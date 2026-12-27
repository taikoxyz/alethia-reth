//! Engine payload validator implementation for Taiko execution payloads.
use crate::engine::state_root::TaikoStateRootStrategy;
use alethia_reth_block::config::TaikoEvmConfig;
use alethia_reth_chainspec::{hardfork::TaikoHardforks, spec::TaikoChainSpec};
use alethia_reth_primitives::{
    engine::{TaikoEngineTypes, types::TaikoExecutionData},
    etna::validate_etna_root,
    payload::{
        attributes::TaikoPayloadAttributes,
        builder::{TaikoPayloadBuilderAttributes, block_metadata_timestamp_matches},
    },
    transaction::is_allowed_tx_type,
};
use alloy_consensus::{BlockHeader, EMPTY_ROOT_HASH};
use alloy_eips::eip7685::EMPTY_REQUESTS_HASH;
use alloy_primitives::B256;
use alloy_rpc_types_engine::{
    ExecutionPayloadV1, ExecutionPayloadV2, ExecutionPayloadV3, ExecutionPayloadV4, PayloadError,
};
use alloy_rpc_types_eth::Withdrawals;
use reth::primitives::RecoveredBlock;
use reth_engine_primitives::EngineApiValidator;
use reth_engine_tree::tree::{TreeConfig, payload_validator::BasicEngineValidator};
use reth_ethereum::{Block, EthPrimitives};
use reth_evm::ConfigureEngineEvm;
use reth_node_api::{
    AddOnsContext, FullNodeComponents, NewPayloadError, NodeTypes, PayloadTypes, PayloadValidator,
};
use reth_node_builder::rpc::{
    BasicEngineValidatorBuilder, EngineValidatorBuilder, PayloadValidatorBuilder,
};
use reth_payload_primitives::{
    EngineApiMessageVersion, EngineObjectValidationError, InvalidPayloadAttributesError,
    PayloadAttributes, PayloadOrAttributes, VersionSpecificValidationError,
};
use reth_primitives_traits::{Block as BlockTrait, SealedBlock};
use reth_storage_overlay::OverlayManager;
use std::sync::Arc;

/// Taiko-specific payload validation errors that do not map to an upstream Ethereum fork rule.
#[derive(Debug, thiserror::Error)]
enum TaikoPayloadValidationError {
    /// Required Etna payload data is absent or violates the Osaka body contract.
    #[error("invalid Etna payload: {0}")]
    InvalidEtnaPayload(&'static str),
    /// The payload contains blob transactions, which Taiko network never accepts.
    #[error("blob transactions are unsupported")]
    BlobTransactionsUnsupported,
    /// Unzen payloads must carry the original header difficulty through the Taiko sidecar.
    #[error("missing header difficulty for Unzen payload")]
    MissingUnzenHeaderDifficulty,
    /// Before Etna, payload construction does not consume the Amsterdam target-gas-limit
    /// attribute.
    #[error("target gas limit is unsupported before Etna")]
    TargetGasLimitUnsupported,
    /// The fork is chosen from the attributes' timestamp but the block is built at
    /// `blockMetadata.timestamp`, so the two must be equal.
    #[error("block metadata timestamp must match payload attributes timestamp")]
    BlockMetadataTimestampMismatch,
    /// Before Etna, payload conversion rebuilds Unzen headers with the zero root, so a nonzero
    /// build root would disagree with the reconstructed header commitment.
    #[error("non-zero parent beacon block roots are unsupported on Taiko")]
    NonZeroParentBeaconBlockRootUnsupported,
    /// Legacy conversion discards Osaka fields, which must carry only empty bodies and zero
    /// gas/root values to avoid executing data absent from the reconstructed header.
    #[error("nonempty or nonzero Osaka fields are unsupported before Etna")]
    LegacyOsakaFieldsUnsupported,
    /// Only Etna blocks carry an EIP-7928 block access list.
    #[error("block access lists are unsupported before Etna")]
    BlockAccessListUnsupported,
    /// Only Etna blocks carry an EIP-7843 slot number.
    #[error("slot numbers are unsupported before Etna")]
    SlotNumberUnsupported,
    /// An Etna block's slot number is its block number, so the attributes of the block built on a
    /// parent carry the parent's number plus one.
    #[error("Etna slot number must equal the block number")]
    EtnaSlotNumberMismatch,
}

/// Builder for [`TaikoEngineValidator`].
#[derive(Debug, Default, Clone)]
pub struct TaikoEngineValidatorBuilder;

impl<N> PayloadValidatorBuilder<N> for TaikoEngineValidatorBuilder
where
    N: FullNodeComponents<Evm = TaikoEvmConfig>,
    N::Types: NodeTypes<
            Primitives = EthPrimitives,
            ChainSpec = TaikoChainSpec,
            Payload = TaikoEngineTypes,
        >,
{
    /// The consensus implementation to build.
    type Validator = TaikoEngineValidator;

    /// Creates the engine validator.
    async fn build(self, ctx: &AddOnsContext<'_, N>) -> eyre::Result<Self::Validator> {
        Ok(TaikoEngineValidator::new(ctx.config.chain.clone()))
    }
}

impl<N> EngineValidatorBuilder<N> for TaikoEngineValidatorBuilder
where
    N: FullNodeComponents<Evm = TaikoEvmConfig>,
    N::Types: NodeTypes<
            Primitives = EthPrimitives,
            ChainSpec = TaikoChainSpec,
            Payload = TaikoEngineTypes,
        >,
    N::Evm: ConfigureEngineEvm<TaikoExecutionData>,
{
    /// The tree validator type that will be used by the consensus engine.
    type EngineValidator = BasicEngineValidator<N::Provider, N::Evm, TaikoEngineValidator>;

    /// Builds the tree validator for the consensus engine.
    ///
    /// Delegates to upstream's [`BasicEngineValidatorBuilder`] so the tree validator is wired
    /// exactly like reth's (invalid-block hook, overlay manager, and `--engine.txpool-prewarming`,
    /// whose transaction-pool adapter is private to `reth-node-builder`), with Taiko's payload
    /// validator plugged in through this builder's [`PayloadValidatorBuilder`] impl. The result
    /// runs [`TaikoStateRootStrategy`], which keeps pre-Unzen SELFDESTRUCT storage deletions on
    /// reth's synchronous state-root path and in pre-Unzen payload building.
    async fn build_tree_validator(
        self,
        ctx: &AddOnsContext<'_, N>,
        tree_config: TreeConfig,
        overlay_manager: OverlayManager<<N::Types as NodeTypes>::Primitives>,
    ) -> eyre::Result<Self::EngineValidator> {
        let state_root_strategy = Arc::new(TaikoStateRootStrategy::new(
            &tree_config,
            ctx.config.chain.clone(),
            ctx.node.provider().clone(),
            overlay_manager.clone(),
        ));
        let validator = BasicEngineValidatorBuilder::new(self)
            .build_tree_validator(ctx, tree_config, overlay_manager)
            .await?;
        Ok(validator.with_state_root_strategy(state_root_strategy))
    }
}

/// Validator for the Taiko engine API.
#[derive(Debug, Clone)]
pub struct TaikoEngineValidator {
    /// Chain spec used for payload and attribute validation rules.
    pub chain_spec: Arc<TaikoChainSpec>,
}

impl TaikoEngineValidator {
    /// Instantiates a new validator.
    pub const fn new(chain_spec: Arc<TaikoChainSpec>) -> Self {
        Self { chain_spec }
    }

