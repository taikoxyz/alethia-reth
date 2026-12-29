use super::{anchor::validate_input_selector, *};
use alethia_reth_chainspec::{
    TAIKO_DEVNET, TAIKO_MAINNET, hardfork::TaikoHardfork, spec::TaikoChainSpec,
};
use alloy_consensus::{
    BlockBody, EMPTY_OMMER_ROOT_HASH, Header, Signed, TxEip4844, TxLegacy,
    constants::{EMPTY_ROOT_HASH, EMPTY_WITHDRAWALS},
    proofs,
};
use alloy_hardforks::{EthereumHardfork, ForkCondition};
use alloy_primitives::{Address, Bytes, FixedBytes, Signature, U256};
use reth_ethereum_primitives::{Block, EthPrimitives, Receipt, TransactionSigned};

#[derive(Debug)]
struct NullBlockReader;

impl TaikoBlockReader for NullBlockReader {
    fn block_timestamp_by_hash(&self, _hash: B256) -> Option<u64> {
        None
    }
}

#[test]
fn test_validate_input_selector() {
    let input = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc];
    let expected_selector = [0x12, 0x34, 0x56, 0x78];
    assert!(validate_input_selector(&input, &expected_selector).is_ok());

    let wrong_selector = [0x11, 0x22, 0x33, 0x44];
    assert!(validate_input_selector(&input, &wrong_selector).is_err());

    let empty_input = [];
    assert!(validate_input_selector(&empty_input, &expected_selector).is_err());
}

#[test]
fn test_anchor_v4_selector_matches_protocol() {
    assert_eq!(ANCHOR_V4_SELECTOR, &[0x52, 0x3e, 0x68, 0x54]);
}

#[test]
fn min_base_fee_to_clamp_follows_the_chain_id() {
    let mut spec = devnet_chain_spec();
    assert_eq!(min_base_fee_to_clamp(&spec), MIN_BASE_FEE);
    spec.inner.chain = TAIKO_MAINNET.inner.chain;
    assert_eq!(min_base_fee_to_clamp(&spec), MAINNET_MIN_BASE_FEE);
}

#[test]
fn test_validate_block_pre_execution_rejects_blob_transactions() {
    let body = BlockBody { transactions: vec![make_blob_tx()], ..Default::default() };
    let header = Header {
        transactions_root: proofs::calculate_transaction_root(&body.transactions),
        ..Default::default()
    };

    let block = SealedBlock::seal_slow(Block { header, body });

    assert!(matches!(
        test_consensus(devnet_chain_spec()).validate_block_pre_execution(&block),
        Err(ConsensusError::Other(_))
    ));
}

#[test]
fn pre_unzen_header_still_rejects_nonzero_difficulty() {
    let consensus = test_consensus(pre_unzen_chain_spec());
    let header = Header { difficulty: U256::from(1_u64), ..Default::default() };

    let err = consensus
        .validate_header(&SealedHeader::new_unhashed(header))
        .expect_err("pre-Unzen headers must still reject nonzero difficulty");
    assert!(matches!(err, ConsensusError::TheMergeDifficultyIsNotZero));
}

#[test]
fn unzen_header_allows_nonzero_difficulty() {
    let consensus = test_consensus(devnet_chain_spec());
    let header = Header { difficulty: U256::from(7_u64), ..canonical_unzen_header() };

    consensus
        .validate_header(&SealedHeader::new_unhashed(header))
        .expect("Unzen headers should allow nonzero difficulty");
}

#[test]
fn unzen_headers_require_canonical_fork_fields() {
    let consensus = test_consensus(devnet_chain_spec());
    let header = canonical_unzen_header();
    for noncanonical in [
        Header { parent_beacon_block_root: None, ..header.clone() },
        Header { blob_gas_used: Some(1), ..header.clone() },
        Header { excess_blob_gas: None, ..header.clone() },
        Header { requests_hash: Some(B256::ZERO), ..header.clone() },
    ] {
        assert!(consensus.validate_header(&SealedHeader::new_unhashed(noncanonical)).is_err());
    }

    let pre_unzen = test_consensus(pre_unzen_chain_spec());
    pre_unzen.validate_header(&SealedHeader::new_unhashed(header)).unwrap();
}

