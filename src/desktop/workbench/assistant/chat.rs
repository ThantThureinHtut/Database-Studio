use super::*;
use crate::desktop::{assistant::Provider, demo::structure::ReviewStamp};
use gpui_kit::component::input::InputEvent;
use zeroize::Zeroizing;
mod models;
mod picker;
mod references;
mod tokens;
mod view;

#[derive(Default)]
pub(in crate::desktop::workbench) struct Config {
    pub provider: Provider,
    pub catalog: models::Catalog,
    pub keys: [Zeroizing<String>; 3],
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Ask,
    Auto,
}
impl Mode {
    fn title(self) -> &'static str {
        match self {
            Self::Ask => "Ask for approval",
            Self::Auto => "Approve for me",
        }
    }
    fn help(self) -> &'static str {
        match self {
            Self::Ask => "Review each prompt and database change.",
            Self::Auto => "Ask for references and database changes.",
        }
    }
}

struct Turn {
    prompt: String,
    plan: Plan,
    mode: Mode,
    source: &'static str,
}
pub(in crate::desktop::workbench) struct Chat {
    owner: WeakEntity<Workbench>,
    index: Option<usize>,
    profile: String,
    engine: Engine,
    generation: Option<u64>,
    stamp: Option<ReviewStamp>,
    history: Vec<Turn>,
    mode: Mode,
    mcp: bool,
    request: Entity<TextareaState>,
    alternate: Entity<TextareaState>,
    _changes: Vec<Subscription>,
    picker: picker::Picker,
    prepared: Option<String>,
    code: Option<String>,
    pending: Option<tokio::task::AbortHandle>,
    error: Option<&'static str>,
    serial: u64,
    scroll: ScrollHandle,
}
impl Drop for Chat {
    fn drop(&mut self) {
        self.stop()
    }
}

