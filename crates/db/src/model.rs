//! Taiko origin records and their MDBX table descriptors.
use alloy_primitives::{B256, BlockNumber, U256};
use reth_db_api::{
    TableSet, TableType, TableViewer,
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

impl From<RpcL1Origin> for StoredL1Origin {
    /// Converts an `RpcL1Origin` into a `StoredL1Origin`.
    fn from(rpc_l1_origin: RpcL1Origin) -> Self {
        Self::from(&rpc_l1_origin)
    }
}

impl From<&RpcL1Origin> for StoredL1Origin {
    /// Converts a borrowed `RpcL1Origin` into a `StoredL1Origin` without cloning.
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

            /// Number of Taiko-specific tables.
            pub const COUNT: usize = Self::ALL.len();

            /// Returns the table name persisted by MDBX.
            pub const fn name(&self) -> &'static str {
                match self { $(Self::$name => $name::NAME,)+ }
            }

            /// Origin and batch lookups each have a single result.
            pub const fn is_dupsort(&self) -> bool { false }

            /// Taiko stores each record under a unique key.
            pub const fn table_type(&self) -> TableType { TableType::Table }

            /// Dispatches the viewer with the key and value types of the selected table.
            pub fn view<T: ?Sized + TableViewer<R>, R>(&self, visitor: &T) -> Result<R, T::Error> {
                match self { $(Self::$name => visitor.view::<$name>(),)+ }
            }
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

impl TableInfo for Tables {
    /// Uses the original on-disk table name.
    fn name(&self) -> &'static str {
        self.name()
    }
    /// Reflects the single-value schema used by all three tables.
    fn is_dupsort(&self) -> bool {
        self.is_dupsort()
    }
}

impl TableSet for Tables {
    /// Enumerates the tables used when the database is opened.
    fn tables() -> Box<dyn Iterator<Item = Box<dyn TableInfo>>> {
        Box::new(Self::ALL.iter().map(|t| Box::new(*t) as Box<dyn TableInfo>))
    }
}

impl std::fmt::Display for Tables {
    /// Displays the stable MDBX table name.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl std::str::FromStr for Tables {
    /// Reports names outside the Taiko table set as unknown.
    type Err = String;

    /// Resolves an exact, case-sensitive persisted name.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|table| table.name() == name)
            .ok_or_else(|| format!("unknown table: {name:?}"))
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
        let l1_block_height = U256::from(42);
        let l1_block_hash = B256::from([1u8; 32]);

        let rpc_l1_origin = RpcL1Origin {
            block_id: U256::from(42),
            l2_block_hash: B256::repeat_byte(0xac),
            l1_block_height: Some(l1_block_height),
            l1_block_hash: Some(l1_block_hash),
            build_payload_args_id: [2u8; 8],
            is_forced_inclusion: true,
            signature: [3u8; 65],
        };

        let stored_l1_origin: StoredL1Origin = rpc_l1_origin.clone().into();
        assert_eq!(stored_l1_origin.block_id, rpc_l1_origin.block_id);
        assert_eq!(stored_l1_origin.l2_block_hash, rpc_l1_origin.l2_block_hash);
        assert_eq!(stored_l1_origin.l1_block_height, l1_block_height);
        assert_eq!(stored_l1_origin.l1_block_hash, l1_block_hash);
        assert_eq!(stored_l1_origin.build_payload_args_id, rpc_l1_origin.build_payload_args_id);
        assert_eq!(stored_l1_origin.is_forced_inclusion, rpc_l1_origin.is_forced_inclusion);
        assert_eq!(stored_l1_origin.signature, rpc_l1_origin.signature);
    }
}
