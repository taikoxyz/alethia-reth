use super::{lookup::MAX_BACKWARD_SCAN_BLOCKS, *};
use alethia_reth_block::{executor::TaikoBlockExecutor, factory::TaikoBlockExecutionCtx};
use alethia_reth_chainspec::{TAIKO_DEVNET, TAIKO_MAINNET, hardfork::TaikoHardfork};
use alethia_reth_consensus::validation::ANCHOR_V4_SELECTOR;
use alethia_reth_db::model::{
    BatchToLastBlock, STORED_L1_HEAD_ORIGIN_KEY, StoredL1HeadOriginTable, StoredL1Origin,
    StoredL1OriginTable,
};
use alloy_consensus::{BlockBody, Header, TxLegacy};
use alloy_primitives::{Address, Bytes, Signature, TxKind, U256};
use evm2::evm::InMemoryDB;
use reth_db::{
    ClientVersion, TableSet, Tables,
    mdbx::{DatabaseArguments, init_db_for},
    table::TableInfo,
    test_utils::{
        TempDatabase, create_test_rocksdb_dir, create_test_static_files_dir, tempdir_path,
    },
};
use reth_db_api::transaction::DbTxMut;
use reth_ethereum::{TransactionSigned, chainspec::MAINNET};
use reth_evm_ethereum::{EthEvmEnv, RethReceiptBuilder};
use reth_primitives_traits::{RecoveredBlock, SealedHeader};
use reth_provider::{
    BlockWriter, ProviderFactory,
    providers::{BlockchainProvider, RocksDBBuilder, StaticFileProvider},
    test_utils::MockNodeTypesWithDB,
};
use std::{path::PathBuf, sync::Arc};

use alethia_reth_evm::{factory::TaikoEvmFactory, spec::TaikoSpecId};
use alloy_hardforks::ForkCondition;

fn build_test_anchor_tx(input: &Bytes) -> TransactionSigned {
    let tx = TxLegacy {
        chain_id: None,
        nonce: 0,
        gas_price: 1,
        gas_limit: 21_000,
        to: TxKind::Call(Address::ZERO),
        value: U256::ZERO,
        input: input.clone(),
    };

    TransactionSigned::new_unhashed(tx.into(), Signature::new(U256::from(1), U256::from(2), false))
}

fn anchor_v4_input() -> Bytes {
    let mut input = ANCHOR_V4_SELECTOR.to_vec();
    input.extend_from_slice(&[0u8; 4]);
    Bytes::from(input)
}

/// Builds a ProviderFactory wired with both reth and Taiko tables for lookup tests.
pub(crate) fn create_taiko_test_provider_factory() -> ProviderFactory<MockNodeTypesWithDB> {
    create_taiko_test_provider_factory_with_chain_spec(MAINNET.clone())
}

fn create_taiko_test_provider_factory_with_chain_spec(
    chain_spec: Arc<reth_ethereum::chainspec::ChainSpec>,
) -> ProviderFactory<MockNodeTypesWithDB> {
    struct TaikoTables;

    impl TableSet for TaikoTables {
        fn tables() -> Box<dyn Iterator<Item = Box<dyn TableInfo>>> {
            Box::new(
                Tables::ALL.iter().map(|table| Box::new(*table) as Box<dyn TableInfo>).chain(
                    alethia_reth_db::model::Tables::ALL
                        .iter()
                        .map(|table| Box::new(*table) as Box<dyn TableInfo>),
                ),
            )
        }
    }

    let (static_dir, _) = create_test_static_files_dir();
    let (rocksdb_dir, _) = create_test_rocksdb_dir();
    let path = tempdir_path();
    let db = init_db_for::<PathBuf, TaikoTables>(
        path.clone(),
        DatabaseArguments::new(ClientVersion::default()),
    )
    .expect("init db");
    let db = Arc::new(TempDatabase::new(db, path));
    ProviderFactory::new(
        db,
        chain_spec,
        StaticFileProvider::read_write(static_dir.keep()).expect("static file provider"),
        RocksDBBuilder::new(&rocksdb_dir)
            .with_default_tables()
            .build()
            .expect("failed to create test RocksDB provider"),
        Default::default(),
        reth::tasks::Runtime::test(),
    )
    .expect("failed to create test provider factory")
}

