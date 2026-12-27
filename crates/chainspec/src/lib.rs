#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko chain-spec presets and genesis helpers.
use std::sync::{Arc, LazyLock};

use alloy_genesis::Genesis;
use alloy_primitives::{B256, b256};
use reth_chainspec::ChainSpec;
use reth_ethereum_forks::ChainHardforks;

use crate::{
    hardfork::{TAIKO_DEVNET_HARDFORKS, TAIKO_HOODI_HARDFORKS, TAIKO_MAINNET_HARDFORKS},
    spec::TaikoChainSpec,
};

pub mod hardfork;
pub mod spec;

/// Genesis hash for the Taiko Devnet network when the default Unzen activation (Timestamp(0))
/// is in effect, which makes the genesis header an Osaka-era block.
pub const TAIKO_DEVNET_GENESIS_HASH: B256 =
    b256!("0x0ab9db72570aa79341b50c888abaf2e64395d5ce31d3753b738b7e5abec132c4");

/// Genesis hash for the Taiko Hoodi network.
pub const TAIKO_HOODI_GENESIS_HASH: B256 =
    b256!("0x8e3d16acf3ecc1fbe80309b04e010b90c9ccb3da14e98536cfe66bb93407d228");

/// Genesis hash for the Taiko Mainnet network.
pub const TAIKO_MAINNET_GENESIS_HASH: B256 =
    b256!("0x90bc60466882de9637e269e87abab53c9108cf9113188bc4f80bcfcb10e489b9");

/// EVM chain id for the Taiko Devnet network.
pub const TAIKO_DEVNET_CHAIN_ID: u64 = 167_001;

/// EVM chain id for the Taiko Hoodi network.
pub const TAIKO_HOODI_CHAIN_ID: u64 = 167_013;

/// EVM chain id for the Taiko Mainnet network.
pub const TAIKO_MAINNET_CHAIN_ID: u64 = 167_000;

/// The Taiko Mainnet spec
pub static TAIKO_MAINNET: LazyLock<Arc<TaikoChainSpec>> = LazyLock::new(|| {
    make_taiko_chain_spec(
        include_str!("genesis/mainnet.json"),
        TAIKO_MAINNET_GENESIS_HASH,
        TAIKO_MAINNET_HARDFORKS.clone(),
    )
});

/// The Taiko Devnet spec
pub static TAIKO_DEVNET: LazyLock<Arc<TaikoChainSpec>> = LazyLock::new(|| {
    make_taiko_chain_spec(
        include_str!("genesis/devnet.json"),
        TAIKO_DEVNET_GENESIS_HASH,
        TAIKO_DEVNET_HARDFORKS.clone(),
    )
});

/// The Taiko Hoodi spec
pub static TAIKO_HOODI: LazyLock<Arc<TaikoChainSpec>> = LazyLock::new(|| {
    make_taiko_chain_spec(
        include_str!("genesis/taiko-hoodi.json"),
        TAIKO_HOODI_GENESIS_HASH,
        TAIKO_HOODI_HARDFORKS.clone(),
    )
});

/// Creates the [`TaikoChainSpec`] of a preset from its genesis JSON, whose header must have the
/// hash `genesis_hash`.
fn make_taiko_chain_spec(
    genesis_json: &str,
    genesis_hash: B256,
    hardforks: ChainHardforks,
) -> Arc<TaikoChainSpec> {
    let genesis: Genesis =
        serde_json::from_str(genesis_json).expect("Can't deserialize Taiko genesis json");
    let inner = ChainSpec::builder()
        .chain(genesis.config.chain_id.into())
        .genesis(genesis)
        .with_forks(hardforks)
        .build();
    assert_eq!(inner.genesis_hash(), genesis_hash, "unexpected Taiko genesis hash");

    Arc::new(TaikoChainSpec { inner })
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn presets_pin_the_genesis_hash_and_chain_id() {
        // The header hash does not commit to the chain id, so the id needs its own check.
        for (spec, hash, chain_id) in [
            (&*TAIKO_DEVNET, TAIKO_DEVNET_GENESIS_HASH, TAIKO_DEVNET_CHAIN_ID),
            (&*TAIKO_HOODI, TAIKO_HOODI_GENESIS_HASH, TAIKO_HOODI_CHAIN_ID),
            (&*TAIKO_MAINNET, TAIKO_MAINNET_GENESIS_HASH, TAIKO_MAINNET_CHAIN_ID),
        ] {
            assert_eq!(spec.inner.genesis_header.hash_slow(), hash);
            assert_eq!(spec.inner.chain.id(), chain_id);
        }
    }
}
