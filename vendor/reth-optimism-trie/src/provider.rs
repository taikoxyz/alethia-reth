//! Provider for external proofs storage

use crate::{
    OpProofsHashedAccountCursorFactory, OpProofsProviderRO, OpProofsStorageError,
    OpProofsTrieCursorFactory, proof::DatabaseStateRoot,
};
use alloy_primitives::{Address, B256, BlockNumber, Bytes, StorageValue, keccak256};
use reth_primitives_traits::{Account, Bytecode};
use reth_provider::{
    AccountReader, BlockHashReader, BytecodeReader, HashedPostStateProvider, ProviderError,
    ProviderResult, StateProofProvider, StateProvider, StateRootProvider, StorageRootProvider,
};
use reth_trie::{
    ExecutionWitnessMode, StateRoot,
    hashed_cursor::{HashedCursor, zero_destroyed_account_storage},
    proof::Proof,
    proof_v2::MultiProofCalculator,
    witness::TrieWitness,
};
use reth_trie_common::{
    AccountProof, DecodedMultiProofV2, HashedPostState, HashedStorage, KeccakKeyHasher,
    MultiProofTargetsV2, StorageMultiProof, StorageProof, bundle_state::BundleState,
    updates::TrieUpdates,
};

/// State provider for external proofs storage.
pub struct OpProofsStateProviderRef<'a, P> {
    /// Reader for bytecode and block hashes.
    ///
    /// Bytecode is immutable and addressed by hash, so neither lookup needs a historical view.
    auxiliary: Box<dyn StateProvider + Send + 'a>,

    /// Storage provider for state lookups.
    provider: P,

    /// Max block number that can be used for state lookups.
    block_number: BlockNumber,
}

impl<'a, P> OpProofsStateProviderRef<'a, P> {
    /// Creates a proofs state provider using an existing reth state provider for bytecode and
    /// block-hash reads. Account, storage, and trie reads come from the proofs storage.
    pub const fn new(
        auxiliary: Box<dyn StateProvider + Send + 'a>,
        provider: P,
        block_number: BlockNumber,
    ) -> Self {
        Self { auxiliary, provider, block_number }
    }
}

impl<'a, P> OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO + Clone,
{
    /// Trie node cursors at this block.
    fn trie_cursors(&self) -> OpProofsTrieCursorFactory<P> {
        OpProofsTrieCursorFactory::new(self.provider.clone(), self.block_number)
    }

    /// Account and storage leaf cursors at this block.
    fn hashed_cursors(&self) -> OpProofsHashedAccountCursorFactory<P> {
        OpProofsHashedAccountCursorFactory::new(self.provider.clone(), self.block_number)
    }
}

impl From<OpProofsStorageError> for ProviderError {
    /// Surface proof lookup failures through the state provider API.
    fn from(error: OpProofsStorageError) -> Self {
        Self::other(error)
    }
}

impl<'a, P> BlockHashReader for OpProofsStateProviderRef<'a, P> {
    /// Read the canonical hash at the requested height.
    fn block_hash(&self, number: BlockNumber) -> ProviderResult<Option<B256>> {
        self.auxiliary.block_hash(number)
    }

    /// Read canonical hashes in ascending order over the half-open height range.
    fn canonical_hashes_range(
        &self,
        start: BlockNumber,
        end: BlockNumber,
    ) -> ProviderResult<Vec<B256>> {
        self.auxiliary.canonical_hashes_range(start, end)
    }
}

impl<'a, P> StateRootProvider for OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO + Clone,
{
    /// Compute the root after overlaying the supplied changes on this historical state.
    fn state_root(&self, state: HashedPostState) -> ProviderResult<B256> {
        Ok(StateRoot::overlay_root(self.provider.clone(), self.block_number, state)?)
    }

    /// Return the resulting root and node changes needed to persist the overlay.
    fn state_root_with_updates(
        &self,
        state: HashedPostState,
    ) -> ProviderResult<(B256, TrieUpdates)> {
        Ok(StateRoot::overlay_root_with_updates(self.provider.clone(), self.block_number, state)?)
    }
}

impl<'a, P> StorageRootProvider for OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO + Clone,
{
    /// Unsupported: account proofs already carry the storage root.
    fn storage_root(&self, _address: Address, _storage: HashedStorage) -> ProviderResult<B256> {
        Err(ProviderError::UnsupportedProvider)
    }