#[test]
fn osaka_rejects_blocks_above_the_encoded_size_limit() {
    let mut spec = devnet_chain_spec();
    spec.inner.hardforks.insert(EthereumHardfork::Osaka, ForkCondition::Timestamp(2));
    let consensus = test_consensus(spec);
    let make_block = |timestamp, input_len| {
        let tx = Signed::new_unhashed(
            TxLegacy { input: Bytes::from(vec![0; input_len]), ..Default::default() },
            Signature::new(U256::from(1), U256::from(2), false),
        );
        let body = BlockBody {
            transactions: vec![tx.into()],
            withdrawals: Some(Default::default()),
            ..Default::default()
        };
        let header = Header {
            timestamp,
            transactions_root: proofs::calculate_transaction_root(&body.transactions),
            ..canonical_unzen_header()
        };
        SealedBlock::seal_slow(Block { header, body })
    };
    let oversized = make_block(2, MAX_RLP_BLOCK_SIZE);
    let exact_input_len = 2 * MAX_RLP_BLOCK_SIZE - oversized.rlp_length();
    let at_limit = make_block(2, exact_input_len);
    assert_eq!(at_limit.rlp_length(), MAX_RLP_BLOCK_SIZE);
    consensus.validate_block_pre_execution(&at_limit).unwrap();

    let error = consensus.validate_block_pre_execution(&oversized).unwrap_err();
    assert!(matches!(error, ConsensusError::BlockTooLarge { .. }));

    let pre_osaka = make_block(1, exact_input_len + 1);
    assert_eq!(pre_osaka.rlp_length(), MAX_RLP_BLOCK_SIZE + 1);
    consensus.validate_block_pre_execution(&pre_osaka).unwrap();
}

#[test]
fn shasta_header_requires_exact_extra_data_len() {
    let consensus = test_consensus(devnet_chain_spec());
    let base = canonical_unzen_header();

    consensus
        .validate_header(&SealedHeader::new_unhashed(base.clone()))
        .expect("the 7-byte extraData layout should validate");

    for len in [0, 6, 8, 29] {
        let header = Header { extra_data: vec![0; len].into(), ..base.clone() };
        let err = consensus.validate_header(&SealedHeader::new_unhashed(header)).unwrap_err();
        assert!(err.to_string().contains("extra-data length"), "{len} bytes: {err}");
    }
}

#[test]
fn pre_shasta_header_has_no_extra_data_len_rule() {
    let mut chain_spec = devnet_chain_spec();
    chain_spec.inner.hardforks.insert(TaikoHardfork::Shasta, ForkCondition::Never);
    let consensus = test_consensus(chain_spec);
    let header = Header { extra_data: Bytes::new(), ..canonical_unzen_header() };

    consensus
        .validate_header(&SealedHeader::new_unhashed(header))
        .expect("pre-Shasta headers have no extraData length rule");
}

#[test]
fn amsterdam_without_etna_is_rejected_at_import() {
    let mut chain_spec = devnet_chain_spec();
    chain_spec.inner.hardforks.insert(EthereumHardfork::Amsterdam, ForkCondition::Timestamp(100));
    let consensus = test_consensus(chain_spec);
    let base = Header { timestamp: 99, ..canonical_unzen_header() };

    consensus
        .validate_header(&SealedHeader::new_unhashed(base.clone()))
        .expect("headers before the Amsterdam activation should validate");

    let err = consensus
        .validate_header(&SealedHeader::new_unhashed(Header { timestamp: 100, ..base }))
        .expect_err("Amsterdam-active headers must be rejected at import");
    assert!(err.to_string().contains("Amsterdam"), "unexpected error: {err}");
}

