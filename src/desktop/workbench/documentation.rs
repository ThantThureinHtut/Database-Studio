//! Offline help replaces the workbench surface temporarily, without closing any tabs.
use super::*;
use gpui_kit::component::{
    Selectable,
    input::{Escape, Input, InputEvent, InputState, MoveDown, MoveUp},
};

const GUIDE: &str = include_str!("../../../docs/desktop-guide.md");
const SHORTCUTS: &str = "Keyboard shortcuts";
#[derive(Clone, Copy)]
struct Topic {
    category: &'static str,
    title: &'static str,
    body: &'static str,
}
fn topics() -> Vec<Topic> {
    let mut entries = vec![];
    for chapter in GUIDE.trim_start_matches("# ").split("\n# ") {
        let mut parts = chapter.split("\n## ");
        let category = parts.next().unwrap_or_default().trim();
        for article in parts {
            if let Some((title, body)) = article.split_once('\n') {
                entries.push(Topic {
                    category,
                    title: title.trim(),
                    body: body.trim(),
                });
            }
        }
    }
    entries
}
impl Topic {
    fn icon(self) -> IconName {
        match self.title {
            SHORTCUTS => IconName::Keyboard,
            "Get started" => IconName::BookOpen,
            "Connect a database" => IconName::Server,
            "Files and folders" => IconName::FolderOpen,
            "Tabs and layout" => IconName::Columns2,
            "Themes and settings" => IconName::PaintBucket,
            "Create a table" => IconName::Table2,
            "Columns and rows" => IconName::Rows2,
            "Run a query" => IconName::Play,
            "Results and export" => IconName::FileDown,
            "MongoDB and Redis" => IconName::Database,
            "AI chat" => IconName::Sparkles,
            "Commands and context" => IconName::Paperclip,
            "Review AI changes" => IconName::ShieldCheck,
            _ => IconName::Cable,
        }
    }
    fn matches(self, query: &str) -> bool {
        query.is_empty() || {
            let text = format!("{} {} {}", self.category, self.title, self.body).to_lowercase();
            query.split_whitespace().all(|word| text.contains(word))
        }
    }
}

pub(super) struct Reader {
    owner: WeakEntity<Workbench>,
    return_to: FocusHandle,
    search: Entity<InputState>,
    _watch: Subscription,
    topics: Vec<Topic>,
    selected: usize,
    article: ScrollHandle,
    sidebar: ScrollHandle,
}

impl Workbench {
    pub(super) fn open_documentation(
        &mut self,
        title: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) || self.documentation.is_some() {
            return;
        }
        let owner = cx.weak_entity();
        let return_to = window
            .focused(cx)
            .filter(|target| self.shell_focus.contains(target, window))
            .unwrap_or_else(|| self.shell_focus.clone());
        let topics = topics();
        let selected = topics
            .iter()
            .position(|t| Some(t.title) == title)
            .unwrap_or_default();
        let docs = cx.new(|cx: &mut Context<Reader>| {
            let search = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Search documentation")
                    .validate(|text, _| text.len() <= 100)
            });
            let watch = cx.subscribe(&search, |s, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    s.sidebar.set_offset(Point::default());
                    let results = s.results(cx);
                    if let Some(&i) = results.first()
                        && !results.contains(&s.selected)
                    {
                        s.select(i, cx);
                    }
                    cx.notify();
                }
            });
            Reader {
                owner,
                return_to,
                search,
                _watch: watch,
                topics,
                selected,
                article: ScrollHandle::new(),
                sidebar: ScrollHandle::new(),
            }
        });
        docs.read(cx)
            .search
            .read(cx)
            .focus_handle(cx)
            .focus(window, cx);
        if selected > 0 {
            docs.read(cx).sidebar.scroll_to_item(selected);
        }
        self.documentation = Some(docs);
        cx.notify()
    }
}

