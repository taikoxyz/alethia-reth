//! Precompiles by fork, with Etna's own prices.
use std::{borrow::Cow, sync::LazyLock};

use alloy_primitives::U256;
use evm2::{
    Evm, Precompiles,
    interpreter::{GasTracker, InstrStop, Message},
    precompiles::{Precompile, PrecompileId, PrecompileMap, PrecompileResult, blake2, modexp},
    utils::{read_word_padded, u64_to_address},
};

use crate::{evm::TaikoEvmTypes, spec::TaikoSpecId};

/// Gas per BLAKE2F round on Etna.
const ETNA_BLAKE2F_ROUND_GAS: u64 = 2;

/// Fewest iterations a MODEXP call pays for on Etna.
const ETNA_MODEXP_MIN_ITERATIONS: u128 = 6;

/// Amsterdam's precompiles at Etna's prices.
static ETNA_PRECOMPILES: LazyLock<PrecompileMap<TaikoEvmTypes>> = LazyLock::new(|| {
    let mut precompiles = Precompiles::base(TaikoSpecId::ETNA.into()).as_map().clone();
    precompiles.extend([
        Precompile::new(u64_to_address(5), PrecompileId::ModExp, etna_modexp),
        Precompile::new(u64_to_address(9), PrecompileId::Blake2F, etna_blake2f),
    ]);
    precompiles
});

/// Returns the precompiles active at `spec`.
pub(crate) fn precompiles_for(spec: TaikoSpecId) -> Precompiles<TaikoEvmTypes> {
    if spec.is_enabled_in(TaikoSpecId::ETNA) {
        Precompiles::new(Cow::Borrowed(&ETNA_PRECOMPILES))
    } else {
        Precompiles::base(spec.into())
    }
}

/// Runs evm2's BLAKE2F, which charges 1 gas per round, at [`ETNA_BLAKE2F_ROUND_GAS`].
fn etna_blake2f(
    evm: &mut Evm<'_, TaikoEvmTypes>,
    message: &Message<TaikoEvmTypes>,
    gas: &mut GasTracker,
) -> PrecompileResult {
    let input = evm.message_input(message);
    // evm2 rejects every other length.
    if let (Some(rounds), 213) = (input.first_chunk(), input.len()) {
        gas.spend(u64::from(u32::from_be_bytes(*rounds)) * (ETNA_BLAKE2F_ROUND_GAS - 1))?;
    }
    blake2::run(input, gas)
}

/// Returns the EIP-7883 price of [`ETNA_MODEXP_MIN_ITERATIONS`] for the lengths in `input`.
fn etna_modexp_floor(input: &[u8]) -> u64 {
    let length =
        |offset| U256::from_be_bytes(read_word_padded(input, offset).0).saturating_to::<u64>();
    let max_len = length(0).max(length(64));
    let complexity = if max_len <= 32 { 16 } else { 2 * u128::from(max_len.div_ceil(8)).pow(2) };
    u64::try_from(complexity * ETNA_MODEXP_MIN_ITERATIONS).unwrap_or(u64::MAX)
}

/// Runs evm2's MODEXP for at least [`etna_modexp_floor`]. A call that cannot pay the floor halts
/// before the exponentiation.
fn etna_modexp(
    evm: &mut Evm<'_, TaikoEvmTypes>,
    message: &Message<TaikoEvmTypes>,
    gas: &mut GasTracker,
) -> PrecompileResult {
    let input = evm.message_input(message);
    let floor = etna_modexp_floor(input);
    let supplied = gas.remaining();
    if supplied < floor {
        return Err(InstrStop::OutOfGas.into());
    }
    let output = modexp::run_osaka(input, gas)?;
    gas.spend(floor.saturating_sub(supplied - gas.remaining()))?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use alloy_primitives::{Address, Bytes, bytes, hex};
    use evm2::{
        TxResult,
        evm::{InMemoryDB, SYSTEM_ADDRESS},
        interpreter::InstrStop::{PrecompileError, PrecompileOOG},
    };

    use super::*;
    use crate::factory::TaikoEvmFactory;

    /// Calls a precompile from the top level, where the call pays no intrinsic gas.
    fn run(spec: TaikoSpecId, address: u8, input: &[u8], gas: u64) -> TxResult<TaikoEvmTypes> {
        let env = TaikoEvmFactory.evm_env(spec, Default::default(), 167_001);
        TaikoEvmFactory
            .create_evm(InMemoryDB::default(), env)
            .transact_unmetered_system_call(
                SYSTEM_ADDRESS,
                Address::with_last_byte(address),
                Bytes::copy_from_slice(input),
                gas,
            )
            .expect("the call must execute")
            .result
    }

    fn assert_price(spec: TaikoSpecId, address: u8, input: &[u8], price: u64) -> Bytes {
        assert_eq!(run(spec, address, input, price - 1).stop, PrecompileOOG, "{spec:?} {price}");
        for gas in [price, price + 1_000_000] {
            let result = run(spec, address, input, gas);
            assert!(result.is_success(), "{spec:?} {price}: {result:?}");
            assert_eq!(result.tx_gas_used(), price, "{spec:?}");
        }
        run(spec, address, input, price).output
    }

    #[test]
    fn etna_changes_no_precompile_address() {
        let addresses = |spec| {
            let mut addresses: Vec<_> = precompiles_for(spec).as_map().addresses().collect();
            addresses.sort();
            addresses
        };
        assert_eq!(addresses(TaikoSpecId::ETNA), addresses(TaikoSpecId::UNZEN));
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
        let gas = 2 * u64::from(u32::MAX) - 1;
        assert_eq!(run(TaikoSpecId::ETNA, 9, &input, gas).stop, PrecompileOOG);
        // A wrong length is an input error at any gas, not an out-of-gas halt.
        for len in [0, 4, 212] {
            assert_eq!(run(TaikoSpecId::ETNA, 9, &input[..len], 100).stop, PrecompileError);
        }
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

        // The longer of the base and the modulus sets the price, also when the input ends early.
        let mut header = [0; 96];
        header[30] = 1;
        assert_price(TaikoSpecId::ETNA, 5, &header[..32], 12_288);
        header.rotate_right(64);
        assert_price(TaikoSpecId::ETNA, 5, &header, 12_288);

        let too_long = modexp_input(1_025, &[3]);
        assert_eq!(run(TaikoSpecId::ETNA, 5, &too_long, u64::MAX).stop, PrecompileError);
        assert_eq!(run(TaikoSpecId::ETNA, 5, &[0xff; 96], u64::MAX - 1).stop, PrecompileOOG);
    }
}
