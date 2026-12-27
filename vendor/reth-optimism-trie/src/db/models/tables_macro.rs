/// Defines the tables of the proofs database: a marker type per table and the [`Tables`] enum of
/// all of them.
///
/// UPSTREAM-MIRROR(copy): reth@rev:28a437c `reth_db_api::tables`
///
/// reth's macro defines the tables of reth's own database. Its `Table` impls name their entry of
/// `reth_db_api::Tables`, which a table of another database has none of, so this copy leaves
/// `Table::TABLE` at its default and omits `tables_to_generic!`. It also omits the parts that only
/// reth's `db` command uses. Keep everything else in line with upstream.
///
/// [`Tables`]: super::Tables
macro_rules! proofs_tables {
    (@bool) => { false };
    (@bool $($t:tt)+) => { true };

    ($($(#[$attr:meta])* table $name:ident { type Key = $key:ty; type Value = $value:ty; $(type SubKey = $subkey:ty;)? } )*) => {
        $(
            $(#[$attr])*
            ///
            #[doc = concat!("Marker type representing a database table mapping [`", stringify!($key), "`] to [`", stringify!($value), "`].")]
            $(
                #[doc = concat!("\n\nThis table's `DUPSORT` subkey is [`", stringify!($subkey), "`].")]
            )?
            pub struct $name {
                _private: (),
            }

            impl fmt::Debug for $name {
                /// Never runs: a marker type has no values.
                fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                    unreachable!("this type cannot be instantiated")
                }
            }

            impl reth_db::table::Table for $name
            where
                $value: reth_db::table::Value + 'static
            {
                /// Name used to open the existing MDBX table.
                const NAME: &'static str = stringify!($name);
                /// Whether values with a common primary key are ordered by subkey.
                const DUPSORT: bool = proofs_tables!(@bool $($subkey)?);

                /// Lookup key whose encoding determines row order.
                type Key = $key;
                /// Record yielded for the matching key.
                type Value = $value;
            }

            $(
                impl DupSort for $name {
                    /// Sort key for values that share a primary key.
                    type SubKey = $subkey;
                }
            )?
        )*

        /// A table in the database.
        #[derive(Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Tables {
            $(
                #[doc = concat!("The [`", stringify!($name), "`] database table.")]
                $name,
            )*
        }

        impl Tables {
            /// All the tables in the database.
            pub const ALL: &'static [Self] = &[$(Self::$name,)*];

            /// Returns the name of the table as a string.
            pub const fn name(&self) -> &'static str {
                match self {
                    $(
                        Self::$name => stringify!($name),
                    )*
                }
            }

            /// Returns `true` if the table is a `DUPSORT` table.
            pub const fn is_dupsort(&self) -> bool {
                match self {
                    $(
                        Self::$name => proofs_tables!(@bool $($subkey)?),
                    )*
                }
            }
        }

        impl fmt::Debug for Tables {
            #[inline]
            /// Format a schema identifier without opening its table.
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.name())
            }
        }

        impl TableInfo for Tables {
            /// Name used to open the existing MDBX table.
            fn name(&self) -> &'static str {
                self.name()
            }

            /// Whether values with a common primary key are ordered by subkey.
            fn is_dupsort(&self) -> bool {
                self.is_dupsort()
            }
        }

        impl TableSet for Tables {
            /// Enumerate the tables required when opening a proof store.
            fn tables() -> Box<dyn Iterator<Item = Box<dyn TableInfo>>> {
                Box::new(Self::ALL.iter().map(|table| Box::new(*table) as Box<dyn TableInfo>))
            }
        }
    };
}
