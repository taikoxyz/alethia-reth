use alethia_reth_chainspec::{
    hardfork::{TAIKO_DEVNET_HARDFORKS, TaikoHardfork},
    spec::TaikoChainSpec,
};
use alethia_reth_node::{
    TaikoNode,
    proof_history::{
        DEFAULT_PROOF_HISTORY_MAX_STARTUP_PRUNE_BLOCKS,
        DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL, DEFAULT_PROOF_HISTORY_WINDOW,
        ProofHistoryConfig, ProofHistoryStorage, install_proof_history, install_proof_history_rpc,
    },
};
use alethia_reth_primitives::{
    addresses::etna_staking_address,
    etna::ETNA_SYSTEM_CALLER,
    payload::attributes::{RpcL1Origin, TaikoBlockMetadata, TaikoPayloadAttributes},
};
use alethia_reth_rpc::eth::auth::{TaikoAuthExt, TaikoAuthExtApiServer};
use alloy_eips::{eip2935, eip4788};
use alloy_genesis::{Genesis, GenesisAccount};
use alloy_hardforks::{EthereumHardfork, ForkCondition};
use alloy_primitives::{Address, B256, Bytes, U256};
use alloy_rpc_client::RpcClient;
use alloy_rpc_types_engine::{
    ExecutionPayloadEnvelopeV2, ExecutionPayloadEnvelopeV6, ForkchoiceState, ForkchoiceUpdated,
    PayloadAttributes,
};
use reth::{args::RpcServerArgs, rpc::server_types::RpcModuleSelection, tasks::Runtime};
use reth_chainspec::ChainSpec;
use reth_db::{
    ClientVersion, DatabaseEnv,
    mdbx::{DatabaseArguments, init_db},
    test_utils::{TempDatabase, tempdir_path},
};
use reth_node_api::{FullNodeComponents, TreeConfig};
use reth_node_builder::{
    EngineNodeLauncher, FullNode, Node, NodeAdapter, NodeBuilder, NodeConfig, RethFullAdapter,
};
use reth_rpc::eth::EthApiTypes;
use serde_json::Value;
use std::{sync::Arc, time::Duration};

type TestTypes = RethFullAdapter<Arc<TempDatabase<DatabaseEnv>>, TaikoNode>;
pub type TestNode = FullNode<NodeAdapter<TestTypes>, <TaikoNode as Node<TestTypes>>::AddOns>;

/// Where the staking mock forwards every call it accepts. No test transaction touches it, so a
/// witness holds its code only when the block-start call got past the mock's writes.
pub const STAKING_SINK: Address = Address::with_last_byte(0x55);

/// Chain id of `fixtures/etna-genesis.json`.
const FIXTURE_CHAIN_ID: u64 = 167001;

/// The fixture chain's built-in `EtnaStaking` proxy address, where the staking mock sits.
pub fn fixture_staking_address() -> Address {
    etna_staking_address(FIXTURE_CHAIN_ID).expect("the fixture chain has an EtnaStaking address")
}

