use super::*;

pub(super) struct Draft {
    provider: Provider,
    inputs: [Entity<InputState>; 3],
    remove: [bool; 3],
    _changes: Vec<Subscription>,
}
impl Draft {
    pub(super) fn new(provider: Provider, window: &mut Window, cx: &mut Context<Settings>) -> Self {
        let mut changes = Vec::new();
        let inputs = Provider::ALL.map(|p| {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Paste API key")
                    .validate(|s, _| s.len() <= 512 && s.bytes().all(|b| b.is_ascii_graphic()))
            });
            changes.push(
                cx.subscribe(&input, move |state, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        if !state.ai.inputs[p as usize].read(cx).value().is_empty() {
                            state.ai.remove[p as usize] = false;
                        }
                        cx.notify()
                    }
                }),
            );
            input
        });
        Self {
            provider,
            inputs,
            remove: [false; 3],
            _changes: changes,
        }
    }
    pub(super) fn valid(&self, cx: &App) -> bool {
        Provider::ALL
            .into_iter()
            .all(|p| p.accepts(&self.inputs[p as usize].read(cx).value()))
    }
    pub(super) fn changed(&self, view: &Workbench, cx: &App) -> bool {
        self.provider != view.ai.provider
            || self.remove.contains(&true)
            || self.inputs.iter().any(|i| !i.read(cx).value().is_empty())
    }
    pub(super) fn save(
        &mut self,
        view: &mut Workbench,
        window: &mut Window,
        cx: &mut Context<Settings>,
    ) -> bool {
        if !self.changed(view, cx) {
            return false;
        }
        view.ai.provider = self.provider;
        for (index, input) in self.inputs.iter().enumerate() {
            let value = input.read(cx).value();
            if self.remove[index] || !value.is_empty() {
                view.ai.keys[index] = zeroize::Zeroizing::new(value.to_string());
                self.remove[index] = false;
                input.update(cx, |i, cx| i.set_value("", window, cx));
            }
        }
        if let Some(chat) = &view.chat {
            chat.update(cx, |chat, cx| chat.reset(window, cx));
        }
        true
    }
}
pub(super) fn providers(owner: &Entity<Workbench>, state: &Entity<Settings>, cx: &App) -> Div {
    let draft = &state.read(cx).ai;
    let config = &owner.read(cx).ai;
    pane().gap_3()
        .child("Apply to load models from the selected provider. Pick a model in Chat. Keys stay in memory until quit. Changing keys or provider clears chat.")
        .children(Provider::ALL.map(|p|{
            let i=p as usize;
            let active=draft.provider==p;
            let saved=!config.keys[i].is_empty();
            let remove=draft.remove[i];
            let select=state.clone();
            let clear=state.clone();
            div().flex().flex_col().gap_2().p_3().rounded_md().border_1().border_color(if active{cx.theme().primary}else{cx.theme().border})
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(p.name()))
                .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).min_w_0().truncate().child(if saved && config.provider==p {config.catalog.status()} else {String::new()}))
                .child(div().flex_1())
                .child(Button::new(("choose-ai",i)).small().custom(tab_style(active,cx)).label(if active{"Selected"}else{"Use"}).on_click(move|_,_,cx|select.update(cx,|s,cx|{s.ai.provider=p;cx.notify()}))))
            .child(div().flex().gap_2().items_center()
                .child(div().flex_1().min_w_0().child(Input::new(&draft.inputs[i]).aria_label(format!("{} API key",p.name()))))
                .children(saved.then(||Button::new(("remove-key",i)).small().ghost().label(if remove{"Undo removal"}else{"Remove key"}).on_click(move|_,w,cx|clear.update(cx,|s,cx|{
                    s.ai.inputs[i].update(cx,|input,cx|input.set_value("",w,cx));s.ai.remove[i] = !remove;cx.notify()
                })))))
            .children((!p.accepts(&draft.inputs[i].read(cx).value())).then(||div().text_color(cx.theme().danger).child("This key belongs to another provider.")))
            .children(saved.then(||div().text_color(cx.theme().muted_foreground).child(if remove{"Will remove on Save"}else{"Key set for this session. Leave blank to keep it."})))
        }))
        .child("Send uses your provider account. Charges and retention policies may apply. Keep credentials and private data out of chat.")
}
pub(super) fn mcp(cx: &App) -> Div {
    let config=std::env::current_exe().ok().and_then(|p|p.to_str().map(str::to_owned)).map(|path|serde_json::json!({"mcpServers":{"datastudio":{"command":path,"args":["--mcp"]}}}));
    pane().gap_3()
    .child(section("Connect an AI client",cx)
        .child("1. Copy the local server configuration into your AI client’s MCP settings. Restart the client. No DataStudio API key is needed.")
        .children(config.map(|config|{
            let text=serde_json::to_string_pretty(&config).unwrap_or_default();
            div().flex().flex_col().gap_2().child(div().p_3().bg(cx.theme().muted).rounded_md().font_family(cx.theme().mono_font_family.clone()).child(text.clone()))
                .child(Button::new("copy-mcp").label("Copy configuration").on_click(move|_,w,cx|{
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    w.show_toast(ToastMessage::success("MCP configuration copied."),cx)
                }))
        }))
        .child("2. Ask the client to call get_rules, then preview_plan. Copy only the JSON plan into SQL Assistant → MCP → Import.")
        .child(if cfg!(unix){"3. For direct delivery, select Receive. Give your client the one-use code for request_review. It expires in two minutes."}else{"3. Check the imported proposal in the desktop app."}))
    .child(section("Access limits",cx).child("The server uses local standard input and output. It cannot read connections, run queries, access files or approve changes. Review every draft in DataStudio."))
}
