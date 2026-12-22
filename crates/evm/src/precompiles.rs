//! Precompile sets by fork, with Etna's own prices.

use std::sync::LazyLock;

use reth_revm::precompile::{
    EthPrecompileOutput, Precompile, PrecompileId, PrecompileOutput, PrecompileResult,
    PrecompileSpecId, Precompiles, blake2, u64_to_address,
};

use crate::spec::TaikoSpecId;

/// Gas per BLAKE2F round on Etna.
const ETNA_BLAKE2F_ROUND_GAS: u64 = 2;

/// Amsterdam's precompiles at Etna's prices.
static ETNA_PRECOMPILES: LazyLock<Precompiles> = LazyLock::new(|| {
    let mut precompiles =
        Precompiles::new(PrecompileSpecId::from_spec_id(TaikoSpecId::ETNA.into())).clone();
    precompiles.extend([Precompile::new(PrecompileId::Blake2F, u64_to_address(9), etna_blake2f)]);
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
}
