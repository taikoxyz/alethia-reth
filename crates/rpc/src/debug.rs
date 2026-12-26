//! Proof-history backed overrides for selected `debug_` RPC methods.

mod pages;

use crate::proof_state::{
    ProofHistoryReadiness, ProofHistoryStateProviderFactory, flatten_blocking_task,
};
use alethia_reth_block::{
    config::TaikoEvmConfig,
    executor::{is_recoverable_non_anchor_tx_error, is_zk_gas_limit_exceeded},
};
use alethia_reth_chainspec::hardfork::TaikoHardforks;
use alethia_reth_primitives::{
    payload::builder::decode_recovered_transactions, transaction::is_allowed_tx_type,
};
use alloy_consensus::{BlockHeader, transaction::Recovered};
use alloy_eips::{BlockId, BlockNumberOrTag};
use alloy_primitives::{Address, B256, Bytes};
use alloy_rpc_types_debug::ExecutionWitness;
use evm2::{
    bytecode::Bytecode,
    evm::{Cache, CacheDB, Db, DynDatabase},
};
use jsonrpsee::{core::RpcResult, proc_macros::rpc};
use reth_ethereum::{EthPrimitives, TransactionSigned};
use reth_ethereum_primitives::Block;
use reth_evm::{
    BlockExecutorFactory, CommitChanges, ConfigureEvm,
    database::StateProviderDatabase,
    execute::{BlockExecutionError, BlockExecutor},
    witness::ExecutionWitnessRecord,
};
use reth_optimism_trie::{OpProofsStorage, OpProofsStore};
use reth_primitives_traits::RecoveredBlock;
use reth_provider::{HeaderProvider, StateProvider};
use reth_rpc_eth_api::helpers::FullEthApi;
use reth_rpc_eth_types::EthApiError;
use reth_trie_common::{ExecutionWitnessMode, bundle_state::BundleState};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Semaphore;

/// Maximum number of concurrent proof-history witness requests.
const MAX_CONCURRENT_WITNESS_REQUESTS: usize = 3;

/// Upper bound on the raw (decompressed) RLP tx-list bytes accepted for replay.
///
/// This is a resource guard, not a protocol limit. Derivation does not cap a block's compressed or
/// decompressed tx-list size. The replayed list may also carry transactions the block skipped,
/// which consume no gas, so the block gas limit does not bound it either. The bound is 64 MiB
/// because the Engine API auth server accepts request bodies of at most 128 MiB, which carry the tx
/// list as hex. No tx list derived through the Engine API can therefore exceed it. The request-size
/// limit of the RPC server that serves this method (`--rpc.max-request-size`) applies first.
const MAX_TX_LIST_RAW_BYTES: usize = 64 * 1024 * 1024;

/// RPC server trait for Taiko proof-history backed `debug_` witness methods.
#[rpc(server, namespace = "debug")]
pub trait TaikoDebugWitnessApi {
    /// Returns an execution witness for a canonical block number or tag.
    #[method(name = "executionWitness")]
    async fn execution_witness(
        &self,
        block: BlockNumberOrTag,
        mode: Option<ExecutionWitnessMode>,
    ) -> RpcResult<ExecutionWitness>;

    /// Returns an execution witness for a block hash.
    #[method(name = "executionWitnessByBlockHash")]
    async fn execution_witness_by_block_hash(
        &self,
        hash: B256,
        mode: Option<ExecutionWitnessMode>,
    ) -> RpcResult<ExecutionWitness>;

    /// Returns the canonical witness as base64 RLP with hashes in place of code.
    #[method(name = "executionWitnessManifestV1")]
    async fn execution_witness_manifest_v1(&self, block_hash: B256) -> RpcResult<String>;

    /// Returns the longest prefix of the requested codes fitting one base64-wrapped RLP page.
    /// Pass the executed block hash from the manifest and resume at the first unreturned hash.
    #[method(name = "executionWitnessCodesV1")]
    async fn execution_witness_codes_v1(
        &self,
        block_hash: B256,
        hashes: Vec<B256>,
    ) -> RpcResult<String>;

