#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! Taiko consensus validation rules and base-fee helpers.

pub mod anchor_constants;

pub mod eip4396;

#[cfg(feature = "full")]
pub mod validation;

#[cfg(not(feature = "full"))]
/// Fallback `validation` module that only re-exports anchor-related constants.
pub mod validation {
    pub use super::anchor_constants::*;
}