/// Genesis accounts for the Etna block-start call: a staking mock at the chain's `EtnaStaking`
/// address and the [`STAKING_SINK`] it calls.
///
/// The mock reverts unless called by the system caller. It stores the generation in slot 0, the
/// miss bitmap in slot 1 and the block number in slot 2, calls the sink with all its gas and emits
/// one log, then reverts when the generation is `0xdead`. The sink stores the block number in its
/// slot 0.
pub fn fixture_staking_alloc() -> Vec<(Address, GenesisAccount)> {
    use evm2::interpreter::op as opcode;
    // Jump destinations: offsets of the two `JUMPDEST`s below.
    const AUTHORIZED: u8 = 0x1f;
    const REVERTS: u8 = 0x64;
    let staking = [
        &[opcode::CALLER, opcode::PUSH20][..],
        ETNA_SYSTEM_CALLER.as_slice(),
        &[opcode::EQ, opcode::PUSH1, AUTHORIZED, opcode::JUMPI],
        // Any other caller reverts.
        &[opcode::PUSH1, 0, opcode::PUSH1, 0, opcode::REVERT],
        &[opcode::JUMPDEST], // AUTHORIZED
        &[opcode::PUSH1, 4, opcode::CALLDATALOAD, opcode::PUSH1, 0, opcode::SSTORE],
        &[opcode::PUSH1, 36, opcode::CALLDATALOAD, opcode::PUSH1, 1, opcode::SSTORE],
        &[opcode::NUMBER, opcode::PUSH1, 2, opcode::SSTORE],
        // Call the sink without data or value, drop the success flag, then log topic 1.
        &[opcode::PUSH1, 0, opcode::PUSH1, 0, opcode::PUSH1, 0, opcode::PUSH1, 0],
        &[opcode::PUSH1, 0, opcode::PUSH20],
        STAKING_SINK.as_slice(),
        &[opcode::GAS, opcode::CALL, opcode::POP],
        &[opcode::PUSH1, 1, opcode::PUSH1, 0, opcode::PUSH1, 0, opcode::LOG1],
        // Generation 0xdead reverts.
        &[opcode::PUSH1, 4, opcode::CALLDATALOAD, opcode::PUSH2, 0xde, 0xad, opcode::EQ],
        &[opcode::PUSH1, REVERTS, opcode::JUMPI, opcode::STOP],
        &[opcode::JUMPDEST], // REVERTS
        &[opcode::PUSH1, 0, opcode::PUSH1, 0, opcode::REVERT],
    ]
    .concat();
    assert_eq!(staking[usize::from(AUTHORIZED)], opcode::JUMPDEST);
    assert_eq!(staking[usize::from(REVERTS)], opcode::JUMPDEST);
    // Slot 0 = SLOTNUM.
    let sink = vec![opcode::SLOTNUM, opcode::PUSH1, 0, opcode::SSTORE, opcode::STOP];
    [(fixture_staking_address(), staking), (STAKING_SINK, sink)]
        .into_iter()
        .map(|(address, code)| {
            let account =
                GenesisAccount { nonce: Some(1), code: Some(code.into()), ..Default::default() };
            (address, account)
        })
        .collect()
}

/// The fixture chain: `fixtures/etna-genesis.json` plus [`fixture_staking_alloc`], with Etna from
/// timestamp 100.
pub fn fixture_chain_spec() -> Arc<TaikoChainSpec> {
    fixture_chain_spec_with(|_| {})
}

pub fn fixture_chain_spec_with(customize: impl FnOnce(&mut Genesis)) -> Arc<TaikoChainSpec> {
    let mut genesis: Genesis =
        serde_json::from_str(include_str!("../fixtures/etna-genesis.json")).unwrap();
    genesis.alloc.extend(fixture_staking_alloc());
    customize(&mut genesis);
    let mut forks = TAIKO_DEVNET_HARDFORKS.clone();
    forks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(100));
    forks.insert(EthereumHardfork::Amsterdam, ForkCondition::Timestamp(100));
    let mut inner = ChainSpec::builder()
        .chain(genesis.config.chain_id.into())
        .genesis(genesis)
        .with_forks(forks)
        .build();
    inner.paris_block_and_final_difficulty = Some((0, U256::ZERO));
    Arc::new(TaikoChainSpec { inner })
}

pub fn fixture_attributes(timestamp: u64) -> TaikoPayloadAttributes {
    TaikoPayloadAttributes {
        payload_attributes: PayloadAttributes {
            timestamp,
            prev_randao: B256::ZERO,
            suggested_fee_recipient: Address::with_last_byte(0x42),
            withdrawals: Some(vec![]),
            parent_beacon_block_root: Some(if timestamp >= 100 {
                B256::with_last_byte(1)
            } else {
                B256::ZERO
            }),
            slot_number: None,
            target_gas_limit: None,
        },
        base_fee_per_gas: U256::from(1),
        block_metadata: TaikoBlockMetadata {
            beneficiary: Address::with_last_byte(0x42),
            gas_limit: 30_000_000,
            timestamp: U256::from(timestamp),
            mix_hash: B256::ZERO,
            tx_list: Some(Bytes::from_static(&[0xc0])),
            extra_data: if timestamp >= 100 {
                etna_extra_data(0, 0)
            } else {
                Bytes::from_static(&[0; 7])
            },
        },
        l1_origin: (timestamp < 100).then(|| RpcL1Origin {
            block_id: U256::from(1),
            l2_block_hash: B256::ZERO,
            l1_block_height: Some(U256::from(1)),
            l1_block_hash: Some(B256::with_last_byte(2)),
            build_payload_args_id: [0; 8],
            is_forced_inclusion: false,
            signature: [0; 65],
        }),
        anchor_transaction: None,
    }
}

