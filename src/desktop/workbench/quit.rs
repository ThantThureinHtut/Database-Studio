use super::{Engine, ResultsView, RowTool, Tab, Tool, Workbench, demo, query::QuerySource};
use crate::desktop::{
    dialog::{ReviewButton, review_plan, save_before_quit},
    toast::{ToastMessage, ToastWindowExt},
    tools::Review,
};
use gpui_kit::*;

enum Pending {
    RowDialog(AnyWindowHandle, Entity<RowTool>),
    Cell(usize, Tab, Entity<ResultsView>, (EntityId, SharedString)),
    Definition(usize, Entity<Review>),
    Query(QuerySource, EntityId),
}

impl Workbench {
    fn pending_quit_changes(&self, cx: &App) -> Vec<Pending> {
        let mut pending = Vec::new();
        for (window, tool) in &self.row_dialogs {
            if let Some(tool) = tool.upgrade().filter(|tool| tool.read(cx).dirty(cx)) {
                pending.push(Pending::RowDialog(*window, tool));
            }
        }
        for (index, profile) in self.profiles.iter().enumerate() {
            if let Some(results) = &profile.object_results
                && let Some(edit) = results.read(cx).unsaved_edit(cx)
            {
                pending.push(Pending::Cell(index, Tab::Object, results.clone(), edit));
            }
            match &profile.tool {
                Some(Tool::Review(_, review)) if review.read(cx).definition_dirty(cx) => {
                    pending.push(Pending::Definition(index, review.clone()));
                }
                _ => {}
            }
            for (key, draft) in profile.query_drafts() {
                if draft.dirty(key.engine(), cx) {
                    pending.push(Pending::Query(
                        QuerySource {
                            profile: index,
                            key,
                        },
                        draft.editor.entity_id(),
                    ));
                }
            }
        }
        pending
    }

    pub(super) fn query_file_busy(&self) -> bool {
        self.query_path_change.is_some()
            || self.profiles.iter().any(|profile| {
                profile.query_files.changing()
                    || profile.query_drafts().any(|(_, draft)| draft.save_busy())
            })
    }

    fn has_unsaved_preview(&self, cx: &App) -> bool {
        self.profiles.iter().any(|profile| {
            Engine::ALL
                .into_iter()
                .filter(|engine| !demo::relational(*engine))
                .any(|engine| {
                    profile.rows[engine as usize]
                        .as_ref()
                        .is_some_and(|rows| rows.count() > 0)
                })
                || matches!(&profile.tool, Some(Tool::Rows(_, tool)) if tool.read(cx).dirty(cx))
        })
    }

    pub(in crate::desktop) fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.quit_in_progress {
            return;
        }
        window.activate_window();
        if self.live_creation_pending(None) {
            quit_error(
                "Wait for the database to confirm the creation before quitting.",
                window,
                cx,
            );
            return;
        }
        if self.query_file_busy() {
            quit_error(
                "Wait for the query file operation to finish before quitting.",
                window,
                cx,
            );
            return;
        }
        let pending = self.pending_quit_changes(cx);
        if self.has_unsaved_preview(cx) {
            quit_error(
                "Finish or remove the open document or key changes before quitting.",
                window,
                cx,
            );
            return;
        }
        if self.session_store.is_none()
            && (self.session_revision > 0
                || pending
                    .iter()
                    .any(|item| !matches!(item, Pending::Query(..))))
        {
            quit_error(
                "The workspace file is unavailable. DataStudio is still open.",
                window,
                cx,
            );
            return;
        }
        let confirmation =
            (!pending.is_empty()).then(|| save_before_quit(pending.len(), window, cx));
        self.quit_in_progress = true;
        cx.spawn_in(window, async move |view, cx| {
            let mut ready = match confirmation {
                Some(confirmation) => confirmation.recv().await == Ok(true),
                None => true,
            };
            if ready {
                for item in pending {
                    if !item.save(&view, cx).await {
                        ready = false;
                        break;
                    }
                }
            }
            if ready {
                ready = flush_workspace(&view, cx).await;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                view.quit_in_progress = false;
                if ready {
                    if view.query_file_busy()
                        || view.has_unsaved_preview(cx)
                        || !view.pending_quit_changes(cx).is_empty()
                    {
                        quit_error(
                            "There are more unsaved changes. Quit again to review them.",
                            window,
                            cx,
                        );
                    } else {
                        cx.quit();
                    }
                }
            });
        })
        .detach();
    }

    fn show_quit_item(&mut self, index: usize, tab: Tab, window: &Window, cx: &mut Context<Self>) {
        self.activate_profile(index, window, cx);
        if self.profiles[index].tab_is_in_main(tab) {
            self.show_workspace(window);
            self.tab = tab;
        }
        cx.notify();
    }
}

