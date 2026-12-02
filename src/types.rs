use std::collections::BTreeMap;

use base64::Engine;
use serde::{Deserialize, Deserializer, Serialize, de};
use serde_json::Value;

use crate::Error;

pub type Questions = BTreeMap<String, Question>;
pub type ChoiceCriteria = BTreeMap<String, Value>;

/// Criteria and instructions accept JSON text, objects, arrays, or null.
/// To include an image, use its reference in the JSON and attach it to the request.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Question {
    Noul {
        #[serde(default)]
        instructions: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        criteria: Option<NoulCriteria>,
    },
    Choice {
        #[serde(default)]
        instructions: Value,
        criteria: ChoiceCriteria,
    },
    Score {
        #[serde(default)]
        instructions: Value,
        criteria: Vec<Value>,
    },
    Box {
        #[serde(default)]
        instructions: Value,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct NoulCriteria {
    #[serde(rename = "true", skip_serializing_if = "Option::is_none")]
    pub yes: Option<Value>,
    #[serde(rename = "false", skip_serializing_if = "Option::is_none")]
    pub no: Option<Value>,
}

pub fn noul(instructions: impl Into<Value>) -> Question {
    Question::Noul {
        instructions: instructions.into(),
        criteria: None,
    }
}

pub fn choice(instructions: impl Into<Value>, criteria: ChoiceCriteria) -> Question {
    Question::Choice {
        instructions: instructions.into(),
        criteria,
    }
}

pub fn score(
    instructions: impl Into<Value>,
    criteria: impl IntoIterator<Item = impl Into<Value>>,
) -> Question {
    Question::Score {
        instructions: instructions.into(),
        criteria: criteria.into_iter().map(Into::into).collect(),
    }
}

/// Locate an object in an image. Use the `jev-preview` model.
pub fn box_question(instructions: impl Into<Value>) -> Question {
    Question::Box {
        instructions: instructions.into(),
    }
}

/// Raw PNG or JPEG bytes to send as a multipart asset.
#[derive(Clone)]
pub struct Image(pub(crate) Vec<u8>);

impl Image {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Result<Self, Error> {
        let bytes = bytes.into();
        if bytes.is_empty() {
            return Err(Error::InvalidRequest("Image data is empty".into()));
        }
        Ok(Self(bytes))
    }

    pub fn from_base64(text: &str) -> Result<Self, Error> {
        Self::new(base64::engine::general_purpose::STANDARD.decode(text)?)
    }

    pub(crate) fn content_type(&self) -> &'static str {
        if self.0.starts_with(b"\x89PNG\r\n\x1a\n") {
            "image/png"
        } else if self.0.starts_with(b"\xff\xd8\xff") {
            "image/jpeg"
        } else {
            "application/octet-stream"
        }
    }
}

#[derive(Clone)]
pub struct SystemOneRequest {
    pub state: Value,
    pub questions: Questions,
    pub model: Option<String>,
    /// Image references must occur in the state, instructions, or criteria.
    pub assets: BTreeMap<String, Image>,
    /// Additional top-level API fields, including explicit null values.
    pub extra: serde_json::Map<String, Value>,
}

impl SystemOneRequest {
    pub fn new<K>(
        state: impl Into<Value>,
        questions: impl IntoIterator<Item = (K, Question)>,
    ) -> Self
    where
        K: Into<String>,
    {
        Self {
            state: state.into(),
            questions: questions.into_iter().map(|(k, v)| (k.into(), v)).collect(),
            model: None,
            assets: BTreeMap::new(),
            extra: serde_json::Map::new(),
        }
    }

    pub fn with_model(mut self, model: impl Into<String>) -> Self {
        self.model = Some(model.into());
        self
    }

    pub fn with_asset(mut self, reference: impl Into<String>, image: Image) -> Self {
        self.assets.insert(reference.into(), image);
        self
    }
}

/// Results are keyed by the names from the request.
#[derive(Debug, Clone, Deserialize)]
pub struct SystemOneResult {
    pub model: String,
    pub answers: BTreeMap<String, Answer>,
    pub usage: Usage,
}