pub fn with_extra(
    mut attrs: TaikoPayloadAttributes,
    generation: u64,
    miss_bitmap: u128,
) -> TaikoPayloadAttributes {
    attrs.block_metadata.extra_data = etna_extra_data(generation, miss_bitmap);
    attrs
}

/// Returns Etna `extraData`: byte 0 = 100, `generation`, L1 anchor block 1, `miss_bitmap`.
fn etna_extra_data(generation: u64, miss_bitmap: u128) -> Bytes {
    let mut extra_data = [0u8; 29];
    extra_data[0] = 100;
    extra_data[1..7].copy_from_slice(&generation.to_be_bytes()[2..]);
    extra_data[12] = 1;
    extra_data[13..].copy_from_slice(&miss_bitmap.to_be_bytes());
    Bytes::copy_from_slice(&extra_data)
}

/// Returns the staking mock's slots 0 (generation), 1 (miss bitmap) and 2 (block number), then the
/// sink's slot 0 (block number), at the node's latest block.
pub fn staking_mock_record(node: &TestNode) -> (U256, U256, U256, U256) {
    use reth_storage_api::{StateProvider, StateProviderFactory};
    let state = node.provider.latest().unwrap();
    let slot = |address, slot: u64| {
        state.storage(address, B256::from(U256::from(slot))).unwrap().unwrap_or_default()
    };
    let staking = fixture_staking_address();
    (slot(staking, 0), slot(staking, 1), slot(staking, 2), slot(STAKING_SINK, 0))
}

pub async fn launch_test_node(chain_spec: Arc<TaikoChainSpec>) -> eyre::Result<TestNode> {
    launch_test_node_with(chain_spec, TreeConfig::default()).await
}

pub async fn launch_test_node_with(
    chain_spec: Arc<TaikoChainSpec>,
    tree: TreeConfig,
) -> eyre::Result<TestNode> {
    let interval = DEFAULT_PROOF_HISTORY_VERIFICATION_INTERVAL;
    Ok(launch_test_node_with_proofs(chain_spec, tree, interval).await?.0)
}

/// Also returns the node's proof-history storage, which re-executes every `verification_interval`th
/// block.
pub async fn launch_test_node_with_proofs(
    chain_spec: Arc<TaikoChainSpec>,
    tree: TreeConfig,
    verification_interval: u64,
) -> eyre::Result<(TestNode, ProofHistoryStorage)> {
    let runtime = Runtime::test();
    TEST_RUNTIMES.lock().unwrap().push(runtime.clone());
    let path = tempdir_path();
    let mut database = init_db(&path, DatabaseArguments::new(ClientVersion::default()))?;
    database.create_and_track_tables_for::<alethia_reth_db::model::Tables>()?;
    let mut config = NodeConfig::new(chain_spec)
        .with_disabled_discovery()
        .with_rpc(RpcServerArgs::default().with_http().with_http_api(RpcModuleSelection::All))
        .with_unused_ports();
    config.datadir.datadir = path.join("node").into();
    config.network.no_persist_peers = true;
    let builder = NodeBuilder::new(config)
        .with_database(Arc::new(TempDatabase::new(database, path.clone())))
        .with_launch_context(runtime)
        .node(TaikoNode);
    let (builder, handles) = install_proof_history(
        builder,
        Some(ProofHistoryConfig {
            storage_path: path.join("proof-history"),
            window: DEFAULT_PROOF_HISTORY_WINDOW,
            backfill_window_only: false,
            prune_interval: Duration::from_secs(15),
            verification_interval,
            max_startup_prune_blocks: DEFAULT_PROOF_HISTORY_MAX_STARTUP_PRUNE_BLOCKS,
        }),
    )?;
    let handles = handles.unwrap();
    let storage = handles.0.clone();
    let builder = builder.extend_rpc_modules(move |mut ctx| {
        // Mirror the binary's authenticated `taikoAuth` registration.
        let taiko_auth = TaikoAuthExt::new(
            ctx.node().provider().clone(),
            ctx.node().pool().clone(),
            ctx.registry.eth_api().converter().clone(),
            ctx.node().evm_config().clone(),
        );
        ctx.auth_module.merge_auth_methods(taiko_auth.into_rpc())?;
        install_proof_history_rpc(&mut ctx, handles)
    });
    let handle = tokio::time::timeout(
        Duration::from_secs(30),
        builder.launch_with_fn(|builder| {
            let launcher = EngineNodeLauncher::new(
                builder.task_executor().clone(),
                builder.config().datadir(),
                tree.with_cross_block_cache_size(1024 * 1024),
            );
            builder.launch_with(launcher)
        }),
    )
    .await??;
    Ok((handle.node, storage))
}

