use reth_db::{
    DatabaseError,
    table::{Decode, Encode},
};
use serde::{Deserialize, Serialize};

/// Proof Window key for tracking active proof window bounds
///
/// Used to store earliest and latest block numbers in the external storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum ProofWindowKey {
    /// Earliest block number stored in external storage
    EarliestBlock = 0,
    /// Latest block number stored in external storage
    LatestBlock = 1,
    /// Anchor block from where the  initial state initialization started
    InitialStateAnchor = 2,
}

impl Encode for ProofWindowKey {
    /// Byte representation ordered for MDBX lookups.
    type Encoded = [u8; 1];

    /// Encode the key for ordered database access.
    fn encode(self) -> Self::Encoded {
        [self as u8]
    }
}

impl Decode for ProofWindowKey {
    /// Decode a persisted key and reject malformed input.
    fn decode(value: &[u8]) -> Result<Self, DatabaseError> {
        match value.first() {
            Some(&0) => Ok(Self::EarliestBlock),
            Some(&1) => Ok(Self::LatestBlock),
            Some(&2) => Ok(Self::InitialStateAnchor),
            _ => Err(DatabaseError::Decode),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_metadata_key_encode_decode() {
        let key = ProofWindowKey::EarliestBlock;
        let encoded = key.encode();
        let decoded = ProofWindowKey::decode(&encoded).unwrap();
        assert_eq!(key, decoded);

        let key = ProofWindowKey::LatestBlock;
        let encoded = key.encode();
        let decoded = ProofWindowKey::decode(&encoded).unwrap();
        assert_eq!(key, decoded);
    }
}
