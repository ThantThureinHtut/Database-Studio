use super::*;
use crate::desktop::live_catalog::read::{
    ReadIssue, ReadJob,
    details::{Details, Role as FieldRole},
};

#[derive(Default)]
pub(super) struct Tree {
    branches: Vec<Branch>,
    next: usize,
}
struct Branch {
    id: usize,
    table: NodeKind,
    rows: Vec<Item>,
    _task: Option<Task<()>>,
}
pub(super) struct Item {
    pub parent: NodeKind,
    pub label: String,
    pub hint: String,
    pub icon: Option<ExplorerIcon>,
    pub count: Option<usize>,
    pub open: bool,
    pub focus: FocusHandle,
    pub expander: FocusHandle,
}

impl Item {
    fn new(parent: NodeKind, label: String, cx: &App) -> Self {
        Self {
            parent,
            label,
            hint: String::new(),
            icon: None,
            count: None,
            open: false,
            focus: cx.focus_handle(),
            expander: cx.focus_handle(),
        }
    }
}

fn section(role: FieldRole) -> (usize, ExplorerIcon) {
    use FieldRole::*;
    match role {
        Column => (0, ExplorerIcon::Column),
        Required => (0, ExplorerIcon::Required),
        Primary => (0, ExplorerIcon::Primary),
        Key => (1, ExplorerIcon::Key),
        Foreign => (2, ExplorerIcon::Foreign),
        Index => (3, ExplorerIcon::Index),
        Default => (4, ExplorerIcon::DefaultValue),
    }
}

fn display_hint(role: FieldRole, hint: &str) -> String {
    let (data_type, _) = hint.split_once(" = ").unwrap_or((hint, ""));
    if matches!(
        role,
        FieldRole::Column | FieldRole::Required | FieldRole::Primary
    ) && ["INTEGER", "REAL", "TEXT", "BLOB", "NUMERIC"]
        .iter()
        .any(|name| data_type.eq_ignore_ascii_case(name))
    {
        let mut display = data_type.to_ascii_lowercase();
        display.push_str(&hint[data_type.len()..]);
        display
    } else {
        hint.to_owned()
    }
}

impl Branch {
    fn fill(&mut self, details: Result<Details, ReadIssue>, cx: &App) {
        let data = match details {
            Ok(data) => data,
            Err(e) => {
                self.rows = vec![Item::new(self.table, e.message().into(), cx)];
                return;
            }
        };
        let previous = std::mem::take(&mut self.rows);
        for (group, title) in ["columns", "keys", "foreign keys", "indexes", "defaults"]
            .into_iter()
            .enumerate()
        {
            let items = data.items.iter().filter(|d| section(d.role).0 == group);
            let count = items.clone().count();
            if count == 0 {
                continue;
            }
            let parent = NodeKind::Detail(self.id, self.rows.len());
            let mut header = Item::new(self.table, title.into(), cx);
            header.count = Some(count);
            header.open = previous.iter().any(|r| r.label == title && r.open);
            self.rows.push(header);
            for d in items {
                let mut leaf = Item::new(parent, d.name.clone(), cx);
                leaf.icon = Some(section(d.role).1);
                leaf.hint = display_hint(d.role, &d.hint);
                self.rows.push(leaf);
            }
        }
    }
}

impl Tree {
    pub fn clear(&mut self) {
        self.branches.clear()
    }
    pub fn item(&self, kind: NodeKind) -> Option<&Item> {
        let NodeKind::Detail(id, i) = kind else {
            return None;
        };
        self.branches.iter().find(|b| b.id == id)?.rows.get(i)
    }
    pub fn visible(&self, kind: NodeKind) -> impl Iterator<Item = NodeKind> + '_ {
        self.branches
            .iter()
            .find(move |b| b.table == kind)
            .into_iter()
            .flat_map(|b| {
                b.rows.iter().enumerate().filter_map(move |(i, r)| {
                    let visible = match r.parent {
                        NodeKind::Detail(_, parent) => b.rows[parent].open,
                        _ => true,
                    };
                    visible.then_some(NodeKind::Detail(b.id, i))
                })
            })
    }
}

fn demo_details(rows: &crate::desktop::demo::rows::Rows) -> Result<Details, ReadIssue> {
    let mut data = Details::default();
    for (i, c) in rows.columns().into_iter().enumerate() {
        let role = if i == 0 {
            data.push(
                FieldRole::Key,
                "Primary key".into(),
                format!("({})", c.name),
            )?;
            FieldRole::Primary
        } else if rows.required(i) {
            FieldRole::Required
        } else {
            FieldRole::Column
        };
        data.push(role, c.name.into_owned(), c.data_type.into())?;
    }
    Ok(data)
}

