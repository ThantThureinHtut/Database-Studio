//! The text stays authoritative for review, clipboard, validation and Undo.
//! Chips only decorate references that were selected in the composer.
use super::*;
use crate::desktop::theme::{Accent, readable_ink};
use gpui_kit::component::input::{InlineToken, InlineTokenContext, InlineTokenSpan, InputContent};
use std::ops::Range;

pub(super) fn icon(name: &str) -> IconName {
    match name {
        "@database" => IconName::Database,
        "@file" => IconName::FileText,
        _ if name.starts_with("@query:") => IconName::FileText,
        _ if name.starts_with("@folder:") || name.starts_with("@group:") => IconName::FolderOpen,
        "@last" => IconName::Clock,
        "/plan" => IconName::ListEnd,
        "/query" => IconName::Terminal,
        "/build" => IconName::Table2,
        "/help" => IconName::BookOpen,
        _ => IconName::Table2,
    }
}

fn named(name: &str) -> bool {
    name.starts_with('@') && name != "@last" && !name.contains('.')
}

pub(super) fn presentation(
    name: &str,
    value: &str,
    profile: &str,
    cx: &App,
) -> (String, String, IconName, Hsla) {
    let (title, detail, accent) = match name {
        "@database" => (
            value.to_owned(),
            format!("{profile} › Database"),
            Accent::Amber,
        ),
        "@file" => (value.into(), "Open query".into(), Accent::Blue),
        "@last" => (name.to_owned(), value.into(), Accent::Purple),
        n if n.starts_with("@folder:") || n.starts_with("@group:") => {
            (value.into(), format!("{profile} › Folder"), Accent::Amber)
        }
        n if n.starts_with("@query:") => (
            value.into(),
            format!("{profile} › Query Files"),
            Accent::Blue,
        ),
        n if n.starts_with("@table:") => {
            (value.into(), format!("{profile} › Tables"), Accent::Cyan)
        }
        n if n.starts_with("@collection:") => (
            value.into(),
            format!("{profile} › Collections"),
            Accent::Green,
        ),
        n if n.starts_with('@')
            && let Some((ns, table)) = n[1..].split_once('.') =>
        {
            (table.into(), format!("{profile} › {ns}"), Accent::Cyan)
        }
        _ => (name.into(), value.into(), Accent::Blue),
    };
    let theme = cx.theme();
    (
        title,
        detail,
        icon(name),
        readable_ink(accent.ink(theme.mode.is_dark()), theme.popover),
    )
}

pub(super) fn chip(item: &InlineTokenContext, _: &mut Window, cx: &mut App) -> Div {
    let theme = cx.theme();
    let name = item.token().text();
    let blue = readable_ink(
        Accent::Blue.ink(theme.mode.is_dark()),
        theme.background.blend(theme.foreground.alpha(0.075)),
    );
    if name.starts_with('/') {
        return div()
            .flex()
            .items_center()
            .h(item.line_height())
            .text_size(px(13.))
            .text_color(blue)
            .font_weight(FontWeight::SEMIBOLD)
            .when(item.is_selected(), |d| d.bg(theme.selection))
            .child(name.clone());
    }
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(5.))
        .h(item.line_height())
        .max_w(px(224.).min(item.available_width()))
        .rounded(px(5.))
        .border_1()
        .border_color(if item.is_selected() {
            theme.primary
        } else {
            theme.border
        })
        .bg(if item.is_selected() {
            theme.selection
        } else {
            theme.background
        })
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(blue)
        .cursor_pointer()
        .child(
            Icon::new(IconName::X)
                .size(px(11.))
                .text_color(theme.muted_foreground),
        )
        .child(Icon::new(icon(name)).size(px(12.)).text_color(blue))
        .child(
            div()
                .min_w_0()
                .truncate()
                .child(item.token().label().clone()),
        )
}

// A named chip must still point at the file or database the user picked.
pub(super) fn current(spans: &[InlineTokenSpan], refs: &[(String, String)]) -> bool {
    spans.iter().all(|span| {
        let token = span.token();
        !named(token.text())
            || refs.iter().any(|(name, value)| {
                name == token.text().as_ref() && value == token.label().as_ref()
            })
    })
}

fn annotate(text: &str, names: &[(String, String)]) -> Option<InputContent> {
    let mut content = InputContent::new(text.to_owned());
    let mut offset = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let i = offset;
        offset += part.len();
        let word = part.trim_end();
        if matches!(word, "/plan" | "/build" | "/sql" | "/query" | "/help") {
            content = content
                .with_token(
                    i..i + word.len(),
                    InlineToken::new(word.to_owned(), word.to_owned()),
                )
                .ok()?;
            continue;
        }
        if !part.starts_with('@') {
            continue;
        }
        let name = part.trim_end().trim_end_matches([',', '.', '?', '!']);
        if let Some((_, label)) = names.iter().find(|(n, _)| n == name) {
            let token =
                InlineToken::new(name.to_owned(), name.to_owned()).with_label(label.clone());
            content = content.with_token(i..i + name.len(), token).ok()?;
        }
    }
    Some(content)
}

