//! Live trie collector executing blocks against proof-history storage.
//!
//! Kept from `reth-optimism-trie` at OP `bcf489ea`; its replacement (`EngineHandle`) buffers blocks
//! in memory and persists them in batches on its own thread.

use alloy_eips::{BlockNumHash, eip1898::BlockWithParent};
use reth_evm::{ConfigureEvm, database::StateProviderDatabase, execute::Executor};
use reth_optimism_trie::{
    BlockStateDiff, OpProofsStorage, OpProofsStorageError, OpProofsStore,
    api::{OpProofsProviderRO, OpProofsProviderRw},
    provider::OpProofsStateProviderRef,
};
use reth_primitives_traits::{AlloyBlockHeader, BlockTy, RecoveredBlock};
use reth_provider::{
    HashedPostStateProvider, StateProvider, StateProviderFactory, StateRootProvider,
};
use reth_trie_common::{HashedPostStateSorted, updates::TrieUpdatesSorted};
use std::time::Instant;
use tracing::info;

/// Live trie collector for external proofs storage.
#[derive(Debug)]
pub struct LiveTrieCollector<'tx, Evm, Provider, PreimageStore> {
    /// EVM configuration used to re-execute blocks whose trie updates are collected.
    evm_config: Evm,
    /// Provider the collector reads parent state from.
    provider: Provider,
    /// Proof-history storage the collected trie updates are written to.
    storage: &'tx OpProofsStorage<PreimageStore>,
}