pub async fn fcu(client: &RpcClient, genesis: B256, head: B256) -> eyre::Result<ForkchoiceUpdated> {
    forkchoice_updated(client, "engine_forkchoiceUpdatedV4", genesis, head, None).await
}

async fn forkchoice_updated(
    client: &RpcClient,
    method: &'static str,
    genesis: B256,
    head: B256,
    attrs: Option<TaikoPayloadAttributes>,
) -> eyre::Result<ForkchoiceUpdated> {
    Ok(tokio::time::timeout(
        Duration::from_secs(30),
        client.request(
            method,
            (
                ForkchoiceState {
                    head_block_hash: head,
                    safe_block_hash: genesis,
                    finalized_block_hash: genesis,
                },
                attrs,
            ),
        ),
    )
    .await??)
}

pub const GOLDEN_TOUCH_KEY: &str =
    "0x92954368afd3caa1f3ce3ead0069c1af414054aefe1ef9aeacc1bf426222ce38";

/// Key of `0x70997970c51812dc3a010c7d01b50e0d17dc79c8`, funded in the fixture genesis.
pub const POOL_SENDER_KEY: &str =
    "0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";

/// An EIP-1559 transaction on the fixture chain with a 1 gwei fee cap, signed by `key`.
pub fn sign_eip1559(
    key: &str,
    nonce: u64,
    tip: u128,
    gas_limit: u64,
    value: u64,
    target: impl Into<alloy_primitives::TxKind>,
    input: Bytes,
) -> reth_ethereum_primitives::TransactionSigned {
    use alloy_consensus::{SignableTransaction, Signed, TxEip1559};
    use alloy_signer::SignerSync;
    let signer: alloy_signer_local::PrivateKeySigner = key.parse().unwrap();
    let tx = TxEip1559 {
        chain_id: 167001,
        nonce,
        gas_limit,
        max_fee_per_gas: 1_000_000_000,
        max_priority_fee_per_gas: tip,
        to: target.into(),
        value: U256::from(value),
        access_list: Default::default(),
        input,
    };
    let signature = signer.sign_hash_sync(&tx.signature_hash()).unwrap();
    Signed::new_unhashed(tx, signature).into()
}

/// The sender authorizes itself after the transaction increments its nonce.
pub fn sign_delegation(
    signer: &alloy_signer_local::PrivateKeySigner,
    nonce: u64,
    address: Address,
    to: Address,
) -> reth_ethereum_primitives::TransactionSigned {
    use alloy_consensus::{SignableTransaction, Signed, TxEip7702};
    use alloy_eips::eip7702::Authorization;
    use alloy_signer::SignerSync;

    let auth = Authorization { chain_id: U256::from(FIXTURE_CHAIN_ID), address, nonce: nonce + 1 };
    let signature = signer.sign_hash_sync(&auth.signature_hash()).unwrap();
    let tx = TxEip7702 {
        chain_id: FIXTURE_CHAIN_ID,
        nonce,
        gas_limit: 1_000_000,
        max_fee_per_gas: 1_000_000_000,
        to,
        authorization_list: vec![auth.into_signed(signature)],
        ..Default::default()
    };
    let signature = signer.sign_hash_sync(&tx.signature_hash()).unwrap();
    Signed::new_unhashed(tx, signature).into()
}

