mod support;
use alethia_reth_primitives::payload::attributes::TaikoPayloadAttributes;
use alloy_primitives::{B256, b256};
use reth_chainspec::EthChainSpec;
use support::*;

fn block_access_list(built: &Built) -> alloy_eips::eip7928::BlockAccessList {
    let raw: alloy_primitives::Bytes =
        serde_json::from_value(built.payload["blockAccessList"].clone()).unwrap();
    assert_eq!(built.block.block_access_list_hash, Some(alloy_primitives::keccak256(&raw)));
    assert_eq!(built.block.slot_number, Some(built.block.number));
    alloy_rlp::decode_exact(&raw).unwrap()
}

// Fork choice can return before the pool processes the canonical head notification.
async fn wait_for_pool_fork(node: &TestNode, etna: bool) -> eyre::Result<()> {
    use tokio::time::{Duration, sleep, timeout};

    let tracker = node.pool.validator().validator.fork_tracker();
    timeout(Duration::from_secs(5), async {
        while tracker.is_amsterdam_activated() != etna {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    Ok(())
}

#[test]
fn cross_fork_lifecycle_checks_inputs_traces_and_reorgs() -> eyre::Result<()> {
    run_live_test(async {
        use alethia_reth_primitives::engine::TaikoEngineTypes;
        use alloy_primitives::{Address, Bytes, U256};
        use alloy_rpc_types_engine::PayloadStatus;
        use reth_node_api::PayloadTypes;
        use reth_storage_api::{ReceiptProvider, StateProvider, StateProviderFactory};
        let spec = fixture_chain_spec();
        let genesis = spec.genesis_hash();
        let a = launch_test_node(spec.clone()).await?;
        let b = launch_test_node(spec.clone()).await?;
        let ca = a.auth_server_handle().http_client();
        let cb = b.auth_server_handle().http_client();
        for client in [&ca, &cb] {
            fcu(client, genesis, genesis, None).await?;
        }
        let anchor = signed_tx(
            0,
            true,
            Address::with_last_byte(0x21),
            Bytes::copy_from_slice(alethia_reth_consensus::validation::ANCHOR_V4_SELECTOR),
        );
        let legacy = build(
            &ca,
            spec.clone(),
            spec.genesis_header(),
            with_txs(fixture_attributes(99), &[anchor]),
        )
        .await?;
        // The pre-migration node at 284fcd72 produced these hashes for this signed fixture.
        // Pin both sides of the fork independently of the local builder and validator.
        assert_eq!(legacy.block.difficulty, U256::from(243_111));
        assert_eq!(
            legacy.block.hash(),
            b256!("ab953cb6078c5727246f5ce74d60f6db3a203d09ddee9720551ab32860454e98")
        );
        canonicalize(&ca, genesis, &legacy).await?;
        // B first sees `legacy` on the direct route: a rejected legacy Osaka sidecar must not
        // poison the honest hash while reth converts and executes concurrently.
        let data = TaikoEngineTypes::block_to_payload(legacy.block.clone(), None);
        let mut tampered = data.clone();
        tampered.taiko_sidecar.osaka.as_mut().unwrap().parent_beacon_block_root =
            B256::with_last_byte(7);
        let rejected: PayloadStatus =
            cb.request("reth_newPayload", serde_json::json!([tampered, false, false])).await?;
        assert!(rejected.status.is_invalid(), "{rejected:?}");
        let recovered: PayloadStatus =
            cb.request("reth_newPayload", serde_json::json!([&data, false, false])).await?;
        assert!(recovered.status.is_valid(), "honest hash was poisoned: {recovered:?}");
        canonicalize(&cb, genesis, &legacy).await?;
        let http = a.rpc_server_handle().http_client().unwrap();
        let transfer = sign_eip1559(
            POOL_SENDER_KEY,
            0,
            7,
            15_000,
            0,
            Address::with_last_byte(0x99),
            Bytes::new(),
        );
        let err = send_raw(&http, &transfer).await.unwrap_err();
        assert!(err.to_string().contains("intrinsic gas too low"), "{err}");
        // A pending Etna child of the seven-byte legacy parent has no L1 root: null, not an error.
        assert_eq!(
            http.request::<_, serde_json::Value>(
                "eth_getBlockByNumber",
                serde_json::json!(["pending", true])
            )
            .await?,
            serde_json::Value::Null
        );
        let activation = build(
            &cb,
            spec.clone(),
            legacy.block.header(),
            with_txs(
                fixture_attributes(100),
                &[sign_eip1559(
                    GOLDEN_TOUCH_KEY,
                    1,
                    7,
                    204_600,
                    1,
                    Address::with_last_byte(0x98),
                    Bytes::new(),
                )],
            ),
        )
        .await?;
        assert_eq!(activation.block.extra_data, activation.attrs.block_metadata.extra_data);
        // The new account costs 120 state bytes. The receipt also charges 21,000 execution gas.
        assert_eq!(activation.block.gas_used, 183_600);
        // Submit forged payloads to A before it sees the valid activation block.
        let v5 = |payload: serde_json::Value| {
            ca.request::<_, PayloadStatus>(
                "engine_newPayloadV5",
                serde_json::json!([
                    payload,
                    Vec::<B256>::new(),
                    activation.root,
                    Vec::<Bytes>::new()
                ]),
            )
        };
        assert!(
            legacy.block.block_access_list_hash.is_none() && legacy.block.slot_number.is_none()
        );
        let bal = block_access_list(&activation);
        let treasury = alethia_reth_primitives::addresses::get_treasury_address(spec.chain().id());
        assert!(!bal.iter().any(|entry| entry.address == treasury), "zero treasury share");
        assert!(
            !bal.iter()
                .any(|entry| entry.address == alethia_reth_primitives::etna::ETNA_SYSTEM_CALLER)
        );
        let sink = bal.iter().find(|change| change.address == STAKING_SINK).unwrap();
        assert_eq!(sink.storage_changes[0].changes[0].block_access_index.0, 0);
        let recipient =
            bal.iter().find(|change| change.address == Address::with_last_byte(0x98)).unwrap();
        assert_eq!(recipient.balance_changes[0].block_access_index.0, 1);

        // Rehash each forged header so only re-execution or the slot rule can reject it.
        let mut wrong = activation.block.clone().into_block();
        wrong.header.block_access_list_hash =
            Some(alloy_eips::eip7928::EMPTY_BLOCK_ACCESS_LIST_HASH);
        let mut payload = activation.payload.clone();
        payload["blockAccessList"] = serde_json::json!("0xc0");
        payload["blockHash"] = serde_json::to_value(wrong.header.hash_slow())?;
        let status = v5(payload).await?;
        assert!(status.status.is_invalid(), "{status:?}");

        let mut wrong = activation.block.clone().into_block();
        wrong.header.slot_number = Some(1);
        let mut payload = activation.payload.clone();
        payload["slotNumber"] = serde_json::json!("0x1");
        payload["blockHash"] = serde_json::to_value(wrong.header.hash_slow())?;
        let status = v5(payload).await?;
        assert!(status.status.is_invalid(), "{status:?}");

        // Even a self-consistent hash must be rejected if it uses receipt gas in the header.
        let mut wrong = activation.block.clone().into_block();
        wrong.header.gas_used = 204_600;
        let mut payload = activation.payload.clone();
        payload["gasUsed"] =
            serde_json::to_value(alloy_primitives::U64::from(wrong.header.gas_used))?;
        payload["blockHash"] = serde_json::to_value(wrong.header.hash_slow())?;
        let status = v5(payload).await?;
        assert!(status.status.is_invalid(), "{status:?}");
        // A Shasta-shaped extraData and the old 13-byte layout without a miss bitmap are INVALID.
        for extra_data in [
            Bytes::from_static(&[0; 7]),
            Bytes::from_static(&[100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]),
        ] {
            let mut short = activation.block.clone().into_block();
            short.header.extra_data = extra_data;
            let mut payload = activation.payload.clone();
            payload["extraData"] = serde_json::to_value(&short.header.extra_data)?;
            payload["blockHash"] = serde_json::to_value(short.header.hash_slow())?;
            let status = v5(payload).await?;
            assert!(status.status.is_invalid(), "{status:?}");
            assert!(format!("{status:?}").contains("extraData"), "{status:?}");
        }
        for client in [&ca, &cb] {
            canonicalize(client, genesis, &activation).await?;
        }
        assert_eq!(
            activation.block.hash(),
            b256!("1dc8f99c67559aef916c937360646135d2570c4e12880117faaa04bc39db6afe")
        );
        assert_execution_parity(&b, &activation).await?;
        // Replay tracing charges the index-0 golden-touch transaction ordinary fees.
        let traces: serde_json::Value = http
            .request(
                "debug_traceBlockByHash",
                serde_json::json!([
                    activation.block.hash(),
                    serde_json::json!({"tracer":"prestateTracer", "tracerConfig":{"diffMode":true}})
                ]),
            )
            .await?;
        let receipts = a.provider.receipts_by_block(activation.block.hash().into())?.unwrap();
        assert_eq!(receipts[0].cumulative_gas_used, 204_600);
        let gas = U256::from(receipts[0].cumulative_gas_used);
        let result = &traces[0]["result"];
        let balance = |section: &str, address: Address| -> U256 {
            serde_json::from_value(
                result[section][address.to_string().to_lowercase()]["balance"].clone(),
            )
            .unwrap_or_default()
        };
        let sender = Address::from(alethia_reth_primitives::addresses::TAIKO_GOLDEN_TOUCH_ADDRESS);
        let beneficiary = activation.block.beneficiary;
        let fee = gas * U256::from(activation.block.base_fee_per_gas.unwrap() + 7);
        assert_eq!(balance("pre", sender) - balance("post", sender), fee + U256::ONE);
        // Etna extraData[0] is 100, so the beneficiary also receives the whole base fee, and
        // `blockValue` reports exactly that revenue. The block meters no zk gas.
        assert_eq!(balance("post", beneficiary) - balance("pre", beneficiary), fee);
        assert_eq!(activation.block_value, fee);
        assert_eq!(activation.block.difficulty, U256::ZERO);
        wait_for_pool_fork(&a, true).await?;
        assert_eq!(send_raw(&http, &transfer).await?, *transfer.tx_hash());
        wait_for_pool_fork(&b, true).await?;
        // A builds the alternative legacy branch, and both nodes reorg to it.
        fcu(&ca, genesis, genesis, None).await?;
        let alternative =
            build(&ca, spec.clone(), spec.genesis_header(), fixture_attributes(98)).await?;
        for client in [&ca, &cb] {
            canonicalize(client, genesis, &alternative).await?;
        }
        let http_b = b.rpc_server_handle().http_client().unwrap();
        wait_for_pool_fork(&b, false).await?;
        let err = send_raw(&http_b, &transfer).await.unwrap_err();
        assert!(err.to_string().contains("intrinsic gas too low"), "{err}");
        let forward =
            build(&ca, spec.clone(), alternative.block.header(), fixture_attributes(101)).await?;
        for client in [&ca, &cb] {
            canonicalize(client, genesis, &forward).await?;
        }
        // An empty Etna block runs EIP-2935/4788 without gas.
        assert_eq!((forward.block.gas_used, forward.block.difficulty), (0, U256::ZERO));
        assert!(forward.block.body().transactions.is_empty());
        let empty_bal = block_access_list(&forward);
        for queue in [
            alloy_eips::eip7002::WITHDRAWAL_REQUEST_PREDEPLOY_ADDRESS,
            alloy_eips::eip7251::CONSOLIDATION_REQUEST_PREDEPLOY_ADDRESS,
        ] {
            assert!(!empty_bal.iter().any(|entry| entry.address == queue));
        }
        let state = b.provider.latest()?;
        assert_eq!(
            state
                .storage(alloy_eips::eip2935::HISTORY_STORAGE_ADDRESS, B256::from(U256::from(1)))?,
            Some(U256::from_be_bytes(alternative.block.hash().0))
        );
        assert_eq!(
            state
                .storage(alloy_eips::eip4788::BEACON_ROOTS_ADDRESS, B256::from(U256::from(8292)))?,
            Some(U256::from(1))
        );
        assert_eq!(
            forward.block.hash(),
            b256!("83b8bad776e309247da145da4da4907facc389ea143ac9e6fce88ea85a0c5188")
        );
        let empty_witness = execution_witness(&b, forward.block.hash()).await?;
        assert!(empty_witness.codes.iter().all(|code| !code.is_empty()));
        assert!(
            !empty_witness
                .keys
                .iter()
                .any(|key| key.as_ref() == forward.block.beneficiary.as_slice())
        );
        assert_execution_parity(&b, &forward).await?;
        wait_for_pool_fork(&b, true).await?;
        assert_eq!(send_raw(&http_b, &transfer).await?, *transfer.tx_hash());
        Ok(())
    })
}

/// CONS-3.1-16.l/n: at 45M the 245th transfer cannot reserve 204,600 in the 201,600 left.
#[test]
fn etna_receipts_can_exceed_the_block_limit() -> eyre::Result<()> {
    run_live_test(async {
        use alloy_primitives::{Address, Bytes, U256};
        use reth_storage_api::ReceiptProvider;
        let spec = fixture_chain_spec();
        let node = launch_test_node(spec.clone()).await?;
        let client = node.auth_server_handle().http_client();
        let genesis = spec.genesis_hash();
        fcu(&client, genesis, genesis, None).await?;
        let txs: Vec<_> = (1..=245u8)
            .map(|i| {
                sign_eip1559(
                    POOL_SENDER_KEY,
                    u64::from(i - 1),
                    7,
                    204_600,
                    1,
                    Address::repeat_byte(i),
                    Bytes::new(),
                )
            })
            .collect();
        let mut attrs = with_txs(fixture_attributes(100), &txs);
        attrs.block_metadata.gas_limit = 45_000_000;
        let built = build(&client, spec.clone(), spec.genesis_header(), attrs).await?;
        assert_eq!(built.block.body().transactions.len(), 244);
        assert_eq!(built.block.gas_used, 244 * 183_600);
        canonicalize(&client, genesis, &built).await?;
        let receipts = node.provider.receipts_by_block(built.block.hash().into())?.unwrap();
        let charged = receipts.last().unwrap().cumulative_gas_used;
        assert_eq!(charged, 244 * 204_600);
        assert_eq!(
            built.block_value,
            U256::from(charged) * U256::from(built.block.base_fee_per_gas.unwrap() + 7)
        );
        assert_execution_parity(&node, &built).await?;
        Ok(())
    })
}

/// A given list builds past EIP-7928's `gasLimit / 2000` access-list items, so the block reaches
/// `newPayloadV5`, which answers INVALID. A pool build past the bound fails.
#[test]
fn etna_access_list_item_bound_fails_pool_builds_and_given_list_imports() -> eyre::Result<()> {
    run_live_test(async {
        use alloy_eips::eip7928::{BlockAccessListGasError, ITEM_COST, total_bal_items};
        use alloy_rpc_types_engine::PayloadStatusEnum;
        let spec = fixture_chain_spec();
        let node = launch_test_node(spec.clone()).await?;
        let client = node.auth_server_handle().http_client();
        let genesis = spec.genesis_hash();
        fcu(&client, genesis, genesis, None).await?;
        let with_gas_limit = |gas_limit| {
            let mut attrs = fixture_attributes(100);
            attrs.block_metadata.gas_limit = gas_limit;
            attrs
        };
        let build_on_genesis = |attrs| build(&client, spec.clone(), spec.genesis_header(), attrs);
        // An empty block's list holds only the block-start accesses.
        let items = total_bal_items(&block_access_list(
            &build_on_genesis(with_gas_limit(30_000_000)).await?,
        ));
        let at_bound = build_on_genesis(with_gas_limit(items * ITEM_COST as u64)).await?;
        assert!(import(&client, &at_bound).await?.status.is_valid());

        let gas_limit = items * ITEM_COST as u64 - 1;
        let over = build_on_genesis(with_gas_limit(gas_limit)).await?;
        assert_eq!(total_bal_items(&block_access_list(&over)), items);
        let status = import(&client, &over).await?;
        let reason = BlockAccessListGasError::new(items, gas_limit).to_string();
        assert!(
            matches!(&status.status, PayloadStatusEnum::Invalid { validation_error }
                if validation_error.contains(&reason)),
            "{status:?}"
        );

        // The empty pool selects the same empty block.
        let error = build_on_genesis(pool_mode(with_gas_limit(gas_limit)))
            .await
            .err()
            .expect("a pool build past the bound fails");
        let error = error.downcast_ref::<alloy_transport::TransportError>();
        assert!(
            matches!(error, Some(alloy_transport::TransportError::ErrorResp(call)) if call.code == -32603),
            "{error:?}"
        );
        Ok(())
    })
}

#[test]
fn devnet_etna_genesis_serves_preselection_and_pending_simulation() -> eyre::Result<()> {
    run_live_test(async {
        use alethia_reth_chainspec::{TAIKO_DEVNET, spec::TaikoDevnetConfigExt};
        use serde_json::{Value, json};
        let spec = std::sync::Arc::new(TAIKO_DEVNET.clone_with_devnet_etna_timestamp(0).unwrap());
        let node = launch_test_node(spec.clone()).await?;
        let client = node.auth_server_handle().http_client();
        let status = fcu(&client, spec.genesis_hash(), spec.genesis_hash(), None).await?;
        assert!(status.payload_status.status.is_valid(), "{status:?}");
        // Preselection over an Etna genesis needs no beacon root: it never runs system calls.
        let lists: Value = client
            .request(
                "taikoAuth_txPoolContent",
                serde_json::json!([
                    alloy_primitives::Address::with_last_byte(0x42),
                    1u64,
                    30_000_000u64,
                    120_000u64,
                    Option::<Vec<alloy_primitives::Address>>::None,
                    1u64
                ]),
            )
            .await?;
        assert!(lists.is_array(), "{lists}");
        let http = node.rpc_server_handle().http_client().unwrap();
        let tx = json!({"to": "0x0000000000000000000000000000000000000021"});
        assert_eq!(
            http.request::<_, Value>("eth_call", serde_json::json!([&tx, "pending"])).await?,
            json!("0x")
        );
        assert_eq!(
            http.request::<_, Value>("eth_estimateGas", serde_json::json!([&tx, "pending"]))
                .await?,
            json!("0x3a98")
        );
        // No authoritative L1 root exists for a local pending block, so it stays null.
        assert_eq!(
            http.request::<_, Value>("eth_getBlockByNumber", serde_json::json!(["pending", true]))
                .await?,
            Value::Null
        );
        Ok(())
    })
}

/// Etna refuses a zero beacon root, so blocks simulated on an Etna parent keep its root. Before
/// Etna the default stays zero, also after a block that overrides it.
#[test]
fn simulated_blocks_inherit_the_beacon_root_from_etna_on() -> eyre::Result<()> {
    run_live_test(async {
        use serde_json::{Value, json};
        let spec = fixture_chain_spec();
        let node = launch_test_node(spec.clone()).await?;
        let client = node.auth_server_handle().http_client();
        let genesis = spec.genesis_hash();
        fcu(&client, genesis, genesis, None).await?;
        let http = node.rpc_server_handle().http_client().unwrap();
        let root = B256::with_last_byte(0x2a);
        let calls = json!({"blockStateCalls": [{"blockOverrides": {"beaconRoot": root}}, {}]});
        let blocks: Vec<Value> =
            http.request("eth_simulateV1", serde_json::json!([calls, "latest"])).await?;
        assert_eq!(blocks[0]["parentBeaconBlockRoot"], json!(root));
        assert_eq!(blocks[1]["parentBeaconBlockRoot"], json!(B256::ZERO));

        let head =
            build(&client, spec.clone(), spec.genesis_header(), fixture_attributes(100)).await?;
        canonicalize(&client, genesis, &head).await?;
        // The gap between the head and block 4 makes reth fill in blocks 2 and 3.
        let calls = json!({"blockStateCalls": [{"blockOverrides": {"number": "0x4"}}]});
        let blocks: Vec<Value> =
            http.request("eth_simulateV1", serde_json::json!([calls, "latest"])).await?;
        assert_eq!(blocks.len(), 3);
        for block in blocks {
            assert_eq!(block["parentBeaconBlockRoot"], json!(head.root));
        }
        Ok(())
    })
}

#[test]
fn first_etna_build_clears_empty_staking_account_with_sparse_trie_enabled() -> eyre::Result<()> {
    run_live_test(async {
        use alethia_reth_chainspec::spec::TaikoExecutorSpec;
        use alloy_genesis::GenesisAccount;
        use alloy_primitives::U256;
        use reth_chainspec::ChainSpec;
        use reth_node_api::TreeConfig;
        use reth_storage_api::{AccountReader, StateProvider, StateProviderFactory};

        let mut spec = fixture_chain_spec();
        let staking = spec.etna_staking_address().unwrap();
        let inner = &mut std::sync::Arc::get_mut(&mut spec).unwrap().inner;
        let mut genesis = inner.genesis.clone();
        let slot = B256::with_last_byte(1);
        genesis.alloc.insert(
            staking,
            GenesisAccount {
                storage: Some([(slot, B256::with_last_byte(7))].into()),
                ..Default::default()
            },
        );
        let paris = inner.paris_block_and_final_difficulty;
        *inner = ChainSpec::builder()
            .chain(inner.chain)
            .genesis(genesis)
            .with_forks(inner.hardforks.clone())
            .build();
        inner.paris_block_and_final_difficulty = paris;

        let tree = TreeConfig::default().with_has_enough_parallelism(true);
        let shared = launch_test_node_with(
            spec.clone(),
            tree.clone().with_share_sparse_trie_with_payload_builder(true),
        )
        .await?;
        let serial = launch_test_node_with(spec.clone(), tree).await?;
        let shared_rpc = shared.auth_server_handle().http_client();
        let serial_rpc = serial.auth_server_handle().http_client();
        let genesis = spec.genesis_hash();
        let initial = serial.provider.latest()?;
        assert_eq!(initial.storage(staking, slot)?, Some(U256::from(7)));

        // Prime the sparse trie with an Unzen parent that still holds the genesis storage.
        let parent =
            build(&serial_rpc, spec.clone(), spec.genesis_header(), fixture_attributes(99)).await?;
        for rpc in [&shared_rpc, &serial_rpc] {
            canonicalize(rpc, genesis, &parent).await?;
        }
        let attrs = fixture_attributes(100);
        let expected =
            build(&serial_rpc, spec.clone(), parent.block.header(), attrs.clone()).await?;
        let actual = build(&shared_rpc, spec, parent.block.header(), attrs).await?;
        assert_eq!(actual.block.state_root, expected.block.state_root);

        canonicalize(&shared_rpc, genesis, &actual).await?;
        let state = shared.provider.latest()?;
        assert!(state.basic_account(&staking)?.is_none());
        assert!(state.storage(staking, slot)?.is_none_or(|value| value.is_zero()));
        Ok(())
    })
}

#[test]
fn etna_given_list_preserves_driver_order_and_obeys_the_byte_limit() -> eyre::Result<()> {
    run_live_test(async {
        use alethia_reth_primitives::etna::ETNA_MAX_BLOCK_BYTES;
        use alloy_primitives::{Address, Bytes};
        let spec = fixture_chain_spec();
        let genesis = spec.genesis_hash();
        let node = launch_test_node(spec.clone()).await?;
        let client = node.auth_server_handle().http_client();
        let http = node.rpc_server_handle().http_client().unwrap();
        fcu(&client, genesis, genesis, None).await?;
        let target = Address::with_last_byte(0x21);
        let p = signed_tx_with_key(POOL_SENDER_KEY, 0, target, Bytes::from(vec![0; 2_000]));
        assert_eq!(send_raw(&http, &p).await?, *p.tx_hash());
        // The driver owns FI-first ordering and supplies it through the generic given list.
        let fi = signed_tx(0, false, target, Bytes::new());
        let (fi_hash, p_hash) = (*fi.tx_hash(), *p.tx_hash());
        let attrs = fixture_attributes(100);
        let build_on_genesis = |attrs| build(&client, spec.clone(), spec.genesis_header(), attrs);
        let hashes = |built: &Built| {
            built.block.body().transactions.iter().map(|tx| *tx.tx_hash()).collect::<Vec<_>>()
        };

        let ordered = build_on_genesis(with_txs(attrs.clone(), &[fi.clone(), p.clone()])).await?;
        assert_eq!(hashes(&ordered), [fi_hash, p_hash]);
        // A transaction that would take the block past the Etna byte bound is left out, though
        // its gas limit covers the calldata floor.
        let calldata = Bytes::from(vec![0; ETNA_MAX_BLOCK_BYTES as usize]);
        let oversized = sign_eip1559(POOL_SENDER_KEY, 0, 7, 2_000_000, 0, target, calldata);
        let bounded = build_on_genesis(with_txs(attrs.clone(), &[fi, oversized])).await?;
        assert_eq!(hashes(&bounded), [fi_hash]);

        let pool = build_on_genesis(pool_mode(attrs)).await?;
        assert_ne!(pool.id, ordered.id);
        assert_eq!(hashes(&pool), [p_hash]);
        Ok(())
    })
}

/// Attributes of the first Etna block: one plain transaction, generation 1 and miss bitmap 5.
fn first_staking_block_attributes() -> TaikoPayloadAttributes {
    use alloy_primitives::{Address, Bytes};
    let tx = signed_tx(0, false, Address::with_last_byte(0x21), Bytes::new());
    with_extra(with_txs(fixture_attributes(100), &[tx]), 1, 5)
}

#[test]
fn unzen_traces_preserve_anchor_exemption_and_fee_sharing() -> eyre::Result<()> {
    use alethia_reth_primitives::addresses::{TAIKO_GOLDEN_TOUCH_ADDRESS, get_treasury_address};
    use alloy_primitives::{Address, Bytes, U256};
    use serde_json::{Value, json};

    run_live_test(async {
        let golden = Address::from(TAIKO_GOLDEN_TOUCH_ADDRESS);
        let spec = fixture_chain_spec_with(|genesis| {
            let account = genesis.alloc.get_mut(&golden).unwrap();
            account.balance = U256::ZERO;
            account.nonce = Some(7);
        });
        let genesis = spec.genesis_hash();
        let treasury = get_treasury_address(spec.chain().id());
        let node = launch_test_node(spec.clone()).await?;
        let auth = node.auth_server_handle().http_client();
        fcu(&auth, genesis, genesis, None).await?;
        let anchor = signed_tx(
            7,
            true,
            treasury,
            Bytes::copy_from_slice(alethia_reth_consensus::validation::ANCHOR_V4_SELECTOR),
        );
        let user =
            signed_tx_with_key(POOL_SENDER_KEY, 0, Address::with_last_byte(0x99), Bytes::new());
        let mut attrs = with_txs(fixture_attributes(99), &[anchor, user]);
        attrs.block_metadata.extra_data = Bytes::from_static(&[25, 0, 0, 0, 0, 0, 0]);
        let built = build(&auth, spec.clone(), spec.genesis_header(), attrs).await?;
        canonicalize(&auth, genesis, &built).await?;
        let http = node.rpc_server_handle().http_client().unwrap();
        let opts = json!({"tracer": "prestateTracer", "tracerConfig": {"diffMode": true}});
        let traces: Vec<Value> =
            http.request("debug_traceBlockByHash", json!([built.block.hash(), opts])).await?;
        assert_eq!(traces.len(), 2);
        assert_eq!(traces[0]["result"]["post"][format!("{golden:#x}")]["nonce"], 8);
        let fee = u128::from(built.block.base_fee_per_gas.unwrap()) * 21_000;
        assert_eq!(
            traces[1]["result"]["post"][format!("{treasury:#x}")]["balance"],
            json!(U256::from(fee * 75 / 100))
        );
        for (tx, trace) in built.block.body().transactions.iter().zip(traces) {
            let single: Value =
                http.request("debug_traceTransaction", json!([tx.tx_hash(), opts])).await?;
            assert_eq!(single, trace["result"]);
        }
        Ok(())
    })
}

async fn check_witnesses(
    spec: std::sync::Arc<alethia_reth_chainspec::spec::TaikoChainSpec>,
    timestamp: u64,
    mut txs: Vec<reth_ethereum_primitives::TransactionSigned>,
    check: impl Fn(&str, &alloy_rpc_types_debug::ExecutionWitness),
) -> eyre::Result<()> {
    use alethia_reth_chainspec::hardfork::TaikoHardforks;
    use alethia_reth_primitives::addresses::get_treasury_address;
    use alloy_primitives::Bytes;
    use alloy_rpc_types_debug::ExecutionWitness;
    use serde_json::json;

    let genesis = spec.genesis_hash();
    let node = launch_test_node(spec.clone()).await?;
    let auth = node.auth_server_handle().http_client();
    fcu(&auth, genesis, genesis, None).await?;
    if !spec.is_etna_active(timestamp) {
        txs.insert(
            0,
            signed_tx(
                0,
                true,
                get_treasury_address(spec.chain().id()),
                Bytes::copy_from_slice(alethia_reth_consensus::validation::ANCHOR_V4_SELECTOR),
            ),
        );
    }
    let attrs = with_txs(fixture_attributes(timestamp), &txs);
    let built = build(&auth, spec.clone(), spec.genesis_header(), attrs).await?;
    assert_eq!(built.block.body().transactions, txs);
    canonicalize(&auth, genesis, &built).await?;
    let hash = built.block.hash();
    let http = node.rpc_server_handle().http_client().unwrap();
    let legacy = execution_witness(&node, hash).await?;
    let canonical: ExecutionWitness =
        http.request("debug_executionWitnessByBlockHash", json!([hash, "canonical"])).await?;
    let block = alloy_eips::BlockId::hash(hash);
    let tx_list = built.attrs.block_metadata.tx_list.unwrap();
    for (mode, witness) in [("legacy", legacy), ("canonical", canonical)] {
        let replay: ExecutionWitness =
            http.request("debug_executionWitnessForTxList", json!([block, tx_list, mode])).await?;
        check(mode, &witness);
        check(mode, &replay);
    }
    Ok(())
}

#[test]
fn unzen_witness_tracks_delegations_and_same_block_storage_reads() -> eyre::Result<()> {
    use alloy_genesis::GenesisAccount;
    use alloy_primitives::{Address, Bytes, TxKind, U256};

    let existing = Address::with_last_byte(0x77);
    let delegate = Address::with_last_byte(0x88);
    let marker = evm2::bytecode::Bytecode::new_eip7702(delegate).original_bytes();
    let spec = fixture_chain_spec_with(|genesis| {
        genesis.alloc.insert(
            existing,
            GenesisAccount { nonce: Some(1), code: Some(marker.clone()), ..Default::default() },
        );
        // BALANCE loads the existing authority without reading its delegation.
        genesis.alloc.insert(
            delegate,
            GenesisAccount {
                nonce: Some(1),
                code: Some(Bytes::from_static(&[0x60, 0x77, 0x31, 0x00])),
                ..Default::default()
            },
        );
    });
    // Deploy PUSH1 0x2a SLOAD STOP, then call it from a self-authorizing sender.
    let create = sign_eip1559(
        POOL_SENDER_KEY,
        0,
        7,
        1_000_000,
        0,
        TxKind::Create,
        Bytes::from_static(&[
            0x63, 0x60, 0x2a, 0x54, 0x00, 0x5f, 0x52, 0x60, 0x04, 0x60, 0x1c, 0xf3,
        ]),
    );
    let signer: alloy_signer_local::PrivateKeySigner = POOL_SENDER_KEY.parse()?;
    // Reuse the sender's delegation across a nonce change, then load the identical
    // marker from the existing authority. Only the last call needs its parent code.
    let txs = [
        create,
        sign_delegation(&signer, 1, delegate, signer.address().create(0)),
        signed_tx_with_key(POOL_SENDER_KEY, 3, signer.address(), Bytes::new()),
        signed_tx_with_key(POOL_SENDER_KEY, 4, signer.address(), Bytes::new()),
        signed_tx_with_key(POOL_SENDER_KEY, 5, existing, Bytes::new()),
    ];
    for (calls, parent_codes) in [(&txs[..4], 0), (&txs[..], 1)] {
        run_live_test(check_witnesses(spec.clone(), 99, calls.to_vec(), |mode, w| {
            let copies = |code: &[u8]| w.codes.iter().filter(|c| c.as_ref() == code).count();
            let legacy = usize::from(mode == "legacy");
            assert_eq!(copies(&marker), legacy + parent_codes, "{mode}");
            assert_eq!(copies(&[0x60, 0x2a, 0x54, 0x00]), legacy + 1, "{mode}");
            assert!(
                w.keys.iter().any(|k| k.as_ref() == existing.as_slice()),
                "{mode} missing authority"
            );
            assert!(
                w.keys.iter().any(|k| k.as_ref() == U256::from(0x2a).to_be_bytes::<32>()),
                "{mode} missing slot 0x2a"
            );
        }))?;
    }
    Ok(())
}

#[test]
fn unzen_witness_omits_replaced_and_cleared_delegations() -> eyre::Result<()> {
    use alloy_primitives::Address;
    use evm2::bytecode::Bytecode;

    let signer = POOL_SENDER_KEY.parse()?;
    let [replaced, cleared, kept] = [0x81, 0x82, 0x83].map(Address::with_last_byte);
    let set =
        |nonce, target| sign_delegation(&signer, nonce, target, Address::with_last_byte(0x99));
    let txs = vec![set(0, replaced), set(2, cleared), set(4, Address::ZERO), set(6, kept)];
    run_live_test(check_witnesses(fixture_chain_spec(), 99, txs, |mode, w| {
        let has_marker = |target| w.codes.contains(&Bytecode::new_eip7702(target).original_bytes());
        assert!(!has_marker(replaced), "{mode} retained a replaced delegation");
        assert!(!has_marker(cleared), "{mode} retained a cleared delegation");
        assert_eq!(has_marker(kept), mode == "legacy");
    }))
}

#[test]
fn shasta_witness_drops_slots_of_destroyed_same_block_contracts() -> eyre::Result<()> {
    use alethia_reth_chainspec::hardfork::TaikoHardfork;
    use alloy_hardforks::{EthereumHardfork, ForkCondition};
    use alloy_primitives::{Bytes, TxKind, U256};

    let mut spec = fixture_chain_spec();
    let forks = &mut std::sync::Arc::make_mut(&mut spec).inner.hardforks;
    forks.insert(TaikoHardfork::Unzen, ForkCondition::Timestamp(100));
    for fork in [EthereumHardfork::Cancun, EthereumHardfork::Prague, EthereumHardfork::Osaka] {
        forks.insert(fork, ForkCondition::Timestamp(100));
    }
    let signer: alloy_signer_local::PrivateKeySigner = POOL_SENDER_KEY.parse()?;
    // Shasta still deletes a contract when a later transaction calls SELFDESTRUCT.
    let create = sign_eip1559(
        POOL_SENDER_KEY,
        0,
        7,
        1_000_000,
        0,
        TxKind::Create,
        Bytes::from_static(&[
            0x64, 0x60, 0x2a, 0x54, 0x33, 0xff, // PUSH1 0x2a SLOAD CALLER SELFDESTRUCT
            0x5f, 0x52, 0x60, 0x05, 0x60, 0x1b, 0xf3,
        ]),
    );
    let call = signed_tx_with_key(POOL_SENDER_KEY, 1, signer.address().create(0), Bytes::new());
    run_live_test(check_witnesses(spec, 99, vec![create, call], |mode, w| {
        assert!(
            w.codes.iter().any(|c| c.as_ref() == [0x60, 0x2a, 0x54, 0x33, 0xff]),
            "{mode} missing runtime"
        );
        assert!(
            !w.keys.iter().any(|k| k.as_ref() == U256::from(0x2a).to_be_bytes::<32>()),
            "{mode} retained slot 0x2a"
        );
    }))
}

#[test]
fn etna_witness_drops_destroyed_storage_even_when_a_balance_survives() -> eyre::Result<()> {
    use alloy_genesis::GenesisAccount;
    use alloy_primitives::{Address, Bytes, bytes};

    let factory = Address::with_last_byte(0xbb);
    let code = bytes!(
        "365f5f375f365f5ff5" // CREATE2 with calldata as initcode and salt zero.
        "3d602c015450"       // Read slot 44 + RETURNDATASIZE to distinguish a one-byte revert.
        "34601457005b"       // Stop unless funded.
        "5f5f5f5f5f855af150" // Call the child to selfdestruct.
        "5f5f5f5f34855af1"   // Send it the transaction value after destruction.
    );
    let spec = fixture_chain_spec_with(|genesis| {
        genesis.alloc.insert(
            factory,
            GenesisAccount { nonce: Some(1), code: Some(code), ..Default::default() },
        );
    });
    let init = bytes!(
        "4715600c57602a5460015ffd5b" // A funded address reads slot 42 and reverts one byte.
        "6934600957602b5433ff5b"     // Runtime accepts funds. A zero-value call reads slot 43
        "5f52600a6016f3"             // and selfdestructs to the caller.
    );
    let child = factory.create2_from_code(B256::ZERO, &init);
    for destroy in [false, true] {
        let create = sign_eip1559(
            POOL_SENDER_KEY,
            0,
            7,
            1_000_000,
            u64::from(destroy),
            factory,
            init.clone(),
        );
        let next = if destroy {
            // EIP-8246 keeps the wei sent after SELFDESTRUCT. Retry CREATE2 at that address.
            signed_tx_with_key(POOL_SENDER_KEY, 1, factory, init.clone())
        } else {
            // EIP-6780 preserves the contract when SELFDESTRUCT runs in a later transaction.
            signed_tx_with_key(POOL_SENDER_KEY, 1, child, Bytes::new())
        };
        run_live_test(check_witnesses(spec.clone(), 100, vec![create, next], |mode, w| {
            let has_slot = |slot| w.keys.contains(&Bytes::from(B256::with_last_byte(slot)));
            assert!(
                w.keys.iter().any(|key| key.as_ref() == child.as_slice()),
                "{mode} missing child"
            );
            assert_eq!(has_slot(45), destroy, "{mode} unexpected CREATE2 revert data");
            assert!(!has_slot(42), "{mode} retained the reverted CREATE2 read");
            assert_eq!(has_slot(43), !destroy, "{mode} wrong surviving storage");
        }))?;
    }
    Ok(())
}

#[test]
fn witness_pages_reconstruct_the_canonical_debug_witness() -> eyre::Result<()> {
    use alloy_primitives::{Bytes, keccak256};
    use alloy_rpc_types_debug::ExecutionWitness;
    use base64::{Engine as _, engine::general_purpose::STANDARD};

    // Decode the public wire format independently of the server's encoder.
    #[derive(alloy_rlp::RlpDecodable)]
    struct Manifest {
        block: B256,
        parent: B256,
        headers: Vec<Bytes>,
        state: Vec<Bytes>,
        keys: Vec<Bytes>,
        hashes: Vec<B256>,
    }

    run_live_test(async {
        let spec = fixture_chain_spec();
        let genesis = spec.genesis_hash();
        let node = launch_test_node(spec.clone()).await?;
        let auth = node.auth_server_handle().http_client();
        fcu(&auth, genesis, genesis, None).await?;
        // Deploy a one-byte runtime that is absent from the parent state.
        let create = sign_eip1559(
            POOL_SENDER_KEY,
            0,
            7,
            1_000_000,
            0,
            alloy_primitives::TxKind::Create,
            Bytes::from_static(&[0x60, 0x42, 0x5f, 0x53, 0x60, 1, 0x5f, 0xf3]),
        );
        let attrs = with_txs(fixture_attributes(100), &[create]);
        let built = build(&auth, spec.clone(), spec.genesis_header(), attrs).await?;
        canonicalize(&auth, genesis, &built).await?;
        let hash = built.block.hash();
        let legacy = execution_witness(&node, hash).await?;
        let runtime = Bytes::from_static(&[0x42]);
        assert!(legacy.codes.contains(&runtime));
        let http = node.rpc_server_handle().http_client().unwrap();
        let mut expected: ExecutionWitness = http
            .request("debug_executionWitnessByBlockHash", serde_json::json!([hash, "canonical"]))
            .await?;
        // Legacy exposes both the cached deployment and the bundle entry.
        assert_eq!(legacy.codes.iter().filter(|code| **code == runtime).count(), 2);
        assert!(expected.codes.contains(&runtime));
        assert_eq!(legacy.headers, expected.headers);
        let raw: String =
            http.request("debug_executionWitnessManifestV1", serde_json::json!([hash])).await?;
        let mut manifest: Manifest = alloy_rlp::decode_exact(STANDARD.decode(raw)?)?;
        assert_eq!((manifest.block, manifest.parent), (hash, genesis));
        assert_eq!(manifest.headers, expected.headers);
        // The proof-history provider can return the same trie preimages in a different order.
        manifest.state.sort();
        expected.state.sort();
        manifest.keys.sort();
        expected.keys.sort();
        assert_eq!(manifest.keys, expected.keys);
        assert_eq!(manifest.state, expected.state);
        assert!(manifest.hashes.len() > 1);
        assert_eq!(manifest.hashes, expected.codes.iter().map(keccak256).collect::<Vec<_>>());

        let mut codes = Vec::new();
        for hashes in manifest.hashes.chunks(2) {
            let page: String = http
                .request(
                    "debug_executionWitnessCodesV1",
                    serde_json::json!([manifest.block, hashes]),
                )
                .await?;
            let decoded: Vec<Bytes> = alloy_rlp::decode_exact(STANDARD.decode(page)?)?;
            assert_eq!(decoded.iter().map(keccak256).collect::<Vec<_>>(), hashes);
            codes.extend(decoded);
        }
        assert_eq!(codes, expected.codes);
        let created: String = http
            .request(
                "debug_executionWitnessCodesV1",
                serde_json::json!([hash, [keccak256(&runtime)]]),
            )
            .await?;
        assert_eq!(alloy_rlp::decode_exact::<Vec<Bytes>>(STANDARD.decode(created)?)?, [runtime]);

        // Missing code must not appear as an empty program or a truncated successful response.
        let missing = [manifest.hashes[0], B256::ZERO];
        let unknown = B256::repeat_byte(0xee);
        for (method, params, code) in [
            ("debug_executionWitnessCodesV1", serde_json::json!([hash, missing]), -32002),
            ("debug_executionWitnessCodesV1", serde_json::json!([unknown, [B256::ZERO]]), -32001),
            ("debug_executionWitnessManifestV1", serde_json::json!([unknown]), -32001),
        ] {
            let error = http.request::<_, String>(method, params).await.unwrap_err();
            let alloy_transport::TransportError::ErrorResp(error) = error else {
                panic!("{error}")
            };
            assert_eq!(error.code, code, "{method}: {error}");
        }
        Ok(())
    })
}

/// Every Etna block calls the staking mock with its own generation and miss bitmap, on the builder
/// and on the importer. The call stays out of receipts, the logs bloom, gasUsed and call traces,
/// and leaves the system caller without nonce or balance.
#[test]
fn etna_block_start_call_takes_its_arguments_from_each_block() -> eyre::Result<()> {
    run_live_test(async {
        use alethia_reth_primitives::etna::ETNA_SYSTEM_CALLER;
        use alloy_primitives::{Address, Bloom, U256, address};
        use reth_storage_api::{AccountReader, ReceiptProvider, StateProviderFactory};
        let spec = fixture_chain_spec();
        let genesis = spec.genesis_hash();
        let a = launch_test_node(spec.clone()).await?;
        let b = launch_test_node(spec.clone()).await?;
        let ca = a.auth_server_handle().http_client();
        let cb = b.auth_server_handle().http_client();
        for client in [&ca, &cb] {
            fcu(client, genesis, genesis, None).await?;
        }
        let served: Option<Address> =
            ca.request("taikoAuth_etnaStakingAddress", serde_json::json!([])).await?;
        assert_eq!(served, Some(address!("0x1670010000000000000000000000000000010003")));
        // A chain without a built-in address serves JSON null.
        let hoodi = launch_test_node(alethia_reth_chainspec::TAIKO_HOODI.clone()).await?;
        let served: serde_json::Value = hoodi
            .auth_server_handle()
            .http_client()
            .request("taikoAuth_etnaStakingAddress", serde_json::json!([]))
            .await?;
        assert_eq!(served, serde_json::Value::Null);

        let block1 =
            build(&ca, spec.clone(), spec.genesis_header(), first_staking_block_attributes())
                .await?;
        for client in [&ca, &cb] {
            canonicalize(client, genesis, &block1).await?;
        }
        let one = U256::from(1);
        for node in [&a, &b] {
            assert_eq!(staking_mock_record(node), (one, U256::from(5), one, one));
            let caller = node.provider.latest()?.basic_account(&ETNA_SYSTEM_CALLER)?;
            assert!(
                caller.is_none_or(|caller| caller.nonce == 0 && caller.balance.is_zero()),
                "{caller:?}"
            );
        }
        // The mock's log reaches no receipt and no bloom.
        let receipts = b.provider.receipts_by_block(block1.block.hash().into())?.unwrap();
        assert_eq!(receipts.len(), 1);
        assert!(receipts.iter().all(|receipt| receipt.logs.is_empty()), "{receipts:?}");
        assert_eq!(block1.block.logs_bloom, Bloom::ZERO);
        assert_execution_parity(&b, &block1).await?;
        // Tracing replays the call but traces only the transaction.
        let http = a.rpc_server_handle().http_client().unwrap();
        let traces: serde_json::Value = http
            .request(
                "debug_traceBlockByHash",
                serde_json::json!([
                    block1.block.hash(),
                    serde_json::json!({"tracer":"callTracer"})
                ]),
            )
            .await?;
        assert_eq!(traces.as_array().map(Vec::len), Some(1), "{traces}");

        // An empty block still makes the call, with its own arguments and outside gas.
        let block2 = build_on(
            &ca,
            spec.clone(),
            block1.block.header(),
            0,
            with_extra(fixture_attributes(101), 2, 6),
        )
        .await?;
        for client in [&ca, &cb] {
            canonicalize(client, genesis, &block2).await?;
        }
        assert_eq!((block2.block.gas_used, block2.block.difficulty), (0, U256::ZERO));
        let two = U256::from(2);
        for node in [&a, &b] {
            assert_eq!(staking_mock_record(node), (two, U256::from(6), two, two));
        }
        Ok(())
    })
}

/// A block-start call that reverts after its writes leaves a valid block and none of its state, and
/// the witness still holds what the failed call read. A given list whose only transaction is
/// dropped still makes the call, which alone sets the state root.
#[test]
fn failed_and_singleton_block_start_calls_keep_blocks_valid() -> eyre::Result<()> {
    run_live_test(async {
        use alloy_primitives::{Address, Bytes, U256};
        use reth_storage_api::{StateProvider, StateProviderFactory};
        let spec = fixture_chain_spec();
        let genesis = spec.genesis_hash();
        let a = launch_test_node(spec.clone()).await?;
        let b = launch_test_node(spec.clone()).await?;
        let ca = a.auth_server_handle().http_client();
        let cb = b.auth_server_handle().http_client();
        for client in [&ca, &cb] {
            fcu(client, genesis, genesis, None).await?;
        }
        let block1 =
            build(&ca, spec.clone(), spec.genesis_header(), first_staking_block_attributes())
                .await?;
        for client in [&ca, &cb] {
            canonicalize(client, genesis, &block1).await?;
        }

        // Generation 0xdead makes the mock revert after its writes and its call into the sink.
        let block2 = build_on(
            &ca,
            spec.clone(),
            block1.block.header(),
            0,
            with_extra(fixture_attributes(101), 0xdead, 6),
        )
        .await?;
        let bal = block_access_list(&block2);
        let sink = bal.iter().find(|change| change.address == STAKING_SINK).unwrap();
        assert!(sink.storage_changes.is_empty());
        assert_eq!(sink.storage_reads, [U256::ZERO]);
        // B imports the block VALID, and neither node keeps any of the call's writes.
        for client in [&cb, &ca] {
            canonicalize(client, genesis, &block2).await?;
        }
        let one = U256::from(1);
        for node in [&a, &b] {
            assert_eq!(staking_mock_record(node), (one, U256::from(5), one, one));
        }
        assert_execution_parity(&b, &block2).await?;
        // Only the call reaches the sink, after the mock's writes, so the sink in the witness shows
        // that the failed call ran past them.
        let witness = execution_witness(&b, block2.block.hash()).await?;
        let sink_code = b.provider.latest()?.account_code(&STAKING_SINK)?.unwrap();
        assert!(witness.codes.contains(&sink_code.original_bytes()), "missing sink code");
        assert!(
            witness.keys.contains(&Bytes::copy_from_slice(STAKING_SINK.as_slice())),
            "missing sink account key"
        );

        // The given list's only transaction reuses block 1's nonce, so the builder drops it and
        // each block holds only the call, whose miss bitmap then decides the state root.
        let spent = signed_tx(0, false, Address::with_last_byte(0x21), Bytes::new());
        let singleton = |miss_bitmap| {
            build_on(
                &ca,
                spec.clone(),
                block2.block.header(),
                block1.block.timestamp,
                with_extra(
                    with_txs(fixture_attributes(102), std::slice::from_ref(&spent)),
                    3,
                    miss_bitmap,
                ),
            )
        };
        let first = singleton(5).await?;
        let second = singleton(6).await?;
        for built in [&first, &second] {
            assert!(built.block.body().transactions.is_empty(), "{:?}", built.block.body());
        }
        assert_ne!(first.block.state_root, second.block.state_root);
        let status = import(&cb, &first).await?;
        assert!(status.status.is_valid(), "{status:?}");
        Ok(())
    })
}

/// The first Etna block takes EIP-4396's 4 s target although its parent and grandparent are Unzen
/// blocks, while the last Unzen block keeps 2 s, and `engine_newPayload` rejects the other
/// target's result for each, as the spec's base-fee vectors for a switching chain require.
#[test]
fn first_etna_block_base_fee_uses_the_etna_target_at_import() -> eyre::Result<()> {
    run_live_test(async {
        let spec = fixture_chain_spec();
        let genesis = spec.genesis_hash();
        let node = launch_test_node(spec.clone()).await?;
        let client = node.auth_server_handle().http_client();
        fcu(&client, genesis, genesis, None).await?;
        // Blocks 1..3 at 97..99 are Unzen and block 4 at 100 is the first Etna block. All are
        // empty. Block 1 is fixed at 0.025 gwei, and block 2's 97 s interval caps `adjusted` at
        // 95% of the gas limit under either target; blocks 3 and 4 come 1 s after their parents,
        // so the two targets disagree there. (timestamp, base fee, the other target's base fee)
        let expected = [
            (97, 25_000_000, None),
            (98, 19_062_500, None),
            (99, 17_871_094, Some(18_466_797)),
            (100, 17_312_623, Some(16_754_151)),
        ];
        let mut chain = vec![spec.genesis_header().clone()];
        for (timestamp, base_fee, other_target) in expected {
            let parent = chain.last().unwrap();
            let grandparent = chain.iter().rev().nth(1).map_or(0, |header| header.timestamp);
            let built =
                build_on(&client, spec.clone(), parent, grandparent, fixture_attributes(timestamp))
                    .await?;
            assert_eq!(built.block.base_fee_per_gas, Some(base_fee), "block at {timestamp}");
            if let Some(other) = other_target {
                let mut header = built.block.header().clone();
                header.base_fee_per_gas = Some(other);
                let mut payload = built.payload.clone();
                payload["baseFeePerGas"] = format!("{other:#x}").into();
                payload["blockHash"] = serde_json::to_value(header.hash_slow())?;
                let status = new_payload(&client, &built, &payload).await?;
                assert!(status.status.is_invalid(), "block at {timestamp}: {status:?}");
                assert!(
                    format!("{status:?}").contains(&format!("got {other}, expected {base_fee}")),
                    "block at {timestamp}: {status:?}"
                );
            }
            canonicalize(&client, genesis, &built).await?;
            chain.push(built.block.header().clone());
        }
        Ok(())
    })
}
