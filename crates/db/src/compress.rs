use alloy_primitives::{B256, U256};
use alloy_rlp::{Buf, BufMut};
use reth_codecs::DecompressError;

use crate::model::StoredL1Origin;

/// Fixed byte length of a compressed [`StoredL1Origin`] row: `block_id` (32) +
/// `l2_block_hash` (32) + `l1_block_height` (32) + `l1_block_hash` (32) +
/// `build_payload_args_id` (8) + `is_forced_inclusion` (1) + `signature` (65).
const STORED_L1_ORIGIN_COMPACT_LEN: usize = 32 + 32 + 32 + 32 + 8 + 1 + 65;

impl reth_db_api::table::Compress for StoredL1Origin {
    /// Owned bytes of a single fixed-width MDBX origin record.
    type Compressed = Vec<u8>;

    /// Appends the fields in declaration order; integers are big-endian.
    fn compress_to_buf<B: BufMut + AsMut<[u8]>>(&self, buf: &mut B) {
        buf.put_slice(&self.block_id.to_be_bytes::<32>());
        buf.put_slice(self.l2_block_hash.as_slice());
        buf.put_slice(&self.l1_block_height.to_be_bytes::<32>());
        buf.put_slice(self.l1_block_hash.as_slice());
        buf.put_slice(&self.build_payload_args_id);
        buf.put_u8(self.is_forced_inclusion as u8);
        buf.put_slice(&self.signature);
    }
}

/// Takes the next `N` bytes off `row`; panics when fewer are left.
fn take<const N: usize>(row: &mut &[u8]) -> [u8; N] {
    let mut bytes = [0; N];
    row.copy_to_slice(&mut bytes);
    bytes
}

impl reth_db_api::table::Decompress for StoredL1Origin {
    /// Rejects truncated or oversized database rows before decoding any fields.
    fn decompress(mut value: &[u8]) -> Result<Self, DecompressError> {
        if value.len() != STORED_L1_ORIGIN_COMPACT_LEN {
            return Err(DecompressError::new(std::io::Error::other("invalid row length")));
        }
        Ok(Self {
            block_id: U256::from_be_bytes(take::<32>(&mut value)),
            l2_block_hash: B256::new(take(&mut value)),
            l1_block_height: U256::from_be_bytes(take::<32>(&mut value)),
            l1_block_hash: B256::new(take(&mut value)),
            build_payload_args_id: take(&mut value),
            is_forced_inclusion: value.get_u8() != 0,
            signature: take(&mut value),
        })
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use reth_db_api::table::{Compress, Decompress};

    #[test]
    fn origin_row_keeps_its_layout_and_rejects_other_lengths() {
        let stored = StoredL1Origin {
            block_id: U256::from(42),
            l2_block_hash: B256::repeat_byte(0xac),
            l1_block_height: U256::from(112),
            l1_block_hash: B256::repeat_byte(0xbe),
            build_payload_args_id: [1u8; 8],
            is_forced_inclusion: true,
            signature: [2u8; 65],
        };

        let mut buf = Vec::new();
        stored.compress_to_buf(&mut buf);
        // Live databases hold rows in this order.
        assert_eq!(buf[..32], B256::with_last_byte(42)[..]);
        assert_eq!(buf[32..64], [0xac; 32]);
        assert_eq!(buf[64..96], B256::with_last_byte(112)[..]);
        assert_eq!(buf[96..128], [0xbe; 32]);
        assert_eq!(buf[128..136], [1; 8]);
        assert_eq!(buf[136], 1);
        assert_eq!(buf[137..], [2; 65]);
        assert_eq!(StoredL1Origin::decompress(&buf).unwrap(), stored);

        for len in [0, 1, 32, buf.len() - 1] {
            assert!(
                StoredL1Origin::decompress(&buf[..len]).is_err(),
                "decompress of {len}-byte row should fail"
            );
        }
        buf.push(0xff);
        assert!(StoredL1Origin::decompress(&buf).is_err());
    }
}
