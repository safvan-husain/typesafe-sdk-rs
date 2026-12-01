//! Async Rust client for the TypeSafe AI API.
#![doc = include_str!("../README.md")]

mod client;
mod types;

pub use client::{ClientConfig, Error, RequestOptions, TypeSafeClient};
pub use reqwest::header;
pub use types::*;
