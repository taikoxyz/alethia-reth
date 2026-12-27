#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko block assembly, execution, and transaction-selection components.
pub mod assembler;
pub mod config;
#[cfg(feature = "prover")]
pub mod derived_block;
pub mod executor;
/// Executor factory wiring for Taiko block execution.
pub mod factory;
/// Executor adapter for prover hooks and builds without reth's standard-library executor.
#[cfg(any(feature = "prover", not(feature = "std")))]
mod guest_executor;
#[cfg(any(test, feature = "test-utils"))]
pub mod testutil;
#[cfg(feature = "net")]
pub mod tx_selection;