    /// Unsupported: slots are proven through [`StateProofProvider::proof`].
    fn storage_proof(
        &self,
        _address: Address,
        _slot: B256,
        _storage: HashedStorage,
    ) -> ProviderResult<StorageProof> {
        Err(ProviderError::UnsupportedProvider)
    }

    /// Unsupported: slots are proven through [`StateProofProvider::multiproof_v2`].
    fn storage_multiproof(
        &self,
        _address: Address,
        _slots: &[B256],
        _storage: HashedStorage,
    ) -> ProviderResult<StorageMultiProof> {
        Err(ProviderError::UnsupportedProvider)
    }
}

impl<'a, P> StateProofProvider for OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO + Clone,
{
    /// Prove the account and its requested slots against this block state.
    fn proof(&self, address: Address, slots: &[B256]) -> ProviderResult<AccountProof> {
        Ok(Proof::new(self.trie_cursors(), self.hashed_cursors()).account_proof(address, slots)?)
    }

    /// Resolve shared account and storage paths for the supplied proof targets.
    fn multiproof_v2(
        &self,
        targets: MultiProofTargetsV2,
        _requires_masks: bool,
    ) -> ProviderResult<DecodedMultiProofV2> {
        // The proofs storage versions trie nodes together with hashed state, so masks are exact
        // at every block and `requires_masks` needs no special handling.
        Ok(MultiProofCalculator::new(
            self.trie_cursors(),
            self.hashed_cursors(),
            Default::default(),
            Default::default(),
        )
        .multiproof(targets)?)
    }

    /// Collect node preimages needed to apply the target state.
    fn witness(
        &self,
        target: HashedPostState,
        _mode: ExecutionWitnessMode,
    ) -> ProviderResult<Vec<Bytes>> {
        let nodes = TrieWitness::new(self.trie_cursors(), self.hashed_cursors())
            .always_include_root_node()
            .compute(target)?;
        Ok(nodes.into_values().collect())
    }
}

impl<'a, P> HashedPostStateProvider for OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO + Clone,
{
    /// UPSTREAM-MIRROR(copy): reth@rev:28a437c
    /// `reth_provider::LatestStateProviderRef::hashed_post_state`
    ///
    /// Mirrors the hashing/zeroing sequence, using historical OP proofs cursors instead of
    /// upstream's database cursors. The deletion algorithm itself is delegated upstream.
    fn hashed_post_state(&self, bundle_state: &BundleState) -> ProviderResult<HashedPostState> {
        let mut hashed_state =
            HashedPostState::from_bundle_state::<KeccakKeyHasher>(bundle_state.state());
        // `from_bundle_state` no longer marks destroyed accounts' storage as wiped, so the
        // deletions have to be materialized as explicit zero-valued slots against the parent
        // state — here the proofs storage at `block_number`.
        zero_destroyed_account_storage(
            &self.hashed_cursors(),
            bundle_state.state(),
            &mut hashed_state,
        )?;
        Ok(hashed_state)
    }
}

impl<'a, P> AccountReader for OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO,
{
    /// Resolve the account at the selected height, including historical deletions.
    fn basic_account(&self, address: &Address) -> ProviderResult<Option<Account>> {
        let hashed_key = keccak256(address.0);
        Ok(self
            .provider
            .account_hashed_cursor(self.block_number)?
            .seek(hashed_key)?
            .and_then(|(key, account)| (key == hashed_key).then_some(account)))
    }
}

impl<'a, P> StateProvider for OpProofsStateProviderRef<'a, P>
where
    P: OpProofsProviderRO + Clone,
{
    /// Read a slot at the selected height, including values overwritten since then.
    fn storage(&self, address: Address, storage_key: B256) -> ProviderResult<Option<StorageValue>> {
        let hashed_key = keccak256(storage_key);
        Ok(self
            .provider
            .storage_hashed_cursor(keccak256(address.0), self.block_number)?
            .seek(hashed_key)?
            .and_then(|(key, storage)| (key == hashed_key).then_some(storage)))
    }
}