    /// Checks Etna body and sidecar invariants, for Engine RPC and direct tree submissions alike.
    fn validate_etna_payload(&self, payload: &TaikoExecutionData) -> Result<(), NewPayloadError> {
        let invalid = |reason| {
            NewPayloadError::other(TaikoPayloadValidationError::InvalidEtnaPayload(reason))
        };
        let sidecar = &payload.taiko_sidecar;
        if sidecar.block_access_list.is_none() {
            return Err(invalid("missing block access list"));
        }
        if sidecar.slot_number.is_none() {
            return Err(invalid("missing slot number"));
        }
        let osaka = sidecar.osaka.as_ref().ok_or_else(|| invalid("missing Osaka fields"))?;
        validate_etna_root(
            true,
            payload.execution_payload.block_number,
            Some(osaka.parent_beacon_block_root),
        )
        .map_err(NewPayloadError::other)?;
        let transactions = payload
            .execution_payload
            .transactions
            .as_ref()
            .ok_or_else(|| invalid("missing complete transaction array"))?;
        if !osaka.withdrawals.is_empty() {
            return Err(invalid("withdrawals must be empty"));
        }
        if osaka.blob_gas_used != 0 || osaka.excess_blob_gas != 0 {
            return Err(invalid("blob gas must be zero"));
        }
        if !osaka.expected_blob_versioned_hashes.is_empty() {
            return Err(invalid("blob versioned hashes must be empty"));
        }
        if !osaka.execution_requests.is_empty() {
            return Err(invalid("execution requests must be empty"));
        }
        if sidecar.tx_hash != alloy_consensus::proofs::ordered_trie_root_encoded(transactions) ||
            sidecar.withdrawals_hash !=
                Some(alloy_consensus::proofs::calculate_withdrawals_root(&osaka.withdrawals))
        {
            return Err(invalid("legacy root overrides must match the actual body"));
        }
        Ok(())
    }
}

impl<Types> PayloadValidator<Types> for TaikoEngineValidator
where
    Types: PayloadTypes<ExecutionData = TaikoExecutionData>,
{
    /// The block type used by the engine.
    type Block = Block;

    /// Converts the given payload into a sealed block without recovering signatures.
    ///
    /// Direct tree imports bypass version checks. Verify the sidecar here too, and reject
    /// invalid header commitments before accepting a block through either path.
    fn convert_payload_to_block(
        &self,
        payload: Types::ExecutionData,
    ) -> Result<Arc<SealedBlock<Self::Block>>, NewPayloadError> {
        let is_etna_active = self.chain_spec.is_etna_active(payload.execution_payload.timestamp);
        if is_etna_active {
            self.validate_etna_payload(&payload)?;
        } else if payload.taiko_sidecar.block_access_list.is_some() {
            return Err(NewPayloadError::other(
                TaikoPayloadValidationError::BlockAccessListUnsupported,
            ));
        } else if payload.taiko_sidecar.slot_number.is_some() {
            return Err(NewPayloadError::other(TaikoPayloadValidationError::SlotNumberUnsupported));
        } else if payload.taiko_sidecar.osaka.as_ref().is_some_and(|osaka| {
            !osaka.parent_beacon_block_root.is_zero() ||
                !osaka.withdrawals.is_empty() ||
                osaka.blob_gas_used != 0 ||
                osaka.excess_blob_gas != 0 ||
                !osaka.expected_blob_versioned_hashes.is_empty() ||
                !osaka.execution_requests.is_empty()
        }) {
            // A conversion error keeps the block out of the invalid-header cache. reth may execute
            // concurrently, so the execution context ignores legacy sidecar roots as well.
            return Err(NewPayloadError::other(
                TaikoPayloadValidationError::LegacyOsakaFieldsUnsupported,
            ));
        }
        let TaikoExecutionData { execution_payload, taiko_sidecar } = payload;

        let expected_hash = execution_payload.block_hash;
        let is_unzen_active = self.chain_spec.is_unzen_active(execution_payload.timestamp);

        if self.chain_spec.commits_zk_gas_to_difficulty(execution_payload.timestamp) &&
            taiko_sidecar.header_difficulty.is_none()
        {
            return Err(NewPayloadError::other(
                TaikoPayloadValidationError::MissingUnzenHeaderDifficulty,
            ));
        }

        let block = if is_etna_active {
            // Validation above requires these sidecar fields; reconstruct roots from the actual
            // body and the access-list hash from the access list.
            let missing = |reason| {
                NewPayloadError::other(TaikoPayloadValidationError::InvalidEtnaPayload(reason))
            };
            let osaka = taiko_sidecar.osaka.ok_or_else(|| missing("missing Osaka fields"))?;
            let block_access_list = taiko_sidecar
                .block_access_list
                .ok_or_else(|| missing("missing block access list"))?;
            let slot_number =
                taiko_sidecar.slot_number.ok_or_else(|| missing("missing slot number"))?;
            if slot_number != execution_payload.block_number {
                return Err(NewPayloadError::other(
                    TaikoPayloadValidationError::EtnaSlotNumberMismatch,
                ));
            }
            let v4 = ExecutionPayloadV4 {
                payload_inner: ExecutionPayloadV3 {
                    payload_inner: ExecutionPayloadV2 {
                        payload_inner: execution_payload.into(),
                        withdrawals: osaka.withdrawals,
                    },
                    blob_gas_used: osaka.blob_gas_used,
                    excess_blob_gas: osaka.excess_blob_gas,
                },
                block_access_list,
                slot_number,
            };
            let mut block = v4.try_into_block()?;
            block.header.parent_beacon_block_root = Some(osaka.parent_beacon_block_root);
            block.header.requests_hash = Some(EMPTY_REQUESTS_HASH);
            if block.body.transactions.iter().any(|tx| !is_allowed_tx_type(tx)) {
                return Err(NewPayloadError::other(
                    TaikoPayloadValidationError::BlobTransactionsUnsupported,
                ));
            }
            block
        } else {
            // First parse the block.
            let mut block = Into::<ExecutionPayloadV1>::into(execution_payload).try_into_block()?;
            if let Some(header_difficulty) = taiko_sidecar.header_difficulty {
                block.header.difficulty = header_difficulty;
            }
            block.header.parent_beacon_block_root = is_unzen_active.then_some(B256::ZERO);
            block.header.blob_gas_used = is_unzen_active.then_some(0);
            block.header.excess_blob_gas = is_unzen_active.then_some(0);
            block.header.requests_hash = is_unzen_active.then_some(EMPTY_REQUESTS_HASH);
            if !taiko_sidecar.tx_hash.is_zero() {
                block.header.transactions_root = taiko_sidecar.tx_hash;
            }
            if let Some(withdrawals_hash) = taiko_sidecar.withdrawals_hash {
                if !withdrawals_hash.is_zero() {
                    block.header.withdrawals_root = taiko_sidecar.withdrawals_hash;
                } else {
                    block.header.withdrawals_root = Some(EMPTY_ROOT_HASH);
                }
                block.body.withdrawals = Some(Withdrawals::default());
            }
            block
        };
        let sealed_block = block.seal_slow();

        // Ensure the hash included in the payload matches the block hash
        if expected_hash != sealed_block.hash() {
            return Err(NewPayloadError::Eth(PayloadError::BlockHash {
                execution: sealed_block.hash(),
                consensus: expected_hash,
            }));
        }

        Ok(Arc::new(sealed_block))
    }

    /// Ensures that the given payload does not violate any consensus rules that concern the block's
    /// layout.
    ///
    /// This function must convert the payload into the executable block and pre-validate its
    /// fields.
    fn ensure_well_formed_payload(
        &self,
        payload: Types::ExecutionData,
    ) -> Result<RecoveredBlock<Self::Block>, NewPayloadError> {
        let sealed_block =
            <Self as PayloadValidator<Types>>::convert_payload_to_block(self, payload)?;

        if sealed_block.body().transactions().into_iter().any(|tx| !is_allowed_tx_type(tx)) {
            return Err(NewPayloadError::other(
                TaikoPayloadValidationError::BlobTransactionsUnsupported,
            ));
        }

        Arc::unwrap_or_clone(sealed_block)
            .try_recover()
            .map_err(|e| NewPayloadError::Other(e.into()))
    }

    /// Validates the payload attributes with respect to the parent header. An Etna build's slot
    /// number is the parent's number plus one; only Etna builds carry one.
    fn validate_payload_attributes_against_header(
        &self,
        attr: &Types::PayloadAttributes,
        header: &<Self::Block as BlockTrait>::Header,
    ) -> Result<(), InvalidPayloadAttributesError> {
        // We allow the payload attributes to have a timestamp that is equal to the parent header's
        // timestamp in Taiko network.
        if attr.timestamp() < header.timestamp() {
            return Err(InvalidPayloadAttributesError::InvalidTimestamp);
        }
        let is_etna_active = self.chain_spec.is_etna_active(attr.timestamp());
        let expected_slot = if is_etna_active { header.number().checked_add(1) } else { None };
        if attr.slot_number() != expected_slot {
            let error = if is_etna_active {
                TaikoPayloadValidationError::EtnaSlotNumberMismatch
            } else {
                TaikoPayloadValidationError::SlotNumberUnsupported
            };
            return Err(InvalidPayloadAttributesError::InvalidParams(Box::new(error)));
        }
        Ok(())
    }
}

// EngineApiValidator implementation for TaikoEngineValidator
impl<Types> EngineApiValidator<Types> for TaikoEngineValidator
where
    Types: PayloadTypes<PayloadAttributes = TaikoPayloadAttributes, ExecutionData = TaikoExecutionData>,
{
    /// Validates the presence or exclusion of fork-specific fields based on the payload attributes
    /// and the message version.
    ///
    /// V2 serves every fork before Etna, Unzen included. Etna is served only by the Amsterdam
    /// method of each kind: `forkchoiceUpdatedV4` attributes and `newPayloadV5` payloads. Any
    /// other pairing answers `-38005`. The Amsterdam field rules are keyed on Etna rather than on
    /// the chain spec's Amsterdam activation.
    fn validate_version_specific_fields(
        &self,
        version: EngineApiMessageVersion,
        payload_or_attrs: PayloadOrAttributes<'_, Types::ExecutionData, Types::PayloadAttributes>,
    ) -> Result<(), EngineObjectValidationError> {
        let validation_kind = payload_or_attrs.message_validation_kind();
        let check_metadata_timestamp = || match &payload_or_attrs {
            PayloadOrAttributes::PayloadAttributes(attributes)
                if !block_metadata_timestamp_matches(attributes) =>
            {
                Err(EngineObjectValidationError::InvalidParams(Box::new(
                    TaikoPayloadValidationError::BlockMetadataTimestampMismatch,
                )))
            }
            _ => Ok(()),
        };

        if !self.chain_spec.is_etna_active(payload_or_attrs.timestamp()) {
            if version != EngineApiMessageVersion::V2 {
                return Err(EngineObjectValidationError::UnsupportedFork);
            }
            if payload_or_attrs.block_access_list().is_some() {
                return Err(validation_kind
                    .to_error(VersionSpecificValidationError::BlockAccessListNotSupported));
            }
            if payload_or_attrs.slot_number().is_some() {
                return Err(validation_kind
                    .to_error(VersionSpecificValidationError::SlotNumberNotSupported));
            }
            if payload_or_attrs.target_gas_limit().is_some() {
                return Err(EngineObjectValidationError::InvalidParams(Box::new(
                    TaikoPayloadValidationError::TargetGasLimitUnsupported,
                )));
            }
            check_metadata_timestamp()?;
            // Zero (the network invariant) and absent roots are equivalent downstream; only a
            // non-zero root would be silently committed into an unimportable block, so it fails
            // closed here before a payload job can start.
            if payload_or_attrs.parent_beacon_block_root().is_some_and(|root| !root.is_zero()) {
                return Err(EngineObjectValidationError::InvalidParams(Box::new(
                    TaikoPayloadValidationError::NonZeroParentBeaconBlockRootUnsupported,
                )));
            }
            return Ok(());
        }

        let etna_version = match payload_or_attrs {
            PayloadOrAttributes::ExecutionPayload(_) => EngineApiMessageVersion::V5,
            PayloadOrAttributes::PayloadAttributes(_) => EngineApiMessageVersion::V4,
        };
        if version != etna_version {
            return Err(EngineObjectValidationError::UnsupportedFork);
        }
        let missing = [
            (
                payload_or_attrs.withdrawals().is_none(),
                VersionSpecificValidationError::NoWithdrawalsPostShanghai,
            ),
            (
                payload_or_attrs.parent_beacon_block_root().is_none(),
                VersionSpecificValidationError::NoParentBeaconBlockRootPostCancun,
            ),
            (
                payload_or_attrs.slot_number().is_none(),
                VersionSpecificValidationError::NoSlotNumberPostAmsterdam,
            ),
            (
                matches!(payload_or_attrs, PayloadOrAttributes::ExecutionPayload(_)) &&
                    payload_or_attrs.block_access_list().is_none(),
                VersionSpecificValidationError::NoBlockAccessListPostAmsterdam,
            ),
        ];
        if let Some((_, error)) = missing.into_iter().find(|(is_missing, _)| *is_missing) {
            return Err(validation_kind.to_error(error));
        }
        check_metadata_timestamp()?;
        match payload_or_attrs {
            PayloadOrAttributes::ExecutionPayload(payload) => self
                .validate_etna_payload(payload)
                .map_err(|err| EngineObjectValidationError::InvalidParams(Box::new(err))),
            PayloadOrAttributes::PayloadAttributes(attributes) => {
                TaikoPayloadBuilderAttributes::try_new_for_fork(
                    B256::ZERO,
                    attributes.clone(),
                    true,
                )
                .map(drop)
                .map_err(|err| EngineObjectValidationError::InvalidParams(Box::new(err)))
            }
        }
    }

    /// Ensures that the payload attributes are valid for the given [`EngineApiMessageVersion`].
    fn ensure_well_formed_attributes(
        &self,
        version: EngineApiMessageVersion,
        attributes: &Types::PayloadAttributes,
    ) -> Result<(), EngineObjectValidationError> {
        <Self as EngineApiValidator<Types>>::validate_version_specific_fields(
            self,
            version,
            PayloadOrAttributes::from_attributes(attributes),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alethia_reth_chainspec::{TAIKO_DEVNET, hardfork::TaikoHardfork};
    use alethia_reth_primitives::{
        engine::{
            TaikoEngineTypes,
            types::{TaikoExecutionData, TaikoExecutionDataSidecar},
        },
        payload::attributes::{RpcL1Origin, TaikoBlockMetadata, TaikoPayloadAttributes},
    };
    use alloy_consensus::{BlockBody, Header, constants::EMPTY_WITHDRAWALS};
    use alloy_eips::merge::BEACON_NONCE;
    use alloy_hardforks::ForkCondition;
    use alloy_primitives::{Address, B256, Bytes, U256};
    use alloy_rpc_types_engine::{ExecutionPayloadV1, PayloadAttributes as EthPayloadAttributes};
    use alloy_rpc_types_eth::Withdrawals;
    use reth_primitives_traits::BlockBody as _;

    fn etna_validator() -> TaikoEngineValidator {
        let mut spec = unzen_chain_spec();
        spec.inner.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(100));
        TaikoEngineValidator::new(Arc::new(spec))
    }

    /// RLP of an empty EIP-7928 block access list.
    const EMPTY_BAL: Bytes = Bytes::from_static(&[0xc0]);

    fn etna_data() -> TaikoExecutionData {
        let old = sample_unzen_execution_data(U256::ZERO, Some(U256::ZERO), Some(B256::ZERO));
        let mut block = convert_payload(old).unwrap().into_block();
        block.header.timestamp = 100;
        block.header.parent_beacon_block_root = Some(B256::with_last_byte(42));
        block.header.extra_data = Bytes::from(vec![
            100, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ]);
        block.header.block_access_list_hash = Some(alloy_primitives::keccak256(&EMPTY_BAL));
        block.header.slot_number = Some(block.header.number);
        TaikoEngineTypes::block_to_payload(block.seal_slow(), Some(EMPTY_BAL))
    }

    fn convert_etna(payload: TaikoExecutionData) -> Result<SealedBlock<Block>, NewPayloadError> {
        <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(
            &etna_validator(),
            payload,
        )
        .map(Arc::unwrap_or_clone)
    }

    fn version_etna(payload: &TaikoExecutionData) -> Result<(), EngineObjectValidationError> {
        validate_payload_version(EngineApiMessageVersion::V5, payload)
    }

    fn validate_payload_version(
        version: EngineApiMessageVersion,
        payload: &TaikoExecutionData,
    ) -> Result<(), EngineObjectValidationError> {
        <TaikoEngineValidator as EngineApiValidator<TaikoEngineTypes>>::validate_version_specific_fields(&etna_validator(), version, PayloadOrAttributes::from_execution_payload(payload))
    }

    fn validate_attributes_version(
        version: EngineApiMessageVersion,
        attributes: &TaikoPayloadAttributes,
    ) -> Result<(), EngineObjectValidationError> {
        <TaikoEngineValidator as EngineApiValidator<TaikoEngineTypes>>::validate_version_specific_fields(&etna_validator(), version, PayloadOrAttributes::from_attributes(attributes))
    }

    fn etna_attributes() -> TaikoPayloadAttributes {
        let mut attributes = sample_payload_attributes();
        attributes.payload_attributes.timestamp = 100;
        attributes.block_metadata.timestamp = U256::from(100);
        attributes.payload_attributes.parent_beacon_block_root = Some(B256::with_last_byte(42));
        attributes.payload_attributes.slot_number = Some(2);
        attributes.payload_attributes.target_gas_limit = Some(30_000_000);
        attributes.block_metadata.extra_data = etna_data().execution_payload.extra_data;
        attributes
    }

    #[test]
    fn etna_payloads_take_new_payload_v5_only() {
        use EngineApiMessageVersion::{V2, V3, V4, V5, V6};
        let data = etna_data();
        version_etna(&data).expect("newPayloadV5 serves an Etna payload");
        assert_eq!(convert_etna(data.clone()).unwrap().hash(), data.execution_payload.block_hash);
        for version in [V2, V3, V4, V6] {
            assert!(
                matches!(
                    validate_payload_version(version, &data),
                    Err(EngineObjectValidationError::UnsupportedFork)
                ),
                "{version:?} must not serve an Etna payload"
            );
        }
        // A pre-Etna payload stays on V2.
        let mut legacy = data;
        legacy.execution_payload.timestamp = 99;
        assert!(matches!(
            validate_payload_version(V5, &legacy),
            Err(EngineObjectValidationError::UnsupportedFork)
        ));
    }

    #[test]
    fn etna_attributes_take_forkchoice_updated_v4_only() {
        use EngineApiMessageVersion::{V2, V3, V4, V5, V6};
        validate_attributes_version(V4, &etna_attributes())
            .expect("forkchoiceUpdatedV4 serves Etna attributes");
        for version in [V2, V3, V5, V6] {
            assert!(
                matches!(
                    validate_attributes_version(version, &etna_attributes()),
                    Err(EngineObjectValidationError::UnsupportedFork)
                ),
                "{version:?} must not serve Etna attributes"
            );
        }
        let mut legacy = sample_payload_attributes();
        legacy.payload_attributes.timestamp = 99;
        legacy.block_metadata.timestamp = U256::from(99);
        assert!(matches!(
            validate_attributes_version(V4, &legacy),
            Err(EngineObjectValidationError::UnsupportedFork)
        ));

        // A missing slot fails the attribute structure (-38003); a missing or different target gas
        // limit breaks Taiko's rule (-32602).
        let mut attributes = etna_attributes();
        attributes.payload_attributes.slot_number = None;
        assert!(matches!(
            validate_attributes_version(V4, &attributes),
            Err(EngineObjectValidationError::PayloadAttributes(
                VersionSpecificValidationError::NoSlotNumberPostAmsterdam
            ))
        ));
        for target_gas_limit in [None, Some(29_999_999)] {
            let mut attributes = etna_attributes();
            attributes.payload_attributes.target_gas_limit = target_gas_limit;
            let error = validate_attributes_version(V4, &attributes).unwrap_err();
            assert!(error.to_string().contains("target_gas_limit"), "{error}");
        }
    }

    #[test]
    fn etna_slot_number_is_the_parents_number_plus_one() {
        let validator = etna_validator();
        let validate = |attributes: &TaikoPayloadAttributes, parent_number| {
            let header = Header { number: parent_number, timestamp: 99, ..Default::default() };
            <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::validate_payload_attributes_against_header(&validator, attributes, &header)
        };
        validate(&etna_attributes(), 1).expect("slot 2 builds on block 1");
        for parent_number in [0, 2, u64::MAX] {
            assert!(validate(&etna_attributes(), parent_number).is_err(), "parent {parent_number}");
        }
        let mut attributes = etna_attributes();
        attributes.payload_attributes.slot_number = None;
        assert!(validate(&attributes, 1).is_err());
        // Before Etna no slot is accepted.
        let mut legacy = sample_payload_attributes();
        legacy.payload_attributes.timestamp = 99;
        validate(&legacy, 1).expect("a pre-Etna build carries no slot");
        legacy.payload_attributes.slot_number = Some(2);
        assert!(validate(&legacy, 1).is_err());
    }

    #[test]
    fn legacy_osaka_sidecars_preserve_honest_blocks_and_reject_discarded_data() {
        let mut spec = unzen_chain_spec();
        spec.inner.hardforks.insert(TaikoHardfork::Unzen, ForkCondition::Timestamp(50));
        spec.inner.hardforks.insert(TaikoHardfork::Etna, ForkCondition::Timestamp(100));
        let validator = TaikoEngineValidator::new(Arc::new(spec));
        for timestamp in [49, 99] {
            let mut block = convert_payload(sample_unzen_execution_data(
                U256::ZERO,
                Some(U256::ZERO),
                Some(B256::ZERO),
            ))
            .unwrap()
            .into_block();
            block.header.timestamp = timestamp;
            if timestamp == 49 {
                block.header.parent_beacon_block_root = None;
                block.header.blob_gas_used = None;
                block.header.excess_blob_gas = None;
                block.header.requests_hash = None;
            }
            let block = block.seal_slow();
            let data = TaikoEngineTypes::block_to_payload(block.clone(), None);
            // A pre-Unzen block has an Osaka sidecar solely to preserve withdrawals.
            assert!(data.taiko_sidecar.osaka.is_some());
            let convert = |data| {
                <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(
                    &validator, data,
                )
            };
            assert_eq!(*convert(data.clone()).unwrap(), block);
            let mut absent = data.clone();
            absent.taiko_sidecar.osaka = None;
            assert_eq!(*convert(absent).unwrap(), block);
            for case in 0..6 {
                let mut invalid = data.clone();
                let osaka = invalid.taiko_sidecar.osaka.as_mut().unwrap();
                match case {
                    0 => osaka.parent_beacon_block_root = B256::with_last_byte(7),
                    1 => osaka.withdrawals.push(Default::default()),
                    2 => osaka.blob_gas_used = 1,
                    3 => osaka.excess_blob_gas = 1,
                    4 => osaka.expected_blob_versioned_hashes.push(B256::with_last_byte(1)),
                    _ => osaka.execution_requests.push(Bytes::from_static(&[0, 1])),
                }
                assert!(convert(invalid).is_err(), "timestamp {timestamp}, case {case}");
            }
        }
    }

    #[test]
    fn etna_invalid_sidecar_mutations_fail_rpc_and_direct_tree_validation() {
        for case in 0..11 {
            let mut data = etna_data();
            match case {
                0 => data.taiko_sidecar.osaka = None,
                1 => {
                    data.taiko_sidecar.osaka.as_mut().unwrap().parent_beacon_block_root = B256::ZERO
                }
                2 => data.execution_payload.transactions = None,
                3 => {
                    data.taiko_sidecar.osaka.as_mut().unwrap().withdrawals.push(Default::default())
                }
                4 => data.taiko_sidecar.osaka.as_mut().unwrap().blob_gas_used = 1,
                5 => data.taiko_sidecar.osaka.as_mut().unwrap().excess_blob_gas = 1,
                6 => data
                    .taiko_sidecar
                    .osaka
                    .as_mut()
                    .unwrap()
                    .expected_blob_versioned_hashes
                    .push(B256::with_last_byte(1)),
                7 => data
                    .taiko_sidecar
                    .osaka
                    .as_mut()
                    .unwrap()
                    .execution_requests
                    .push(Bytes::from_static(&[1])),
                8 => data.taiko_sidecar.tx_hash = B256::with_last_byte(1),
                9 => data.taiko_sidecar.block_access_list = None,
                _ => data.taiko_sidecar.slot_number = None,
            }
            assert!(version_etna(&data).is_err(), "RPC accepted case {case}");
            assert!(convert_etna(data).is_err(), "direct tree accepted case {case}");
        }
        let mut data = etna_data();
        data.taiko_sidecar.withdrawals_hash = Some(B256::with_last_byte(1));
        assert!(version_etna(&data).is_err());
        assert!(convert_etna(data).is_err());
    }

    #[test]
    fn etna_original_hash_is_checked_after_restoring_the_root() {
        let mut data = etna_data();
        data.execution_payload.block_hash = B256::with_last_byte(1);
        assert!(convert_etna(data).unwrap_err().is_block_hash_mismatch());
        // The header commits to the access list's hash, so other bytes fail the hash check.
        let mut data = etna_data();
        data.taiko_sidecar.block_access_list = Some(Bytes::from_static(&[0xc1, 0xc0]));
        version_etna(&data).expect("the header hash, not the RPC layer, checks the content");
        assert!(convert_etna(data).unwrap_err().is_block_hash_mismatch());
        // The block is rebuilt with zero difficulty, whatever the sidecar declares, so a hash
        // committing to another difficulty fails.
        let mut block = convert_etna(etna_data()).unwrap().into_block();
        block.header.difficulty = U256::from(92);
        let data = TaikoEngineTypes::block_to_payload(block.seal_slow(), Some(EMPTY_BAL));
        assert_eq!(data.taiko_sidecar.header_difficulty, Some(U256::from(92)));
        assert!(convert_etna(data).unwrap_err().is_block_hash_mismatch());
    }

    #[test]
    fn etna_blob_transaction_rejected_without_versioned_hash_side_parameters() {
        use alloy_eips::eip2718::Encodable2718;
        let tx = reth_ethereum::TransactionSigned::new_unhashed(
            alloy_consensus::TxEip4844::default().into(),
            alloy_primitives::Signature::new(U256::from(1), U256::from(2), false),
        );
        let mut block = convert_etna(etna_data()).unwrap().into_block();
        block.body.transactions.push(tx.clone());
        block.header.transactions_root =
            alloy_consensus::proofs::calculate_transaction_root(&block.body.transactions);
        let mut data = TaikoEngineTypes::block_to_payload(block.seal_slow(), Some(EMPTY_BAL));
        data.execution_payload.transactions = Some(vec![tx.encoded_2718().into()]);
        data.taiko_sidecar.osaka.as_mut().unwrap().expected_blob_versioned_hashes.clear();
        assert!(convert_etna(data).unwrap_err().to_string().contains("blob transactions"));
    }

    #[test]
    fn formats_blob_transactions_unsupported_error() {
        assert_eq!(
            TaikoPayloadValidationError::BlobTransactionsUnsupported.to_string(),
            "blob transactions are unsupported"
        );
    }

    #[test]
    fn rejects_unzen_payload_without_header_difficulty() {
        let validator = TaikoEngineValidator::new(Arc::new(unzen_chain_spec()));
        let payload = sample_unzen_execution_data(U256::from(7_u64), None, None);

        let err =
            <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(
                &validator, payload,
            )
            .expect_err("Unzen payloads must supply header difficulty explicitly");

        assert_eq!(err.to_string(), "missing header difficulty for Unzen payload");
    }

    #[test]
    fn accepts_unzen_payload_when_sidecar_supplies_header_difficulty() {
        let validator = TaikoEngineValidator::new(Arc::new(unzen_chain_spec()));
        let payload = sample_unzen_execution_data(
            U256::from(7_u64),
            Some(U256::from(7_u64)),
            Some(B256::ZERO),
        );

        let sealed =
            <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(
                &validator,
                payload.clone(),
            )
            .expect("explicit header difficulty should restore the original hash");

        assert_eq!(sealed.hash(), payload.execution_payload.block_hash);
        assert_eq!(sealed.header().difficulty, U256::from(7_u64));
    }

    #[test]
    fn accepts_unzen_payload_when_validator_infers_parent_beacon_block_root() {
        let validator = TaikoEngineValidator::new(Arc::new(unzen_chain_spec()));
        let payload = sample_unzen_execution_data(
            U256::from(7_u64),
            Some(U256::from(7_u64)),
            Some(B256::ZERO),
        );

        let sealed =
            <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(
                &validator,
                payload.clone(),
            )
            .expect("validator should infer parent beacon block root from Unzen activation");

        assert_eq!(sealed.hash(), payload.execution_payload.block_hash);
        assert_eq!(sealed.header().parent_beacon_block_root, Some(B256::ZERO));
        assert_eq!(sealed.header().blob_gas_used, Some(0));
        assert_eq!(sealed.header().excess_blob_gas, Some(0));
        assert_eq!(sealed.header().requests_hash, Some(EMPTY_REQUESTS_HASH));
    }

    #[test]
    fn rejects_non_zero_parent_beacon_block_root_in_payload_attributes() {
        let mut attributes = sample_payload_attributes();
        attributes.payload_attributes.parent_beacon_block_root = Some(B256::repeat_byte(0x33));

        let error = validate_payload_attributes(&attributes)
            .expect_err("a non-zero beacon root cannot round-trip and must fail closed");
        assert!(error.to_string().contains("non-zero parent beacon block roots"));

        // The zero root is the network invariant and must stay valid — the shared fixture
        // already carries `Some(B256::ZERO)`.
        validate_payload_attributes(&sample_payload_attributes())
            .expect("the zero beacon root must remain accepted");
    }

    #[test]
    fn rejects_slot_number_in_payload_attributes_json() {
        let attributes =
            payload_attributes_with_extra_field("slotNumber", serde_json::json!("0x1"));

        let error = validate_payload_attributes(&attributes)
            .expect_err("Taiko payload attributes must reject slotNumber");

        assert_eq!(
            error.to_string(),
            "Payload attributes validation error: slot number not supported in this engine API version"
        );
    }

    #[test]
    fn rejects_target_gas_limit_in_payload_attributes_json() {
        let attributes =
            payload_attributes_with_extra_field("targetGasLimit", serde_json::json!("0x1c9c380"));

        let error = validate_payload_attributes(&attributes)
            .expect_err("Taiko payload attributes must reject targetGasLimit");

        assert_eq!(
            error.to_string(),
            "Invalid params: target gas limit is unsupported before Etna"
        );
    }

    #[test]
    fn rejects_block_access_list_supplied_through_block_to_payload() {
        // reth's `reth_newPayload` BlockRlp arm (mounted unconditionally on the auth server)
        // and the debug consensus clients convert caller input through
        // `PayloadTypes::block_to_payload`, so the sidecar sentinel must carry the caller's
        // block access list into validation instead of silently dropping it.
        let bal = Bytes::from_static(&[0xc0]);
        // An Unzen block carries withdrawals and a zero root, so its BAL-free payload is a valid
        // `newPayloadV2` input.
        let block = convert_payload(sample_unzen_execution_data(
            U256::ZERO,
            Some(U256::ZERO),
            Some(B256::ZERO),
        ))
        .unwrap()
        .into_block();

        let payload = TaikoEngineTypes::block_to_payload(
            SealedBlock::new_unhashed(block.clone()),
            Some(bal.clone()),
        );
        assert_eq!(
            payload.taiko_sidecar.block_access_list,
            Some(bal),
            "block_to_payload must preserve a caller-supplied block access list"
        );

        // The engine-API layer rejects it on the `engine_newPayloadV2` route.
        let error = validate_execution_payload(&payload)
            .expect_err("a caller-supplied block access list must fail closed");
        assert_eq!(
            error.to_string(),
            "Payload validation error: block access list not supported in this engine API version"
        );

        // The engine-tree conversion — the route `reth_newPayload` reaches without the
        // engine-API layer — must fail closed as well.
        let error = convert_payload(payload)
            .expect_err("the engine-tree conversion route must also reject the BAL");
        assert_eq!(error.to_string(), "block access lists are unsupported before Etna");

        let bal_free = TaikoEngineTypes::block_to_payload(SealedBlock::new_unhashed(block), None);
        validate_execution_payload(&bal_free)
            .expect("conversions without a block access list must remain valid");
    }

    #[test]
    fn rejects_inbound_sentinels_on_the_engine_tree_route() {
        // reth's `reth_newPayload` ExecutionData arm accepts a caller-supplied sidecar and
        // bypasses `validate_version_specific_fields` entirely, so the sentinels must be
        // rejected by the conversion itself.
        let with_bal =
            execution_data_with_extra_field("blockAccessList", serde_json::json!("0xc0"));
        let error = convert_payload(with_bal)
            .expect_err("a payload-borne block access list must fail closed at conversion");
        assert_eq!(error.to_string(), "block access lists are unsupported before Etna");

        let with_slot = execution_data_with_extra_field("slotNumber", serde_json::json!("0x1"));
        let error = convert_payload(with_slot)
            .expect_err("a payload-borne slot number must fail closed at conversion");
        assert_eq!(error.to_string(), "slot numbers are unsupported before Etna");
    }

    fn convert_payload(payload: TaikoExecutionData) -> Result<SealedBlock<Block>, NewPayloadError> {
        <TaikoEngineValidator as PayloadValidator<TaikoEngineTypes>>::convert_payload_to_block(
            &TaikoEngineValidator::new(Arc::new(unzen_chain_spec())),
            payload,
        )
        .map(Arc::unwrap_or_clone)
    }

    fn validate_payload_attributes(
        attributes: &TaikoPayloadAttributes,
    ) -> Result<(), EngineObjectValidationError> {
        <TaikoEngineValidator as EngineApiValidator<TaikoEngineTypes>>::
            validate_version_specific_fields(
                &TaikoEngineValidator::new(Arc::new(unzen_chain_spec())),
                EngineApiMessageVersion::V2,
                PayloadOrAttributes::from_attributes(attributes),
            )
    }

    fn validate_execution_payload(
        payload: &TaikoExecutionData,
    ) -> Result<(), EngineObjectValidationError> {
        <TaikoEngineValidator as EngineApiValidator<TaikoEngineTypes>>::
            validate_version_specific_fields(
                &TaikoEngineValidator::new(Arc::new(unzen_chain_spec())),
                EngineApiMessageVersion::V2,
                PayloadOrAttributes::from_execution_payload(payload),
            )
    }

    fn payload_attributes_with_extra_field(
        field: &str,
        value: serde_json::Value,
    ) -> TaikoPayloadAttributes {
        let mut json = serde_json::to_value(sample_payload_attributes())
            .expect("sample payload attributes must serialize");
        json.as_object_mut()
            .expect("payload attributes must serialize as an object")
            .insert(field.to_owned(), value);
        serde_json::from_value(json).expect("payload attributes with fork field must deserialize")
    }

    fn execution_data_with_extra_field(
        field: &str,
        value: serde_json::Value,
    ) -> TaikoExecutionData {
        let mut json = serde_json::to_value(sample_unzen_execution_data(
            U256::from(7_u64),
            Some(U256::from(7_u64)),
            Some(B256::ZERO),
        ))
        .expect("sample execution data must serialize");
        json.as_object_mut()
            .expect("execution data must serialize as an object")
            .insert(field.to_owned(), value);
        serde_json::from_value(json).expect("execution data with fork field must deserialize")
    }

    fn sample_payload_attributes() -> TaikoPayloadAttributes {
        TaikoPayloadAttributes {
            payload_attributes: EthPayloadAttributes {
                timestamp: 1,
                prev_randao: B256::with_last_byte(0x11),
                suggested_fee_recipient: Address::with_last_byte(0x22),
                withdrawals: Some(Vec::new()),
                parent_beacon_block_root: Some(B256::ZERO),
                slot_number: None,
                target_gas_limit: None,
            },
            base_fee_per_gas: U256::from(1_u64),
            block_metadata: TaikoBlockMetadata {
                beneficiary: Address::with_last_byte(0x33),
                gas_limit: 30_000_000,
                timestamp: U256::from(1_u64),
                mix_hash: B256::with_last_byte(0x44),
                tx_list: None,
                extra_data: Bytes::new(),
            },
            l1_origin: RpcL1Origin {
                block_id: U256::ZERO,
                l2_block_hash: B256::ZERO,
                l1_block_height: None,
                l1_block_hash: None,
                build_payload_args_id: [0; 8],
                is_forced_inclusion: false,
                signature: [0; 65],
            },
            anchor_transaction: None,
        }
    }

    fn unzen_chain_spec() -> TaikoChainSpec {
        let mut chain_spec = (*TAIKO_DEVNET).as_ref().clone();
        chain_spec.inner.hardforks.insert(TaikoHardfork::Unzen, ForkCondition::Timestamp(0));
        chain_spec
    }

    fn sample_unzen_execution_data(
        difficulty: U256,
        header_difficulty: Option<U256>,
        parent_beacon_block_root: Option<B256>,
    ) -> TaikoExecutionData {
        let block = reth_ethereum::Block {
            header: Header {
                parent_hash: B256::with_last_byte(0x11),
                beneficiary: Address::with_last_byte(0x22),
                state_root: B256::with_last_byte(0x33),
                transactions_root: alloy_consensus::proofs::calculate_transaction_root(&Vec::<
                    reth_ethereum::TransactionSigned,
                >::new(
                )),
                receipts_root: B256::with_last_byte(0x44),
                withdrawals_root: Some(EMPTY_WITHDRAWALS),
                logs_bloom: Default::default(),
                number: 1,
                gas_limit: 30_000_000,
                gas_used: 0,
                timestamp: 1,
                mix_hash: B256::with_last_byte(0x55),
                nonce: BEACON_NONCE.into(),
                base_fee_per_gas: Some(1),
                extra_data: Bytes::default(),
                difficulty,
                parent_beacon_block_root,
                blob_gas_used: Some(0),
                excess_blob_gas: Some(0),
                requests_hash: Some(EMPTY_REQUESTS_HASH),
                ..Default::default()
            },
            body: BlockBody {
                transactions: vec![],
                ommers: vec![],
                withdrawals: Some(Withdrawals::default()),
            },
        };
        let block_hash = block.header.hash_slow();
        let execution_payload = ExecutionPayloadV1::from_block_unchecked(block_hash, &block);

        TaikoExecutionData {
            execution_payload: execution_payload.into(),
            taiko_sidecar: TaikoExecutionDataSidecar {
                tx_hash: block.body.calculate_tx_root(),
                withdrawals_hash: Some(EMPTY_WITHDRAWALS),
                header_difficulty,
                taiko_block: Some(true),
                block_access_list: None,
                slot_number: None,
                osaka: None,
            },
        }
    }
}