/// Writable provider returned by the genesis-seeded test factories.
type TestProviderRw = reth_provider::DatabaseProviderRW<
    Arc<TempDatabase<reth_db::mdbx::DatabaseEnv>>,
    MockNodeTypesWithDB,
>;

/// Creates a Taiko test provider factory and inserts a genesis block.
///
/// Returns the factory and an open writable provider for further block insertions.
/// The caller must commit the provider when done writing.
fn create_taiko_test_provider_factory_with_genesis()
-> (ProviderFactory<MockNodeTypesWithDB>, TestProviderRw) {
    create_taiko_test_provider_factory_with_genesis_and_chain_spec(MAINNET.clone())
}

/// Same as [`create_taiko_test_provider_factory_with_genesis`], for the provided chain spec.
fn create_taiko_test_provider_factory_with_genesis_and_chain_spec(
    chain_spec: Arc<reth_ethereum::chainspec::ChainSpec>,
) -> (ProviderFactory<MockNodeTypesWithDB>, TestProviderRw) {
    let factory = create_taiko_test_provider_factory_with_chain_spec(chain_spec);
    let provider_rw = factory.provider_rw().expect("provider rw");
    let genesis_header = Header { number: 0, gas_limit: 1_000_000, ..Default::default() };
    let genesis_block = genesis_header.into_block(BlockBody::default());
    let genesis_recovered = RecoveredBlock::new_unhashed(genesis_block, vec![]);
    provider_rw.insert_block(&genesis_recovered).expect("insert genesis block");
    (factory, provider_rw)
}

/// Set the canonical head without persisting a block in the initially empty test database.
pub(crate) fn blockchain_with_latest(
    factory: ProviderFactory<MockNodeTypesWithDB>,
    latest: Header,
) -> BlockchainProvider<MockNodeTypesWithDB> {
    let headers = reth_chain_state::ChainInfoHeaders {
        canonical_head: SealedHeader::seal_slow(latest),
        safe: None,
        finalized: None,
    };
    let state = reth_chain_state::CanonicalInMemoryState::without_writer(
        headers,
        factory.in_memory_state().clone(),
    );
    BlockchainProvider::with_canonical_in_memory_state(factory, state)
}

/// Builds a legacy block's extraData carrying `proposal_id`.
fn proposal_extra(proposal_id: u64) -> Bytes {
    let mut extra = proposal_id.to_be_bytes()[1..].to_vec();
    extra[0] = 0x2a;
    extra.into()
}

/// Inserts block `number`, whose only transaction is an anchor, and returns its header.
fn insert_anchor_block(provider_rw: &TestProviderRw, number: u64, extra_data: Bytes) -> Header {
    let header = Header { number, gas_limit: 1_000_000, extra_data, ..Default::default() };
    let body = BlockBody {
        transactions: vec![build_test_anchor_tx(&anchor_v4_input())],
        ..Default::default()
    };
    let block = header.clone().into_block(body);
    provider_rw
        .insert_block(&RecoveredBlock::new_unhashed(block, vec![Address::ZERO]))
        .expect("insert block");
    header
}

/// L1 origin of `block_id`; a zero `l1_height` marks a preconfirmation block.
fn stored_origin(block_id: u64, l1_height: u64) -> StoredL1Origin {
    StoredL1Origin {
        block_id: U256::from(block_id),
        l2_block_hash: Default::default(),
        l1_block_height: U256::from(l1_height),
        l1_block_hash: Default::default(),
        build_payload_args_id: [0u8; 8],
        is_forced_inclusion: false,
        signature: [0u8; 65],
    }
}