impl Chat {
    pub(super) fn decorate(&self, input: &Entity<TextareaState>, cx: &mut Context<Self>) {
        let state = input.read(cx);
        let text = state.value();
        if text.len() > 2000 || (!text.contains('/') && !text.contains('@')) {
            return;
        }
        let Some(owner) = self.owner.upgrade() else {
            return;
        };
        let mut names: Vec<_> = state
            .tokens()
            .iter()
            .filter(|s| s.token().text().starts_with('@'))
            .map(|s| (s.token().text().to_string(), s.token().label().to_string()))
            .collect();
        for part in text
            .split_whitespace()
            .filter(|w| w.starts_with('@'))
            .take(4)
        {
            let name = part.trim_end_matches([',', '.', '?', '!']);
            if !names.iter().any(|(key, _)| key == name)
                && let Some((_, label)) = self
                    .references(owner.read(cx), name, true)
                    .into_iter()
                    .next()
            {
                names.push((name.into(), if named(name) { label } else { name.into() }));
            }
        }
        if let Some(content) = annotate(&text, &names) {
            input.update(cx, |v, cx| {
                let _ = v.set_tokens(content, cx);
            });
        }
    }

    pub(super) fn edit_request(
        &mut self,
        text: String,
        caret: usize,
        added: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let label = added.and_then(|name| {
            if !named(name) {
                return None;
            }
            let owner = self.owner.upgrade()?;
            self.references(owner.read(cx), name, true)
                .into_iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v)
        });
        self.request.update(cx, |v, cx| {
            let mut names: Vec<_> = v
                .tokens()
                .iter()
                .map(|s| (s.token().text().to_string(), s.token().label().to_string()))
                .collect();
            if let Some(name) = added.filter(|n| n.starts_with('@')) {
                names.push((name.to_owned(), label.unwrap_or_else(|| name.to_owned())));
            }
            let content = annotate(&text, &names);
            v.replace_all(text, w, cx);
            v.set_selected_range(caret..caret, cx);
            if let Some(content) = content {
                // IME composition may reject decoration. The visible plain text still works.
                let _ = v.set_tokens(content, cx);
            }
        });
        self.prepared = None;
        self.error = None;
        self.picker.input_changed();
        self.request.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    pub(super) fn remove_reference(
        &mut self,
        mut range: Range<usize>,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !name.starts_with('@') || self.mcp || self.pending.is_some() {
            return;
        }
        let mut text = self.request.read(cx).value().to_string();
        if text.get(range.clone()) != Some(name) {
            return;
        }
        if text[range.end..].starts_with(' ') {
            range.end += 1;
        }
        let caret = range.start;
        text.replace_range(range, "");
        self.edit_request(text, caret, None, w, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{annotate, current};
    #[test]
    fn commands_and_metadata_keep_original_text() {
        let refs = [
            ("@query:2".into(), "sales.sql".into()),
            ("@folder:1".into(), "Reports".into()),
        ];
        for cmd in ["/plan", "/query", "/sql", "/build", "/help"] {
            let text = format!("{cmd} compare @query:2, @folder:1");
            let decorated = annotate(&text, &refs).unwrap();
            assert_eq!(decorated.tokens().len(), 3);
            assert_eq!(decorated.text().as_ref(), text);
            assert!(current(decorated.tokens(), &refs));
            assert!(!current(decorated.tokens(), &refs[1..]));
        }
    }
    #[test]
    fn changed_or_closed_file_requires_reselection() {
        let original = [("@file".into(), "before.sql".into())];
        let request = annotate("explain @file", &original).unwrap();
        assert!(current(request.tokens(), &original));
        assert!(!current(request.tokens(), &[]));
        assert!(!current(
            request.tokens(),
            &[("@file".into(), "after.sql".into())]
        ));
    }
    #[test]
    fn chips_preserve_unicode_offsets_and_exact_prompt() {
        let text = "မင်္ဂလာပါ user@file, @file, user@site and @database @last";
        let content = annotate(
            text,
            &[
                ("@file".into(), "query.sql".into()),
                ("@database".into(), "Shop".into()),
            ],
        )
        .unwrap();
        assert_eq!(content.text().as_ref(), text);
        assert_eq!(content.tokens().len(), 2);
        assert_eq!(content.tokens()[0].token().label().as_ref(), "query.sql");
        assert_eq!(
            content.tokens()[0].range().start,
            text.rfind("@file").unwrap()
        );
        assert_eq!(&text[content.tokens()[0].range()], "@file");
        assert_eq!(&text[content.tokens()[1].range()], "@database");
    }
}