#[test]
fn pre_amsterdam_header_rejects_block_access_list_hash() {
    let consensus = test_consensus(devnet_chain_spec());
    let header = Header { block_access_list_hash: Some(B256::ZERO), ..canonical_unzen_header() };

    let err = consensus
        .validate_header(&SealedHeader::new_unhashed(header))
        .expect_err("pre-Amsterdam headers must not carry a block access list hash");
    assert!(matches!(err, ConsensusError::BlockAccessListHashUnexpected));
}

#[test]
fn pre_amsterdam_header_rejects_slot_number() {
    let consensus = test_consensus(devnet_chain_spec());
    let header = Header { slot_number: Some(1), ..canonical_unzen_header() };

    let err = consensus
        .validate_header(&SealedHeader::new_unhashed(header))
        .expect_err("pre-Amsterdam headers must not carry a slot number");
    assert!(matches!(err, ConsensusError::SlotNumberUnexpected));
}

#[test]
fn unzen_post_execution_rejects_body_past_truncation_point() {
    let consensus = test_consensus(devnet_chain_spec());
    let result = BlockExecutionResult::<Receipt>::default();
    let header = Header {
        timestamp: 1,
        base_fee_per_gas: Some(1),
        gas_limit: 30_000_000,
        gas_used: 0,
        blob_gas_used: Some(0),
        receipts_root: EMPTY_ROOT_HASH,
        requests_hash: Some(result.requests.requests_hash()),
        ..Default::default()
    };
    let block = Block {
        header,
        body: BlockBody { transactions: vec![make_legacy_tx()], ommers: vec![], withdrawals: None },
    };
    let recovered = RecoveredBlock::new_unhashed(block, vec![Address::ZERO]);

    let err =
        <TaikoBeaconConsensus as FullConsensus<EthPrimitives>>::validate_block_post_execution(
            &consensus, &recovered, &result, None, None,
        )
        .expect_err("Unzen blocks must reject bodies that extend past the truncation point");
    assert!(matches!(err, ConsensusError::Other(_)));
    assert!(err.to_string().contains("truncation"));
}

#[test]
fn test_validate_block_pre_execution_rejects_non_empty_ommer_hash() {
    let header = Header { ommers_hash: FixedBytes::<32>::with_last_byte(1), ..Default::default() };
    let expected = header.ommers_hash;

    let block = SealedBlock::seal_slow(Block { header, body: BlockBody::default() });

    assert!(matches!(
        test_consensus(devnet_chain_spec()).validate_block_pre_execution(&block),
        Err(ConsensusError::BodyOmmersHashDiff(diff))
            if diff.got == expected && diff.expected == EMPTY_OMMER_ROOT_HASH
    ));
}

#[test]
fn test_validate_block_pre_execution_rejects_non_empty_ommers_body() {
    let header = Header::default();
    let body = BlockBody { ommers: vec![Header::default()], ..Default::default() };

    let block = SealedBlock::seal_slow(Block { header, body });

    assert!(matches!(
        test_consensus(devnet_chain_spec()).validate_block_pre_execution(&block),
        Err(ConsensusError::BodyOmmersHashDiff(_))
    ));
}

#[test]
fn block_body_must_match_the_withdrawals_root_before_etna() {
    let validate = |chain_spec: &TaikoChainSpec, withdrawals_root, withdrawals: Option<Vec<_>>| {
        let header = Header { withdrawals_root, ..Default::default() };
        let body = BlockBody { withdrawals: withdrawals.map(Into::into), ..Default::default() };
        test_consensus(chain_spec.clone())
            .validate_block_pre_execution(&SealedBlock::<Block>::seal_slow(Block { header, body }))
    };
    let empty = Some(EMPTY_WITHDRAWALS);

    for chain_spec in [&TAIKO_MAINNET, &TAIKO_DEVNET] {
        validate(chain_spec, empty, Some(vec![])).expect("an empty list matches the empty root");
        for (withdrawals_root, withdrawals) in [
            (empty, Some(vec![Default::default()])),
            (empty, None),
            (Some(B256::with_last_byte(1)), Some(vec![])),
            (None, None),
        ] {
            let result = validate(chain_spec, withdrawals_root, withdrawals.clone());
            assert!(result.is_err(), "root {withdrawals_root:?}, body {withdrawals:?}");
        }
    }

    // A custom genesis file can leave Shanghai out. Blocks are still built with an empty list, and
    // reth's storage returns them without it.
    let mut without_shanghai = devnet_chain_spec();
    without_shanghai.inner.hardforks.insert(EthereumHardfork::Shanghai, ForkCondition::Never);
    for withdrawals in [Some(vec![]), None] {
        validate(&without_shanghai, empty, withdrawals).expect("no rule before Shanghai");
    }
}