impl Pending {
    async fn save(self, owner: &WeakEntity<Workbench>, cx: &mut AsyncWindowContext) -> bool {
        match self {
            Self::Query(source, editor) => {
                let save = owner.update_in(cx, |view, window, cx| {
                    let draft = view.query_document(source)?;
                    if draft.editor.entity_id() != editor {
                        return None;
                    }
                    let save = view.save_query_for_quit(source, window, cx);
                    if save.is_none() {
                        quit_error("Could not start saving this query file.", window, cx);
                    }
                    save
                });
                match save {
                    Ok(Some(result)) => result.recv().await == Ok(true),
                    _ => false,
                }
            }
            Self::Definition(index, review) => {
                let confirm = owner.update_in(cx, |view, window, cx| {
                    if !matches!(&view.profiles[index].tool, Some(Tool::Review(_, open)) if *open == review) {
                        return None;
                    }
                    view.show_quit_item(index, Tab::Tool, window, cx);
                    Some((view.profiles[index].tab_title(Tab::Tool), view.preferences))
                });
                let Ok(Some((label, preferences))) = confirm else {
                    return false;
                };
                let confirm = cx.update(|window, cx| {
                    let plan = review.update(cx, |view, cx| view.quit_plan(window, cx));
                    let Some(plan) = plan else {
                        quit_error("Check the table design before saving.", window, cx);
                        return None;
                    };
                    Some(review_plan(
                        "Review table changes",
                        label,
                        Some(preferences.sql_preview(plan, cx)),
                        ReviewButton::Primary("Apply"),
                        window,
                        cx,
                    ))
                });
                let Ok(Some(confirm)) = confirm else {
                    return false;
                };
                if confirm.recv().await != Ok(true) {
                    return false;
                }
                cx.update(|window, cx| review.update(cx, |view, cx| view.finish(window, cx)))
                    .unwrap_or(false)
            }
            Self::Cell(index, tab, results, edit) => cx
                .update(|window, cx| {
                    let _ =
                        owner.update(cx, |view, cx| view.show_quit_item(index, tab, window, cx));
                    if results.read(cx).unsaved_edit(cx) != Some(edit) {
                        quit_error(
                            "A cell edit changed during saving. Quit again to review it.",
                            window,
                            cx,
                        );
                        return false;
                    }
                    results.update(cx, |view, cx| view.save_inline_on_close(window, cx))
                })
                .unwrap_or(false),
            Self::RowDialog(window, tool) => window
                .update(cx, |_, window, cx| {
                    tool.update(cx, |view, cx| view.stage(window, cx))
                })
                .unwrap_or(false),
        }
    }
}

async fn flush_workspace(owner: &WeakEntity<Workbench>, cx: &mut AsyncWindowContext) -> bool {
    let Ok((revision, snapshot)) = owner.read_with(cx, |view, _| {
        (view.session_revision, view.session_snapshot())
    }) else {
        return false;
    };
    let Some((store, _, snapshot)) = snapshot else {
        if revision != 0 {
            let _ = cx.update(|window, cx| {
                quit_error(
                    "The workspace file is unavailable. DataStudio is still open.",
                    window,
                    cx,
                );
            });
            return false;
        }
        return true;
    };
    let saved = cx
        .background_executor()
        .spawn(async move { store.save(revision, snapshot) })
        .await;
    cx.update(|window, cx| match saved {
        Ok(()) => {
            if owner
                .upgrade()
                .is_some_and(|view| view.read(cx).session_revision == revision)
            {
                true
            } else {
                quit_error(
                    "The workspace changed during saving. Quit again to review it.",
                    window,
                    cx,
                );
                false
            }
        }
        Err(error) => {
            let message = if error.kind() == std::io::ErrorKind::AlreadyExists {
                "The workspace changed on disk. DataStudio is still open."
            } else {
                "Could not save the workspace. DataStudio is still open."
            };
            quit_error(message, window, cx);
            false
        }
    })
    .unwrap_or(false)
}

fn quit_error(message: &'static str, window: &mut Window, cx: &mut App) {
    window.show_toast(ToastMessage::error(message), cx);
}
