//! Catalogs are scoped to one session key. Only provider-returned IDs can be selected.
use super::{Provider, Value, authorize, client, read_json};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in crate::desktop) enum Effort {
    #[default]
    Default,
    Low,
    Medium,
    High,
}

impl Effort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
        }
    }
}

#[derive(Clone)]
pub(in crate::desktop) struct Model {
    pub id: String,
    pub provider: Provider,
    pub levels: Vec<Effort>,
}

const BAD_LIST: &str = "Could not read the model list. Refresh models or check your key.";
const EMPTY: &str = "No compatible text models found. Check this key’s model access.";

fn compatible(p: Provider, id: &str, info: &Value) -> bool {
    let name = id.to_ascii_lowercase();
    if name.is_empty()
        || name.len() > 160
        || !name.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-:".contains(&c))
        || name.contains("..")
        || (p != Provider::OpenAi && name.contains(':'))
        || [
            "embedding",
            "realtime",
            "audio",
            "tts",
            "transcribe",
            "image",
            "computer-use",
            "deep-research",
            "deep_research",
            "robotics",
            "nano-banana",
            "search-preview",
            "moderation",
            "live-",
            "vision-preview",
        ]
        .iter()
        .any(|part| name.contains(part))
    {
        return false;
    }
    match p {
        Provider::OpenAi => {
            ["gpt-", "o1", "o3", "o4", "ft:gpt-", "ft:o"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
                && !name.starts_with("gpt-3")
                && !name.starts_with("gpt-4-0")
        }
        Provider::Claude => name.starts_with("claude-"),
        Provider::Gemini => info["supportedGenerationMethods"]
            .as_array()
            .is_some_and(|ms| ms.iter().any(|m| m == "generateContent")),
    }
}

fn levels(p: Provider, id: &str, info: &Value) -> Vec<Effort> {
    use Effort::*;
    let basic = [Low, Medium, High];
    let mut out = vec![Default];
    match p {
        Provider::Claude => {
            let capability = &info["capabilities"]["effort"];
            if capability["supported"] == true {
                out.extend(basic.into_iter().filter(|level| {
                    capability[level.label().to_ascii_lowercase()]["supported"] == true
                }));
            }
        }
        Provider::Gemini if info["thinking"] == false => {}
        Provider::Gemini if id.starts_with("gemini-3-pro") => out.extend([Low, High]),
        Provider::Gemini
            if (id.starts_with("gemini-3") || id.starts_with("gemini-4"))
                && (id.contains("flash")
                    || id.contains("pro")
                    || id.contains("neon")
                    || id.contains("carbon")
                    || id.contains("argon")
                    || id.contains("hydrogen")) =>
        {
            out.extend(basic)
        }
        Provider::OpenAi if id.starts_with("gpt-5-pro") => out.push(High),
        Provider::OpenAi if id.starts_with("gpt-5") && id.contains("-pro") => {
            out.extend([Medium, High])
        }
        Provider::OpenAi
            if !id.contains("chat")
                && !id.contains("preview")
                && !id.starts_with("o1-mini")
                && ["gpt-5", "gpt-6", "o1", "o3", "o4-mini"]
                    .iter()
                    .any(|prefix| id.starts_with(prefix)) =>
        {
            out.extend(basic)
        }
        _ => {}
    }
    out
}

fn page(
    p: Provider,
    data: &Value,
    output: &mut Vec<Model>,
) -> Result<Option<String>, &'static str> {
    let rows = if p == Provider::Gemini {
        &data["models"]
    } else {
        &data["data"]
    };
    for info in rows.as_array().ok_or(BAD_LIST)? {
        let id = if p == Provider::Gemini {
            info["name"]
                .as_str()
                .and_then(|s| s.strip_prefix("models/"))
        } else {
            info["id"].as_str()
        };
        if let Some(id) = id
            && compatible(p, id, info)
        {
            if output.len() >= 2048 {
                return Err(BAD_LIST);
            }
            output.push(Model {
                id: id.to_owned(),
                provider: p,
                levels: levels(p, id, info),
            });
        }
    }
    let next = match p {
        Provider::Claude if data["has_more"] == true => {
            Some(data["last_id"].as_str().ok_or(BAD_LIST)?)
        }
        Provider::Gemini => data["nextPageToken"].as_str(),
        _ => None,
    };
    if next.is_some_and(|v| v.len() > 2048) {
        return Err(BAD_LIST);
    }
    Ok(next.filter(|s| !s.is_empty()).map(str::to_owned))
}

