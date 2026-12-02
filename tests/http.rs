use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use serde_json::{Value, json};
use typesafe_sdk::{
    Answer, AnswerLookupError, ClientConfig, Error, Image, RequestOptions, SystemOneRequest,
    TypeSafeClient, box_question, choice, noul, score,
};

async fn serve(app: Router) -> TypeSafeClient {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    TypeSafeClient::with_config(ClientConfig {
        api_key: Some("test-key".into()),
        base_url: Some(format!("http://{address}/")),
        default_model: Some("jev-latest".into()),
        ..Default::default()
    })
    .unwrap()
}

#[tokio::test]
async fn sends_questions_and_decodes_keyed_answers() {
    let client = serve(Router::new().route(
        "/v1/systemone",
        post(|headers: HeaderMap, Json(body): Json<Value>| async move {
            assert_eq!(headers["authorization"], "Bearer test-key");
            assert_eq!(body["model"], "jev-latest");
            assert_eq!(body["state"]["text"], "I was billed twice.");
            assert!(body.get("custom").unwrap().is_null());
            assert_eq!(
                body["questions"]["rank"]["criteria"],
                json!(["low", "high"])
            );
            assert_eq!(
                body["questions"]["category"]["criteria"],
                json!({"billing": null})
            );
            Json(json!({
                "model": "jev-latest",
                "answers": {
                    "urgent": {"type": "noul", "noul": 0.7},
                    "category": {
                        "type": "choice", "choice": "billing", "confidence": 1,
                        "probabilities": {"billing": 1}
                    },
                    "rank": {
                        "type": "score", "score": 0.75, "confidence": 0.5,
                        "legend": {"0": "low", "1": "high"},
                        "probabilities": {"0": 0.25, "1": 0.75}
                    }
                },
                "usage": {"input_tokens": 12, "output_tokens": null}
            }))
        }),
    ))
    .await;
    let mut request = SystemOneRequest::new(
        json!({"text": "I was billed twice."}),
        [
            ("urgent", noul("Urgent?")),
            (
                "category",
                choice("Topic?", [("billing".into(), Value::Null)].into()),
            ),
            ("rank", score("Severity?", ["low", "high"])),
        ],
    );
    request.extra.insert("custom".into(), Value::Null);
    let result = client.system_one(request).await.unwrap();
    assert!(matches!(
        result.answers["urgent"],
        Answer::Noul { noul: 0.7 }
    ));
    assert!(
        matches!(&result.answers["category"], Answer::Choice { choice, .. } if choice == "billing")
    );
    let Answer::Score { probabilities, .. } = &result.answers["rank"] else {
        panic!("expected score answer");
    };
    assert_eq!(probabilities[&1], 0.75);
    assert_eq!(result.usage.output_tokens, None);

    let urgent = result.noul("urgent").unwrap();
    assert_eq!(urgent.probability(), 0.7);
    assert!(urgent.is_true(0.5));
    assert!(!urgent.is_true(0.7));
    assert!(!urgent.is_false(0.5));
    assert!(urgent.is_false(0.25));
    assert!(matches!(
        result.noul("missing"),
        Err(AnswerLookupError::Missing { key }) if key == "missing"
    ));
    assert!(matches!(
        result.noul("category"),
        Err(AnswerLookupError::WrongType { key, expected: "noul" }) if key == "category"
    ));
}

#[tokio::test]
async fn sends_named_image_parts_and_decodes_box() {
    let client = serve(Router::new().route(
        "/v1/systemone",
        post(|headers: HeaderMap, body: Bytes| async move {
            assert_eq!(headers["typesafe-danger-zone-images"], "true");
            assert!(
                headers["content-type"]
                    .to_str()
                    .unwrap()
                    .starts_with("multipart/form-data; boundary=")
            );
            let text = String::from_utf8_lossy(&body);
            assert!(
                text.contains("name=\"request\"\r\nContent-Type: application/json")
                    || text.contains("name=\"request\"\r\ncontent-type: application/json")
            );
            let request_json = text
                .split("\r\n\r\n")
                .nth(1)
                .unwrap()
                .split("\r\n")
                .next()
                .unwrap();
            let request: Value = serde_json::from_str(request_json).unwrap();
            assert_eq!(request["state"], "<photo>");
            assert_eq!(request["model"], "jev-preview");
            assert_eq!(
                request["assets"],
                json!({"<photo>": {"type": "image", "part": "asset-0"}})
            );
            assert!(text.contains("name=\"asset-0\"; filename=\"asset-0\""));
            assert!(body.windows(8).any(|bytes| bytes == b"\x89PNG\r\n\x1a\n"));
            Json(json!({
                "model": "jev-preview",
                "answers": {"damage": {
                    "type": "box", "box": {"top": 0.1, "bottom": 0.9, "left": 0.2, "right": 0.8},
                    "confidence": null
                }},
                "usage": {"input_tokens": null, "output_tokens": null}
            }))
        }),
    ))
    .await;
    let request = SystemOneRequest::new("<photo>", [("damage", box_question("Damage"))])
        .with_model("jev-preview")
        .with_asset("<photo>", Image::new(b"\x89PNG\r\n\x1a\n").unwrap());
    let mut options = RequestOptions::default();
    options
        .headers
        .insert("typesafe-danger-zone-images", "true".parse().unwrap());
    let result = client
        .system_one_with_options(request, options)
        .await
        .unwrap();
    assert!(
        matches!(&result.answers["damage"], Answer::Box { coordinates, confidence: None } if coordinates.top == 0.1)
    );
}

#[tokio::test]
async fn lists_models_after_a_retry_and_preserves_api_error_metadata() {
    let attempts = Arc::new(AtomicUsize::new(0));
    let server_attempts = Arc::clone(&attempts);
    let client = serve(Router::new()
        .route("/v1/models", get(move |headers: HeaderMap| async move {
            if server_attempts.fetch_add(1, Ordering::Relaxed) == 0 {
                assert!(!headers.contains_key("x-typesafe-retry-count"));
                return (StatusCode::TOO_MANY_REQUESTS, [("retry-after-ms", "0")], Json(json!({})));
            }
            assert_eq!(headers["x-typesafe-retry-count"], "1");
            (StatusCode::OK, [("x-typesafe-request-id", "models")], Json(json!({
                "models": [{"name": "jev-latest", "description": "Latest", "release_date": "2026-10-01"}]
            })))
        }))
        .route("/v1/systemone", post(|| async {
            (StatusCode::UNAUTHORIZED, [("x-typesafe-request-id", "req_1")], "Invalid key")
        })))
    .await;
    assert_eq!(client.list_models().await.unwrap()[0].name, "jev-latest");
    assert_eq!(attempts.load(Ordering::Relaxed), 2);

    let invalid = SystemOneRequest::new("text", [("rank", score("Severity?", ["low"]))]);
    assert!(matches!(
        client.system_one(invalid).await,
        Err(Error::InvalidRequest(_))
    ));

    let request = SystemOneRequest::new("text", [("urgent", noul("Urgent?"))]);
    match client.system_one(request).await.unwrap_err() {
        Error::Api {
            status,
            request_id,
            body,
        } => {
            assert_eq!(status, StatusCode::UNAUTHORIZED);
            assert_eq!(request_id.as_deref(), Some("req_1"));
            assert_eq!(body, "Invalid key");
        }
        other => panic!("Unexpected error: {other}"),
    }
}
