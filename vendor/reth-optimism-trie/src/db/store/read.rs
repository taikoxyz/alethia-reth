//! Read-only helpers for [`MdbxProofsProvider`].

use super::MdbxProofsProvider;
use crate::{
    OpProofsStorageError, OpProofsStorageResult,
    api::ProofWindowRange,
    db::{ProofWindowKey, V2ProofWindow},
};
use alloy_eips::{BlockNumHash, NumHash};
use reth_db::{cursor::DbCursorRO, transaction::DbTx};

impl<TX: DbTx> MdbxProofsProvider<TX> {
    /// Read the block identity at a retained height in this transaction.
    pub(super) fn get_block_number_hash_inner(
        &self,
        key: ProofWindowKey,
    ) -> OpProofsStorageResult<NumHash> {
        let mut cursor = self.tx.cursor_read::<V2ProofWindow>()?;
        cursor
            .seek_exact(key)?
            .map(|(_, val)| NumHash::new(val.number(), *val.hash()))
            .ok_or(OpProofsStorageError::NoBlocksFound)
    }

    /// Returns `true` when `max_block_number` is >= the latest stored block,
    /// meaning the current-state tables are authoritative and history/changeset
    /// lookups can be skipped entirely.
    pub(super) fn is_latest_block(&self, max_block_number: u64) -> OpProofsStorageResult<bool> {
        match self.get_block_number_hash_inner(ProofWindowKey::LatestBlock) {
            Ok(latest) => Ok(max_block_number >= latest.number),
            // No blocks stored yet → current state is empty but correct.
            Err(OpProofsStorageError::NoBlocksFound) => Ok(true),
            Err(err) => Err(err),
        }
    }

    /// Resolve both inclusive proof-window boundaries in one database snapshot.
    pub(super) fn get_proof_window_inner(&self) -> OpProofsStorageResult<ProofWindowRange> {
        let earliest = self.get_block_number_hash_inner(ProofWindowKey::EarliestBlock)?;
        let latest = self.get_block_number_hash_inner(ProofWindowKey::LatestBlock)?;
        Ok(ProofWindowRange { earliest, latest })
    }

    /// Read the block at which the initial state copy is anchored.
    pub(super) fn get_initial_state_anchor_inner(
        &self,
    ) -> OpProofsStorageResult<Option<BlockNumHash>> {
        let mut cur = self.tx.cursor_read::<V2ProofWindow>()?;
        Ok(cur.seek_exact(ProofWindowKey::InitialStateAnchor)?.map(|(_k, v)| v.into()))
    }
}