pub fn signed_tx(
    nonce: u64,
    anchor: bool,
    target: Address,
    input: Bytes,
) -> reth_ethereum_primitives::TransactionSigned {
    sign_eip1559(GOLDEN_TOUCH_KEY, nonce, if anchor { 0 } else { 7 }, 1_000_000, 0, target, input)
}

/// An EIP-1559 transaction with tip 7 signed by `key`.
pub fn signed_tx_with_key(
    key: &str,
    nonce: u64,
    target: Address,
    input: Bytes,
) -> reth_ethereum_primitives::TransactionSigned {
    sign_eip1559(key, nonce, 7, 1_000_000, 0, target, input)
}

pub async fn send_raw(
    http: &RpcClient,
    tx: &reth_ethereum_primitives::TransactionSigned,
) -> eyre::Result<B256> {
    use alloy_eips::eip2718::Encodable2718;
    Ok(http.request("eth_sendRawTransaction", [Bytes::from(tx.encoded_2718())]).await?)
}

/// Returns `attrs` without a transaction list, so the build selects from the pool.
pub fn pool_mode(mut attrs: TaikoPayloadAttributes) -> TaikoPayloadAttributes {
    attrs.block_metadata.tx_list = None;
    attrs
}

pub fn with_txs(
    mut attrs: TaikoPayloadAttributes,
    txs: &[reth_ethereum_primitives::TransactionSigned],
) -> TaikoPayloadAttributes {
    attrs.block_metadata.tx_list = Some(alloy_rlp::encode(txs.to_vec()).into());
    attrs
}

pub struct Built {
    /// Whether the block is served by the Etna methods (V4/V5/V6) rather than V2.
    pub etna: bool,
    /// The `blockValue` of the envelope the block was read from.
    pub block_value: U256,
    pub payload: Value,
    pub root: B256,
    pub block: reth_primitives_traits::SealedBlock<reth_ethereum_primitives::Block>,
    pub attrs: TaikoPayloadAttributes,
}

pub async fn build(
    client: &RpcClient,
    spec: Arc<TaikoChainSpec>,
    parent: &alloy_consensus::Header,
    attrs: TaikoPayloadAttributes,
) -> eyre::Result<Built> {
    assert!(parent.number <= 1, "build() assumes the grandparent is genesis at timestamp 0");
    build_on(client, spec, parent, 0, attrs).await
}

