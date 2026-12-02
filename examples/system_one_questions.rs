//! TypeSafe SDK SystemOne macro examples. Running this example makes no API calls.

#![allow(dead_code)]

fn main() {}

mod all_question_kinds {
    use serde_json::{Value, json};
    use typesafe_sdk::{
        BoxAnswer, ChoiceAnswer, ChoiceCriteria, Image, NoulAnswer, RunQuestionsError, ScoreAnswer,
        TypeSafeClient, define_questions,
    };

    const IMAGE_REFERENCE: &str = "<photo>";

    define_questions! {
        input: image: Image;
        model: "jev-preview";
        assets: [(IMAGE_REFERENCE, image)];

        yes_or_no: noul {
            instructions: "",
        },
        pick_one: choice {
            instructions: "",
            criteria: ChoiceCriteria::new(),
        },
        rating: score {
            instructions: "",
            criteria: Vec::<String>::new(),
        },
        region: box {
            instructions: "",
        },
    }

    // Fill in the prompts, at least one choice and at least two score levels
    // before calling this example against the API.
    async fn ask(
        client: &TypeSafeClient,
        state: Value,
        image: Image,
    ) -> Result<(NoulAnswer, ChoiceAnswer, ScoreAnswer, BoxAnswer), RunQuestionsError> {
        let state = json!({ "context": state, "image": IMAGE_REFERENCE });
        let QuestionAnswers {
            yes_or_no,
            pick_one,
            rating,
            region,
        } = run_questions(client, state, image).await?;
        Ok((yes_or_no, pick_one, rating, region))
    }
}

mod runtime_choices {
    use std::ops::RangeInclusive;

    use serde_json::Value;
    use typesafe_sdk::{ChoiceCriteria, RunQuestionsError, TypeSafeClient, define_questions};

    struct ChoiceInput {
        question: String,
        choices: ChoiceCriteria,
    }

    define_questions! {
        input: input: ChoiceInput;

        selection: choice {
            instructions: input.question,
            criteria: input.choices,
            handle: |answer| -> String { answer.choice },
        },
    }

    fn numbered_choices(numbers: RangeInclusive<u8>) -> ChoiceCriteria {
        numbers
            .map(|number| {
                (
                    number.to_string(),
                    format!("Exactly {number} date mentions").into(),
                )
            })
            .collect()
    }

    async fn ask_for_number(
        client: &TypeSafeClient,
        state: Value,
    ) -> Result<String, RunQuestionsError> {
        ask_with_user_choices(
            client,
            state,
            "How many dates are mentioned?".into(),
            numbered_choices(1..=9),
        )
        .await
    }

    // Both the prompt and the label-to-description map can come from the user.
    async fn ask_with_user_choices(
        client: &TypeSafeClient,
        state: Value,
        question: String,
        choices: ChoiceCriteria,
    ) -> Result<String, RunQuestionsError> {
        let input = ChoiceInput { question, choices };
        let answers = run_questions(client, state, input).await?;
        Ok(answers.selection)
    }
}

mod runtime_question_keys {
    use std::collections::BTreeMap;

    use serde_json::Value;
    use typesafe_sdk::{Answer, RunQuestionsError, TypeSafeClient, define_questions, noul};

    define_questions! {
        input: prompts: BTreeMap<String, String>;
        dynamic: prompts.into_iter().map(|(key, prompt)| (key, noul(prompt)));
    }

    // The user supplies the keys as well as the prompts.
    async fn ask(
        client: &TypeSafeClient,
        state: Value,
        prompts: BTreeMap<String, String>,
    ) -> Result<BTreeMap<String, Answer>, RunQuestionsError> {
        run_questions(client, state, prompts).await
    }
}

mod date_reference {
    use typesafe_sdk::define_questions;

    #[cfg(test)]
    use serde_json::json;

    define_questions! {
        mentions_date: noul {
            instructions: "Does the message refer to a calendar date?",
            handle: |answer| -> bool { answer.is_true(0.5) },
        },
        mentions_order_number: noul {
            instructions: "Does the message contain an order number?",
        },
    }

    #[test]
    fn request_contains_only_the_expected_questions() {
        let request = build_live_question_request(
            json!({ "message": "Book me for November 12, 2026." }),
            &[QuestionKey::mentions_date],
        );
        let keys: Vec<_> = request.questions.keys().map(String::as_str).collect();
        assert_eq!(keys, ["mentions_date"]);
    }

    // cargo test --example system_one_questions live_typesafe -- --ignored
    typesafe_sdk::live_typesafe_cases! {
        appointment_date {
            state: json!({ "message": "Book me for November 12, 2026." }),
            expect: {
                QuestionKey::mentions_date => > 0.85,
            },
        },
        order_number {
            state: json!({ "message": "My order number is 12112026." }),
            expect: {
                QuestionKey::mentions_date => < 0.20,
                QuestionKey::mentions_order_number => > 0.85,
            },
        },
    }
}