impl Reader {
    fn results(&self, cx: &App) -> Vec<usize> {
        let q = self.search.read(cx).value().trim().to_lowercase();
        self.topics
            .iter()
            .enumerate()
            .filter(|(_, t)| t.matches(&q))
            .map(|(i, _)| i)
            .collect()
    }
    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.article.set_offset(Point::default());
        cx.notify()
    }
    fn close(&self, w: &mut Window, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |owner, cx| {
            owner.documentation = None;
            // The search input is going away. Give the workspace keyboard focus
            // now, even if a detached tab or a closed popup owned the old handle.
            owner.shell_focus.focus(w, cx);
            let focus = self.return_to.clone();
            let shell = owner.shell_focus.clone();
            w.on_next_frame(move |w, cx| {
                if shell.is_focused(w) && focus.is_rendered(w) {
                    focus.focus(w, cx);
                }
            });
            cx.notify()
        });
    }
    fn move_selection(&mut self, previous: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.search.read(cx).focus_handle(cx).is_focused(w) {
            return;
        }
        let results = self.results(cx);
        if let Some(pos) = results.iter().position(|&i| i == self.selected) {
            let next = if previous {
                pos.saturating_sub(1)
            } else {
                (pos + 1).min(results.len() - 1)
            };
            self.select(results[next], cx);
            self.sidebar.scroll_to_item(next);
        }
        cx.stop_propagation()
    }
    fn navigation(&self, indices: &[usize], compact: bool, cx: &Context<Self>) -> Div {
        let mut menu = div()
            .id("guide-tabs")
            .flex()
            .min_w_0()
            .min_h_0()
            .flex_1()
            .gap_1()
            .track_scroll(&self.sidebar)
            .when_else(
                compact,
                |d| d.overflow_x_scroll(),
                |d| d.flex_col().overflow_y_scroll(),
            );
        let mut previous = "";
        for &i in indices {
            let topic = self.topics[i];
            let active = i == self.selected;
            let mut item = div().flex().flex_col().flex_shrink_0();
            if !compact && previous != topic.category {
                item = item.child(
                    div()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(cx.theme().muted_foreground)
                        .child(topic.category),
                );
            }
            previous = topic.category;
            let label = div()
                .flex()
                .items_center()
                .gap_2()
                .when(!compact, |d| d.w_full())
                .child(
                    Icon::new(topic.icon())
                        .size(px(15.))
                        .when(active, |icon| icon.text_color(cx.theme().primary)),
                )
                .child(
                    div()
                        .when(active, |t| t.font_weight(FontWeight::SEMIBOLD))
                        .child(topic.title),
                );
            menu = menu.child(
                item.child(
                    Button::new(("guide-topic", i))
                        .ghost()
                        .selected(active)
                        .accessibility_label(topic.title)
                        .h(px(30.))
                        .px_2()
                        .when(!compact, |b| b.w_full())
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| s.select(i, cx))),
                ),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .p_3()
            .bg(cx.theme().sidebar)
            .border_color(cx.theme().border)
            .when_else(
                compact,
                |d| d.h(px(106.)).border_b_1(),
                |d| d.w(px(246.)).border_r_1(),
            )
            .child(
                Input::new(&self.search)
                    .prefix(Icon::new(IconName::Search).small())
                    .aria_label("Search documentation")
                    .cleanable(true),
            )
            .child(menu)
    }
    fn article(&self, indices: &[usize], w: &Window, cx: &Context<Self>) -> Div {
        let Some(pos) = indices.iter().position(|&i| i == self.selected) else {
            return div()
                .py_6()
                .child("No matching guides. Try another word or clear the search.");
        };
        let topic = self.topics[self.selected];
        let theme = cx.theme();
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .w_full()
            .max_w(px(720.))
            .py_6()
            .text_size(px(14.))
            .line_height(px(22.))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.primary)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(topic.category),
            )
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(27.))
                    .line_height(px(34.))
                    .child(topic.title),
            );
        let mut lines = topic.body.lines().filter(|line| !line.is_empty());
        if let Some(intro) = lines.next() {
            content = content.child(div().text_color(theme.muted_foreground).pb_2().child(intro));
        }
        if topic.title == SHORTCUTS {
            content = content.child(workspace_controls::shortcuts(w, cx));
        }
        while let Some(line) = lines.next() {
            if line == "```sql" {
                let sql = lines
                    .by_ref()
                    .take_while(|line| *line != "```")
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Some(owner) = self.owner.upgrade() {
                    let code = owner.read(cx).preferences.sql_preview(sql.clone(), cx);
                    content = content.child(
                        div()
                            .flex()
                            .flex_col()
                            .rounded_md()
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .px_3()
                                    .py_1()
                                    .child("SQL")
                                    .child(
                                        Button::new("copy-example")
                                            .small()
                                            .ghost()
                                            .icon(IconName::Copy)
                                            .label("Copy")
                                            .on_click(move |_, w, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    sql.clone(),
                                                ));
                                                w.show_toast(
                                                    ToastMessage::success("Example copied."),
                                                    cx,
                                                )
                                            }),
                                    ),
                            )
                            .child(code.render(div().p_3().bg(code.background(theme.muted)), cx)),
                    );
                }
            } else if let Some(h) = line.strip_prefix("### ") {
                content = content.child(
                    div()
                        .pt_2()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(17.))
                        .child(h),
                )
            } else if let Some((num, step)) = line
                .split_once(". ")
                .filter(|(n, _)| n.parse::<u8>().is_ok())
            {
                content = content.child(
                    div()
                        .flex()
                        .gap_3()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(23.))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(theme.secondary)
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(num),
                        )
                        .child(div().min_w_0().flex_1().child(step)),
                )
            } else {
                content = content.child(div().child(line))
            }
        }
        let mut footer = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .border_t_1()
            .border_color(theme.border)
            .mt_4()
            .pt_3();
        for delta in [-1isize, 1] {
            if delta == 1 {
                footer = footer.child(div().flex_1())
            }
            if let Some(&i) = pos.checked_add_signed(delta).and_then(|n| indices.get(n)) {
                let name = self.topics[i].title;
                footer = footer.child(
                    Button::new(("neighbor", i))
                        .ghost()
                        .small()
                        .label(if delta < 0 {
                            format!("‹  {name}")
                        } else {
                            format!("{name}  ›")
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.select(i, cx);
                            s.sidebar
                                .scroll_to_item(pos.checked_add_signed(delta).unwrap());
                        })),
                );
            }
        }
        content.child(footer)
    }
}