    /// Replays an explicit transaction list on top of the requested block's parent state and
    /// returns the generated execution witness.
    #[method(name = "executionWitnessForTxList")]
    async fn execution_witness_for_tx_list(
        &self,
        block: BlockId,
        tx_list: Bytes,
        mode: Option<ExecutionWitnessMode>,
        options: Option<TxListWitnessOptions>,
    ) -> RpcResult<ExecutionWitness>;
}

/// Options for `debug_executionWitnessForTxList`.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxListWitnessOptions {
    /// Skip matching recomputed zk gas against `header.difficulty`.
    ///
    /// This is only useful for debug experiments that replay non-canonical transaction lists on
    /// top of a canonical parent state.
    #[serde(default)]
    pub skip_zk_gas_difficulty_check: bool,
}

/// `debug_` namespace overrides that use proof-history state for witness generation.
#[derive(Debug)]
pub struct TaikoDebugWitnessExt<Eth, Storage, Provider> {
    /// Provider used to fetch ancestor block headers for the returned witness.
    provider: Provider,
    /// Ethereum RPC API used to load blocks, state, and the EVM configuration.
    eth_api: Eth,
    /// Factory for sidecar-backed state providers.
    state_provider_factory: ProofHistoryStateProviderFactory<Eth, Storage>,
    /// Semaphore limiting concurrent witness generation.
    semaphore: Arc<Semaphore>,
}

impl<Eth, Storage, Provider> TaikoDebugWitnessExt<Eth, Storage, Provider>
where
    Eth: FullEthApi<Primitives = EthPrimitives, Evm = TaikoEvmConfig> + Send + Sync + 'static,
    Storage: OpProofsStore + Clone + 'static,
    Provider: HeaderProvider + Clone + Send + Sync + 'static,
    Provider::Header: BlockHeader + alloy_rlp::Encodable,
{
    /// Creates a new proof-history backed debug witness override.
    pub fn new(
        provider: Provider,
        eth_api: Eth,
        storage: OpProofsStorage<Storage>,
        readiness: ProofHistoryReadiness,
    ) -> Self {
        Self {
            provider,
            state_provider_factory: ProofHistoryStateProviderFactory::new(
                eth_api.clone(),
                storage,
                readiness,
            ),
            eth_api,
            semaphore: Arc::new(Semaphore::new(MAX_CONCURRENT_WITNESS_REQUESTS)),
        }
    }

    /// Executes once, formatting the result on the same blocking worker as the EVM replay.
    async fn execution_witness_for_id<T: Send + 'static>(
        &self,
        block_id: BlockId,
        mode: ExecutionWitnessMode,
        tx_list: Option<(Bytes, TxListWitnessOptions)>,
        format: impl FnOnce(B256, B256, ExecutionWitness) -> Result<T, EthApiError> + Send + 'static,
    ) -> Result<T, Eth::Error> {
        let block = self
            .eth_api
            .recovered_block(block_id)
            .await?
            .ok_or(EthApiError::HeaderNotFound(block_id))?;
        let evm_config = self.eth_api.evm_config().clone();
        let header_provider = self.provider.clone();
        self.with_block_state(block.parent_hash(), move |state_provider| {
            let db = StateProviderDatabase::new(state_provider.into_evm_state_provider());
            let mut state = CacheDB::new(Db::new(db));
            let output = if let Some((list, options)) = tx_list {
                // Keep signature recovery on the same permit-guarded worker as replay.
                let txs = decode_recovered_tx_list(list)?;
                replay_for_witness(
                    &evm_config,
                    &mut state,
                    &block,
                    txs.iter().map(Recovered::as_recovered_ref),
                    Some(options),
                )
            } else {
                replay_for_witness(
                    &evm_config,
                    &mut state,
                    &block,
                    block.transactions_recovered(),
                    None,
                )
            }?;
            let witness = execution_witness(
                &mut state,
                output,
                state_provider,
                &header_provider,
                block.header().number(),
                mode,
            )?;
            format(block.hash(), block.parent_hash(), witness)
        })
        .await
    }

    /// Runs proof-history lookups and response assembly under the witness concurrency limit.
    async fn with_block_state<T: Send + 'static>(
        &self,
        block_hash: B256,
        read: impl FnOnce(&dyn StateProvider) -> Result<T, EthApiError> + Send + 'static,
    ) -> Result<T, Eth::Error> {
        // The blocking task outlives a cancelled request, so it must own the permit.
        let permit = self
            .semaphore
            .clone()
            .acquire_owned()
            .await
            .expect("witness request semaphore is never closed");
        let (block_number, canonical_state) = self
            .state_provider_factory
            .resolve_block_state(BlockId::hash(block_hash))
            .await
            .map_err(EthApiError::from)?;
        let factory = self.state_provider_factory.clone();
        let witness_task = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let state_provider = factory.state_provider_at(canonical_state, block_number)?;
            read(&*state_provider)
        })
        .await;
        Ok(flatten_blocking_task(witness_task)?)
    }
}

