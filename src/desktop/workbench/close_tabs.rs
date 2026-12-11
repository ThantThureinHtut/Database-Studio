use super::{Tab, Tool, Workbench, WorkspaceProfile};
use crate::desktop::dialog::{SaveChoice, save_before_close};
use crate::desktop::toast::{ToastMessage, ToastWindowExt};
use gpui_kit::*;

#[derive(PartialEq, Eq)]
enum Unsaved {
    Query(EntityId, u64),
    Definition(EntityId),
    Cell(EntityId, SharedString),
}

impl WorkspaceProfile {
    fn unsaved(&self, tab: Tab, cx: &App) -> Option<Unsaved> {
        match tab {
            Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => {
                let key = self.query_key(tab)?;
                let draft = self.query_for(key)?;
                let (editor, revision) = draft.edit_stamp();
                draft
                    .dirty(key.engine(), cx)
                    .then_some(Unsaved::Query(editor, revision))
            }
            Tab::Tool => match &self.tool {
                Some(Tool::Review(_, review)) if review.read(cx).definition_dirty(cx) => {
                    Some(Unsaved::Definition(review.entity_id()))
                }
                _ => None,
            },
            Tab::Object => self
                .results_for(tab)?
                .read(cx)
                .unsaved_edit(cx)
                .map(|(entity, text)| Unsaved::Cell(entity, text)),
            Tab::Overview => None,
        }
    }

    fn results_for(&self, tab: Tab) -> Option<&Entity<super::ResultsView>> {
        match tab {
            Tab::Object => self.object_results.as_ref(),
            _ => None,
        }
    }
}

impl Workbench {
    pub(super) fn close_tab_set(
        &mut self,
        index: usize,
        tabs: &[Tab],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &self.profiles[index];
        let pending = tabs.iter().enumerate().find_map(|(position, &tab)| {
            if !profile.tab_is_open(tab) {
                None
            } else if profile
                .query_key(tab)
                .and_then(|key| profile.query_for(key))
                .is_some_and(|draft| {
                    draft.save_busy()
                        || draft
                            .file_path()
                            .is_some_and(|path| self.query_file_locked(path))
                })
            {
                Some((position, None))
            } else {
                profile
                    .unsaved(tab, cx)
                    .map(|draft| (position, Some(draft)))
            }
        });
        let Some((position, draft)) = pending else {
            self.close_tab_set_now(index, tabs, window, cx);
            return;
        };
        if position > 0 {
            self.close_tab_set_now(index, &tabs[..position], window, cx);
        }
        let Some(draft) = draft else {
            window.show_toast(
                ToastMessage::error("Wait for the query file operation to finish before closing."),
                cx,
            );
            return;
        };
        let tabs = tabs[position..].to_vec();
        let tab = tabs[0];
        let engine = self.profiles[index].draft.engine;
        let choice = save_before_close(self.profiles[index].tab_title(tab), window, cx);
        cx.spawn_in(window, async move |view, cx| {
            let Ok(choice) = choice.recv().await else {
                return;
            };
            let _ = view.update_in(cx, |view, window, cx| {
                let profile = &view.profiles[index];
                if matches!(choice, SaveChoice::Cancel)
                    || !profile.tab_is_open(tab)
                    || profile.draft.engine != engine
                    || profile.unsaved(tab, cx) != Some(draft)
                {
                    return;
                }
                match choice {
                    SaveChoice::Discard => {
                        if let Some(source) = view.query_source(index, tab)
                            && let Some(draft) = view.query_document_mut(source)
                        {
                            draft.discard_edits(source.key.engine(), window, cx);
                        }
                        view.close_tab_set_now(index, &[tab], window, cx);
                        if tabs.len() > 1 {
                            view.close_tab_set(index, &tabs[1..], window, cx);
                        }
                    }
                    SaveChoice::Save => view.save_and_close_tab(index, tabs, window, cx),
                    SaveChoice::Cancel => {}
                }
            });
        })
        .detach();
    }

    fn save_and_close_tab(
        &mut self,
        index: usize,
        tabs: Vec<Tab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tab = tabs[0];
        let profile = &self.profiles[index];
        match tab {
            Tab::Query | Tab::HistoryQuery | Tab::QueryFile(_) => {
                if let Some(source) = self.query_source(index, tab) {
                    self.save_query_on_close(source, tabs, window, cx);
                }
            }
            Tab::Tool => {
                if let Some(Tool::Review(_, review)) = &profile.tool {
                    let review = review.clone();
                    let owner = cx.entity();
                    window.defer(cx, move |window, cx| {
                        let saved =
                            review.update(cx, |review, cx| review.save_definition(window, cx));
                        if saved && tabs.len() > 1 {
                            owner.update(cx, |view, cx| {
                                view.close_tab_set(index, &tabs[1..], window, cx)
                            });
                        }
                    });
                }
            }
            Tab::Object => {
                if let Some(results) = profile.results_for(tab).cloned() {
                    let owner = cx.entity();
                    window.defer(cx, move |window, cx| {
                        if results.update(cx, |view, cx| view.save_inline_on_close(window, cx)) {
                            owner.update(cx, |view, cx| {
                                view.close_tab_set(index, &tabs, window, cx)
                            });
                        }
                    });
                }
            }
            Tab::Overview => {}
        }
    }
}