impl SystemOneResult {
    /// Looks up the Noul answer for a question key.
    ///
    /// Returns an error if the key is missing or contains a different answer type.
    pub fn noul(&self, key: &str) -> Result<NoulAnswer, AnswerLookupError> {
        match self.answers.get(key) {
            Some(Answer::Noul { noul }) => Ok(NoulAnswer { probability: *noul }),
            Some(_) => Err(AnswerLookupError::WrongType {
                key: key.into(),
                expected: "noul",
            }),
            None => Err(AnswerLookupError::Missing { key: key.into() }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AnswerLookupError {
    #[error("No answer for question {key:?}")]
    Missing { key: String },
    #[error("Expected a {expected} answer for question {key:?}")]
    WrongType { key: String, expected: &'static str },
}

/// The request or answer lookup failed in a generated question runner.
#[derive(Debug, thiserror::Error)]
pub enum RunQuestionsError {
    #[error(transparent)]
    Request(#[from] Error),
    #[error(transparent)]
    AnswerLookup(#[from] AnswerLookupError),
}

/// A Noul answer with the probability of a yes response.
#[derive(Debug, Clone, Copy)]
pub struct NoulAnswer {
    probability: f64,
}

impl NoulAnswer {
    pub fn probability(&self) -> f64 {
        self.probability
    }

    /// Returns whether the probability of yes is strictly greater than the threshold.
    pub fn is_true(&self, threshold: f64) -> bool {
        self.probability > threshold
    }

    /// Returns whether the probability of no is strictly greater than the threshold.
    pub fn is_false(&self, threshold: f64) -> bool {
        1.0 - self.probability > threshold
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Answer {
    Noul {
        noul: f64,
    },
    Choice {
        choice: String,
        confidence: f64,
        probabilities: BTreeMap<String, f64>,
    },
    Score {
        score: f64,
        confidence: f64,
        #[serde(deserialize_with = "deserialize_score_indices")]
        legend: BTreeMap<usize, Value>,
        #[serde(deserialize_with = "deserialize_score_indices")]
        probabilities: BTreeMap<usize, f64>,
    },
    Box {
        #[serde(rename = "box")]
        coordinates: BoxCoordinates,
        confidence: Option<f64>,
    },
}

/// The selected label and its probabilities.
#[derive(Debug, Clone)]
pub struct ChoiceAnswer {
    pub choice: String,
    pub confidence: f64,
    pub probabilities: BTreeMap<String, f64>,
}

/// The score and its rubric.
#[derive(Debug, Clone)]
pub struct ScoreAnswer {
    pub score: f64,
    pub confidence: f64,
    pub legend: BTreeMap<usize, Value>,
    pub probabilities: BTreeMap<usize, f64>,
}

/// The coordinates returned for an image region.
#[derive(Debug, Clone)]
pub struct BoxAnswer {
    pub coordinates: BoxCoordinates,
    pub confidence: Option<f64>,
}

// Used by the exported question macro to move answers into typed fields.
#[doc(hidden)]
pub trait __TypedAnswer: Sized {
    const KIND: &'static str;
    fn decode(answer: Answer) -> Option<Self>;
}

macro_rules! typed_answer {
    ($name:ident, $kind:literal, $pattern:pat => $answer:expr) => {
        impl __TypedAnswer for $name {
            const KIND: &'static str = $kind;

            fn decode(answer: Answer) -> Option<Self> {
                match answer {
                    $pattern => Some($answer),
                    _ => None,
                }
            }
        }
    };
}

typed_answer!(NoulAnswer, "noul", Answer::Noul { noul } => Self { probability: noul });
typed_answer!(ChoiceAnswer, "choice", Answer::Choice { choice, confidence, probabilities } =>
    Self { choice, confidence, probabilities });
typed_answer!(ScoreAnswer, "score", Answer::Score { score, confidence, legend, probabilities } =>
    Self { score, confidence, legend, probabilities });
typed_answer!(BoxAnswer, "box", Answer::Box { coordinates, confidence } =>
    Self { coordinates, confidence });

impl SystemOneResult {
    #[doc(hidden)]
    pub fn __take_answer<T: __TypedAnswer>(&mut self, key: &str) -> Result<T, AnswerLookupError> {
        let answer = self
            .answers
            .remove(key)
            .ok_or_else(|| AnswerLookupError::Missing { key: key.into() })?;
        T::decode(answer).ok_or_else(|| AnswerLookupError::WrongType {
            key: key.into(),
            expected: T::KIND,
        })
    }

    #[doc(hidden)]
    pub fn __take_dynamic_answers(
        mut self,
        expected_kinds: BTreeMap<String, &'static str>,
    ) -> Result<BTreeMap<String, Answer>, AnswerLookupError> {
        expected_kinds
            .into_iter()
            .map(|(key, expected)| {
                let answer = self
                    .answers
                    .remove(&key)
                    .ok_or_else(|| AnswerLookupError::Missing { key: key.clone() })?;
                let kind = match &answer {
                    Answer::Noul { .. } => "noul",
                    Answer::Choice { .. } => "choice",
                    Answer::Score { .. } => "score",
                    Answer::Box { .. } => "box",
                };
                if kind != expected {
                    return Err(AnswerLookupError::WrongType { key, expected });
                }
                Ok((key, answer))
            })
            .collect()
    }
}

impl SystemOneRequest {
    #[doc(hidden)]
    pub fn __question_kinds(&self) -> BTreeMap<String, &'static str> {
        self.questions
            .iter()
            .map(|(key, question)| {
                let kind = match question {
                    Question::Noul { .. } => "noul",
                    Question::Choice { .. } => "choice",
                    Question::Score { .. } => "score",
                    Question::Box { .. } => "box",
                };
                (key.clone(), kind)
            })
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct BoxCoordinates {
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelCard {
    pub name: String,
    pub description: String,
    pub release_date: String,
}

// Serde buffers tagged enum data, so JSON object keys arrive as strings here.
fn deserialize_score_indices<'de, D, T>(deserializer: D) -> Result<BTreeMap<usize, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    BTreeMap::<String, T>::deserialize(deserializer)?
        .into_iter()
        .map(|(key, value)| {
            key.parse()
                .map(|index| (index, value))
                .map_err(de::Error::custom)
        })
        .collect()
}