pub(in crate::desktop) async fn discover(
    p: Provider,
    key: Zeroizing<String>,
) -> Result<Vec<Model>, &'static str> {
    let client = client()?;
    let mut cursor: Option<String> = None;
    let mut output = Vec::new();
    for _ in 0..20 {
        let mut url = reqwest::Url::parse(match p {
            Provider::OpenAi => "https://api.openai.com/v1/models",
            Provider::Claude => "https://api.anthropic.com/v1/models?limit=100",
            Provider::Gemini => {
                "https://generativelanguage.googleapis.com/v1beta/models?pageSize=100"
            }
        })
        .map_err(|_| BAD_LIST)?;
        if let Some(token) = &cursor {
            url.query_pairs_mut().append_pair(
                if p == Provider::Claude {
                    "after_id"
                } else {
                    "pageToken"
                },
                token,
            );
        }
        let request = client.get(url);
        let bytes = read_json(authorize(request, p, &key)?, 1_048_576).await?;
        let next = page(
            p,
            &serde_json::from_slice(&bytes).map_err(|_| BAD_LIST)?,
            &mut output,
        )?;
        if next.is_none() {
            if output.is_empty() {
                return Err(EMPTY);
            }
            output.sort_by(|a, b| a.id.cmp(&b.id));
            output.dedup_by(|a, b| a.id == b.id);
            return Ok(output);
        }
        if next == cursor {
            return Err(BAD_LIST);
        }
        cursor = next;
    }
    Err(BAD_LIST)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn one_key_only_lists_its_models_and_filters_other_modalities() {
        let mut out = vec![];
        let data = json!({"models":[
            {"name":"models/gemini-3.5-flash","supportedGenerationMethods":["generateContent"]},
            {"name":"models/gemini-image","supportedGenerationMethods":["generateContent"]},
            {"name":"models/x?key=bad","supportedGenerationMethods":["generateContent"]},
            {"name":"models/other","supportedGenerationMethods":["embedContent"]}],"nextPageToken":"next"});
        assert_eq!(
            page(Provider::Gemini, &data, &mut out).unwrap().as_deref(),
            Some("next")
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "gemini-3.5-flash");
        assert_eq!(out[0].levels.len(), 4);
    }
    #[test]
    fn explicitly_disabled_thinking_wins_over_family_defaults() {
        assert_eq!(
            levels(
                Provider::Gemini,
                "gemini-3.5-flash",
                &json!({"thinking":false})
            ),
            [Effort::Default]
        );
        assert_eq!(
            levels(Provider::Gemini, "gemini-3-pro-preview", &json!({})),
            [Effort::Default, Effort::Low, Effort::High]
        );
    }
    #[test]
    fn capability_flags_and_pages_control_choices() {
        let mut out = vec![];
        let info = json!({"data":[{"id":"claude-test","capabilities":{"effort":{"supported":true,"low":{"supported":true},"high":{"supported":false}}}}],"has_more":true,"last_id":"claude-test"});
        assert_eq!(
            page(Provider::Claude, &info, &mut out).unwrap().as_deref(),
            Some("claude-test")
        );
        assert_eq!(out[0].levels, [Effort::Default, Effort::Low]);
        out.clear();
        page(Provider::OpenAi,&json!({"data":[{"id":"gpt-5-mini"},{"id":"gpt-4.1-mini"},{"id":"gpt-image-1"},{"id":"gpt-4o-audio-preview"}]}),&mut out).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].levels.len(), 4);
        assert_eq!(out[1].levels, [Effort::Default]);
    }
}