impl WorkspaceProfile {
    pub(super) fn detail_expansion(&self, kind: NodeKind) -> Option<bool> {
        let tree = &self.explorer.details;
        if let Some(row) = tree.item(kind) {
            return row.count.map(|_| row.open);
        }
        if !crate::desktop::demo::relational(self.draft.engine) {
            return None;
        }
        if (self.draft.live && self.can_read_live() && self.explorer.live.table(kind).is_some())
            || (!self.draft.live && table_id(kind).is_some())
        {
            return Some(tree.branches.iter().any(|b| b.table == kind));
        }
        None
    }
    pub(in crate::desktop::workbench) fn refresh_details(&mut self, id: TableId, cx: &App) {
        let kind = table_folders::table_node(id);
        if self.detail_expansion(kind) == Some(true)
            && let Some(rows) = self.rows_for(id)
        {
            let data = demo_details(rows);
            if let Some(branch) = self
                .explorer
                .details
                .branches
                .iter_mut()
                .find(|b| b.table == kind)
            {
                branch.fill(data, cx);
            }
        }
    }
}

impl Workbench {
    pub(super) fn toggle_details(
        &mut self,
        node: NodeId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let profile = &mut self.profiles[node.profile];
        let Some(open) = profile.detail_expansion(node.kind) else {
            return;
        };
        let tree = &mut profile.explorer.details;
        if let NodeKind::Detail(id, i) = node.kind {
            if let Some(b) = tree.branches.iter_mut().find(|b| b.id == id) {
                b.rows[i].open = !open;
            }
        } else if open {
            tree.branches.retain(|b| b.table != node.kind);
        } else {
            if tree.branches.len() >= 16 {
                window.show_toast(
                    ToastMessage::info("Collapse a table before expanding another."),
                    cx,
                );
                return;
            }
            tree.next = tree.next.wrapping_add(1);
            let id = tree.next;
            let mut branch = Branch {
                id,
                table: node.kind,
                rows: vec![],
                _task: None,
            };
            if let Some(t) = table_id(node.kind) {
                branch.fill(demo_details(profile.rows_for_mut(t)), cx);
            } else if let (Some(object), Some(session)) = (
                profile.explorer.live.table(node.kind),
                profile.live_read_session(),
            ) {
                let mut draft = profile.draft.clone();
                if let Some(name) = profile
                    .explorer
                    .live
                    .row(node.kind)
                    .and_then(|row| row.database.clone())
                {
                    draft.set(Field::Database, name);
                }
                match ReadJob::details(draft, session, object) {
                    Err(e) => branch.fill(Err(e), cx),
                    Ok(job) => {
                        branch
                            .rows
                            .push(Item::new(node.kind, "Loading structure…".into(), cx));
                        branch._task = Some(cx.spawn_in(window, async move |view, cx| {
                            let result = job.finish().await;
                            let _ = view.update_in(cx, |view, _, cx| {
                                let Some(profile) = view.profiles.get_mut(node.profile) else {
                                    return;
                                };
                                if profile.explorer.live.row(node.kind).is_none() {
                                    return;
                                }
                                let Some(b) = profile
                                    .explorer
                                    .details
                                    .branches
                                    .iter_mut()
                                    .find(|b| b.id == id && b.table == node.kind)
                                else {
                                    return;
                                };
                                if matches!(result, Err(ReadIssue::ChangedFile)) {
                                    profile.mark_sqlite_file_changed();
                                } else {
                                    b.fill(result, cx);
                                }
                                cx.notify();
                            });
                        }));
                    }
                }
            }
            profile.explorer.details.branches.push(branch);
        }
        self.select_explorer_node(node.profile, node.kind);
        cx.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn column_hint_preserves_default_values_and_user_defined_types() {
        assert_eq!(
            display_hint(FieldRole::Column, "TEXT = 'Cash'"),
            "text = 'Cash'"
        );
        assert_eq!(
            display_hint(FieldRole::Column, "\"CustomType\""),
            "\"CustomType\""
        );
        assert_eq!(display_hint(FieldRole::Key, "TEXT"), "TEXT");
    }

    #[core::prelude::v1::test]
    fn demo_tree_reports_only_actual_metadata() {
        for engine in [
            Engine::SqlServer,
            Engine::Postgres,
            Engine::Mysql,
            Engine::Sqlite,
        ] {
            let rows = crate::desktop::demo::rows::Rows::new(engine);
            let details = demo_details(&rows).unwrap();
            assert_eq!(
                details
                    .items
                    .iter()
                    .filter(|i| section(i.role).0 == 0)
                    .count(),
                rows.columns().len()
            );
            assert_eq!(
                details
                    .items
                    .iter()
                    .filter(|i| i.role == FieldRole::Key)
                    .count(),
                1
            );
            assert_eq!(
                details
                    .items
                    .iter()
                    .filter(|i| i.role == FieldRole::Primary)
                    .count(),
                1
            );
        }
    }
}
