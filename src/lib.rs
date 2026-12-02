//! Async Rust client for the TypeSafe AI API.
#![doc = include_str!("../README.md")]

mod client;
mod types;

pub use client::{ClientConfig, Error, RequestOptions, TypeSafeClient};
pub use reqwest::header;
pub use types::*;

/// Defines keyed questions and generates `build_questions` and `read_answers`.
///
/// `read_answers` borrows the response and returns a `QuestionAnswers` struct.
/// Each field corresponds to a question key and is `None` if the response
/// omitted that answer. Destructure without `..` to account for every question
/// at compile time. All generated items are private to the invoking module.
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

        #[allow(dead_code)] // Consumers can explicitly ignore answer fields.
        struct QuestionAnswers<'a> {
            $($key: ::core::option::Option<&'a $crate::Answer>),+
        }

        #[allow(dead_code)] // Consumers can continue using QuestionKey directly.
        fn read_answers(result: &$crate::SystemOneResult) -> QuestionAnswers<'_> {
            QuestionAnswers {
                $($key: result.answers.get(QuestionKey::$key.as_str())),+
            }
        }
    };
}