impl<'tx, Evm, Provider, Store> LiveTrieCollector<'tx, Evm, Provider, Store>
where
    Evm: ConfigureEvm,
    Provider: StateProviderFactory,
    Store: 'tx + OpProofsStore + Clone + 'static,
{
    /// Creates a collector that executes blocks with `evm_config` against `provider` and writes
    /// their trie updates into `storage`.
    pub const fn new(
        evm_config: Evm,
        provider: Provider,
        storage: &'tx OpProofsStorage<Store>,
    ) -> Self {
        Self { evm_config, provider, storage }
    }

    /// Re-executes a direct child of the stored tip and appends its updates only if the root
    /// matches the header. Returns `OutOfOrder` before execution for any other block.
    pub fn execute_and_store_block_updates(
        &self,
        block: &RecoveredBlock<BlockTy<Evm::Primitives>>,
    ) -> Result<(), OpProofsStorageError> {
        let start = Instant::now();
        let provider_ro = self.storage.provider_ro()?;
        let latest = provider_ro.get_proof_window()?.latest;
        // The store rechecks this when writing in case a reorg moved the tip.
        if block.parent_hash() != latest.hash {
            return Err(OpProofsStorageError::OutOfOrder {
                block_number: block.number(),
                parent_block_hash: block.parent_hash(),
                latest_block_hash: latest.hash,
            });
        }

        let state_provider = OpProofsStateProviderRef::new(
            self.provider.state_by_block_hash(block.parent_hash())?,
            provider_ro,
            latest.number,
        );

        let db = StateProviderDatabase::new((&state_provider).into_evm_state_provider());
        let block_executor = self.evm_config.executor(db);

        let execution_result = block_executor.execute(block)?;

        let executed = Instant::now();

        let hashed_state = state_provider.hashed_post_state(&execution_result.state)?;
        let (state_root, trie_updates) =
            state_provider.state_root_with_updates(hashed_state.clone())?;

        if state_root != block.state_root() {
            return Err(OpProofsStorageError::StateRootMismatch {
                block_number: block.number(),
                current_state_hash: state_root,
                expected_state_hash: block.state_root(),
            });
        }

        let rooted = Instant::now();
        let provider_rw = self.storage.provider_rw()?;
        let update_result = provider_rw.store_trie_updates(
            block.block_with_parent(),
            BlockStateDiff {
                sorted_trie_updates: trie_updates.into_sorted(),
                sorted_post_state: hashed_state.into_sorted(),
            },
        )?;
        provider_rw.commit()?;

        let written = Instant::now();
        info!(
            block_number = block.number(),
            execution_duration = ?executed.duration_since(start),
            state_root_duration = ?rooted.duration_since(executed),
            write_duration = ?written.duration_since(rooted),
            total_duration = ?written.duration_since(start),
            ?update_result,
            "Block executed and trie updates stored successfully",
        );

        Ok(())
    }

    /// Store trie updates for a given block.
    pub fn store_block_updates(
        &self,
        block: BlockWithParent,
        sorted_trie_updates: TrieUpdatesSorted,
        sorted_post_state: HashedPostStateSorted,
    ) -> Result<(), OpProofsStorageError> {
        let start = Instant::now();

        let provider_rw = self.storage.provider_rw()?;
        let storage_result = provider_rw
            .store_trie_updates(block, BlockStateDiff { sorted_trie_updates, sorted_post_state })?;
        provider_rw.commit()?;

        info!(
            block_number = block.block.number,
            write_duration = ?start.elapsed(),
            ?storage_result,
            "Trie updates stored successfully",
        );

        Ok(())
    }

    /// Replaces every stored block after the first update's parent with `block_updates`, in one
    /// transaction. That parent must be above the retained earliest block: `replace_updates`
    /// refuses the boundary.
    pub fn unwind_and_store_block_updates(
        &self,
        block_updates: Vec<(BlockWithParent, BlockStateDiff)>,
    ) -> Result<(), OpProofsStorageError> {
        let (Some((first, _)), Some((last, _))) = (block_updates.first(), block_updates.last())
        else {
            return Ok(());
        };

        let start = Instant::now();
        let (start_block_number, end_block_number) = (first.block.number, last.block.number);
        let latest_common_block =
            BlockNumHash::new(start_block_number.saturating_sub(1), first.parent);
        let provider_rw = self.storage.provider_rw()?;
        provider_rw.replace_updates(latest_common_block, block_updates)?;
        provider_rw.commit()?;
        info!(
            start_block_number,
            end_block_number,
            write_duration = ?start.elapsed(),
            "Trie updates rewound and stored successfully",
        );
        Ok(())
    }

    /// Remove account, storage and trie updates from historical storage for all blocks from
    /// the specified block (inclusive).
    pub fn unwind_history(&self, to: BlockWithParent) -> Result<(), OpProofsStorageError> {
        let provider_rw = self.storage.provider_rw()?;
        provider_rw.unwind_history(to)?;
        provider_rw.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proof_history::storage_init::initialize_proof_history_storage;
    use alloy_consensus::Header;
    use alloy_eips::NumHash;
    use alloy_primitives::B256;
    use reth_chainspec::{ChainSpec, ChainSpecBuilder, MAINNET};
    use reth_db_common::init::init_genesis;
    use reth_ethereum_primitives::{Block, BlockBody};
    use reth_evm_ethereum::EthEvmConfig;
    use reth_optimism_trie::db::MdbxProofsStorage;
    use reth_primitives_traits::Block as _;
    use reth_provider::{
        providers::BlockchainProvider,
        test_utils::{MockNodeTypesWithDB, create_test_provider_factory_with_chain_spec},
    };
    use std::sync::Arc;
    use tempfile::TempDir;

    /// Paris-activated chain spec on the mainnet genesis; empty blocks keep the genesis root.
    fn test_chain_spec() -> Arc<ChainSpec> {
        Arc::new(
            ChainSpecBuilder::default()
                .chain(MAINNET.chain)
                .genesis(MAINNET.genesis.clone())
                .paris_activated()
                .build(),
        )
    }

    /// Empty block at `number` on top of `parent_hash` claiming `state_root`.
    fn empty_block(number: u64, parent_hash: B256, state_root: B256) -> RecoveredBlock<Block> {
        Block {
            header: Header { parent_hash, number, state_root, ..Default::default() },
            body: BlockBody::default(),
        }
        .try_into_recovered()
        .expect("empty block recovers without senders")
    }

    /// Genesis-initialized blockchain provider plus proofs storage seeded at block zero.
    fn genesis_fixture(
        chain_spec: &Arc<ChainSpec>,
    ) -> (BlockchainProvider<MockNodeTypesWithDB>, OpProofsStorage<Arc<MdbxProofsStorage>>) {
        let factory = create_test_provider_factory_with_chain_spec(chain_spec.clone());
        init_genesis(&factory).expect("genesis state initializes");

        let path = TempDir::new().expect("temp dir").keep();
        let storage: OpProofsStorage<Arc<MdbxProofsStorage>> =
            Arc::new(MdbxProofsStorage::new(&path).expect("mdbx proofs storage opens")).into();

        initialize_proof_history_storage(&factory, storage.clone())
            .expect("proofs storage initializes to genesis");

        let provider = BlockchainProvider::new(factory).expect("blockchain provider");
        (provider, storage)
    }

    /// Latest block recorded in the proofs storage window.
    fn stored_latest(storage: &OpProofsStorage<Arc<MdbxProofsStorage>>) -> NumHash {
        storage
            .provider_ro()
            .expect("read provider opens")
            .get_proof_window()
            .expect("proof window exists")
            .latest
    }

    #[test]
    fn collector_executes_and_stores_an_empty_block() {
        let chain_spec = test_chain_spec();
        let (provider, storage) = genesis_fixture(&chain_spec);
        let collector =
            LiveTrieCollector::new(EthEvmConfig::ethereum(chain_spec.clone()), provider, &storage);

        let genesis_root = chain_spec.genesis_header().state_root;
        let block = empty_block(1, chain_spec.genesis_hash(), genesis_root);

        collector.execute_and_store_block_updates(&block).expect("empty block stores cleanly");
        assert_eq!(stored_latest(&storage), NumHash::new(1, block.hash()));
    }

    #[test]
    fn collector_rejects_a_block_executing_inside_the_stored_window() {
        let chain_spec = test_chain_spec();
        let (provider, storage) = genesis_fixture(&chain_spec);
        let collector =
            LiveTrieCollector::new(EthEvmConfig::ethereum(chain_spec.clone()), provider, &storage);

        // Window [0, 1]: a block on top of genesis is a reorg of the stored tip, which goes through
        // `unwind_and_store_block_updates`. The wrong root shows that it is refused before
        // execution.
        let stored =
            BlockWithParent::new(chain_spec.genesis_hash(), NumHash::new(1, B256::repeat_byte(1)));
        collector
            .store_block_updates(stored, Default::default(), Default::default())
            .expect("canonical block stores cleanly");

        let block = empty_block(1, chain_spec.genesis_hash(), B256::repeat_byte(0xAA));
        let err = collector.execute_and_store_block_updates(&block).unwrap_err();
        assert!(matches!(err, OpProofsStorageError::OutOfOrder { .. }), "got {err:?}");
    }

    #[test]
    fn collector_rejects_a_block_with_a_wrong_state_root() {
        let chain_spec = test_chain_spec();
        let (provider, storage) = genesis_fixture(&chain_spec);
        let collector =
            LiveTrieCollector::new(EthEvmConfig::ethereum(chain_spec.clone()), provider, &storage);

        let block = empty_block(1, chain_spec.genesis_hash(), B256::repeat_byte(0xAA));
        let err = collector.execute_and_store_block_updates(&block).unwrap_err();
        assert!(matches!(err, OpProofsStorageError::StateRootMismatch { .. }), "got {err:?}");
    }

    #[test]
    fn collector_stores_precomputed_updates_and_unwinds_them() {
        let chain_spec = test_chain_spec();
        let (provider, storage) = genesis_fixture(&chain_spec);
        let collector =
            LiveTrieCollector::new(EthEvmConfig::ethereum(chain_spec.clone()), provider, &storage);

        let block_hash = B256::repeat_byte(0x01);
        let block_ref =
            BlockWithParent::new(chain_spec.genesis_hash(), NumHash::new(1, block_hash));
        collector
            .store_block_updates(block_ref, Default::default(), Default::default())
            .expect("precomputed updates store cleanly");
        assert_eq!(stored_latest(&storage), NumHash::new(1, block_hash));

        collector.unwind_history(block_ref).expect("stored block unwinds");
        assert_eq!(stored_latest(&storage), NumHash::new(0, chain_spec.genesis_hash()));

        // A reorg at the retained earliest block continues from the anchor this way.
        let replacement =
            BlockWithParent::new(chain_spec.genesis_hash(), NumHash::new(1, B256::repeat_byte(2)));
        collector
            .store_block_updates(replacement, Default::default(), Default::default())
            .expect("replacement stores on the anchor");
        assert_eq!(stored_latest(&storage), replacement.block);
    }

    #[test]
    fn collector_replaces_blocks_after_the_common_ancestor() {
        let chain_spec = test_chain_spec();
        let (provider, storage) = genesis_fixture(&chain_spec);
        let collector =
            LiveTrieCollector::new(EthEvmConfig::ethereum(chain_spec.clone()), provider, &storage);

        // Grow the window to [0, 2] and reorg block 2 on top of block 1: a common ancestor
        // strictly above the earliest block takes the `replace_updates` path.
        let block_one =
            BlockWithParent::new(chain_spec.genesis_hash(), NumHash::new(1, B256::repeat_byte(1)));
        let original =
            BlockWithParent::new(block_one.block.hash, NumHash::new(2, B256::repeat_byte(2)));
        for block in [block_one, original] {
            collector
                .store_block_updates(block, Default::default(), Default::default())
                .expect("canonical block stores cleanly");
        }

        let replacement =
            BlockWithParent::new(block_one.block.hash, NumHash::new(2, B256::repeat_byte(3)));
        collector
            .unwind_and_store_block_updates(vec![(replacement, BlockStateDiff::default())])
            .expect("reorg replacement stores cleanly");
        assert_eq!(stored_latest(&storage), replacement.block);

        collector.unwind_and_store_block_updates(vec![]).expect("empty replacement is a no-op");
        assert_eq!(stored_latest(&storage), replacement.block);
    }
}
