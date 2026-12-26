#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
#![cfg_attr(test, allow(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko block assembly, execution, and transaction-selection components.
/// Block assembler implementation for Taiko payloads.
pub mod assembler;
/// EVM and block-construction configuration for Taiko execution.
pub mod config;
/// Prover helpers for executing derived candidate blocks.
#[cfg(feature = "prover")]
pub mod derived_block;
/// Block execution strategy and anchor pre-execution logic.
pub mod executor;
/// Executor factory wiring for Taiko block execution.
pub mod factory;
/// Executor adapter for prover hooks and builds without reth's standard-library executor.
#[cfg(any(feature = "prover", not(feature = "std")))]
mod guest_executor;
/// Shared test utilities for zk gas integration tests.
#[cfg(any(test, feature = "test-utils"))]
pub mod testutil;
/// Shared transaction-selection primitives used by block and RPC flows.
#[cfg(feature = "net")]
pub mod tx_selection;