pub async fn build_on(
    client: &RpcClient,
    spec: Arc<TaikoChainSpec>,
    parent: &alloy_consensus::Header,
    grandparent_timestamp: u64,
    mut attrs: TaikoPayloadAttributes,
) -> eyre::Result<Built> {
    use alethia_reth_chainspec::hardfork::TaikoHardforks;
    use alethia_reth_consensus::eip4396::{
        MIN_BASE_FEE, block_time_target, calculate_next_block_eip4396_base_fee,
    };
    use alethia_reth_primitives::engine::{TaikoEngineTypes, types::TaikoExecutionData};
    use reth_chainspec::EthChainSpec;
    use reth_node_api::PayloadValidator;
    attrs.base_fee_per_gas = U256::from(calculate_next_block_eip4396_base_fee(
        parent,
        parent.timestamp - grandparent_timestamp,
        block_time_target(spec.is_etna_active(attrs.payload_attributes.timestamp)),
        parent.base_fee_per_gas.unwrap(),
        MIN_BASE_FEE,
    ));
    if let Some(l1_origin) = &mut attrs.l1_origin {
        l1_origin.block_id = U256::from(parent.number + 1);
    }
    let etna = spec.is_etna_active(attrs.payload_attributes.timestamp);
    if etna {
        attrs.payload_attributes.slot_number = Some(parent.number + 1);
        attrs.payload_attributes.target_gas_limit = Some(attrs.block_metadata.gas_limit);
    }
    let fcu_method = if etna { "engine_forkchoiceUpdatedV4" } else { "engine_forkchoiceUpdatedV2" };
    let status = forkchoice_updated(
        client,
        fcu_method,
        spec.genesis_hash(),
        parent.hash_slow(),
        Some(attrs.clone()),
    )
    .await?;
    assert!(status.payload_status.status.is_valid(), "{status:?}");
    let id = status.payload_id.unwrap();
    let root = attrs.payload_attributes.parent_beacon_block_root.unwrap();
    let timeout = Duration::from_secs(30);
    let (block_value, payload, data) = if etna {
        let envelope: ExecutionPayloadEnvelopeV6 =
            tokio::time::timeout(timeout, client.request("engine_getPayloadV6", [id])).await??;
        let payload = serde_json::to_value(&envelope.execution_payload)?;
        (
            envelope.block_value,
            payload,
            TaikoExecutionData::from_new_payload_v5(envelope.execution_payload, root),
        )
    } else {
        // V2 carries the Unzen difficulty in `blockValue`; zero root overrides keep the body's.
        let envelope: ExecutionPayloadEnvelopeV2 =
            tokio::time::timeout(timeout, client.request("engine_getPayloadV2", [id])).await??;
        let mut payload = serde_json::to_value(&envelope.execution_payload)?;
        if spec.commits_zk_gas_to_difficulty(attrs.payload_attributes.timestamp) {
            payload["headerDifficulty"] = serde_json::to_value(envelope.block_value)?;
        }
        payload["txHash"] = serde_json::to_value(B256::ZERO)?;
        payload["withdrawalsHash"] = serde_json::to_value(B256::ZERO)?;
        (envelope.block_value, payload.clone(), serde_json::from_value(payload)?)
    };
    let validator = alethia_reth_rpc::engine::validator::TaikoEngineValidator::new(spec);
    let block =
        <_ as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(&validator, data)?;
    Ok(Built { etna, block_value, payload, root, block: Arc::unwrap_or_clone(block), attrs })
}

pub async fn import(
    client: &RpcClient,
    built: &Built,
) -> eyre::Result<alloy_rpc_types_engine::PayloadStatus> {
    new_payload(client, built, &built.payload).await
}

/// Submits `payload` over the `newPayload` version that serves `built`'s fork.
pub async fn new_payload(
    client: &RpcClient,
    built: &Built,
    payload: &Value,
) -> eyre::Result<alloy_rpc_types_engine::PayloadStatus> {
    let (method, params) = if built.etna {
        (
            "engine_newPayloadV5",
            serde_json::json!([payload, Vec::<B256>::new(), built.root, Vec::<Bytes>::new()]),
        )
    } else {
        ("engine_newPayloadV2", serde_json::json!([payload]))
    };
    Ok(tokio::time::timeout(Duration::from_secs(30), client.request(method, params)).await??)
}

pub async fn canonicalize(client: &RpcClient, genesis: B256, built: &Built) -> eyre::Result<()> {
    let status = import(client, built).await?;
    assert!(status.status.is_valid(), "{status:?}");
    let status = fcu(client, genesis, built.block.hash()).await?;
    assert!(status.payload_status.status.is_valid(), "{status:?}");
    Ok(())
}

/// Returns the node's `debug_executionWitnessByBlockHash` witness of block `hash`.
pub async fn execution_witness(
    node: &TestNode,
    hash: B256,
) -> eyre::Result<alloy_rpc_types_debug::ExecutionWitness> {
    let http = node.rpc_server_handle().http_client().unwrap();
    let witness = http.request("debug_executionWitnessByBlockHash", [hash]);
    Ok(tokio::time::timeout(Duration::from_secs(30), witness).await??)
}