impl<'a, P> BytecodeReader for OpProofsStateProviderRef<'a, P> {
    /// Load the immutable code for a hash through the backing provider.
    fn bytecode_by_hash(&self, code_hash: &B256) -> ProviderResult<Option<Bytecode>> {
        self.auxiliary.bytecode_by_hash(code_hash)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::OpProofsStore,
        test_utils::{
            create_storage,
            destroyed_accounts::{
                FailingStorageProvider, StorageFailure, assert_injected_error, bundle,
                created_and_destroyed, destroyed, destroyed_and_recreated, hashed_storage,
                seed_initial_storage,
            },
        },
    };
    use reth_provider::noop::NoopProvider;

    const DESTROYED: Address = Address::repeat_byte(0x01);
    const DESTROYED_TOO: Address = Address::repeat_byte(0x02);
    const UNTOUCHED: Address = Address::repeat_byte(0x03);

    fn hashed_post_state<P: OpProofsProviderRO + Clone>(
        provider: P,
        bundle: &BundleState,
    ) -> ProviderResult<HashedPostState> {
        OpProofsStateProviderRef::new(Box::new(NoopProvider::default()), provider, 0)
            .hashed_post_state(bundle)
    }

    /// Persisted slots of pre-existing destroyed accounts come back as explicit zeros, for every
    /// destroyed account sharing the storage cursor; untouched accounts get no storage entry.
    #[test]
    fn destroyed_account_zeroes_persisted_slots() {
        fn check<S: OpProofsStore>(store: &S) {
            seed_initial_storage(
                store,
                &[
                    (DESTROYED, &[(1, 11), (2, 22)]),
                    (DESTROYED_TOO, &[(3, 33)]),
                    (UNTOUCHED, &[(1, 44)]),
                ],
            );
            let bundle = bundle([(DESTROYED, destroyed()), (DESTROYED_TOO, destroyed())]);

            let state = hashed_post_state(store.provider_ro().unwrap(), &bundle).unwrap();

            assert_eq!(
                state.storages.get(&keccak256(DESTROYED)),
                Some(&hashed_storage(&[(1, 0), (2, 0)]))
            );
            assert_eq!(
                state.storages.get(&keccak256(DESTROYED_TOO)),
                Some(&hashed_storage(&[(3, 0)]))
            );
            assert!(!state.storages.contains_key(&keccak256(UNTOUCHED)));
        }
        check(&*create_storage());
    }

    /// A slot written by the recreated account keeps the bundle's value; other persisted slots
    /// are zeroed.
    #[test]
    fn recreated_account_keeps_bundle_values() {
        fn check<S: OpProofsStore>(store: &S) {
            seed_initial_storage(store, &[(DESTROYED, &[(1, 11), (2, 22)])]);
            let bundle = bundle([(DESTROYED, destroyed_and_recreated(&[(1, 99)]))]);

            let state = hashed_post_state(store.provider_ro().unwrap(), &bundle).unwrap();

            assert_eq!(
                state.storages.get(&keccak256(DESTROYED)),
                Some(&hashed_storage(&[(1, 99), (2, 0)]))
            );
        }
        check(&*create_storage());
    }

    /// An account created and destroyed within the bundle has no parent storage: its persisted
    /// storage is neither read nor zeroed.
    #[test]
    fn created_and_destroyed_account_skips_parent_scan() {
        let bundle = bundle([(DESTROYED, created_and_destroyed())]);

        let store = create_storage();
        seed_initial_storage(&*store, &[(DESTROYED, &[(1, 11)])]);
        let state = hashed_post_state(store.provider_ro().unwrap(), &bundle).unwrap();
        assert!(!state.storages.contains_key(&keccak256(DESTROYED)));

        for failure in [StorageFailure::Open, StorageFailure::Seek] {
            let state = hashed_post_state(FailingStorageProvider::new(failure), &bundle).unwrap();
            assert!(state.storages.is_empty());
        }
    }

    /// A storage cursor that fails to open or to seek fails the whole call.
    #[test]
    fn storage_cursor_error_propagates() {
        let bundle = bundle([(DESTROYED, destroyed())]);
        for failure in [StorageFailure::Open, StorageFailure::Seek] {
            assert_injected_error(hashed_post_state(FailingStorageProvider::new(failure), &bundle));
        }
    }
}
