//! Precompile sets by fork, with Etna's own prices.

use std::sync::LazyLock;

use alloy_primitives::U256;
use reth_revm::precompile::{
    EthPrecompileOutput, Precompile, PrecompileId, PrecompileOutput, PrecompileResult,
    PrecompileSpecId, Precompiles, blake2, modexp, u64_to_address,
};

use crate::spec::TaikoSpecId;

/// Gas per BLAKE2F round on Etna.
const ETNA_BLAKE2F_ROUND_GAS: u64 = 2;

/// Fewest iterations a MODEXP call pays for on Etna.
const ETNA_MODEXP_MIN_ITERATIONS: u64 = 6;

/// Amsterdam's precompiles at Etna's prices.
static ETNA_PRECOMPILES: LazyLock<Precompiles> = LazyLock::new(|| {
    let mut precompiles =
        Precompiles::new(PrecompileSpecId::from_spec_id(TaikoSpecId::ETNA.into())).clone();
    precompiles.extend([
        Precompile::new(PrecompileId::ModExp, u64_to_address(5), etna_modexp),
        Precompile::new(PrecompileId::Blake2F, u64_to_address(9), etna_blake2f),
    ]);
    precompiles
});

/// Returns the precompiles active at `spec_id`.
pub(crate) fn precompiles_for(spec_id: TaikoSpecId) -> &'static Precompiles {
    if spec_id.is_enabled_in(TaikoSpecId::ETNA) {
        &ETNA_PRECOMPILES
    } else {
        Precompiles::new(PrecompileSpecId::from_spec_id(spec_id.into()))
    }
}

/// Runs revm's BLAKE2F, which charges 1 gas per round, at [`ETNA_BLAKE2F_ROUND_GAS`].
fn etna_blake2f(input: &[u8], gas_limit: u64, reservoir: u64) -> PrecompileResult {
    let result = blake2::run(input, gas_limit / ETNA_BLAKE2F_ROUND_GAS).map(|output| {
        EthPrecompileOutput::new(output.gas_used * ETNA_BLAKE2F_ROUND_GAS, output.bytes)
    });
    Ok(PrecompileOutput::from_eth_result(result, reservoir))
}

/// Returns the EIP-7883 price of a MODEXP call for at least [`ETNA_MODEXP_MIN_ITERATIONS`].
/// EIP-7883 counts `n` iterations for the one-byte exponent `1 << n`.
fn etna_modexp_gas(base_len: u64, exp_len: u64, mod_len: u64, exp_highp: &U256) -> u64 {
    let floor_exponent = U256::from(1u64 << ETNA_MODEXP_MIN_ITERATIONS);
    let floor = modexp::osaka_gas_calc(base_len, 1, mod_len, &floor_exponent);
    modexp::osaka_gas_calc(base_len, exp_len, mod_len, exp_highp).max(floor)
}

/// Runs MODEXP at [`etna_modexp_gas`], within the EIP-7823 input limits.
fn etna_modexp(input: &[u8], gas_limit: u64, reservoir: u64) -> PrecompileResult {
    let result = modexp::run_inner::<_, true>(input, gas_limit, 500, etna_modexp_gas);
    Ok(PrecompileOutput::from_eth_result(result, reservoir))
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Bytes, bytes, hex};
    use reth_revm::precompile::PrecompileHalt;

    use super::*;

    fn run(spec_id: TaikoSpecId, address: u64, input: &[u8], gas_limit: u64) -> PrecompileOutput {
        let output = precompiles_for(spec_id)
            .get(&u64_to_address(address))
            .expect("the precompile is active")
            .execute(input, gas_limit, 5)
            .expect("no fatal error");
        assert_eq!(output.reservoir, 5, "a precompile spends no state gas");
        output
    }

    fn assert_out_of_gas(spec_id: TaikoSpecId, address: u64, input: &[u8], gas_limit: u64) {
        let output = run(spec_id, address, input, gas_limit);
        assert_eq!(output.halt_reason(), Some(&PrecompileHalt::OutOfGas), "{spec_id:?}");
    }

    fn assert_price(spec_id: TaikoSpecId, address: u64, input: &[u8], price: u64) -> Bytes {
        assert_out_of_gas(spec_id, address, input, price - 1);
        let output = run(spec_id, address, input, price);
        assert!(output.is_success(), "{spec_id:?}: {:?}", output.status);
        assert_eq!(output.gas_used, price, "{spec_id:?}");
        output.bytes
    }

    #[test]
    fn etna_changes_no_precompile_address() {
        assert_eq!(
            precompiles_for(TaikoSpecId::ETNA).addresses_set(),
            precompiles_for(TaikoSpecId::UNZEN).addresses_set()
        );
    }

    #[test]
    fn etna_blake2f_costs_two_gas_per_round() {
        // EIP-152 test vector 5.
        let mut input = [0; 213];
        input[..71].copy_from_slice(&hex!(
            "0000000c48c9bdf267e6096a3ba7ca8485ae67bb2bf894fe72f36e3cf1361d5f3af54fa5d182e6ad7f520e511f6c3e2b8c68059b6bbd41fbabd9831f79217e1319cde05b616263"
        ));
        input[196] = 3;
        input[212] = 1;
        let hash = bytes!(
            "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923"
        );
        assert_eq!(assert_price(TaikoSpecId::UNZEN, 9, &input, 12), hash);
        assert_eq!(assert_price(TaikoSpecId::ETNA, 9, &input, 24), hash);

        input[..4].fill(0xff);
        assert_out_of_gas(TaikoSpecId::ETNA, 9, &input, 8_589_934_589);
    }

    #[test]
    fn etna_modexp_costs_at_least_six_iterations() {
        /// `7^exponent % 100` with a base and a modulus of `len` bytes.
        fn modexp_input(len: usize, exponent: &[u8]) -> Vec<u8> {
            let header = [len, exponent.len(), len].map(|len| U256::from(len).to_be_bytes::<32>());
            let mut input = header.concat();
            input.resize(96 + len, 0);
            input[95 + len] = 7;
            input.extend_from_slice(exponent);
            input.resize(96 + 2 * len + exponent.len(), 0);
            *input.last_mut().unwrap() = 100;
            input
        }

        for (len, exponent, unzen, etna) in [
            (256, &[3][..], 2_048, 12_288),
            (256, &[32], 10_240, 12_288),
            (256, &[64], 12_288, 12_288),
            (256, &[128], 14_336, 14_336),
            (32, &[3], 500, 500),
            (48, &[3], 500, 500),
            (56, &[3], 500, 588),
            // An empty exponent counts as one iteration and a 33-byte one as at least 16.
            (1_024, &[], 32_768, 196_608),
            (256, &[0; 33], 32_768, 32_768),
        ] {
            let input = modexp_input(len, exponent);
            assert_price(TaikoSpecId::UNZEN, 5, &input, unzen);
            assert_price(TaikoSpecId::ETNA, 5, &input, etna);
        }

        // 7^3 = 343.
        let output = assert_price(TaikoSpecId::ETNA, 5, &modexp_input(32, &[3]), 500);
        assert_eq!(output, U256::from(43).to_be_bytes_vec());

        let output = run(TaikoSpecId::ETNA, 5, &modexp_input(1_025, &[3]), u64::MAX);
        assert_eq!(output.halt_reason(), Some(&PrecompileHalt::ModexpEip7823LimitSize));
    }
}
