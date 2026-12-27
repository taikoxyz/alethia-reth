#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
#![cfg_attr(test, allow(missing_docs, clippy::missing_docs_in_private_items))]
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
/// Taiko-specific handler behavior for fee sharing and anchor processing.
pub mod handler;
/// Taiko hardfork spec identifiers and conversions.
pub mod spec;
/// Fork-scoped zk gas schedules for Taiko consensus.
pub mod zk_gas;
