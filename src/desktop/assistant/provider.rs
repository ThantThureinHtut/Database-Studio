//! Provider-specific wire formats. No endpoint or tool comes from model output.
use super::{Engine, INVALID, Plan, Value, json, parse, rules};
use std::time::Duration;
pub(super) mod models;
use models::{Effort, Model};
const NETWORK: &str = "Provider request failed. Check the network and model access.";
use zeroize::Zeroizing;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop) enum Provider {
    #[default]
    OpenAi,
    Claude,
    Gemini,
}
impl Provider {
    pub const ALL: [Self; 3] = [Self::OpenAi, Self::Claude, Self::Gemini];
    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Claude => "Claude",
            Self::Gemini => "Gemini",
        }
    }
    pub fn accepts(self, key: &str) -> bool {
        if key.starts_with("sk-ant-") {
            return self == Self::Claude;
        }
        if key.starts_with("sk-") {
            return self == Self::OpenAi;
        }
        if key.starts_with("AIza") {
            return self == Self::Gemini;
        }
        true
    }
    fn endpoint(self, id: &str) -> String {
        match self {
            Self::OpenAi => "https://api.openai.com/v1/responses".into(),
            Self::Claude => "https://api.anthropic.com/v1/messages".into(),
            Self::Gemini => format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
                id
            ),
        }
    }
}
pub(super) fn payload(model: &Model, effort: Effort, engine: Engine, request: &str) -> Value {
    let rules = rules(Some(engine));
    let budget = if model.levels.len() > 1 { 8192 } else { 2000 };
    let mut body = match model.provider {
        Provider::OpenAi => {
            json!({"model":model.id,"store":false,"text":{"format":{"type":"json_object"}},"max_output_tokens":budget,
            "instructions":rules,"input":request})
        }
        Provider::Claude => json!({"model":model.id,"max_tokens":budget,"system":rules,
            "messages":[{"role":"user","content":request}]}),
        Provider::Gemini => {
            json!({"systemInstruction":{"parts":[{"text":rules}]},"contents":[{"role":"user","parts":[{"text":request}]}],
            "generationConfig":{"responseMimeType":"application/json","maxOutputTokens":budget}})
        }
    };
    if effort != Effort::Default {
        let value = effort.label().to_ascii_lowercase();
        match model.provider {
            Provider::OpenAi => body["reasoning"] = json!({"effort":value}),
            Provider::Claude => body["output_config"] = json!({"effort":value}),
            Provider::Gemini => {
                body["generationConfig"]["thinkingConfig"] =
                    json!({"thinkingLevel":value.to_ascii_uppercase()})
            }
        }
    }
    body
}

