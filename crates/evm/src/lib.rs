#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko EVM extensions, handlers, and fork-spec adapters.
/// Taiko block-execution and system-call extensions.
pub mod alloy;
#[allow(clippy::module_inception)]
/// Native evm2 types and block-scoped Taiko state.
pub mod evm;
/// Taiko transaction execution integration points.
pub mod execution;
/// Factory wiring for Taiko EVM builders.
pub mod factory;
pub mod handler;
pub mod spec;
pub mod zk_gas;