impl Workbench {
    pub(in crate::desktop) fn open_assistant(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        self.chat_expanded = false;
        if self.chat.take().is_some() {
            self.shell_focus.focus(window, cx);
            cx.notify();
            return;
        }
        let active = self.active.and_then(|i| self.profiles.get(i));
        if active.is_some_and(|p| p.draft.session.environment != Environment::Local) {
            window.show_toast(
                ToastMessage::warning("Choose a Local / Test connection to open SQL Assistant."),
                cx,
            );
            return;
        }
        let owner = cx.weak_entity();
        let state = cx.new(|cx: &mut Context<Chat>| {
            let request = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder("Ask about your database…")
            });
            let changes = cx.subscribe(&request, |s, input, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    s.decorate(&input, cx);
                    s.picker.input_changed();
                    s.prepared = None;
                    s.error = None;
                    cx.notify()
                }
            });
            let (picker, search) = picker::Picker::new(window, cx);
            let alternate = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 6)
                    .placeholder("Paste an MCP plan…")
            });
            let mcp_changes = cx.subscribe(&alternate, |s, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    s.error = None;
                    cx.notify()
                }
            });
            Chat {
                owner,
                index: self.active,
                profile: active
                    .map_or("New database", |p| p.draft.value(Field::Name))
                    .to_owned(),
                engine: active.map_or(Engine::Sqlite, |p| p.draft.engine),
                generation: active.map(WorkspaceProfile::assistant_generation),
                stamp: active.map(|p| p.definition_revision.capture()),
                request,
                alternate,
                picker,
                _changes: vec![changes, search, mcp_changes],
                history: vec![],
                mode: Mode::Ask,
                mcp: false,
                prepared: None,
                pending: None,
                error: None,
                serial: 0,
                code: None,
                scroll: ScrollHandle::new(),
            }
        });
        state
            .read(cx)
            .request
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        self.chat = Some(state);
        cx.notify()
    }
}
fn safe_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 96
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._- ".contains(&b))
}
mod request;
use request::{accepts_reply, prompt};
impl Chat {
    pub(in crate::desktop::workbench) fn current(&self, view: &Workbench) -> bool {
        view.active == self.index
            && self.stamp.as_ref().is_none_or(ReviewStamp::is_current)
            && self.index.is_none_or(|i| {
                view.profiles.get(i).is_some_and(|p| {
                    p.draft.engine == self.engine
                        && p.draft.session.environment == Environment::Local
                        && p.draft.value(Field::Name) == self.profile
                        && Some(p.assistant_generation()) == self.generation
                })
            })
    }
    fn stop(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        if let Some(job) = self.pending.take() {
            job.abort()
        }
        self.code = None;
        self.prepared = None;
        self.error = None;
    }
    pub(in crate::desktop::workbench) fn reset(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.stop();
        self.picker.input_changed();
        self.alternate.update(cx, |v, cx| v.set_value("", w, cx));
        self.history.clear();
        self.mode = Mode::Ask;
        self.request
            .update(cx, |input, cx| input.set_value("", w, cx));
        cx.notify();
    }
    fn show_latest(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.scroll.scroll_to_bottom();
        let chat = cx.weak_entity();
        w.on_next_frame(move |_, cx| {
            let _ = chat.update(cx, |s, cx| {
                s.scroll.set_offset(point(px(0.), -s.scroll.max_offset().y));
                cx.notify()
            });
        });
    }
    fn record(
        &mut self,
        plan: Plan,
        text: String,
        source: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.history.len() == 8 {
            self.history.remove(0);
        }
        self.history.push(Turn {
            prompt: text,
            plan,
            source,
            mode: self.mode,
        });
        self.prepared = None;
        self.error = None;
        self.request
            .update(cx, |input, cx| input.set_value("", w, cx));
        self.show_latest(w, cx);
        cx.notify()
    }
    fn wait(
        &mut self,
        job: tokio::task::JoinHandle<Result<Plan, &'static str>>,
        text: String,
        source: &'static str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending = Some(job.abort_handle());
        self.error = None;
        self.prepared = None;
        let serial = self.serial;
        cx.spawn_in(w, async move |state, cx| {
            let answer = job.await.unwrap_or(Err("Request interrupted."));
            let _ = state.update_in(cx, |s, w, cx| {
                if serial != s.serial {
                    return;
                }
                s.pending = None;
                s.code = None;
                if !s.owner.upgrade().is_some_and(|o| s.current(o.read(cx))) {
                    s.error = Some(CHANGED)
                } else {
                    match answer {
                        Ok(plan) if !accepts_reply(&text, &plan) => {
                            s.error =
                                Some("The reply did not match the command. Review your request.");
                        }
                        Ok(plan) => s.record(plan, text, source, w, cx),
                        Err(e) => s.error = Some(e),
                    }
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
    fn send(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if self.pending.is_some() {
            return Ok(());
        }
        let owner = self.owner.upgrade().ok_or(CHANGED)?;
        let view = owner.read(cx);
        if !self.current(view) {
            return Err(CHANGED);
        }
        let text = self.request.read(cx).value().to_string();
        if self.mcp {
            let plan = assistant::parse(self.engine, &text)?;
            self.record(plan, "Imported proposal".into(), "MCP", w, cx);
            return Ok(());
        }
        if text.len() > 2000 {
            return Err("Enter a request up to 2,000 bytes.");
        }
        let config = &view.ai;
        let provider = config.provider;
        let key = &config.keys[provider as usize];
        if key.is_empty() {
            return Err("Open AI providers, add a key and click Save.");
        }
        let model = config
            .catalog
            .selected()
            .filter(|m| m.provider == provider)
            .ok_or("Select a model before sending.")?;
        if text
            .split_whitespace()
            .filter(|w| w.starts_with('@'))
            .count()
            > 4
        {
            return Err("Use up to four references.");
        }
        let mut refs = vec![];
        for word in text
            .split_whitespace()
            .filter(|w| w.starts_with('@'))
            .take(5)
        {
            refs.extend(self.references(view, word.trim_end_matches([',', '.', '?', '!']), true));
        }
        if !tokens::current(self.request.read(cx).tokens(), &refs) {
            return Err("A reference changed. Remove it and select it again.");
        }
        let body = prompt(&text, &refs, self.mode, config)?;
        if (self.mode != Mode::Auto || text.contains('@')) && self.prepared.as_ref() != Some(&body)
        {
            self.prepared = Some(body);
            self.error = None;
            self.show_latest(w, cx);
            cx.notify();
            return Ok(());
        }
        let rt = runtime().ok_or("Service unavailable.")?;
        let job = rt.spawn(assistant::generate(
            model.clone(),
            config.catalog.effort,
            self.engine,
            key.clone(),
            body,
        ));
        self.wait(job, text, provider.name(), w, cx);
        Ok(())
    }
    #[cfg(unix)]
    fn receive(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() {
            return;
        }
        if let (Some(rt), Ok(code)) = (runtime(), assistant::inbox::code()) {
            self.code = Some(code.clone());
            let job = rt.spawn(assistant::inbox::receive(code, self.engine));
            self.wait(job, "Received proposal".into(), "MCP", w, cx);
        } else {
            self.error = Some("MCP unavailable.");
            cx.notify()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, Mode, Zeroizing, prompt, safe_label};
    #[test]
    fn planning_never_accepts_an_action() {
        let write = super::assistant::parse(
            super::Engine::Sqlite,
            r#"{"op":"create_table","sql":"CREATE TABLE demo (id INTEGER)"}"#,
        )
        .unwrap();
        assert!(!super::accepts_reply("  /plan design", &write));
        assert!(super::accepts_reply("/build design", &write));
        assert!(super::accepts_reply(
            "/plan design",
            &super::Plan::Advice("Start small".into())
        ));
    }
    #[test]
    fn only_explicit_refs_leave_and_keys_stay_out() {
        assert!(Mode::default() == Mode::Ask);
        let mut config = Config::default();
        config.keys[2] = Zeroizing::new("SYNTHETIC_SECRET".to_owned());
        let refs = vec![
            ("@file".into(), "customers.sql".into()),
            ("@last".into(), "prior".into()),
        ];
        let body = prompt("/plan @file design", &refs, Mode::Ask, &config).unwrap();
        assert!(body.contains("customers.sql") && !body.contains("prior"));
        for text in [
            "@unknown query",
            "/run x",
            "SYNTHETIC_SECRET",
            "postgres://example",
            "sk-test",
        ] {
            assert!(prompt(text, &refs, Mode::Auto, &config).is_err());
        }
        assert!(!safe_label("/Users/a/file.sql"));
    }
}
