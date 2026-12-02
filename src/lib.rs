//! Async Rust client for the TypeSafe AI API.
#![doc = include_str!("../README.md")]

mod client;
mod types;

pub use client::{ClientConfig, Error, RequestOptions, TypeSafeClient};
pub use reqwest::header;
#[doc(hidden)]
pub use serde_json::Value as __JsonValue;
pub use types::*;

/// Defines keyed questions.
///
/// Noul entries generate `run_questions(client, state)`, which sends the request
/// and returns `Result<QuestionAnswers, RunQuestionsError>`. Each answer field
/// is a `NoulAnswer` unless a `handle: |answer| -> Output { ... }` converts it.
/// `instructions` is required. Optional `criteria: { yes: ..., no: ... }`
/// accepts either or both criteria. Instructions and criteria accept strings
/// or other values convertible to JSON.
///
/// An optional leading `on_lookup_error: |error| { ... };` receives a reference
/// to the first missing or wrong-kind answer error. Answer handlers run after
/// every lookup succeeds.
///
/// With `key: question_expression` entries, the macro still generates
/// `build_questions` and `read_answers`, and each answer field is an
/// `Option<&Answer>`. Destructure `QuestionAnswers` without `..` to account for
/// every question at compile time. Generated items are private to the invoking module.
#[macro_export]
macro_rules! define_questions {
    (on_lookup_error: |$error:ident| $on_error:block; $($questions:tt)+) => {
        $crate::define_questions!(@noul [|$error| $on_error] $($questions)+);
    };

    ($key:ident: noul { $($entry:tt)* } $($rest:tt)*) => {
        $crate::define_questions!(@noul [] $key: noul { $($entry)* } $($rest)*);
    };

    (@noul [$(|$error:ident| $on_error:block)?] $($key:ident: noul {
        instructions: $instructions:expr
        $(, criteria: { $($criterion:ident: $criterion_value:expr),+ $(,)? })?
        $(, handle: |$answer:ident| -> $output:ty $body:block)?
        $(,)?
    }),+ $(,)?) => {
        #[allow(dead_code)] // Consumers can explicitly ignore answer fields.
        struct QuestionAnswers {
            $($key: $crate::define_questions!(@output $($output)?)),+
        }

        async fn run_questions(
            client: &$crate::TypeSafeClient,
            state: impl Into<$crate::__JsonValue>,
        ) -> ::core::result::Result<QuestionAnswers, $crate::RunQuestionsError> {
            fn read_answers(
                result: &$crate::SystemOneResult,
            ) -> ::core::result::Result<QuestionAnswers, $crate::AnswerLookupError> {
                $(let $key = result.noul(stringify!($key))?;)+
                Ok(QuestionAnswers {
                    $($key: $crate::define_questions!(@handle $key
                        $(, |$answer| -> $output $body)?
                    )),+
                })
            }

            let request = $crate::SystemOneRequest::new(state, [$(
                (stringify!($key), $crate::Question::Noul {
                    instructions: ($instructions).into(),
                    criteria: $crate::define_questions!(@criteria $($($criterion: $criterion_value),+)?),
                }),
            )+]);
            let result = client.system_one(request).await?;
            let answers = read_answers(&result);
            $(let answers = answers.inspect_err(|$error| $on_error);)?
            Ok(answers?)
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
    (@criteria $($criterion:ident: $value:expr),+) => {
        ::core::option::Option::Some($crate::NoulCriteria {
            $($criterion: ::core::option::Option::Some(($value).into())),+,
            ..$crate::NoulCriteria::default()
        })
    };

    (@output) => { $crate::NoulAnswer };
    (@output $output:ty) => { $output };

    (@handle $value:expr) => { $value };
    (@handle $value:expr, |$answer:ident| -> $output:ty $body:block) => {
        (|$answer: $crate::NoulAnswer| -> $output { $body })($value)
    };
}
