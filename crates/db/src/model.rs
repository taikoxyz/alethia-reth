//! Taiko origin records and their MDBX table descriptors.
use alloy_primitives::{B256, BlockNumber, U256};
use reth_db_api::{
    TableSet,
    table::{Table, TableInfo},
};
use serde::{Deserialize, Serialize};
use serde_with::{Bytes, serde_as};

use alethia_reth_primitives::payload::attributes::RpcL1Origin;

/// The key for the stored L1 head origin in the database.
pub const STORED_L1_HEAD_ORIGIN_KEY: u64 = 0;

/// Represents the L1 origin for a L2 block in Taiko network, which is saved in the database.
#[serde_as]
#[derive(Debug, Eq, PartialEq, Clone, Serialize, Deserialize)]
pub struct StoredL1Origin {
    /// The number of the L2 block for which this L1 origin is created.
    pub block_id: U256,
    /// The hash of the L2 block.
    pub l2_block_hash: B256,
    /// The height of the L1 block that included the L2 block.
    pub l1_block_height: U256,
    /// The hash of the L1 block that included the L2 block.
    pub l1_block_hash: B256,
    /// The ID of the build payload arguments.
    pub build_payload_args_id: [u8; 8],
    /// Indicates if the L2 block was included as a forced inclusion.
    pub is_forced_inclusion: bool,
    /// The signature of the L2 block payload.
    #[serde_as(as = "Bytes")]
    pub signature: [u8; 65],
}

impl From<&RpcL1Origin> for StoredL1Origin {
    /// An absent L1 height or hash is stored as zero, which marks a preconfirmation block.
    fn from(rpc_l1_origin: &RpcL1Origin) -> Self {
        StoredL1Origin {
            block_id: rpc_l1_origin.block_id,
            l2_block_hash: rpc_l1_origin.l2_block_hash,
            l1_block_height: rpc_l1_origin.l1_block_height.unwrap_or(U256::ZERO),
            l1_block_hash: rpc_l1_origin.l1_block_hash.unwrap_or(B256::ZERO),
            build_payload_args_id: rpc_l1_origin.build_payload_args_id,
            is_forced_inclusion: rpc_l1_origin.is_forced_inclusion,
            signature: rpc_l1_origin.signature,
        }
    }
}

impl StoredL1Origin {
    /// Converts the stored representation back into its RPC form.
    pub fn into_rpc(self) -> RpcL1Origin {
        RpcL1Origin {
            block_id: self.block_id,
            l2_block_hash: self.l2_block_hash,
            l1_block_height: Some(self.l1_block_height),
            l1_block_hash: Some(self.l1_block_hash),
            build_payload_args_id: self.build_payload_args_id,
            is_forced_inclusion: self.is_forced_inclusion,
            signature: self.signature,
        }
    }
}

/// Defines tables outside reth's built-in table index. MDBX opens these by their existing name.
/// Reth's `tables!` cannot be used: its [`Table`] impls name an entry of `reth_db_api::Tables`.
macro_rules! taiko_tables {
    ($( $(#[$doc:meta])* $name:ident => $value:ty ),+ $(,)?) => {
        $(
            $(#[$doc])*
            #[derive(Debug)]
            pub enum $name {}

            impl Table for $name {
                /// Database name retained across reth upgrades.
                const NAME: &'static str = stringify!($name);
                /// Each key maps to one value.
                const DUPSORT: bool = false;
                /// L2 block number, batch id or the fixed head key.
                type Key = BlockNumber;
                /// Persisted value decoded with the Taiko table's codec.
                type Value = $value;
            }
        )+

        /// Named tables added when opening a Taiko database.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Tables {
            $( $(#[$doc])* $name, )+
        }

        impl Tables {
            /// Registration order for new and existing databases.
            pub const ALL: &'static [Self] = &[$(Self::$name),+];
        }

        impl TableInfo for Tables {
            /// Returns the table name persisted by MDBX.
            fn name(&self) -> &'static str {
                match self { $(Self::$name => $name::NAME,)+ }
            }

            /// Origin and batch lookups each have a single result.
            fn is_dupsort(&self) -> bool { false }
        }
    };
}

taiko_tables! {
    /// Origin metadata by L2 block number.
    StoredL1OriginTable => StoredL1Origin,
    /// Latest confirmed L2 block under the fixed head key.
    StoredL1HeadOriginTable => BlockNumber,
    /// Last L2 block number recorded for a batch id.
    BatchToLastBlock => BlockNumber,
}

impl TableSet for Tables {
    /// Lists the tables a Taiko database holds next to reth's own.
    fn tables() -> Box<dyn Iterator<Item = Box<dyn TableInfo>>> {
        Box::new(Self::ALL.iter().map(|table| Box::new(*table) as Box<dyn TableInfo>))
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn taiko_tables_keep_their_mdbx_names_and_unique_keys() {
        let names = Tables::tables()
            .map(|table| {
                assert!(!table.is_dupsort());
                table.name()
            })
            .collect::<Vec<_>>();
        assert_eq!(names, ["StoredL1OriginTable", "StoredL1HeadOriginTable", "BatchToLastBlock"]);
    }

    #[test]
    fn test_stored_l1_origin_from() {
        let rpc_l1_origin = RpcL1Origin {
            block_id: U256::from(42),
            l2_block_hash: B256::repeat_byte(0xac),
            l1_block_height: Some(U256::from(112)),
            l1_block_hash: Some(B256::from([1u8; 32])),
            build_payload_args_id: [2u8; 8],
            is_forced_inclusion: true,
            signature: [3u8; 65],
        };
        assert_eq!(StoredL1Origin::from(&rpc_l1_origin).into_rpc(), rpc_l1_origin);

        // Zero marks a preconfirmation block, which has no L1 block yet.
        let preconf = RpcL1Origin { l1_block_height: None, l1_block_hash: None, ..rpc_l1_origin };
        let stored = StoredL1Origin::from(&preconf);
        assert_eq!((stored.l1_block_height, stored.l1_block_hash), (U256::ZERO, B256::ZERO));
    }
}
