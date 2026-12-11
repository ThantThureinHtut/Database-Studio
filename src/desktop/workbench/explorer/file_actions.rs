use super::{NodeId, NodeKind, QueryId, Workbench};
use crate::desktop::{
    chrome::menu_command,
    toast::{ToastMessage, ToastWindowExt},
    workbench::query_files::{CutReview, QueryItemSource, QueryItems},
};
use gpui_kit::{
    assets::IconName,
    component::{
        input::{Copy, Cut, Paste},
        menu::{PopupMenu, PopupMenuItem},
    },
    *,
};
use std::{
    path::Path,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

const FILE_CLIPBOARD_PREFIX: &str = "DataStudio/query-items/";

pub(super) struct FileClipboard {
    items: QueryItems,
    cut: Option<CutReview>,
    token: String,
}

fn independent_query_sources(sources: Vec<QueryItemSource>) -> Vec<QueryItemSource> {
    let folders: Vec<_> = sources
        .iter()
        .filter(|source| source.folder)
        .map(|source| source.path.clone())
        .collect();
    sources
        .into_iter()
        .filter(|source| {
            !folders
                .iter()
                .any(|folder| source.path != *folder && source.path.starts_with(folder))
        })
        .collect()
}

impl Workbench {
    pub(super) fn explorer_clipboard_matches(&self, cx: &App) -> bool {
        let Some(files) = &self.explorer.file_clipboard else {
            return false;
        };
        cx.read_from_clipboard()
            .as_ref()
            .and_then(|item| item.metadata())
            .is_some_and(|token| files.token == *token)
    }

    pub(super) fn query_clipboard_menu(
        mut menu: PopupMenu,
        node: NodeId,
        view: &WeakEntity<Self>,
        copyable: bool,
        can_paste: bool,
    ) -> PopupMenu {
        if copyable {
            for (item, cut) in [
                (PopupMenuItem::new("Cut").action(Box::new(Cut)), true),
                (
                    menu_command(IconName::Copy, "Copy").action(Box::new(Copy)),
                    false,
                ),
            ] {
                let owner = view.clone();
                menu = menu.item(item.on_click(move |_, window, cx| {
                    let _ = owner.update(cx, |view, cx| {
                        view.put_explorer_files(node, cut, window, cx)
                    });
                }));
            }
        }
        let owner = view.clone();
        menu.item(
            menu_command(IconName::ClipboardPaste, "Paste")
                .action(Box::new(Paste))
                .disabled(!can_paste)
                .on_click(move |_, window, cx| {
                    let _ =
                        owner.update(cx, |view, cx| view.paste_explorer_files(node, window, cx));
                }),
        )
    }

    pub(super) fn put_explorer_files(
        &mut self,
        node: NodeId,
        cut: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sources = if let Some(members) = self.explorer.selection.group_at(node) {
            let rows = self.explorer_nodes();
            if members
                .iter()
                .any(|&item| rows.contains(&item) && self.query_item_source(item).is_none())
            {
                window.show_toast(
                    ToastMessage::info(
                        "Set a workspace folder before copying or moving these query files.",
                    ),
                    cx,
                );
                return;
            }
            self.selected_query_sources(&rows)
        } else if self.explorer.selection.contains(node) {
            self.query_item_source(node).into_iter().collect()
        } else {
            return;
        };
        if sources.is_empty() {
            return;
        }
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let token = format!(
            "{FILE_CLIPBOARD_PREFIX}{}/{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let text = sources
            .iter()
            .filter_map(|source| source.path.file_name())
            .map(|name| name.to_string_lossy())
            .collect::<Vec<_>>()
            .join("\n");
        let message = if cut {
            "Cut to clipboard. Paste into a folder to move the selection."
        } else {
            "Copied query items to the clipboard."
        };
        let cut = cut.then(|| CutReview::capture(&sources, cx));
        self.explorer.file_clipboard = Some(FileClipboard {
            items: QueryItems {
                profile: node.profile,
                engine: self.profiles[node.profile].draft.engine,
                sources: sources.into(),
            },
            cut,
            token: token.clone(),
        });
        cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(text, token));
        window.show_toast(ToastMessage::info(message), cx);
    }

    pub(super) fn query_paste_parent(&self, node: NodeId) -> Option<Option<QueryId>> {
        match node.kind {
            NodeKind::QueryFiles | NodeKind::Query => Some(None),
            NodeKind::QueryEntry(id) => {
                let entry = self.profiles[node.profile].query_files.entries.get(&id)?;
                Some(if entry.folder { Some(id) } else { entry.parent })
            }
            _ => None,
        }
    }

    pub(super) fn paste_explorer_files(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let clipboard = cx.read_from_clipboard();
        let Some(token) = clipboard
            .as_ref()
            .and_then(|item| item.metadata())
            .filter(|token| token.starts_with(FILE_CLIPBOARD_PREFIX))
        else {
            return false;
        };
        let result = match (&self.explorer.file_clipboard, self.query_paste_parent(node)) {
            (Some(file_clipboard), Some(parent)) if file_clipboard.token == *token => {
                let items = file_clipboard.items.clone();
                let cut = file_clipboard
                    .cut
                    .clone()
                    .map(|review| (token.clone(), review));
                self.paste_query_items(&items, node.profile, parent, cut, window, cx)
            }
            (Some(file_clipboard), None) if file_clipboard.token == *token => {
                Err("Select Query Files or a folder to paste the selection.")
            }
            _ => Err("Copy or cut the query items again before pasting."),
        };
        if let Err(message) = result {
            window.show_toast(ToastMessage::error(message), cx);
        }
        true
    }

    pub(in crate::desktop::workbench) fn finish_explorer_cut<'a>(
        &mut self,
        token: &str,
        all_completed: bool,
        moved: impl Iterator<Item = &'a Path>,
    ) {
        let Some(clipboard) = &mut self.explorer.file_clipboard else {
            return;
        };
        if clipboard.token != token {
            return;
        }
        if all_completed {
            self.explorer.file_clipboard = None;
            return;
        }
        let moved: Vec<_> = moved.collect();
        let remaining: Rc<[_]> = clipboard
            .items
            .sources
            .iter()
            .filter(|source| !moved.contains(&source.path.as_path()))
            .cloned()
            .collect();
        if remaining.is_empty() {
            self.explorer.file_clipboard = None;
        } else {
            clipboard.items.sources = remaining;
        }
    }

    pub(super) fn paste_into_query(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_explorer_node(index, NodeKind::Query, window, cx);
        let focus = self.profiles[index].query().read(cx).focus_handle(cx);
        window.on_next_frame(move |window, cx| {
            focus.focus(window, cx);
            window.dispatch_action(Box::new(Paste), cx);
        });
    }

    pub(super) fn query_item_source(&self, node: NodeId) -> Option<QueryItemSource> {
        self.profiles[node.profile].folder.as_ref()?;
        self.query_file_source(node)
    }

    fn query_file_source(&self, node: NodeId) -> Option<QueryItemSource> {
        let profile = &self.profiles[node.profile];
        let (entry, folder, path) = match node.kind {
            NodeKind::QueryEntry(id) => {
                let entry = profile.query_files.entries.get(&id)?;
                (Some(id), entry.folder, entry.path.as_path())
            }
            NodeKind::Query => (None, false, profile.query_draft().file_path()?),
            _ => return None,
        };
        Some(QueryItemSource {
            entry,
            folder,
            path: path.to_owned(),
        })
    }

    pub(super) fn explorer_trash_targets(&self, node: NodeId) -> Vec<QueryItemSource> {
        if self.query_paste_parent(node).is_none() {
            return Vec::new();
        }
        let rows = self.selectable_query_rows(node, &self.explorer_nodes());
        independent_query_sources(
            rows.into_iter()
                .filter(|&row| self.explorer.selection.contains(row))
                .filter_map(|row| self.query_file_source(row))
                .collect(),
        )
    }

    pub(super) fn review_explorer_trash(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let targets = self.explorer_trash_targets(node);
        if targets.is_empty() {
            window.show_toast(
                ToastMessage::info("Select the query files or folders to move to Trash."),
                cx,
            );
        } else {
            self.confirm_query_trash(node.profile, targets, window, cx);
        }
    }

    pub(super) fn selected_query_sources(&self, rows: &[NodeId]) -> Vec<QueryItemSource> {
        independent_query_sources(
            rows.iter()
                .copied()
                .filter(|&node| self.explorer.selection.contains(node))
                .filter_map(|node| self.query_item_source(node))
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{QueryItemSource, independent_query_sources};

    #[test]
    fn dragging_a_selection_moves_each_selected_folder_and_its_children_once() {
        let sources = [
            ("Reports/daily.sql", false),
            ("Reports", true),
            ("Reports/January", true),
            ("Reports 2025.sql", false),
        ]
        .map(|(path, folder)| QueryItemSource {
            entry: None,
            folder,
            path: path.into(),
        });
        let moves = independent_query_sources(sources.into());
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].path.to_str(), Some("Reports"));
        assert_eq!(moves[1].path.to_str(), Some("Reports 2025.sql"));
    }
}