impl<Eth, Storage, Provider> TaikoDebugWitnessApiServer
    for TaikoDebugWitnessExt<Eth, Storage, Provider>
where
    Eth: FullEthApi<Primitives = EthPrimitives, Evm = TaikoEvmConfig> + Send + Sync + 'static,
    Storage: OpProofsStore + Clone + 'static,
    Provider: HeaderProvider + Clone + Send + Sync + 'static,
    Provider::Header: BlockHeader + alloy_rlp::Encodable,
{
    /// Handles `debug_executionWitness` with proof-history backed state.
    async fn execution_witness(
        &self,
        block: BlockNumberOrTag,
        mode: Option<ExecutionWitnessMode>,
    ) -> RpcResult<ExecutionWitness> {
        self.execution_witness_for_id(
            block.into(),
            mode.unwrap_or_default(),
            None,
            |_, _, witness| Ok(witness),
        )
        .await
        .map_err(Into::into)
    }

    /// Handles `debug_executionWitnessByBlockHash` with proof-history backed state.
    async fn execution_witness_by_block_hash(
        &self,
        hash: B256,
        mode: Option<ExecutionWitnessMode>,
    ) -> RpcResult<ExecutionWitness> {
        self.execution_witness_for_id(
            hash.into(),
            mode.unwrap_or_default(),
            None,
            |_, _, witness| Ok(witness),
        )
        .await
        .map_err(Into::into)
    }

    /// Returns the canonical witness with code references after one replay.
    async fn execution_witness_manifest_v1(&self, block_hash: B256) -> RpcResult<String> {
        self.execution_witness_for_id(
            block_hash.into(),
            ExecutionWitnessMode::Canonical,
            None,
            |block, parent, witness| Ok(pages::manifest(block, parent, witness)),
        )
        .await
        .map_err(Into::into)
    }

    /// Uses the executed block so the provider also sees code created in the block.
    async fn execution_witness_codes_v1(
        &self,
        block_hash: B256,
        hashes: Vec<B256>,
    ) -> RpcResult<String> {
        pages::validate_hashes(&hashes)?;
        // `with_block_state` reports an unknown block as an internal error.
        if !self.provider.is_known(block_hash).map_err(EthApiError::from)? {
            return Err(EthApiError::HeaderNotFound(block_hash.into()).into());
        }
        self.with_block_state(block_hash, move |provider| {
            pages::codes(&hashes, |hash| {
                Ok(provider.bytecode_by_hash(hash)?.map(|code| code.original_bytes()))
            })
        })
        .await
        .map_err(Into::into)
    }

    /// Handles `debug_executionWitnessForTxList` with proof-history backed parent state.
    async fn execution_witness_for_tx_list(
        &self,
        block: BlockId,
        tx_list: Bytes,
        mode: Option<ExecutionWitnessMode>,
        options: Option<TxListWitnessOptions>,
    ) -> RpcResult<ExecutionWitness> {
        self.execution_witness_for_id(
            block,
            mode.unwrap_or_default(),
            Some((tx_list, options.unwrap_or_default())),
            |_, _, witness| Ok(witness),
        )
        .await
        .map_err(Into::into)
    }
}

