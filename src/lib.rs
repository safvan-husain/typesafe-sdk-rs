//! Async Rust client for the TypeSafe AI API.
#![doc = include_str!("../README.md")]

mod client;
mod types;

pub use client::{ClientConfig, Error, RequestOptions, TypeSafeClient};
pub use reqwest::header;
pub use types::*;

/// Defines keyed questions and generates `build_questions` and `read_answers`.
///
/// With `key: noul { instructions: ... }` entries, each answer field is a
/// `Result<NoulAnswer, AnswerLookupError>`. Add an optional
/// `handle: |answer| -> Output { ... }` to transform a successful answer into
/// `Output`. The handler runs only when the lookup succeeds.
///
/// With `key: question_expression` entries, each answer field is an
/// `Option<&Answer>`. Destructure `QuestionAnswers` without `..` to account for
/// every question at compile time. Generated items are private to the invoking module.
#[macro_export]
macro_rules! define_questions {
    ($($key:ident: noul {
        instructions: $instructions:expr
        $(, criteria: $criteria:expr)?
        $(, handle: |$answer:ident| -> $output:ty $body:block)?
        $(,)?
    }),+ $(,)?) => {
        $crate::define_questions!(@request $($key: $crate::Question::Noul {
            instructions: ($instructions).into(),
            criteria: $crate::define_questions!(@criteria $($criteria)?),
        }),+);

        #[allow(dead_code)] // Consumers can explicitly ignore answer fields.
        struct QuestionAnswers {
            $($key: ::core::result::Result<
                $crate::define_questions!(@output $($output)?),
                $crate::AnswerLookupError,
            >),+
        }

        #[allow(dead_code)] // Consumers can continue using QuestionKey directly.
        fn read_answers(result: &$crate::SystemOneResult) -> QuestionAnswers {
            QuestionAnswers {
                $($key: $crate::define_questions!(@lookup
                    result.noul(QuestionKey::$key.as_str())
                    $(, |$answer| -> $output $body)?
                )),+
            }
        }
    };

    ($($key:ident: $question:expr),+ $(,)?) => {
        $crate::define_questions!(@request $($key: $question),+);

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

    (@request $($key:ident: $question:expr),+) => {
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

    (@criteria) => { ::core::option::Option::None };
    (@criteria $criteria:expr) => { $criteria };

    (@output) => { $crate::NoulAnswer };
    (@output $output:ty) => { $output };

    (@lookup $lookup:expr) => { $lookup };
    (@lookup $lookup:expr, |$answer:ident| -> $output:ty $body:block) => {
        ($lookup).map(|$answer: $crate::NoulAnswer| -> $output { $body })
    };
}
