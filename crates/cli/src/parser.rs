use std::sync::Arc;

use alethia_reth_chainspec::{TAIKO_DEVNET, TAIKO_HOODI, TAIKO_MAINNET, spec::TaikoChainSpec};
use reth_cli::chainspec::{ChainSpecParser, parse_genesis};

/// Taiko chain specification parser.
#[derive(Debug, Clone, Default)]
pub struct TaikoChainSpecParser;

impl ChainSpecParser for TaikoChainSpecParser {
    /// The chain specification type.
    type ChainSpec = TaikoChainSpec;

    /// List of supported chains; the first is the default.
    const SUPPORTED_CHAINS: &'static [&'static str] = &["mainnet", "taiko-hoodi", "devnet"];

    /// Resolves a known chain name, the path to a genesis JSON file, or inline genesis JSON, and
    /// fails on anything else.
    fn parse(s: &str) -> eyre::Result<Arc<TaikoChainSpec>> {
        Ok(match s {
            "mainnet" => TAIKO_MAINNET.clone(),
            "taiko-hoodi" | "taiko hoodi" => TAIKO_HOODI.clone(),
            "devnet" => TAIKO_DEVNET.clone(),
            _ => Arc::new(parse_genesis(s)?.into()),
        })
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_parse_chain_value_by_network_name() {
        let devnet =
            TaikoChainSpecParser::parse("devnet").expect("Failed to parse devnet chain spec");
        assert_eq!(devnet.inner.chain, 167001);

        let hoodi = TaikoChainSpecParser::parse("taiko-hoodi")
            .expect("Failed to parse taiko-hoodi chain spec");
        assert_eq!(hoodi.inner.chain, 167013);

        let mainnet =
            TaikoChainSpecParser::parse("mainnet").expect("Failed to parse mainnet chain spec");
        assert_eq!(mainnet.inner.chain, 167000);

        assert!(TaikoChainSpecParser::parse("supported_network").is_err());
    }
}