fn create_test_api(
    factory: ProviderFactory<MockNodeTypesWithDB>,
    latest: Header,
) -> TaikoAuthExt<(), (), BlockchainProvider<MockNodeTypesWithDB>> {
    let provider = blockchain_with_latest(factory, latest);
    TaikoAuthExt::new(provider, (), (), TaikoEvmConfig::new(TAIKO_DEVNET.clone()))
}

#[test]
fn combined_tx_lists_gas_limit_rejects_u64_overflow() {
    assert_eq!(super::combined_tx_lists_gas_limit(30_000_000, 4).unwrap(), 120_000_000);
    assert!(super::combined_tx_lists_gas_limit(u64::MAX, 2).is_err());
}

#[test]
fn reserves_anchor_zk_gas_for_tx_pool_selection() {
    let mut state = InMemoryDB::default();
    let env = EthEvmEnv::<alethia_reth_evm::evm::TaikoEvmTypes>::new(
        TaikoSpecId::UNZEN,
        Default::default(),
        TAIKO_DEVNET.inner.chain().id(),
    );
    let evm = TaikoEvmFactory.create_evm(&mut state, env);
    let ctx = TaikoBlockExecutionCtx {
        parent_hash: Default::default(),
        parent_beacon_block_root: Some(Default::default()),
        ommers: &[],
        withdrawals: None,
        basefee_per_gas: 0,
        extra_data: Default::default(),
        is_unzen_active: true,
        expected_difficulty: None,
        finalized_block_zk_gas: Default::default(),
    };
    let mut executor = TaikoBlockExecutor::new(
        evm,
        ctx.clone(),
        TAIKO_DEVNET.clone(),
        RethReceiptBuilder::default(),
    );

    super::reserve_anchor_zk_gas_for_tx_pool_selection(&mut executor)
        .expect("tx-pool anchor reserve should fit");

    assert_eq!(ctx.finalized_block_zk_gas(), super::TX_POOL_ANCHOR_ZK_GAS_RESERVE);
}

#[test]
/// An Etna block is recognized by its timestamp, whatever its extraData holds, and is never read as
/// a proposal ID.
fn scans_past_etna_blocks_to_uncached_legacy_batches() {
    let batch_id = U256::from(0x010203040506u64);
    let input = anchor_v4_input();
    let mut chain_spec = TAIKO_DEVNET.inner.clone();
    chain_spec.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(2));
    // Block 1 is the last block of legacy batch 0x010203040506. Block 2 is an Etna block by its
    // timestamp, yet legacy-shaped: its first transaction looks like an anchor and its 7-byte
    // extraData carries that batch ID. Block 3, the head, is an empty Etna block whose generation
    // bytes also equal that batch ID.
    let legacy_extra: Bytes = vec![0x2a, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06].into();
    let etna_extra: Bytes = vec![
        100, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0, 0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0, 0, 0,
    ]
    .into();
    let blocks = [
        (1, legacy_extra.clone(), vec![build_test_anchor_tx(&input)]),
        (2, legacy_extra, vec![build_test_anchor_tx(&input)]),
        (3, etna_extra, vec![]),
    ];

    let (factory, provider_rw) =
        create_taiko_test_provider_factory_with_genesis_and_chain_spec(Arc::new(chain_spec));
    let mut head_header = None;
    for (number, extra_data, transactions) in blocks {
        let header = Header {
            number,
            timestamp: number,
            gas_limit: 1_000_000,
            extra_data,
            ..Default::default()
        };
        let senders = vec![Address::ZERO; transactions.len()];
        let block = header.clone().into_block(BlockBody { transactions, ..Default::default() });
        provider_rw
            .insert_block(&RecoveredBlock::new_unhashed(block, senders))
            .expect("insert block");
        head_header = Some(header);
    }
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, head_header.expect("head header"));

    assert_eq!(api.resolve_last_block_number_by_batch_id(batch_id).unwrap(), U256::from(1));
}

