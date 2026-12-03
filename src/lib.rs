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
/// Typed entries use `noul`, `choice`, `score`, or `box` and generate
/// `run_questions(client, state)` and a `QuestionKey` enum. Each has
/// `instructions` and can use
/// `handle: |answer| -> Output { ... }` to convert its typed answer.
/// Noul accepts optional `criteria: { yes: ..., no: ... }`. Choice takes a
/// `ChoiceCriteria` expression and Score takes an iterable of rubric entries.
/// Box takes instructions and returns coordinates.
///
/// Optional settings, in order, are `input: name: Type;`, `model: expr;`,
/// `assets: expr;`, and `on_lookup_error: |error| { ... };`. Input adds an
/// argument to the runner and can be used in the request and handlers. Assets
/// are an iterable of (reference, image) pairs. A reference must appear in the
/// state, instructions, or criteria.
///
/// The runner returns one error for the request or lookup. Answer handlers run
/// only after all lookups succeed. A `dynamic: expr;` group replaces the fixed
/// entries with runtime (key, question) pairs and returns a map of answers.
///
/// With `key: question_expression` entries, the macro still generates
/// `build_questions` and `read_answers`, and each answer field is an
/// `Option<&Answer>`. Destructure `QuestionAnswers` without `..` to account for
/// every question at compile time. Generated items are private to the invoking module.
#[macro_export]
macro_rules! define_questions {
    (@options [$($opts:tt)*] input: $input:ident: $ty:ty; $($rest:tt)+) => {
        $crate::define_questions!(@options [$($opts)* input $input: $ty;] $($rest)+);
    };
    (@options [$($opts:tt)*] model: $model:expr; $($rest:tt)+) => {
        $crate::define_questions!(@options [$($opts)* model $model;] $($rest)+);
    };
    (@options [$($opts:tt)*] assets: $assets:expr; $($rest:tt)+) => {
        $crate::define_questions!(@options [$($opts)* assets $assets;] $($rest)+);
    };
    (@options [$($opts:tt)*] on_lookup_error: |$error:ident| $body:block; $($rest:tt)+) => {
        $crate::define_questions!(@options [$($opts)* on_error |$error| $body;] $($rest)+);
    };
    (@options $opts:tt $key:ident: $kind:ident { instructions: $($entry:tt)* } $($rest:tt)*) => {
        $crate::define_questions!(@entries $opts [] $key: $kind { instructions: $($entry)* } $($rest)*, @end);
    };
    (@options $opts:tt dynamic: $questions:expr;) => {
        $crate::define_questions!(@dynamic $opts $questions);
    };

    (@entries $opts:tt [$($entries:tt)+] $(,)* @end) => {
        $crate::define_questions!(@typed $opts $($entries)+);
    };
    (@entries $opts:tt [$($entries:tt)*] $key:ident: noul {
        instructions: $instructions:expr,
        criteria: { $($criterion:ident: $value:expr),+ $(,)? }
        $(, handle: |$answer:ident| -> $output:ty $body:block)? $(,)?
    }, $($rest:tt)*) => {
        $crate::define_questions!(@entries $opts [$($entries)*
            ($key noul [$crate::Question::Noul {
                instructions: ($instructions).into(),
                criteria: Some($crate::NoulCriteria {
                    $($criterion: Some(($value).into())),+,
                    ..$crate::NoulCriteria::default()
                }),
            }] [$(|$answer| -> $output $body)?])
        ] $($rest)*);
    };
    (@entries $opts:tt [$($entries:tt)*] $key:ident: $kind:ident {
        instructions: $instructions:expr
        $(, criteria: $criteria:expr)?
        $(, handle: |$answer:ident| -> $output:ty $body:block)? $(,)?
    }, $($rest:tt)*) => {
        $crate::define_questions!(@entries $opts [$($entries)*
            ($key $kind [$crate::define_questions!(@question $kind $instructions $(, $criteria)?)]
                [$(|$answer| -> $output $body)?])
        ] $($rest)*);
    };

    (@typed [
        $(input $input:ident: $input_type:ty;)?
        $(model $model:expr;)?
        $(assets $assets:expr;)?
        $(on_error |$error:ident| $on_error:block;)?
    ] $(($key:ident $kind:ident [$question:expr]
        [$(|$answer:ident| -> $output:ty $body:block)?]))+) => {
        $crate::define_questions!(@keys $($key),+);

        #[cfg(test)]
        #[allow(dead_code)]
        fn build_live_question_request(
            state: $crate::__JsonValue,
            expected_keys: &[QuestionKey],
            $($input: $input_type,)?
        ) -> $crate::SystemOneRequest {
            let mut request = $crate::define_questions!(@typed_request state [ $($model)? ] [ $($assets)? ]
                $(($key, $question)),+
            );
            request.questions.retain(|key, _| {
                expected_keys.iter().any(|expected| expected.as_str() == key)
            });
            request
        }

        #[allow(dead_code)] // Consumers can explicitly ignore answer fields.
        struct QuestionAnswers {
            $($key: $crate::define_questions!(@output $kind $($output)?)),+
        }

        async fn run_questions(
            client: &$crate::TypeSafeClient,
            state: impl Into<$crate::__JsonValue>,
            $($input: $input_type,)?
        ) -> ::core::result::Result<QuestionAnswers, $crate::RunQuestionsError> {
            let request = $crate::define_questions!(@typed_request state [ $($model)? ] [ $($assets)? ]
                $(($key, $question)),+
            );
            let mut result = client.system_one(request).await?;
            let answers: ::core::result::Result<_, $crate::AnswerLookupError> = (|| {
                $(let $key = result.__take_answer::<$crate::define_questions!(@answer_type $kind)>(
                    QuestionKey::$key.as_str(),
                )?;)+
                Ok(QuestionAnswers {
                    $($key: $crate::define_questions!(@handle $kind, $key
                        $(, |$answer| -> $output $body)?
                    )),+
                })
            })();
            $(let answers = answers.inspect_err(|$error| $on_error);)?
            Ok(answers?)
        }
    };

    (@dynamic [
        $(input $input:ident: $input_type:ty;)?
        $(model $model:expr;)?
        $(assets $assets:expr;)?
        $(on_error |$error:ident| $on_error:block;)?
    ] $questions:expr) => {
        async fn run_questions(
            client: &$crate::TypeSafeClient,
            state: impl Into<$crate::__JsonValue>,
            $($input: $input_type,)?
        ) -> ::core::result::Result<
            ::std::collections::BTreeMap<::std::string::String, $crate::Answer>,
            $crate::RunQuestionsError,
        > {
            let request = $crate::SystemOneRequest::new(state, $questions);
            let request = $crate::define_questions!(@configure request [ $($model)? ] [ $($assets)? ]);
            let expected = request.__question_kinds();
            let result = client.system_one(request).await?;
            let answers = result.__take_dynamic_answers(expected);
            $(let answers = answers.inspect_err(|$error| $on_error);)?
            Ok(answers?)
        }
    };

    (@typed_request $state:ident $model:tt $assets:tt $(($key:ident, $question:expr)),+) => {{
        let request = $crate::SystemOneRequest::new(
            $state,
            [$((QuestionKey::$key.as_str(), $question)),+],
        );
        $crate::define_questions!(@configure request $model $assets)
    }};

    (@configure $request:ident [$($model:expr)?] [$($assets:expr)?]) => {{
        $(let $request = $request.with_model($model);)?
        $(let $request = ($assets).into_iter().fold($request, |request, (reference, image)| {
            request.with_asset(reference, image)
        });)?
        $request
    }};

    (@options [] $($key:ident: $question:expr),+ $(,)?) => {
        $crate::define_questions!(@keys $($key),+);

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

    (@keys $($key:ident),+) => {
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
    };

    (@question noul $instructions:expr) => { $crate::noul($instructions) };
    (@question choice $instructions:expr, $criteria:expr) => { $crate::choice($instructions, $criteria) };
    (@question score $instructions:expr, $criteria:expr) => { $crate::score($instructions, $criteria) };
    (@question box $instructions:expr) => { $crate::box_question($instructions) };

    (@answer_type noul) => { $crate::NoulAnswer };
    (@answer_type choice) => { $crate::ChoiceAnswer };
    (@answer_type score) => { $crate::ScoreAnswer };
    (@answer_type box) => { $crate::BoxAnswer };

    (@output $kind:ident) => { $crate::define_questions!(@answer_type $kind) };
    (@output $kind:ident $output:ty) => { $output };

    (@handle $kind:ident, $value:expr) => { $value };
    (@handle $kind:ident, $value:expr, |$answer:ident| -> $output:ty $body:block) => {
        (|$answer: $crate::define_questions!(@answer_type $kind)| -> $output { $body })($value)
    };

    (@$stage:ident $($rest:tt)*) => {
        compile_error!("Invalid define_questions! syntax. Check the question kind, fields, and option order.");
    };

    ($($input:tt)+) => {
        $crate::define_questions!(@options [] $($input)+);
    };
}

/// Defines ignored live tests beside a typed [`define_questions!`] invocation.
///
/// Each case sends only the questions in its required `expect` block using
/// `TYPESAFE_API_KEY`. An optional top-level `expect: { ... },` before the cases
/// adds checks for the questions selected by each case. Both blocks check raw
/// answers from the same request. Failures report every failed comparison.
///
/// Use `noul { yes > 0.75, no < 0.30 }` to check either or both probabilities.
/// Noul `confidence` is the larger of the yes and no probabilities.
/// For other answers use checks such as `choice { choice == "billing", confidence >= 0.7 }`,
/// `score { score >= 0.5 }`, or `box { left >= 0.0, right <= 1.0 }`.
/// Box also supports `top`, `bottom` and `confidence`. A confidence check requires
/// the API to return a confidence value. The shorthand `=> > 0.75` checks Noul yes.
///
/// Provide `input: value,` after `state` if the questions require a typed input.
/// Run explicitly with `cargo test live_typesafe -- --ignored`. Add
/// `--show-output` to see the scores from passing checks as well.
#[macro_export]
macro_rules! live_typesafe_cases {
    (@collect $result:ident, $failures:ident, $scope:literal, $key:expr, $kind:ident {
        $($field:ident $comparison:tt $expected:expr),+ $(,)?
    }) => {{
        let key = $key;
        match $crate::__live_answer::<$crate::define_questions!(@answer_type $kind)>(&$result, key) {
            Ok(answer) => {
                $(
                    let field = stringify!($field);
                    match $crate::live_typesafe_cases!(@field $kind $field, answer) {
                        Some(actual) => {
                            let expected = $expected;
                            let comparison = stringify!($comparison);
                            if actual $comparison expected {
                                eprintln!("[{}] {key}.{field}: got {actual:?}", $scope);
                            } else {
                                $failures.push(format!(
                                    "[{}] {key}.{field}: expected {comparison} {expected:?}, got {actual:?}",
                                    $scope,
                                ));
                            }
                        }
                        None => $failures.push(format!("[{}] {key}.{field}: value missing", $scope)),
                    }
                )+
            }
            Err(error) => $failures.push(format!("[{}] {error}", $scope)),
        }
    }};

    (@field noul yes, $answer:ident) => { Some($answer.probability()) };
    (@field noul no, $answer:ident) => { Some(1.0 - $answer.probability()) };
    (@field noul confidence, $answer:ident) => {{
        let yes = $answer.probability();
        Some(yes.max(1.0 - yes))
    }};
    (@field choice choice, $answer:ident) => { Some($answer.choice.as_str()) };
    (@field box confidence, $answer:ident) => { $answer.confidence };
    (@field box $field:ident, $answer:ident) => { Some($answer.coordinates.$field) };
    (@field $kind:ident $field:ident, $answer:ident) => { Some($answer.$field) };

    (@global $result:ident, $selected:ident, $failures:ident, []) => {};
    (@global $result:ident, $selected:ident, $failures:ident, [{
        $($key:path => $kind:ident {
            $($field:ident $comparison:tt $expected:expr),+ $(,)?
        }),+ $(,)?
    }]) => {
        $(
            let key: QuestionKey = $key;
            let key = key.as_str();
            if $selected.iter().any(|selected| selected.as_str() == key) {
                $crate::live_typesafe_cases!(@collect $result, $failures, "global", key, $kind {
                    $($field $comparison $expected),+
                });
            }
        )+
    };

    (@cases $global:tt $(
        $case:ident {
            state: $state:expr,
            $(input: $input:expr,)?
            expect: {
                $($key:path => $kind:ident {
                    $($field:ident $comparison:tt $expected:expr),+ $(,)?
                }),+ $(,)?
            } $(,)?
        }
    ),+ $(,)?) => {
        #[cfg(test)]
        mod live_typesafe {
            use super::*;

            pub(super) fn check_global_expectations(
                _result: &$crate::SystemOneResult,
                _selected: &[QuestionKey],
                _failures: &mut ::std::vec::Vec<::std::string::String>,
            ) {
                $crate::live_typesafe_cases!(@global _result, _selected, _failures, $global);
            }

            $(
                #[test]
                #[ignore = "makes a live TypeSafe API call"]
                fn $case() {
                    let selected = &[$($key),+];
                    let request = build_live_question_request($state, selected $(, $input)?);
                    let result = $crate::__run_live_questions(request);
                    let mut failures = ::std::vec::Vec::new();

                    $(
                        $crate::live_typesafe_cases!(@collect result, failures, "case", $key.as_str(), $kind {
                            $($field $comparison $expected),+
                        });
                    )+
                    check_global_expectations(&result, selected, &mut failures);

                    assert!(failures.is_empty(), "{}", failures.join("\n"));
                }
            )+
        }
    };

    (@cases $global:tt $(
        $case:ident {
            state: $state:expr,
            $(input: $input:expr,)?
            expect: { $($key:path => $comparison:tt $threshold:expr),+ $(,)? } $(,)?
        }
    ),+ $(,)?) => {
        $crate::live_typesafe_cases! {
            @cases $global
            $(
                $case {
                    state: $state,
                    $(input: $input,)?
                    expect: { $($key => noul { yes $comparison $threshold }),+ },
                }
            ),+
        }
    };

    (expect: $global:tt, $($cases:tt)+) => {
        $crate::live_typesafe_cases!(@cases [$global] $($cases)+);
    };

    (@$stage:ident $($rest:tt)*) => {
        compile_error!("Invalid live_typesafe_cases! syntax");
    };

    ($($cases:tt)+) => {
        $crate::live_typesafe_cases!(@cases [] $($cases)+);
    };
}

#[doc(hidden)]
pub fn __live_answer<T: __TypedAnswer>(
    result: &SystemOneResult,
    key: &str,
) -> Result<T, AnswerLookupError> {
    let answer = result
        .answers
        .get(key)
        .cloned()
        .ok_or_else(|| AnswerLookupError::Missing { key: key.into() })?;
    T::decode(answer).ok_or_else(|| AnswerLookupError::WrongType {
        key: key.into(),
        expected: T::KIND,
    })
}

#[doc(hidden)]
pub fn __run_live_questions(mut request: SystemOneRequest) -> SystemOneResult {
    if !request.assets.is_empty() {
        let questions = serde_json::to_value(&request.questions)
            .expect("could not serialize the live test questions");
        request.assets.retain(|alias, _| {
            !alias.is_empty() && client::has_asset_reference(&request.state, &questions, alias)
        });
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("could not start the TypeSafe test runtime");
    runtime.block_on(async {
        let client =
            TypeSafeClient::from_env().expect("could not configure the live TypeSafe client");
        client
            .system_one(request)
            .await
            .expect("live TypeSafe request failed")
    })
}
