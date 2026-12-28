#![cfg_attr(not(test), deny(missing_docs, clippy::missing_docs_in_private_items))]
//! Shared primitive types used across Alethia Reth crates.
pub mod addresses;
#[cfg(feature = "net")]
pub mod engine;
pub mod etna;
pub mod extra_data;
pub mod payload;
pub mod transaction;

pub use extra_data::{
    ETNA_BASEFEE_SHARING_PCTG, ETNA_EXTRA_DATA_LEN, SHASTA_EXTRA_DATA_LEN,
    decode_shasta_basefee_sharing_pctg, decode_shasta_proposal_id,
};
