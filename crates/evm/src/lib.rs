#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko EVM extensions, handlers, and fork-spec adapters.
pub mod alloy;
pub mod evm;
/// Taiko transaction execution integration points.
pub mod execution;
/// Factory wiring for Taiko EVM builders.
pub mod factory;
pub mod handler;
mod precompiles;
pub mod spec;
pub mod zk_gas;