fn make_blob_tx() -> TransactionSigned {
    let signature = Signature::new(U256::from(1), U256::from(2), false);
    Signed::new_unchecked(TxEip4844::default(), signature, B256::ZERO).into()
}

fn make_legacy_tx() -> TransactionSigned {
    let signature = Signature::new(U256::from(1), U256::from(2), false);
    Signed::new_unchecked(TxLegacy::default(), signature, B256::ZERO).into()
}

fn test_consensus(chain_spec: TaikoChainSpec) -> TaikoBeaconConsensus {
    TaikoBeaconConsensus::new(Arc::new(chain_spec), Arc::new(NullBlockReader))
}

fn canonical_unzen_header() -> Header {
    Header {
        number: 1,
        timestamp: 1,
        gas_limit: 30_000_000,
        base_fee_per_gas: Some(1),
        extra_data: shasta_extra_data(),
        withdrawals_root: Some(EMPTY_ROOT_HASH),
        parent_beacon_block_root: Some(B256::ZERO),
        blob_gas_used: Some(0),
        excess_blob_gas: Some(0),
        requests_hash: Some(EMPTY_REQUESTS_HASH),
        ..Default::default()
    }
}

fn shasta_extra_data() -> Bytes {
    Bytes::from_static(&[75, 0, 0, 0, 0, 0x4c, 0x81])
}

fn etna_extra_data() -> Bytes {
    Bytes::from_static(&[
        100, 0, 0, 0, 0, 0x4c, 0x81, 0, 0, 0, 0, 0x12, 0x34, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0, 0x05,
    ])
}

fn devnet_chain_spec() -> TaikoChainSpec {
    (*TAIKO_DEVNET).as_ref().clone()
}

fn pre_unzen_chain_spec() -> TaikoChainSpec {
    let mut chain_spec = devnet_chain_spec();
    chain_spec.inner.hardforks.insert(TaikoHardfork::Unzen, ForkCondition::Never);
    chain_spec
}

fn etna_chain_spec() -> TaikoChainSpec {
    TAIKO_DEVNET.clone_with_devnet_etna_timestamp(0).unwrap()
}

/// Returns a non-genesis Etna header that satisfies every header rule.
fn etna_header() -> Header {
    Header {
        extra_data: etna_extra_data(),
        parent_beacon_block_root: Some(B256::with_last_byte(7)),
        withdrawals_root: Some(EMPTY_WITHDRAWALS),
        block_access_list_hash: Some(B256::with_last_byte(9)),
        slot_number: Some(1),
        ..canonical_unzen_header()
    }
}

#[test]
fn etna_requires_a_bal_commitment_and_uses_absolute_height_as_slot() {
    let consensus = test_consensus(TAIKO_DEVNET.clone_with_devnet_etna_timestamp(1).unwrap());
    let header = Header { number: 42, slot_number: Some(42), ..etna_header() };
    consensus.validate_header(&SealedHeader::seal_slow(header.clone())).unwrap();
    for invalid in [
        Header { block_access_list_hash: None, ..header.clone() },
        Header { slot_number: None, ..header.clone() },
        Header { slot_number: Some(1), ..header },
    ] {
        assert!(consensus.validate_header(&SealedHeader::seal_slow(invalid)).is_err());
    }
}

