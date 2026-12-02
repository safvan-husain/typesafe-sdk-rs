//! Async Rust client for the TypeSafe AI API.
#![doc = include_str!("../README.md")]

mod client;
mod types;

pub use client::{ClientConfig, Error, RequestOptions, TypeSafeClient};
pub use reqwest::header;
pub use types::*;

/// Defines keyed questions, their key enum, and a builder for request entries.
///
/// The generated `QuestionKey` and `build_questions` items are private to the
/// module where this macro is invoked.
#[macro_export]
macro_rules! define_questions {
    ($($key:ident: $question:expr),+ $(,)?) => {
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy)]
        enum QuestionKey {
            $($key),+
        }

        impl QuestionKey {
            const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$key => stringify!($key)),+
                }
            }
        }

        fn build_questions() -> impl IntoIterator<Item = (&'static str, $crate::Question)> {
            [$((QuestionKey::$key.as_str(), $question)),+]
        }
    };
}
