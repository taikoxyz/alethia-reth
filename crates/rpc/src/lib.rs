#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
#![cfg_attr(test, allow(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko RPC namespace extensions for engine and `eth` APIs.

/// Generate both bindings from one wire definition. Reth ships a server-only fork of
/// jsonrpsee, while downstream clients use the published jsonrpsee client traits.
macro_rules! taiko_rpc {
    ($namespace:literal, $client:ident $(, bounds($($server_bounds:tt)*) ($($client_bounds:tt)*))?;
        $(client_payload($wire:path as $alias:ident);)?
        $(#[$docs:meta])* pub trait $api:ident $(<$param:ident: $bound:path>)? {
            $($(#[$attr:meta])* $($method:ident)+ (&self $($args:tt)*) -> RpcResult<$result:ty>;)*
        }
    ) => {
        #[jsonrpsee::proc_macros::rpc(server, namespace = $namespace $(, server_bounds($($server_bounds)*))?)]
        $(#[$docs])*
        pub trait $api $(<$param: $bound>)? {
            $($(#[$attr])* $($method)+ (&self $($args)*) -> RpcResult<$result>;)*
        }

        #[cfg(feature = "client")]
        pub use client::$client;

        /// Isolate the client macro's generated paths from reth's server types.
        #[cfg(feature = "client")]
        mod client {
            use super::*;
            $(use $wire as $alias;)?
            /// Client runtime expected by the published RPC macro.
            mod jsonrpsee {
                pub use jsonrpsee_client_core as core;
            }

            #[jsonrpsee_client_macros::rpc(client, namespace = $namespace $(, client_bounds($($client_bounds)*))?)]
            $(#[$docs])*
            pub trait $api $(<$param: $bound>)? {
                $($(#[$attr])* $($method)+ (&self $($args)*) -> RpcResult<$result>;)*
            }
        }
    };
}

/// Proof-history backed `debug_` namespace witness overrides.
pub mod debug;
/// Engine API extensions and validator/builder wiring.
pub mod engine;
/// Taiko `eth` namespace extensions and custom RPC methods.
pub mod eth;
/// Proof-history backed state provider factory for RPC witness generation.
pub mod proof_state;