impl Render for Reader {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = w.viewport_size().width < px(710.);
        let owner = self.owner.clone();
        let indices = self.results(cx);
        let inset = if cfg!(target_os = "macos") && !w.is_fullscreen() {
            px(88.)
        } else {
            px(12.)
        };
        let title = TitleBar::new()
            .on_close_window(move |_, w, cx| {
                let _ = owner.update(cx, |v, cx| v.request_quit(w, cx));
            })
            .pl(inset)
            .h(px(40.))
            .bg(cx.theme().title_bar)
            .child(
                div()
                    .flex()
                    .items_center()
                    .w_full()
                    .gap_2()
                    .pr_3()
                    .child(Icon::new(IconName::BookOpen).small())
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Documentation"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("exit-docs")
                            .small()
                            .ghost()
                            .icon(IconName::ArrowLeft)
                            .label(if compact { "Back" } else { "Back to workspace" })
                            .on_click(cx.listener(|s, _, w, cx| s.close(w, cx))),
                    ),
            );
        div()
            .id("documentation")
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .font_family(cx.theme().font_family.clone())
            .text_size(px(UI_TEXT))
            .text_color(cx.theme().foreground)
            .key_context("DataStudioDocs")
            .capture_action(cx.listener(|s, _: &MoveDown, w, cx| s.move_selection(false, w, cx)))
            .capture_action(cx.listener(|s, _: &MoveUp, w, cx| s.move_selection(true, w, cx)))
            .capture_action(cx.listener(|s, _: &Escape, w, cx| {
                s.close(w, cx);
                cx.stop_propagation();
            }))
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    s.close(w, cx);
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|s, _: &OpenDocumentation, w, cx| s.close(w, cx)))
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .when(compact, |d| d.flex_col())
                    .child(self.navigation(&indices, compact, cx))
                    .child(
                        div()
                            .id("doc-content")
                            .min_h_0()
                            .min_w_0()
                            .flex_1()
                            .overflow_y_scroll()
                            .track_scroll(&self.article)
                            .child(
                                div()
                                    .flex()
                                    .justify_center()
                                    .px(if compact { px(16.) } else { px(40.) })
                                    .child(self.article(&indices, w, cx)),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{SHORTCUTS, topics};
    #[test]
    fn guide_index_covers_the_native_routes_and_searches_body_text() {
        let list = topics();
        for title in [
            "Create a table",
            SHORTCUTS,
            "AI chat",
            "MCP clients",
            "Review AI changes",
            "Run a query",
        ] {
            assert_eq!(list.iter().filter(|t| t.title == title).count(), 1);
        }
        for (i, topic) in list.iter().enumerate() {
            assert!(!topic.body.is_empty() && !topic.category.is_empty());
            assert!(!list[..i].iter().any(|t| t.title == topic.title));
            assert_eq!(topic.body.matches("```").count() % 2, 0);
        }
        assert!(
            list.iter()
                .any(|t| t.title == "Create a table" && t.matches("primary reviewed"))
        );
        assert!(!list.iter().any(|t| t.matches("unlisted-no-match")));
    }
}