/// Re-executes `built` through the derived-block path and checks that it reproduces the block's zk
/// gas, state root and header, and that the block and tx-list witnesses agree and hold every system
/// contract the block start reads.
pub async fn assert_execution_parity(node: &TestNode, built: &Built) -> eyre::Result<()> {
    use alethia_reth_block::derived_block::{assemble_filtered_block, execute_derived_block};
    use reth_evm::database::StateProviderDatabase;
    use reth_storage_api::{
        HeaderProvider, StateProvider, StateProviderFactory, StateRootProvider,
    };
    let parent = node.provider.sealed_header_by_hash(built.block.parent_hash)?.unwrap();
    let state = node.provider.history_by_block_hash(parent.hash())?;
    let recovered = built.block.clone().try_recover()?;
    let mut derived = execute_derived_block(
        &node.evm_config,
        &parent,
        &recovered,
        StateProviderDatabase::new((&state).into_evm_state_provider()),
    )?;
    assert_eq!(U256::from(derived.finalized_block_zk_gas), built.block.difficulty);
    let root = state.state_root(std::mem::take(&mut derived.hashed_state))?;
    assert_eq!(root, built.block.state_root);
    let assembled = assemble_filtered_block(&node.evm_config, &parent, &recovered, derived, root)?;
    assert_eq!(assembled.header(), built.block.header());
    let witness = execution_witness(node, built.block.hash()).await?;
    let http = node.rpc_server_handle().http_client().unwrap();
    let replay: alloy_rpc_types_debug::ExecutionWitness = tokio::time::timeout(
        Duration::from_secs(30),
        http.request(
            "debug_executionWitnessForTxList",
            (
                alloy_eips::BlockId::hash(built.block.hash()),
                built.attrs.block_metadata.tx_list.clone().unwrap(),
            ),
        ),
    )
    .await??;
    // Witness node ordering is not contractual; compare the exact sets of proof preimages.
    let normalized = |mut witness: alloy_rpc_types_debug::ExecutionWitness| {
        witness.state.sort();
        witness.codes.sort();
        witness.keys.sort();
        witness.headers.sort();
        witness
    };
    assert_eq!(normalized(witness.clone()), normalized(replay));
    assert!(!witness.state.is_empty());
    assert!(!witness.headers.is_empty());
    // The block-start call loads the staking proxy even when it reverts, so a guest replays it.
    let staking = fixture_staking_address();
    let staking_code = state.account_code(&staking)?.expect("the fixture deploys the staking mock");
    for (address, code) in [
        (staking, staking_code.original_bytes()),
        (eip4788::BEACON_ROOTS_ADDRESS, eip4788::BEACON_ROOTS_CODE.clone()),
        (eip2935::HISTORY_STORAGE_ADDRESS, eip2935::HISTORY_STORAGE_CODE.clone()),
    ] {
        assert!(witness.codes.contains(&code), "missing {address} code");
        assert!(
            witness.keys.contains(&Bytes::copy_from_slice(address.as_slice())),
            "missing {address} account key"
        );
    }
    for slot in [
        built.block.timestamp % 8191,
        built.block.timestamp % 8191 + 8191,
        (built.block.number - 1) % 8191,
    ] {
        assert!(
            witness.keys.contains(&Bytes::copy_from_slice(&U256::from(slot).to_be_bytes::<32>())),
            "missing storage key {slot}"
        );
    }
    Ok(())
}

static TEST_RUNTIMES: std::sync::Mutex<Vec<Runtime>> = std::sync::Mutex::new(Vec::new());

struct RuntimeCleanup;
impl Drop for RuntimeCleanup {
    fn drop(&mut self) {
        // Engine tree/persistence workers keep MDBX alive until their shutdown signal fires.
        // This guard runs before Tokio is dropped, including while unwinding a failed assertion.
        let mut stopped = true;
        for runtime in TEST_RUNTIMES.lock().unwrap().drain(..) {
            stopped &= runtime.graceful_shutdown_with_timeout(Duration::from_secs(5));
        }
        // Never panic again while unwinding.
        assert!(stopped || std::thread::panicking(), "node shutdown timed out");
    }
}

pub fn run_live_test(
    future: impl std::future::Future<Output = eyre::Result<()>>,
) -> eyre::Result<()> {
    // Serialize across cargo test threads and nextest processes. Hold the lock until both
    // Reth's worker threads and Tokio have shut down, so MDBX mappings cannot accumulate.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(std::env::temp_dir().join("alethia-reth-etna-engine-tests.lock"))?;
    lock.lock()?;
    let tokio = tokio::runtime::Runtime::new()?;
    let _cleanup = RuntimeCleanup;
    tokio.block_on(async { tokio::time::timeout(Duration::from_secs(60), future).await? })
}
