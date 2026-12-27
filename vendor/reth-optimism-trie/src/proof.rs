//! Provides state root computation for [`crate::OpProofsStorage`].

use crate::{
    OpProofsHashedAccountCursorFactory, OpProofsTrieCursorFactory, api::OpProofsProviderRO,
};
use alloy_primitives::B256;
use reth_execution_errors::StateRootError;
use reth_trie::{StateRoot, hashed_cursor::HashedPostStateCursorFactory};
use reth_trie_common::{HashedPostState, updates::TrieUpdates};

/// Extends [`StateRoot`] with operations specific for working with [`crate::OpProofsStorage`].
pub trait DatabaseStateRoot<P>: Sized {
    /// Calculate the state root for this [`HashedPostState`].
    /// Internally, this method retrieves prefixsets and uses them
    /// to calculate incremental state root.
    fn overlay_root(
        provider: P,
        block_number: u64,
        post_state: HashedPostState,
    ) -> Result<B256, StateRootError>;

    /// Calculates the state root for this [`HashedPostState`] and returns it alongside trie
    /// updates. See [`Self::overlay_root`] for more info.
    fn overlay_root_with_updates(
        provider: P,
        block_number: u64,
        post_state: HashedPostState,
    ) -> Result<(B256, TrieUpdates), StateRootError>;
}

impl<P> DatabaseStateRoot<P>
    for StateRoot<OpProofsTrieCursorFactory<P>, OpProofsHashedAccountCursorFactory<P>>
where
    P: OpProofsProviderRO + Clone,
{
    /// Compute the root after overlaying the supplied changes on this historical state.
    fn overlay_root(
        provider: P,
        block_number: u64,
        post_state: HashedPostState,
    ) -> Result<B256, StateRootError> {
        let prefix_sets = post_state.construct_prefix_sets().freeze();
        let state_sorted = post_state.into_sorted();
        StateRoot::new(
            OpProofsTrieCursorFactory::new(provider.clone(), block_number),
            HashedPostStateCursorFactory::new(
                OpProofsHashedAccountCursorFactory::new(provider, block_number),
                &state_sorted,
            ),
        )
        .with_prefix_sets(prefix_sets)
        .root()
    }

    /// Return the resulting root and node changes needed to persist the overlay.
    fn overlay_root_with_updates(
        provider: P,
        block_number: u64,
        post_state: HashedPostState,
    ) -> Result<(B256, TrieUpdates), StateRootError> {
        let prefix_sets = post_state.construct_prefix_sets().freeze();
        let state_sorted = post_state.into_sorted();
        StateRoot::new(
            OpProofsTrieCursorFactory::new(provider.clone(), block_number),
            HashedPostStateCursorFactory::new(
                OpProofsHashedAccountCursorFactory::new(provider, block_number),
                &state_sorted,
            ),
        )
        .with_prefix_sets(prefix_sets)
        .root_with_updates()
    }
}
