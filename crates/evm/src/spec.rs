//! Taiko hardfork spec identifiers for EVM feature gating.
use evm2::SpecId;

#[repr(u8)]
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Default)]
/// Taiko network hardfork identifiers ordered by activation.
pub enum TaikoSpecId {
    /// Genesis chain spec for the Taiko network (pre-Ontake fork)
    GENESIS,
    /// Ontake hard fork for the Taiko network
    ONTAKE,
    /// Pacaya hard fork for the Taiko network
    #[default]
    PACAYA,
    /// Shasta hard fork for the Taiko network
    SHASTA,
    /// Unzen hard fork for the Taiko network
    UNZEN,
    /// Etna anchorless hard fork with Amsterdam EVM rules.
    ETNA,
}

impl TaikoSpecId {
    /// Converts the [`TaikoSpecId`] into a [`SpecId`].
    pub const fn into_eth_spec(self) -> SpecId {
        match self {
            Self::GENESIS | Self::ONTAKE | Self::PACAYA | Self::SHASTA => SpecId::SHANGHAI,
            Self::UNZEN => SpecId::OSAKA,
            Self::ETNA => SpecId::AMSTERDAM,
        }
    }

    /// Returns whether the current fork (`self`) is at least as recent as `other`.
    pub const fn is_enabled_in(self, other: TaikoSpecId) -> bool {
        other as u8 <= self as u8
    }
}

impl From<TaikoSpecId> for SpecId {
    /// Converts a Taiko hardfork spec id into the corresponding Ethereum spec id.
    fn from(spec: TaikoSpecId) -> Self {
        spec.into_eth_spec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forks_are_ordered_and_map_to_their_ethereum_spec() {
        let forks = [
            (TaikoSpecId::GENESIS, SpecId::SHANGHAI),
            (TaikoSpecId::ONTAKE, SpecId::SHANGHAI),
            (TaikoSpecId::PACAYA, SpecId::SHANGHAI),
            (TaikoSpecId::SHASTA, SpecId::SHANGHAI),
            (TaikoSpecId::UNZEN, SpecId::OSAKA),
            (TaikoSpecId::ETNA, SpecId::AMSTERDAM),
        ];
        for (i, (fork, eth_spec)) in forks.into_iter().enumerate() {
            assert_eq!(SpecId::from(fork), eth_spec, "{fork:?}");
            for (j, (other, _)) in forks.into_iter().enumerate() {
                assert_eq!(fork.is_enabled_in(other), j <= i, "{fork:?} {other:?}");
            }
        }
    }
}