#[test]
/// The head-origin row does not confirm the head; only the block's own L1 origin does.
fn returns_uncertain_when_match_at_head_without_mapping() {
    let (factory, mut provider_rw) = create_taiko_test_provider_factory_with_genesis();
    let header = insert_anchor_block(&provider_rw, 1, proposal_extra(0x010203040506));
    provider_rw
        .tx_mut()
        .put::<StoredL1HeadOriginTable>(STORED_L1_HEAD_ORIGIN_KEY, header.number)
        .expect("insert head l1 origin");
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, header);

    let err = api.resolve_last_block_number_by_batch_id(U256::from(0x010203040506u64)).unwrap_err();
    assert_eq!(err.code(), -32000);
    assert_eq!(
        err.message(),
        "proposal last block uncertain: BatchToLastBlockID missing and no newer proposal observed",
    );
}

#[test]
fn returns_lookback_exceeded_when_scan_exceeds_limit() {
    let head_number = MAX_BACKWARD_SCAN_BLOCKS + 1;
    let (factory, provider_rw) = create_taiko_test_provider_factory_with_genesis();
    let mut head_header = Header::default();
    for number in 1..=head_number {
        head_header = insert_anchor_block(&provider_rw, number, proposal_extra(number));
    }
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, head_header);

    let err = api.resolve_last_block_number_by_batch_id(U256::from(1)).unwrap_err();
    assert_eq!(err.code(), -32000);
    assert_eq!(
        err.message(),
        "proposal last block lookback exceeded: BatchToLastBlockID missing and lookback limit reached",
    );
}

#[test]
fn returns_not_found_when_proposal_id_below_batch_id() {
    let head_number = MAX_BACKWARD_SCAN_BLOCKS + 1;
    let (factory, provider_rw) = create_taiko_test_provider_factory_with_genesis();
    let mut head_header = Header::default();
    for number in 1..=head_number {
        head_header = insert_anchor_block(&provider_rw, number, proposal_extra(number));
    }
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, head_header);

    let err = api.resolve_last_block_number_by_batch_id(U256::from(head_number + 1)).unwrap_err();
    assert_eq!(err.code(), -32000);
    assert_eq!(err.message(), "not found");
}

#[test]
fn returns_none_when_batch_mapping_exists_but_l1_origin_missing() {
    let batch_id = U256::from(1u64);
    let block_id = U256::from(7u64);
    let genesis_header = Header { number: 0, gas_limit: 1_000_000, ..Default::default() };

    let (factory, mut provider_rw) = create_taiko_test_provider_factory_with_genesis();
    {
        let tx = provider_rw.tx_mut();
        tx.put::<BatchToLastBlock>(batch_id.to(), block_id.to()).expect("insert batch mapping");
    }
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, genesis_header);

    let resolved = api.resolve_last_block_number_by_batch_id(batch_id).unwrap();
    assert_eq!(resolved, block_id);
    assert_eq!(api.read_l1_origin_by_block_id(resolved).unwrap(), None);
}

#[test]
fn returns_last_certain_l1_origin_from_mapping() {
    let batch_id = U256::from(1u64);
    let block_id = U256::from(7u64);
    let genesis_header = Header { number: 0, gas_limit: 1_000_000, ..Default::default() };

    let (factory, mut provider_rw) = create_taiko_test_provider_factory_with_genesis();
    {
        let tx = provider_rw.tx_mut();
        tx.put::<BatchToLastBlock>(batch_id.to(), block_id.to()).expect("insert batch mapping");
        tx.put::<StoredL1OriginTable>(block_id.to(), stored_origin(7, 3))
            .expect("insert l1 origin");
    }
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, genesis_header);
    let resolved = api
        .read_cached_last_block_number_by_batch_id(batch_id)
        .unwrap()
        .and_then(|block_id| api.read_l1_origin_by_block_id(block_id).unwrap())
        .expect("l1 origin should exist");
    assert_eq!(resolved.block_id, block_id);
    assert_eq!(resolved.l1_block_height, Some(U256::from(3u64)));
}