#[test]
fn etna_checks_the_reexecuted_access_list_hash() {
    let consensus = test_consensus(etna_chain_spec());
    let header = etna_header();
    let expected = header.block_access_list_hash;
    let block = RecoveredBlock::new_unhashed(Block { header, ..Default::default() }, vec![]);
    let result = BlockExecutionResult::<Receipt>::default();
    let validate = |hash| {
        FullConsensus::<EthPrimitives>::validate_block_post_execution(
            &consensus, &block, &result, None, hash,
        )
    };

    validate(expected).unwrap();
    assert!(matches!(validate(None), Err(ConsensusError::BlockAccessListHashMissing)));
    assert!(matches!(
        validate(Some(B256::ZERO)),
        Err(ConsensusError::BlockAccessListHashMismatch(_))
    ));
}

#[test]
fn etna_header_requires_nonzero_root_and_ordinary_first_transaction() {
    let spec = etna_chain_spec();
    let consensus = test_consensus(spec.clone());
    for root in [None, Some(B256::ZERO), Some(B256::with_last_byte(7))] {
        let header = Header { parent_beacon_block_root: root, ..etna_header() };
        assert_eq!(
            consensus.validate_header(&SealedHeader::seal_slow(header)).is_ok(),
            root.is_some_and(|r| !r.is_zero())
        );
    }
    // An Etna block's first transaction is ordinary, so the legacy anchor check must skip it.
    let block = RecoveredBlock::new_unhashed(
        Block {
            header: Header { number: 1, timestamp: 1, ..Default::default() },
            body: BlockBody { transactions: vec![make_legacy_tx()], ..Default::default() },
        },
        vec![Address::ZERO],
    );
    assert!(validate_anchor_transaction_in_block(&block, &spec).is_ok());
}

#[test]
fn etna_header_requires_empty_withdrawals_and_requests_and_zero_blob_gas() {
    let consensus = test_consensus(etna_chain_spec());
    consensus
        .validate_header(&SealedHeader::seal_slow(etna_header()))
        .expect("an Etna header with empty body commitments should validate");

    for (name, header) in [
        ("missing withdrawals root", Header { withdrawals_root: None, ..etna_header() }),
        (
            "nonempty withdrawals root",
            Header { withdrawals_root: Some(B256::with_last_byte(1)), ..etna_header() },
        ),
        ("missing blob gas used", Header { blob_gas_used: None, ..etna_header() }),
        ("nonzero blob gas used", Header { blob_gas_used: Some(131_072), ..etna_header() }),
        ("missing excess blob gas", Header { excess_blob_gas: None, ..etna_header() }),
        ("nonzero excess blob gas", Header { excess_blob_gas: Some(1), ..etna_header() }),
        ("missing requests hash", Header { requests_hash: None, ..etna_header() }),
        (
            "nonempty requests hash",
            Header { requests_hash: Some(B256::with_last_byte(1)), ..etna_header() },
        ),
    ] {
        let err = consensus.validate_header(&SealedHeader::seal_slow(header)).expect_err(name);
        assert!(matches!(err, ConsensusError::Other(_)), "{name}: unexpected error {err:?}");
    }

    consensus
        .validate_header(&etna_chain_spec().inner.genesis_header)
        .expect("the Etna genesis header is exempt from the non-genesis header rules");
}

#[test]
fn etna_header_requires_the_etna_extra_data_layout() {
    let consensus = test_consensus(etna_chain_spec());
    let mut wrong_share = etna_extra_data().to_vec();
    wrong_share[0] = 99;
    for (extra_data, reason) in [(vec![0; 7], "got 7 bytes"), (wrong_share, "got 99")] {
        let header = Header { extra_data: extra_data.into(), ..etna_header() };
        let err = consensus.validate_header(&SealedHeader::seal_slow(header)).unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
    }
}

#[test]
fn etna_header_rejects_nonzero_difficulty() {
    let header = Header { difficulty: U256::from(1_u64), ..etna_header() };
    let err = test_consensus(etna_chain_spec())
        .validate_header(&SealedHeader::seal_slow(header))
        .expect_err("an Etna header must carry zero difficulty");
    assert!(matches!(err, ConsensusError::TheMergeDifficultyIsNotZero));
}

