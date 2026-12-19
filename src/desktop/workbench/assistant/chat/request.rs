//! Admission checks for outgoing chat requests and command-specific replies.
use super::{Config, Mode, Plan};
use regex::Regex;
use std::sync::LazyLock;

fn validate_field(value: &str, config: &Config) -> Result<(), &'static str> {
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?i)sk-|aiza|://|-----begin\s|\bbearer\s|\b(password|passwd|pwd|api[_ -]?key|authorization|access[_ -]?token)["']?\s*[:=]"#
    ).expect("fixed credential markers")
    });
    if value.chars().any(|c| {
        !matches!(c, '\n' | '\r' | '\t') && crate::desktop::live_catalog::unsafe_control(c)
    }) {
        return Err("Remove hidden control characters before sending.");
    }
    if SECRET.is_match(value)
        || config
            .keys
            .iter()
            .any(|key| !key.is_empty() && value.contains(key.as_str()))
    {
        return Err("Remove credentials, keys or connection URLs before sending.");
    }
    Ok(())
}
pub(super) fn accepts_reply(request: &str, plan: &Plan) -> bool {
    match request.split_whitespace().next() {
        Some("/plan" | "/help") => matches!(plan, Plan::Advice(_)),
        Some("/query" | "/sql") => matches!(plan, Plan::Read(_) | Plan::Advice(_)),
        _ => true,
    }
}
pub(super) fn prompt(
    text: &str,
    refs: &[(String, String)],
    mode: Mode,
    config: &Config,
) -> Result<String, &'static str> {
    let text = text.trim();
    if text.is_empty() || text.len() > 2000 {
        return Err("Enter a request up to 2,000 bytes.");
    }
    if matches!(text, "/query" | "/sql" | "/build" | "/plan") {
        return Err("Add a short description after the command.");
    }
    let mut words = text.split_whitespace();
    let task = match words.next() {
        Some("/plan") => "Outline a design and tradeoffs in advice.",
        Some("/query" | "/sql") => "Draft a read in the target language.",
        Some("/build") => "Design a database project with tables, or advise for NoSQL.",
        Some("/help") => "Explain the DataStudio workflow in advice.",
        Some(word) if word.starts_with('/') => return Err("Use /plan, /query, /build or /help."),
        _ => "Propose one supported action or give advice.",
    };
    let mut context = Vec::new();
    for token in text.split_whitespace().filter(|w| w.starts_with('@')) {
        let label = token.trim_end_matches([',', '.', '?', '!']);
        let Some(reference) = refs.iter().find(|r| r.0 == label) else {
            return Err("Unknown reference. Type @ to choose from the current connection.");
        };
        if !context.contains(reference) {
            context.push(reference.clone())
        }
        if context.len() > 4 {
            return Err("Use up to four references.");
        }
    }
    // Check the exact fields before JSON escaping, including any selected draft.
    for value in std::iter::once(text).chain(
        context
            .iter()
            .flat_map(|(key, label)| [key.as_str(), label.as_str()]),
    ) {
        validate_field(value, config)?;
    }
    let request =
        serde_json::json!({"task":task,"mode":mode.title(),"request":text,"references":context})
            .to_string();
    if request.len() > 6000 {
        return Err("Context is too large. Remove a reference.");
    }
    Ok(request)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_reviewable_fields_leave_the_app() {
        let mut config = Config::default();
        config.keys[0] = zeroize::Zeroizing::new("quoted\"canary".into());
        let refs = [("@last".into(), "Password = CANARY".into())];
        for text in [
            "@last",
            "quoted\"canary",
            "'API_KEY' : CANARY",
            r#"{"authorization": "CANARY"}"#,
            "show \u{202e}hidden",
            "password = CANARY",
        ] {
            assert!(prompt(text, &refs, Mode::Auto, &config).is_err());
        }
        assert!(prompt("Explain password hashing", &refs, Mode::Ask, &config).is_ok());
    }
    #[test]
    fn direction_marks_are_visible_in_labels_and_blocked_in_advice() {
        let name = "A\u{202e}B";
        assert_eq!(
            crate::desktop::live_catalog::display_identifier(name.into()),
            r"A\u{202e}B"
        );
        let reply = serde_json::json!({"op":"advice","text":"a\u{200f}b"});
        assert!(
            crate::desktop::assistant::parse(super::super::Engine::Sqlite, &reply.to_string())
                .is_err()
        );
    }
    #[test]
    fn help_cannot_return_reads_and_query_cannot_return_changes() {
        let read = Plan::Read("SELECT id FROM customers".into());
        let action = Plan::Database {
            name: "sales".into(),
            tables: vec![],
        };
        assert!(!accepts_reply("/help explain", &read));
        for command in ["/query", "/sql"] {
            assert!(accepts_reply(command, &read));
            assert!(!accepts_reply(command, &action));
        }
    }
}