/// Preserve Alethia's witness format across the switch from revm state to evm2's cache.
/// Both the canonical block and candidate list RPCs expose the same post-execution keys.
fn execution_witness<DB, H: HeaderProvider>(
    state: &mut CacheDB<DB>,
    mut output: BundleState,
    provider: &dyn StateProvider,
    headers: &H,
    number: u64,
    mode: ExecutionWitnessMode,
) -> Result<ExecutionWitness, EthApiError>
where
    H::Header: alloy_rlp::Encodable,
{
    // The cache contains parent reads and CREATE deployments. Only legacy witnesses
    // also include the bundle's code, including newly assigned EIP-7702 delegations.
    let contracts = std::mem::take(&mut output.contracts);
    state.commit_source(&evm2::block::BundleSource(&output));
    let mut witness = ExecutionWitnessRecord::new(state)
        .into_execution_witness(provider, headers, number, mode)?;
    if !mode.is_canonical() {
        // CacheDB starts with the empty program, even if no account received it.
        let has_new_empty_code = output.state.values().any(|account| {
            account.original_info.is_none() &&
                account.info.as_ref().is_some_and(|info| info.is_empty_code_hash())
        });
        if !has_new_empty_code {
            witness.codes.retain(|code| !code.is_empty());
        }
        witness.codes.extend(contracts.values().map(|code| code.original_bytes()));
    }
    // Nonexistent accounts are proof targets but have no post-state key in the
    // Taiko RPC. Filter addresses after proof construction, leaving slot keys intact.
    witness.keys.retain(|key| {
        key.len() != Address::len_bytes() ||
            state.cache.accounts.get(&Address::from_slice(key)).is_some_and(Option::is_some)
    });
    Ok(witness)
}

/// Replays a committed block strictly. Only explicit candidate lists use prover filtering.
fn replay_for_witness<'tx, DB: DynDatabase>(
    evm_config: &TaikoEvmConfig,
    state: &mut CacheDB<DB>,
    block: &RecoveredBlock<Block>,
    transactions: impl Iterator<Item = Recovered<&'tx TransactionSigned>>,
    tx_list: Option<TxListWitnessOptions>,
) -> Result<BundleState, EthApiError> {
    let requires_legacy_anchor = !evm_config.chain_spec().is_etna_active(block.timestamp());
    let mut created = Cache::default();
    let evm = evm_config
        .evm_for_block(&mut *state, block.header())
        .map_err(|err| EthApiError::EvmCustom(err.to_string()))?;
    let mut ctx = evm_config
        .context_for_block(block.sealed_block())
        .map_err(|err| EthApiError::EvmCustom(err.to_string()))?;
    if tx_list.is_some_and(|options| options.skip_zk_gas_difficulty_check) {
        ctx.expected_difficulty = None;
    }
    let mut executor = evm_config.block_executor_factory().create_executor(evm, ctx);
    executor.apply_pre_execution_changes()?;

    for (idx, tx) in transactions.enumerate() {
        let is_anchor = requires_legacy_anchor && idx == 0;
        if tx_list.is_some() && should_skip_disallowed_tx_type(tx.inner(), is_anchor)? {
            continue;
        }

        let mut delegations = Vec::new();
        let result = executor.execute_transaction_with_commit_condition(tx, |_, changes| {
            record_witness_changes(changes, &mut created, &mut delegations);
            CommitChanges::Yes
        });
        if let Err(err) = result {
            if tx_list.is_none() || !is_recoverable_tx_list_error(&err, is_anchor) {
                return Err(err.into());
            }
            if is_zk_gas_limit_exceeded(&err) {
                break;
            }
            continue;
        }

        // Keep block-local delegations inline on their authorities. A cache hit would hide a
        // parent code read for another authority that delegates to the same target.
        let cache = &mut executor.evm_mut().overlay_db_mut().cache;
        for (authority, code) in delegations {
            if let Some(Some(info)) = cache.accounts.get_mut(&authority) {
                cache.contracts.remove(&info.code_hash);
                info.code = Some(code);
            }
        }
    }

    let output = executor.finish()?;
    state.cache.merge(created);
    Ok(output.state)
}