// Discard private reasoning blocks. A second answer or any tool call is still rejected.
fn answer<'a>(items: &'a Value, ignored: &[&str]) -> Result<&'a Value, &'static str> {
    let mut parts = items
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .filter(|item| !item["type"].as_str().is_some_and(|t| ignored.contains(&t)));
    let first = parts.next().ok_or(INVALID)?;
    if parts.next().is_some() {
        return Err(INVALID);
    }
    Ok(first)
}
fn only(value: &Value) -> Result<&Value, &'static str> {
    match value.as_array().map(Vec::as_slice) {
        Some([v]) => Ok(v),
        _ => Err(INVALID),
    }
}
pub(super) fn decode(
    provider: Provider,
    engine: Engine,
    body: &[u8],
) -> Result<Plan, &'static str> {
    let data: Value = serde_json::from_slice(body).map_err(|_| INVALID)?;
    let part = match provider {
        Provider::OpenAi if data["status"] == "completed" => {
            let message = answer(&data["output"], &["reasoning"])?;
            let part = only(&message["content"])?;
            if message["type"] != "message" || part["type"] != "output_text" {
                return Err(INVALID);
            }
            part
        }
        Provider::Claude if data["stop_reason"] == "end_turn" => {
            let part = answer(&data["content"], &["thinking", "redacted_thinking"])?;
            if part["type"] != "text" {
                return Err(INVALID);
            }
            part
        }
        Provider::Gemini => {
            let answer = only(&data["candidates"])?;
            let part = only(&answer["content"]["parts"])?;
            if answer["finishReason"] != "STOP"
                || part["thought"] == true
                || part.get("functionCall").is_some()
            {
                return Err(INVALID);
            }
            part
        }
        _ => return Err("Incomplete reply. Try a shorter request."),
    };
    parse(engine, part["text"].as_str().ok_or(INVALID)?)
}
fn client() -> Result<reqwest::Client, &'static str> {
    reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .retry(reqwest::retry::never())
        .build()
        .map_err(|_| NETWORK)
}
fn authorize(
    request: reqwest::RequestBuilder,
    p: Provider,
    key: &str,
) -> Result<reqwest::RequestBuilder, &'static str> {
    if key.is_empty() || key.len() > 512 || !p.accepts(key) {
        return Err("Check your selected provider and API key.");
    }
    let mut secret = reqwest::header::HeaderValue::from_str(key).map_err(|_| "Invalid API key.")?;
    secret.set_sensitive(true);
    Ok(match p {
        Provider::OpenAi => request.bearer_auth(key),
        Provider::Claude => request
            .header("x-api-key", secret)
            .header("anthropic-version", "2023-06-01"),
        Provider::Gemini => request.header("x-goog-api-key", secret),
    })
}
async fn read_json(
    request: reqwest::RequestBuilder,
    limit: usize,
) -> Result<Vec<u8>, &'static str> {
    let mut response = request.send().await.map_err(|_| NETWORK)?;
    match response.status().as_u16() {
        200 => (),
        401 => return Err("The provider rejected this key. Check AI providers."),
        403 | 404 => {
            return Err(
                "Model or API access denied. Refresh models or check the key’s permissions.",
            );
        }
        400 | 422 => {
            return Err(
                "The provider rejected the request. Try default thinking or another compatible model.",
            );
        }
        429 => return Err("Provider rate or spending limit reached."),
        _ => return Err(NETWORK),
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| NETWORK)? {
        if bytes.len() + chunk.len() > limit {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
pub(in crate::desktop) async fn generate(
    model: Model,
    effort: Effort,
    engine: Engine,
    key: Zeroizing<String>,
    request: String,
) -> Result<Plan, &'static str> {
    if request.trim().is_empty() || request.len() > 6000 || !model.levels.contains(&effort) {
        return Err(INVALID);
    }
    if request.contains(key.trim()) {
        return Err("Remove the API key from the request.");
    }
    let provider = model.provider;
    let post = authorize(client()?.post(provider.endpoint(&model.id)), provider, &key)?
        .header("Content-Type", "application/json")
        .body(payload(&model, effort, engine, &request).to_string());
    decode(provider, engine, &read_json(post, 65536).await?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_and_effort_reach_the_right_wire_fields() {
        for p in Provider::ALL {
            let m = Model {
                id: "user-model".into(),
                provider: p,
                levels: vec![Effort::Default, Effort::High],
            };
            let body = payload(&m, Effort::High, Engine::Sqlite, "query");
            assert!(
                !payload(&m, Effort::Default, Engine::Sqlite, "query")
                    .to_string()
                    .contains("effort")
            );
            match p {
                Provider::OpenAi => assert_eq!(body["reasoning"]["effort"], "high"),
                Provider::Claude => assert_eq!(body["output_config"]["effort"], "high"),
                Provider::Gemini => assert_eq!(
                    body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
                    "HIGH"
                ),
            }
            assert!(body["model"] == "user-model" || p.endpoint(&m.id).contains("/user-model:"));
        }
    }
    #[test]
    fn reasoning_blocks_are_never_displayed_or_treated_as_actions() {
        let msg = json!({"type":"message","content":[{"type":"output_text","text":"{\"op\":\"advice\",\"text\":\"ok\"}"}]});
        for (kind, valid) in [
            ("reasoning", true),
            ("function_call", false),
            ("message", false),
        ] {
            let body = json!({"status":"completed","output":[{"type":kind},msg]});
            assert_eq!(
                decode(
                    Provider::OpenAi,
                    Engine::Sqlite,
                    body.to_string().as_bytes()
                )
                .is_ok(),
                valid
            );
        }
    }
    #[test]
    fn sends_only_relevant_engine_guidance() {
        for engine in Engine::ALL {
            let text = rules(Some(engine));
            assert!(text.len() < rules(None).len());
            assert_eq!(text.contains("example:key"), engine == Engine::Redis);
            assert_eq!(text.contains("projection"), engine == Engine::Mongo);
            assert!(text.contains("native approval"));
        }
    }
    #[test]
    fn known_key_formats_are_never_sent_to_another_vendor() {
        for p in Provider::ALL {
            assert_eq!(p.accepts("sk-ant-test"), p == Provider::Claude);
            assert_eq!(p.accepts("sk-proj-test"), p == Provider::OpenAi);
            assert_eq!(p.accepts("AIza-test"), p == Provider::Gemini);
        }
    }
    #[test]
    fn provider_contracts_reject_partial_or_multiple_answers() {
        let text = r#"{"op":"redis","command":"GET","key":"demo"}"#;
        for (provider, response) in [
            (
                Provider::Claude,
                json!({"stop_reason":"end_turn","content":[{"type":"text","text":text}]}),
            ),
            (
                Provider::Gemini,
                json!({"candidates":[{"finishReason":"STOP","content":{"parts":[{"text":text}]}}]}),
            ),
        ] {
            let body = response.to_string();
            assert!(decode(provider, Engine::Redis, body.as_bytes()).is_ok());
            assert!(decode(provider, Engine::Mongo, body.as_bytes()).is_err());
            assert!(
                decode(
                    provider,
                    Engine::Redis,
                    body.replace("end_turn", "max_tokens")
                        .replace("STOP", "MAX_TOKENS")
                        .as_bytes()
                )
                .is_err()
            );
            assert!(
                payload(
                    &Model {
                        provider,
                        id: "demo".into(),
                        levels: vec![Effort::Default]
                    },
                    Effort::Default,
                    Engine::Redis,
                    "get demo"
                )
                .to_string()
                .contains("get demo")
            );
        }
        for provider in Provider::ALL {
            assert!(provider.endpoint("test").starts_with("https://"));
            assert!(!provider.endpoint("test").contains('?'));
        }
    }
}