#[test]
fn etna_rejects_a_block_that_commits_to_withdrawals() {
    let consensus = test_consensus(etna_chain_spec());
    let mut body = BlockBody { withdrawals: Some(Default::default()), ..Default::default() };
    let valid = SealedBlock::seal_slow(Block { header: etna_header(), body: body.clone() });
    consensus.validate_block_pre_execution(&valid).expect("an empty Etna body should validate");

    // A zero-amount withdrawal with a matching root changes neither Taiko execution nor the
    // body-against-header check, so only the Etna rules can reject it.
    body.withdrawals.as_mut().expect("withdrawals are present").push(Default::default());
    let header = Header {
        withdrawals_root: Some(proofs::calculate_withdrawals_root(
            body.withdrawals.as_ref().expect("withdrawals are present"),
        )),
        ..etna_header()
    };
    let mutated = SealedBlock::seal_slow(Block { header, body });
    <TaikoBeaconConsensus as Consensus<Block>>::validate_body_against_header(
        &consensus,
        mutated.body(),
        mutated.sealed_header(),
    )
    .expect("the mutated body still matches its own header");

    assert!(consensus.validate_block_pre_execution(&mutated).is_err());
}

/// Block reader that knows one block: the grandparent of the header under test.
#[derive(Debug)]
struct GrandparentReader {
    hash: B256,
    timestamp: u64,
}

impl TaikoBlockReader for GrandparentReader {
    fn block_timestamp_by_hash(&self, hash: B256) -> Option<u64> {
        (hash == self.hash).then_some(self.timestamp)
    }
}

/// The target follows the block being validated, not its parent: on the same Unzen parent, an
/// Unzen child uses 2 s and the first Etna child 4 s.
#[test]
fn base_fee_target_switches_at_the_first_etna_block() {
    let spec = TAIKO_DEVNET.clone_with_devnet_etna_timestamp(1_000).unwrap();
    let reader = GrandparentReader { hash: B256::with_last_byte(1), timestamp: 992 };
    // The parent used all 30,000,000 gas 4 s after its own parent: 2 s gives `adjusted` =
    // min(30,000,000, 28,500,000), 4 s gives 15,000,000.
    let parent = SealedHeader::seal_slow(Header {
        number: 5,
        parent_hash: reader.hash,
        timestamp: 996,
        gas_limit: 30_000_000,
        gas_used: 30_000_000,
        base_fee_per_gas: Some(100_000_000),
        ..Default::default()
    });
    let consensus = TaikoBeaconConsensus::new(Arc::new(spec), Arc::new(reader));
    for (timestamp, expected) in [(999, 101_250_000), (1_000, 112_500_000)] {
        for got in [101_250_000, 112_500_000, expected - 1, expected + 1] {
            let result =
                consensus.validate_header_against_parent(&child(&parent, timestamp, got), &parent);
            if got == expected {
                result.unwrap();
            } else {
                assert!(
                    matches!(&result, Err(ConsensusError::BaseFeeDiff(diff))
                        if diff.got == got && diff.expected == expected),
                    "{got} at {timestamp}: {result:?}"
                );
            }
        }
    }
}

#[test]
fn equal_parent_timestamp_is_rejected_from_shasta() {
    let parent = SealedHeader::seal_slow(canonical_unzen_header());
    let header = child(&parent, parent.timestamp, 1);
    assert!(matches!(
        test_consensus(devnet_chain_spec()).validate_header_against_parent(&header, &parent),
        Err(ConsensusError::TimestampIsInPast { .. })
    ));

    let mut pre_shasta = devnet_chain_spec();
    pre_shasta.inner.hardforks.insert(TaikoHardfork::Shasta, ForkCondition::Never);
    test_consensus(pre_shasta).validate_header_against_parent(&header, &parent).unwrap();
}

/// A child of `parent` at `timestamp` that carries `base_fee`.
fn child(parent: &SealedHeader<Header>, timestamp: u64, base_fee: u64) -> SealedHeader<Header> {
    SealedHeader::seal_slow(Header {
        number: parent.number + 1,
        parent_hash: parent.hash(),
        timestamp,
        base_fee_per_gas: Some(base_fee),
        ..Default::default()
    })
}