/// Records contract code and slot reads served by the overlay, plus delegations to
/// restore after commit. The final bundle supplies constructor writes.
fn record_witness_changes(
    changes: evm2::TxStateChanges<'_>,
    created: &mut Cache,
    delegations: &mut Vec<(Address, Bytecode)>,
) {
    for account in changes.account_changes() {
        // evm2 strips inline code even on a nonce or balance change. In that case
        // `account.code` is empty because the code hash stayed the same.
        if let Some(code) = account.current.and_then(|info| info.code.as_ref()) &&
            code.is_eip7702() &&
            account.is_info_changed()
        {
            delegations.push((account.address, code.clone()));
        }

        if account.selfdestructed && account.current.is_none() {
            // The deployed code is still part of the witness, but its slots are gone.
            created.storage.remove(&account.address);
        } else if account.created {
            created.storage.entry(account.address).or_default();
            if let Some((hash, code)) = account.code {
                created.contracts.insert(hash, code.clone());
            }
        } else if let Some(storage) = created.storage.get_mut(&account.address) {
            for (&key, slot) in &account.storage.slots {
                storage.slots.insert(key, slot.value.current);
            }
        }
    }
}

/// Decode an RLP transaction list and recover each transaction signer for EVM execution.
///
/// Rejects oversized inputs (see [`check_tx_list_size`]) before decoding. Uses the same lenient
/// ingestion as the payload builder ([`decode_recovered_transactions`]): transactions whose signer
/// cannot be recovered are skipped rather than failing the request, so the replayed witness matches
/// what the node would have executed for the same tx list. A malformed top-level RLP list is still
/// reported as an error.
fn decode_recovered_tx_list(
    tx_list: Bytes,
) -> Result<Vec<Recovered<TransactionSigned>>, EthApiError> {
    let raw = tx_list.as_ref();
    check_tx_list_size(raw, MAX_TX_LIST_RAW_BYTES)?;
    decode_recovered_transactions(raw)
        .map_err(|err| EthApiError::EvmCustom(format!("failed to decode tx list: {err}")))
}

/// Reject a tx list whose raw RLP bytes exceed `max_raw` before any decoding work.
///
/// `raw` is the decompressed RLP tx list. The check only bounds replay work; it is not a
/// protocol rule (see [`MAX_TX_LIST_RAW_BYTES`]), so no DA or compressed-size limit is applied.
fn check_tx_list_size(raw: &[u8], max_raw: usize) -> Result<(), EthApiError> {
    if raw.len() > max_raw {
        return Err(EthApiError::EvmCustom(format!(
            "tx list size {} exceeds raw limit {max_raw}",
            raw.len(),
        )));
    }

    Ok(())
}

/// Return whether a transaction-list replay error should be tolerated for prover witness parity.
///
/// Anchor (index 0) failures are always fatal; non-anchor failures defer to the shared
/// [`is_recoverable_non_anchor_tx_error`] classifier so the recoverable error set stays in sync
/// with the prover executor and cannot drift.
fn is_recoverable_tx_list_error(err: &BlockExecutionError, is_anchor_transaction: bool) -> bool {
    !is_anchor_transaction && is_recoverable_non_anchor_tx_error(err)
}

