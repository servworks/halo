//! Plugin SDK for building modular Halo service plugins (core + optional `bff` and `web` targets).

pub use halo_core;
pub use halo_protocol;

#[cfg(feature = "bff")]
pub mod bff;

#[cfg(feature = "web")]
pub mod kit;

#[cfg(feature = "web")]
pub mod web;
