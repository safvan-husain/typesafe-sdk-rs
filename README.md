# TypeSafe SDK for Rust

An async Rust client for the TypeSafe AI API, based on the [official TypeScript SDK v0.7.0](https://github.com/typesafe-ai/typesafe-sdk-js/tree/b844cd1). Add it to a Cargo project as a local dependency with `cargo add typesafe-sdk --path ../typesafe-sdk-rs`.

## Quickstart

Set `TYPESAFE_API_KEY` and call the client from a Tokio runtime.

```no_run
use serde_json::json;
use typesafe_sdk::{Answer, SystemOneRequest, TypeSafeClient, noul};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = TypeSafeClient::from_env()?;
    let request = SystemOneRequest::new(
        json!({ "message": "I was billed twice." }),
        [("billing", noul("Is this a billing issue?"))],
    );

    let result = client.system_one(request).await?;
    if let Some(Answer::Noul { noul }) = result.answers.get("billing") {
        println!("{noul}");
    }
    Ok(())
}
```

The default model is `jev-latest`. Override it with `TYPESAFE_DEFAULT_MODEL` or `SystemOneRequest::with_model`. Use `client.list_models().await?` to see the models available to your account.

## Question types

Each builder returns a `Question`. The response stores an `Answer` enum under each question name. Match the enum variant to access its typed fields and handle a missing or unexpected answer.

### Noul

`noul` returns the probability of a yes answer as an `f64` from 0 to 1.

```no_run
use typesafe_sdk::{Answer, SystemOneRequest, TypeSafeClient, noul};

async fn run(client: &TypeSafeClient) -> Result<(), Box<dyn std::error::Error>> {
    let request = SystemOneRequest::new("I was billed twice.", [
        ("duplicate", noul("Was the customer charged more than once?")),
    ]);
    let result = client.system_one(request).await?;
    let Some(Answer::Noul { noul: probability }) = result.answers.get("duplicate") else {
        return Err("Expected a noul answer for duplicate".into());
    };
    println!("Probability of a duplicate charge: {probability}");
    Ok(())
}
```

### Choice

`choice` takes a `ChoiceCriteria` map from labels to descriptions. Use JSON `null` for an undescribed label. The answer contains the selected label as a `String`, its confidence as an `f64`, and probabilities keyed by label.

```no_run
use serde_json::{Value, json};
use typesafe_sdk::{Answer, ChoiceCriteria, SystemOneRequest, TypeSafeClient, choice};

async fn run(client: &TypeSafeClient) -> Result<(), Box<dyn std::error::Error>> {
    let criteria = ChoiceCriteria::from([
        ("billing".into(), json!("Charges, invoices, or refunds")),
        ("technical".into(), json!("Errors or login problems")),
        ("other".into(), Value::Null),
    ]);
    let request = SystemOneRequest::new("I was billed twice.", [
        ("category", choice("What is this ticket about?", criteria)),
    ]);
    let result = client.system_one(request).await?;
    let Some(Answer::Choice { choice: label, confidence, probabilities }) =
        result.answers.get("category")
    else {
        return Err("Expected a choice answer for category".into());
    };
    println!("{label} (confidence: {confidence})");
    println!("Billing probability: {:?}", probabilities.get("billing"));
    Ok(())
}
```

### Score

`score` takes an ordered rubric with at least two entries. The answer contains an expected score as an `f64`, which can fall between levels. The legend and probabilities use zero-based `usize` keys.

```no_run
use typesafe_sdk::{Answer, SystemOneRequest, TypeSafeClient, score};

async fn run(client: &TypeSafeClient) -> Result<(), Box<dyn std::error::Error>> {
    let request = SystemOneRequest::new("The checkout page is down.", [
        ("severity", score("How severe is this issue?", ["minor", "major", "critical"])),
    ]);
    let result = client.system_one(request).await?;
    let Some(Answer::Score { score, confidence, legend, probabilities }) =
        result.answers.get("severity")
    else {
        return Err("Expected a score answer for severity".into());
    };
    println!("Expected severity: {score} (confidence: {confidence})");
    println!("Level 2: {:?}, probability: {:?}", legend.get(&2), probabilities.get(&2));
    Ok(())
}
```

### Box

Use `box_question` with the `jev-preview` model and enable the experimental image header. Put a named image reference such as `<photo>` in the state, instructions, or criteria, and attach the bytes under that reference. The answer contains `BoxCoordinates` with normalized image edges and an optional `f64` confidence.

```no_run
use typesafe_sdk::{
    Answer, BoxCoordinates, Image, RequestOptions, SystemOneRequest, TypeSafeClient, box_question,
};

async fn run(client: &TypeSafeClient) -> Result<(), Box<dyn std::error::Error>> {
    let image = Image::new(std::fs::read("photo.jpg")?)?;
    let request = SystemOneRequest::new("Inspect <photo>.", [
        ("damage", box_question("Locate the damaged area.")),
    ])
    .with_model("jev-preview")
    .with_asset("<photo>", image);

    let mut options = RequestOptions::default();
    options.headers.insert("typesafe-danger-zone-images", "true".parse()?);
    let result = client.system_one_with_options(request, options).await?;
    let Some(Answer::Box {
        coordinates: BoxCoordinates { top, bottom, left, right },
        confidence,
    }) = result.answers.get("damage") else {
        return Err("Expected a box answer for damage".into());
    };
    println!("Edges: {top}, {bottom}, {left}, {right}. Confidence: {confidence:?}");
    Ok(())
}
```

## Transport settings

The client sends uncompressed JSON or multipart bodies. It defaults to a 10-second timeout per attempt and two retries on transient failures. Customize these settings and headers with `ClientConfig` or `RequestOptions`.