/// Return whether a disallowed transaction type should be skipped in tx-list replay.
///
/// Non-anchor transactions match the payload-builder filtering behavior. The anchor transaction is
/// mandatory block setup, so silently skipping it would produce a witness for a block the node
/// would never execute.
fn should_skip_disallowed_tx_type(
    tx: &TransactionSigned,
    is_anchor_transaction: bool,
) -> Result<bool, EthApiError> {
    if is_allowed_tx_type(tx) {
        return Ok(false);
    }

    if is_anchor_transaction {
        return Err(EthApiError::EvmCustom("anchor transaction type is not allowed".to_string()));
    }

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use alethia_reth_block::tx_selection::zlib_compressed_len;
    use alloy_consensus::{Signed, TxEip4844, TxLegacy};
    use alloy_eips::eip4844::BYTES_PER_BLOB;
    use alloy_primitives::{Address, Bytes, Signature, TxKind, U256, keccak256};
    use alloy_rlp::Encodable;
    use reth_evm::execute::BlockValidationError;
    use serde_json::json;

    #[test]
    fn etna_witness_replay_filters_an_invalid_first_transaction() {
        use alethia_reth_block::config::TaikoEvmConfig;
        use alethia_reth_chainspec::{TAIKO_DEVNET, hardfork::TaikoHardfork};
        use alloy_consensus::Header;
        use alloy_hardforks::ForkCondition;
        use evm2::evm::{AccountInfo, InMemoryDB};
        use reth_primitives_traits::SignedTransaction;

        let mut spec = (*TAIKO_DEVNET).as_ref().clone();
        spec.inner.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(0));
        let chain_id = spec.inner.chain().id();
        let config = TaikoEvmConfig::new(Arc::new(spec));
        let signed = |nonce| -> TransactionSigned {
            Signed::new_unchecked(
                TxLegacy {
                    chain_id: Some(chain_id),
                    nonce,
                    gas_price: 1,
                    gas_limit: 21_000,
                    to: TxKind::Call(Address::with_last_byte(0xBB)),
                    ..Default::default()
                },
                Signature::new(U256::from(1), U256::from(2), false),
                B256::ZERO,
            )
            .into()
        };
        let valid = signed(0);
        let sender = valid.try_recover().unwrap();
        // Before Etna a failing index-0 transaction is a fatal anchor failure. From Etna on, its
        // too-high nonce is filtered like any other position and the valid follower commits.
        let mut encoded = vec![];
        vec![signed(99), valid].encode(&mut encoded);
        let txs = decode_recovered_tx_list(encoded.into()).unwrap();
        assert_eq!(txs.len(), 2, "both transactions must reach the replay loop");
        let block = RecoveredBlock::new_unhashed(
            Block {
                header: Header {
                    number: 1,
                    timestamp: 1,
                    base_fee_per_gas: Some(0),
                    gas_limit: 30_000_000,
                    extra_data: vec![
                        100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                        0, 0, 0, 0, 0,
                    ]
                    .into(),
                    parent_beacon_block_root: Some(B256::with_last_byte(7)),
                    ..Default::default()
                },
                body: Default::default(),
            },
            Vec::new(),
        );
        let mut state = InMemoryDB::default();
        for tx in &txs {
            state.insert_account_info(
                &tx.signer(),
                AccountInfo { balance: U256::from(100_000_000), ..Default::default() },
            );
        }

        let mut replay = |options| {
            replay_for_witness(
                &config,
                &mut state,
                &block,
                txs.iter().map(Recovered::as_recovered_ref),
                options,
            )
        };
        assert!(matches!(replay(None), Err(EthApiError::InvalidTransaction(_))));
        let output = replay(Some(TxListWitnessOptions::default()))
            .expect("an Etna first transaction is not an anchor");
        let sender_nonce = output
            .account(&sender)
            .and_then(|account| account.info.as_ref())
            .map(|info| info.nonce);
        assert_eq!(sender_nonce, Some(1), "the valid follower must commit");
    }

    #[test]
    fn decode_recovered_tx_list_accepts_empty_rlp_list() {
        let txs = decode_recovered_tx_list(Bytes::from_static(&[0xc0])).unwrap();

        assert!(txs.is_empty());
    }

    #[test]
    fn blob_transactions_are_not_an_allowed_tx_type() {
        // The replay loop skips any tx for which `is_allowed_tx_type` is false, matching the build
        // paths. Blob (EIP-4844) transactions are never allowed in a Taiko block; legacy ones are.
        let signature = Signature::new(U256::from(1u64), U256::from(1u64), false);

        let legacy: TransactionSigned = Signed::new_unchecked(
            TxLegacy {
                chain_id: Some(1),
                nonce: 0,
                gas_price: 1,
                gas_limit: 21_000,
                to: TxKind::Call(Address::ZERO),
                value: U256::ZERO,
                input: Bytes::new(),
            },
            signature,
            B256::ZERO,
        )
        .into();
        assert!(is_allowed_tx_type(&legacy));

        let blob = blob_transaction();
        assert!(!is_allowed_tx_type(&blob));
    }

    #[test]
    fn decode_recovered_tx_list_skips_unrecoverable_transactions() {
        // A legacy transaction with `r = 0` has an unrecoverable signature. Previously this aborted
        // the whole request; it must now be skipped, matching the payload builder's lenient tx-list
        // ingestion so the replay reflects what the node would have executed.
        let tx = TxLegacy {
            chain_id: Some(1),
            nonce: 0,
            gas_price: 1,
            gas_limit: 21_000,
            to: TxKind::Call(Address::ZERO),
            value: U256::ZERO,
            input: Bytes::new(),
        };
        let signature = Signature::new(U256::ZERO, U256::from(1u64), false);
        let signed: TransactionSigned = Signed::new_unchecked(tx, signature, B256::ZERO).into();
        let mut encoded = Vec::new();
        vec![signed].encode(&mut encoded);

        let txs = decode_recovered_tx_list(Bytes::from(encoded))
            .expect("unrecoverable transactions are skipped, not fatal");

        assert!(txs.is_empty());
    }

    #[test]
    fn tx_list_replay_recovers_non_anchor_block_gas_errors() {
        let err = BlockExecutionError::Validation(
            BlockValidationError::TransactionGasLimitMoreThanAvailableBlockGas {
                transaction_gas_limit: 2,
                block_available_gas: 1,
            },
        );

        assert!(is_recoverable_tx_list_error(&err, false));
        assert!(!is_recoverable_tx_list_error(&err, true));
    }

    #[test]
    fn tx_list_replay_rejects_disallowed_anchor_tx_type() {
        let blob = blob_transaction();

        let err = should_skip_disallowed_tx_type(&blob, true)
            .expect_err("anchor transaction type failures must be fatal");

        assert!(err.to_string().contains("anchor transaction type is not allowed"), "{err}");
    }

    #[test]
    fn tx_list_replay_skips_disallowed_non_anchor_tx_type() {
        let blob = blob_transaction();

        let should_skip = should_skip_disallowed_tx_type(&blob, false)
            .expect("non-anchor disallowed tx types should be skipped");

        assert!(should_skip);
    }

    #[test]
    fn tx_list_witness_options_validate_difficulty_by_default() {
        let options = TxListWitnessOptions::default();

        assert!(!options.skip_zk_gas_difficulty_check);
    }

    #[test]
    fn tx_list_witness_options_accept_camel_case_skip_flag() {
        let options: TxListWitnessOptions =
            serde_json::from_value(json!({ "skipZkGasDifficultyCheck": true })).unwrap();

        assert!(options.skip_zk_gas_difficulty_check);
    }

    #[test]
    fn check_tx_list_size_enforces_raw_limit_inclusively() {
        assert!(check_tx_list_size(&[0u8; 4], 4).is_ok());

        let err = check_tx_list_size(&[0u8; 5], 4).expect_err("raw byte limit must be enforced");
        assert!(err.to_string().contains("raw limit"), "{err}");
    }

    #[test]
    fn decode_recovered_tx_list_accepts_list_larger_than_one_blob_compressed() {
        // Derivation has no per-block DA limit, so a tx list that does not fit one blob after
        // zlib compression is still a list a canonical block may have been derived from.
        let mut input = Vec::with_capacity(2 * BYTES_PER_BLOB);
        let mut word = B256::ZERO;
        while input.len() < 2 * BYTES_PER_BLOB {
            word = keccak256(word);
            input.extend_from_slice(word.as_slice());
        }
        let tx = TxLegacy {
            chain_id: Some(1),
            nonce: 0,
            gas_price: 1,
            gas_limit: 21_000,
            to: TxKind::Call(Address::ZERO),
            value: U256::ZERO,
            input: input.into(),
        };
        let signature = Signature::new(U256::from(1u64), U256::from(1u64), false);
        let signed: TransactionSigned = Signed::new_unchecked(tx, signature, B256::ZERO).into();
        let mut encoded = Vec::new();
        vec![signed].encode(&mut encoded);
        assert!(zlib_compressed_len(&encoded) > BYTES_PER_BLOB as u64);

        decode_recovered_tx_list(Bytes::from(encoded))
            .expect("compressed tx-list size must not limit replay");
    }

    fn blob_transaction() -> TransactionSigned {
        let signature = Signature::new(U256::from(1u64), U256::from(1u64), false);

        Signed::new_unchecked(
            TxEip4844 {
                chain_id: 1,
                nonce: 0,
                gas_limit: 21_000,
                max_fee_per_gas: 1,
                max_priority_fee_per_gas: 0,
                to: Address::ZERO,
                value: U256::ZERO,
                access_list: Default::default(),
                blob_versioned_hashes: vec![B256::ZERO],
                max_fee_per_blob_gas: 1,
                input: Bytes::new(),
            },
            signature,
            B256::ZERO,
        )
        .into()
    }
}
