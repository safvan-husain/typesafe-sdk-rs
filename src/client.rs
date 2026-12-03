use std::collections::BTreeMap;
use std::env;
use std::time::{Duration, SystemTime};

use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderValue, RETRY_AFTER, USER_AGENT,
};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, StatusCode, Url};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;

use crate::{Image, ModelCard, Question, SystemOneRequest, SystemOneResult};

const SDK: &str = concat!("typesafe-sdk-rust/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Error)]
pub enum Error {
    #[error("Set TYPESAFE_API_KEY or provide an API key")]
    MissingApiKey,
    #[error("Invalid configuration: {0}")]
    InvalidConfig(String),
    #[error("Invalid request: {0}")]
    InvalidRequest(String),
    #[error("Invalid image base64: {0}")]
    InvalidBase64(#[from] base64::DecodeError),
    #[error("HTTP transport failed: {0}")]
    Transport(#[from] reqwest::Error),
    #[error("JSON serialization or deserialization failed: {0}")]
    Json(#[from] serde_json::Error),
    #[error("TypeSafe API returned {status} (request ID: {request_id:?})")]
    Api {
        status: StatusCode,
        request_id: Option<String>,
        body: String,
    },
}

/// Explicit settings take precedence over the corresponding environment variables.
#[derive(Default)]
pub struct ClientConfig {
    pub api_key: Option<String>,
    pub base_url: Option<String>,
    pub default_model: Option<String>,
    /// Timeout per attempt. Defaults to 10 seconds.
    pub timeout: Option<Duration>,
    /// Retries after the first attempt. Defaults to two.
    pub max_retries: Option<u32>,
    pub headers: HeaderMap,
}

/// Settings for an individual call.
#[derive(Default)]
pub struct RequestOptions {
    pub timeout: Option<Duration>,
    pub max_retries: Option<u32>,
    pub headers: HeaderMap,
}

#[derive(Clone)]
pub struct TypeSafeClient {
    http: Client,
    authorization: HeaderValue,
    base_url: String,
    default_model: String,
    timeout: Duration,
    max_retries: u32,
    headers: HeaderMap,
}

impl TypeSafeClient {
    pub fn new(api_key: impl Into<String>) -> Result<Self, Error> {
        Self::with_config(ClientConfig {
            api_key: Some(api_key.into()),
            ..Default::default()
        })
    }

    pub fn from_env() -> Result<Self, Error> {
        Self::with_config(ClientConfig::default())
    }

    pub fn with_config(config: ClientConfig) -> Result<Self, Error> {
        let key = config
            .api_key
            .or_else(|| env::var("TYPESAFE_API_KEY").ok())
            .filter(|key| !key.trim().is_empty())
            .ok_or(Error::MissingApiKey)?;
        let mut authorization = HeaderValue::from_str(&format!("Bearer {key}"))
            .map_err(|_| Error::InvalidConfig("Invalid authorization header value".into()))?;
        authorization.set_sensitive(true);

        let base_url = config
            .base_url
            .or_else(|| env::var("TYPESAFE_BASE_URL").ok())
            .unwrap_or_else(|| "https://api.typesafe.ai".into());
        let url = Url::parse(&base_url)
            .map_err(|error| Error::InvalidConfig(format!("Invalid base URL: {error}")))?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || url.query().is_some()
            || url.fragment().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::InvalidConfig(
                "Expected an HTTP(S) API base URL".into(),
            ));
        }
        let timeout = config.timeout.unwrap_or(Duration::from_secs(10));
        validate_timeout(timeout)?;

        Ok(Self {
            http: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            authorization,
            base_url: url.as_str().trim_end_matches('/').into(),
            default_model: config
                .default_model
                .or_else(|| env::var("TYPESAFE_DEFAULT_MODEL").ok())
                .unwrap_or_else(|| "jev-latest".into()),
            timeout,
            max_retries: config.max_retries.unwrap_or(2),
            headers: config.headers,
        })
    }

    pub async fn system_one(&self, request: SystemOneRequest) -> Result<SystemOneResult, Error> {
        self.system_one_with_options(request, RequestOptions::default())
            .await
    }

    pub async fn system_one_with_options(
        &self,
        request: SystemOneRequest,
        options: RequestOptions,
    ) -> Result<SystemOneResult, Error> {
        validate_request(&request)?;
        let questions = serde_json::to_value(request.questions)?;
        let mut payload = request.extra;
        payload.remove("assets");
        payload.insert("state".into(), request.state);
        payload.insert("questions".into(), questions);
        payload.insert(
            "model".into(),
            json!(request.model.as_deref().unwrap_or(&self.default_model)),
        );
        let mut parts = Vec::new();
        if !request.assets.is_empty() {
            let mut assets = BTreeMap::new();
            for (alias, image) in request.assets {
                if alias.is_empty()
                    || !has_asset_reference(&payload["state"], &payload["questions"], &alias)
                {
                    return Err(Error::InvalidRequest(format!(
                        "Unused image reference {alias:?}"
                    )));
                }
                let name = format!("asset-{}", parts.len());
                assets.insert(alias, json!({"type": "image", "part": name}));
                parts.push((name, image));
            }
            payload.insert("assets".into(), json!(assets));
        }
        let body = Body {
            json: serde_json::to_string(&payload)?,
            parts,
        };
        self.request(Method::POST, "/v1/systemone", Some(body), options)
            .await
    }

    pub async fn list_models(&self) -> Result<Vec<ModelCard>, Error> {
        self.list_models_with_options(RequestOptions::default())
            .await
    }

    pub async fn list_models_with_options(
        &self,
        options: RequestOptions,
    ) -> Result<Vec<ModelCard>, Error> {
        #[derive(Deserialize)]
        struct Models {
            models: Vec<ModelCard>,
        }
        let response: Models = self
            .request(Method::GET, "/v1/models", None, options)
            .await?;
        Ok(response.models)
    }

    async fn request<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Body>,
        options: RequestOptions,
    ) -> Result<T, Error> {
        let timeout = options.timeout.unwrap_or(self.timeout);
        validate_timeout(timeout)?;
        let max_retries = options.max_retries.unwrap_or(self.max_retries);
        let mut headers = self.headers.clone();
        headers.extend(options.headers);
        headers.insert(AUTHORIZATION, self.authorization.clone());
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(USER_AGENT, HeaderValue::from_static(SDK));
        headers.insert("x-typesafe-sdk", HeaderValue::from_static(SDK));
        headers.remove(CONTENT_TYPE);
        headers.remove("content-encoding");
        headers.remove("x-typesafe-retry-count");
        let url = format!("{}{path}", self.base_url);

        for attempt in 0..=max_retries {
            if attempt > 0 {
                headers.insert("x-typesafe-retry-count", HeaderValue::from(attempt));
            }
            let request = self
                .http
                .request(method.clone(), &url)
                .headers(headers.clone())
                .timeout(timeout);
            let request = match &body {
                Some(body) => body.apply(request)?,
                None => request,
            };
            match read_response(request).await {
                Ok((status, _, bytes)) if status.is_success() => {
                    return Ok(serde_json::from_slice(&bytes)?);
                }
                Ok((status, headers, bytes)) => {
                    if attempt < max_retries
                        && (status.is_server_error() || matches!(status.as_u16(), 408 | 429))
                    {
                        tokio::time::sleep(
                            retry_after(&headers).unwrap_or_else(|| backoff(attempt)),
                        )
                        .await;
                        continue;
                    }
                    return Err(Error::Api {
                        status,
                        request_id: headers
                            .get("x-typesafe-request-id")
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned),
                        body: String::from_utf8_lossy(&bytes).into_owned(),
                    });
                }
                Err(error)
                    if attempt < max_retries
                        && (error.is_connect()
                            || error.is_timeout()
                            || error.is_request()
                            || error.is_body()) =>
                {
                    tokio::time::sleep(backoff(attempt)).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
        unreachable!("the last attempt returns a result")
    }
}

struct Body {
    json: String,
    parts: Vec<(String, Image)>,
}

impl Body {
    fn apply(&self, request: RequestBuilder) -> Result<RequestBuilder, Error> {
        if self.parts.is_empty() {
            return Ok(request
                .header(CONTENT_TYPE, "application/json")
                .body(self.json.clone()));
        }
        let mut form = Form::new().part(
            "request",
            Part::text(self.json.clone()).mime_str("application/json")?,
        );
        for (name, image) in &self.parts {
            let part = Part::bytes(image.0.clone())
                .file_name(name.clone())
                .mime_str(image.content_type())?;
            form = form.part(name.clone(), part);
        }
        Ok(request.multipart(form))
    }
}

fn validate_timeout(timeout: Duration) -> Result<(), Error> {
    if timeout.is_zero() {
        return Err(Error::InvalidConfig("Timeout must be positive".into()));
    }
    Ok(())
}

fn validate_request(request: &SystemOneRequest) -> Result<(), Error> {
    if request.state.is_null() {
        return Err(Error::InvalidRequest("State is required".into()));
    }
    if request.questions.is_empty() {
        return Err(Error::InvalidRequest(
            "At least one question is required".into(),
        ));
    }
    for (name, question) in &request.questions {
        let message = match question {
            Question::Noul {
                instructions,
                criteria,
            } if instructions.is_null()
                && !criteria
                    .iter()
                    .flat_map(|c| [&c.yes, &c.no])
                    .flatten()
                    .any(|v| !v.is_null()) =>
            {
                "Noul requires instructions or a described outcome"
            }
            Question::Choice { criteria, .. } if criteria.is_empty() => {
                "Choice requires at least one label"
            }
            Question::Score { criteria, .. } if criteria.len() < 2 => {
                "Score requires at least two rubric entries"
            }
            _ => continue,
        };
        return Err(Error::InvalidRequest(format!("{name}: {message}")));
    }
    Ok(())
}

pub(crate) fn has_asset_reference(state: &Value, questions: &Value, alias: &str) -> bool {
    contains_reference(state, alias)
        || questions
            .as_object()
            .into_iter()
            .flatten()
            .any(|(_, question)| {
                contains_reference(&question["instructions"], alias)
                    || contains_reference(&question["criteria"], alias)
            })
}

fn contains_reference(value: &Value, reference: &str) -> bool {
    match value {
        Value::String(text) => text.contains(reference),
        Value::Array(values) => values
            .iter()
            .any(|value| contains_reference(value, reference)),
        Value::Object(values) => values
            .values()
            .any(|value| contains_reference(value, reference)),
        _ => false,
    }
}

async fn read_response(
    request: RequestBuilder,
) -> Result<(StatusCode, HeaderMap, Vec<u8>), reqwest::Error> {
    let response = request.send().await?;
    let status = response.status();
    let headers = response.headers().clone();
    Ok((status, headers, response.bytes().await?.to_vec()))
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let decimal = |text: &str, scale| {
        let seconds = text.parse::<f64>().ok()? * scale;
        Duration::try_from_secs_f64(seconds).ok()
    };
    let delay = headers
        .get("retry-after-ms")
        .and_then(|value| value.to_str().ok())
        .and_then(|text| decimal(text, 0.001))
        .or_else(|| {
            let text = headers.get(RETRY_AFTER)?.to_str().ok()?;
            decimal(text, 1.0).or_else(|| {
                let time = httpdate::parse_http_date(text).ok()?;
                Some(time.duration_since(SystemTime::now()).unwrap_or_default())
            })
        })?;
    (delay <= Duration::from_secs(60)).then_some(delay)
}

fn backoff(attempt: u32) -> Duration {
    let millis = (500_u64 << attempt.min(4)).min(5_000);
    Duration::from_millis(rand::random_range(millis * 3 / 4..=millis))
}