#[test]
fn filters_batch_lookup_results_below_network_threshold() {
    let batch_id = U256::from(1u64);
    let block_id = U256::from(2u64);
    let genesis_header = Header { number: 0, gas_limit: 1_000_000, ..Default::default() };

    let (factory, mut provider_rw) = create_taiko_test_provider_factory_with_genesis_and_chain_spec(
        Arc::new(TAIKO_MAINNET.inner.clone()),
    );
    {
        let tx = provider_rw.tx_mut();
        tx.put::<BatchToLastBlock>(batch_id.to(), block_id.to()).expect("insert batch mapping");
    }
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, genesis_header);
    let raw_resolved = api.read_cached_last_block_number_by_batch_id(batch_id).unwrap();

    assert_eq!(raw_resolved, Some(block_id));
    assert_eq!(api.filter_batch_lookup_block_number(raw_resolved), None);
}

#[test]
fn last_certain_block_does_not_fallback_to_scanning() {
    let proposal_id = U256::from(0x010203040506u64);
    let (factory, mut provider_rw) = create_taiko_test_provider_factory_with_genesis();
    let header = insert_anchor_block(&provider_rw, 1, proposal_extra(0x010203040506));
    provider_rw
        .tx_mut()
        .put::<StoredL1OriginTable>(1, stored_origin(1, 1))
        .expect("insert confirmed l1 origin");
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, header);

    let resolved = api.read_cached_last_block_number_by_batch_id(proposal_id).unwrap();
    assert_eq!(resolved, None);
    let fallback_resolved = api.resolve_last_block_number_by_batch_id(proposal_id).unwrap();
    assert_eq!(fallback_resolved, U256::from(1u64));
}

#[test]
fn returns_invalid_params_when_extra_data_too_short() {
    let (factory, provider_rw) = create_taiko_test_provider_factory_with_genesis();
    let header = insert_anchor_block(&provider_rw, 1, vec![0x2a].into());
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, header);

    let err = api.resolve_last_block_number_by_batch_id(U256::from(1)).unwrap_err();
    assert_eq!(err.code(), -32602);
    assert_eq!(err.message(), "extraData too short for proposalId: 1");
}

#[test]
fn skips_preconfirmation_blocks_when_scanning() {
    let (factory, mut provider_rw) = create_taiko_test_provider_factory_with_genesis();
    insert_anchor_block(&provider_rw, 1, proposal_extra(0x010203040506));
    let head_header = insert_anchor_block(&provider_rw, 2, proposal_extra(0x010203040506));
    let tx = provider_rw.tx_mut();
    tx.put::<StoredL1OriginTable>(1, stored_origin(1, 1)).expect("insert confirmed l1 origin");
    tx.put::<StoredL1OriginTable>(2, stored_origin(2, 0)).expect("insert preconf l1 origin");
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, head_header);

    let block_id =
        api.resolve_last_block_number_by_batch_id(U256::from(0x010203040506u64)).unwrap();
    assert_eq!(block_id, U256::from(1u64));
}

#[tokio::test]
/// Returns a geth-compatible quantity when storing the batch-to-last-block mapping.
async fn set_batch_to_last_block_returns_u256_quantity() {
    let genesis_header = Header { number: 0, gas_limit: 1_000_000, ..Default::default() };
    let (factory, provider_rw) = create_taiko_test_provider_factory_with_genesis();
    provider_rw.commit().expect("commit");

    let api = create_test_api(factory, genesis_header);

    let batch_id = U256::from(7u64);
    let block_id = U256::from(11u64);

    let stored_batch_id =
        api.store_batch_to_last_block(batch_id, block_id).expect("set batch mapping");

    assert_eq!(stored_batch_id, batch_id);
    assert_eq!(
        api.read_cached_last_block_number_by_batch_id(batch_id).expect("read cached mapping"),
        Some(block_id)
    );
}
