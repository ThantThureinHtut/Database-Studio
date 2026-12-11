use super::{NodeId, same_query_tree};
use gpui_kit::Modifiers;

#[derive(Clone, Copy)]
pub(super) enum SelectionGesture {
    Range,
    Toggle,
}

impl SelectionGesture {
    pub(super) fn from_modifiers(modifiers: Modifiers) -> Option<Self> {
        let (toggle, context_menu) = if cfg!(target_os = "macos") {
            (modifiers.platform, modifiers.control)
        } else {
            (modifiers.control, modifiers.platform)
        };
        if modifiers.alt || context_menu {
            return None;
        }
        if modifiers.shift {
            Some(Self::Range)
        } else {
            toggle.then_some(Self::Toggle)
        }
    }
}

#[derive(Default)]
pub(super) struct Selection {
    current: Option<NodeId>,
    group: Option<Group>,
}

struct Group {
    anchor: Option<NodeId>,
    members: Vec<NodeId>,
}

impl Selection {
    pub(super) fn current(&self) -> Option<NodeId> {
        self.current
    }

    pub(super) fn select(&mut self, node: NodeId) {
        self.current = Some(node);
        self.group = None;
    }

    pub(super) fn contains(&self, node: NodeId) -> bool {
        self.group
            .as_ref()
            .map_or(self.current == Some(node), |group| {
                group.members.contains(&node)
            })
    }

    pub(super) fn group(&self) -> Option<&[NodeId]> {
        self.group.as_ref().map(|group| group.members.as_slice())
    }

    pub(super) fn group_at(&self, node: NodeId) -> Option<&[NodeId]> {
        self.group().filter(|_| {
            self.current
                .is_some_and(|current| same_query_tree(current, node))
        })
    }

    pub(super) fn select_all(&mut self, current: NodeId, rows: Vec<NodeId>) {
        let anchor = if rows.contains(&current) {
            Some(current)
        } else {
            rows.first().copied()
        };
        self.current = Some(current);
        self.group = Some(Group {
            anchor,
            members: rows,
        });
    }

    pub(super) fn apply(&mut self, rows: &[NodeId], target: NodeId, gesture: SelectionGesture) {
        let Some(end) = rows.iter().position(|&row| row == target) else {
            return;
        };
        let (anchor, mut members) = self.group.take().map_or_else(
            || (self.current, self.current.into_iter().collect()),
            |group| (group.anchor, group.members),
        );
        let anchor = anchor.filter(|node| rows.contains(node));
        match gesture {
            SelectionGesture::Range => {
                let start = anchor
                    .and_then(|anchor| rows.iter().position(|&row| row == anchor))
                    .unwrap_or(end);
                members = rows[start.min(end)..=start.max(end)].to_vec();
            }
            SelectionGesture::Toggle => {
                members.retain(|node| rows.contains(node));
                if let Some(index) = members.iter().position(|&node| node == target) {
                    members.remove(index);
                } else {
                    members.push(target);
                }
            }
        }
        let anchor = anchor
            .filter(|node| members.contains(node))
            .or_else(|| members.last().copied());
        self.current = Some(target);
        self.group = Some(Group { anchor, members });
    }

    pub(super) fn retain_visible(&mut self, visible: &[NodeId], parent: NodeId) {
        let current_hidden = self
            .current
            .is_some_and(|node| node.profile == parent.profile && !visible.contains(&node));
        if let Some(group) = &mut self.group {
            let had_members = !group.members.is_empty();
            group.members.retain(|node| visible.contains(node));
            if group
                .anchor
                .is_some_and(|node| !group.members.contains(&node))
            {
                group.anchor = group.members.last().copied();
            }
            if current_hidden && had_members && group.members.is_empty() {
                self.select(parent);
                return;
            }
        }
        if current_hidden {
            self.current = Some(parent);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::NodeKind;
    use super::NodeId;
    use super::{Selection, SelectionGesture};
    use crate::desktop::{profile::Engine, workbench::QueryId};

    fn rows() -> [NodeId; 5] {
        std::array::from_fn(|index| {
            NodeId::new(
                0,
                NodeKind::QueryEntry(QueryId(index + 1)),
                Engine::Postgres,
            )
        })
    }

    #[test]
    fn shift_ranges_include_both_ends_and_keep_the_original_anchor() {
        let rows = rows();
        let mut selection = Selection::default();
        selection.select(rows[1]);
        selection.apply(&rows, rows[4], SelectionGesture::Range);
        assert_eq!(selection.group(), Some(&rows[1..]));
        selection.apply(&rows, rows[0], SelectionGesture::Range);
        assert_eq!(selection.group(), Some(&rows[..2]));
        assert_eq!(selection.current(), Some(rows[0]));
    }

    #[test]
    fn toggled_off_row_keeps_focus_and_does_not_reenter_the_group() {
        let rows = rows();
        let mut selection = Selection::default();
        selection.select(rows[0]);
        selection.apply(&rows, rows[2], SelectionGesture::Toggle);
        selection.apply(&rows, rows[4], SelectionGesture::Toggle);
        selection.apply(&rows, rows[2], SelectionGesture::Toggle);
        assert_eq!(
            selection.group_at(rows[2]),
            Some([rows[0], rows[4]].as_slice())
        );
        assert!(!selection.contains(rows[2]));
        let other = NodeId::new(1, rows[1].kind, Engine::Postgres);
        assert!(selection.group_at(other).is_none());
        selection.apply(&rows, rows[0], SelectionGesture::Toggle);
        selection.apply(&rows, rows[4], SelectionGesture::Toggle);
        assert_eq!(selection.group(), Some([].as_slice()));
        selection.apply(&rows, rows[4], SelectionGesture::Toggle);
        assert_eq!(selection.group(), Some(&rows[4..]));
    }

    #[test]
    fn collapse_drops_hidden_children_but_keeps_other_selected_rows() {
        let rows = rows();
        let mut selection = Selection::default();
        selection.select(rows[1]);
        selection.apply(&rows, rows[4], SelectionGesture::Range);
        selection.apply(&rows, rows[2], SelectionGesture::Toggle);
        selection.retain_visible(&[rows[0], rows[3], rows[4]], rows[0]);
        assert_eq!(selection.group(), Some(&rows[3..]));
        assert_eq!(selection.current(), Some(rows[0]));
        assert!(!selection.contains(rows[1]));
    }

    #[test]
    fn selection_restarts_in_the_new_visible_tree() {
        let rows = rows();
        let other = NodeId::new(1, rows[0].kind, Engine::Mysql);
        let mut selection = Selection::default();
        selection.select_all(rows[0], rows.to_vec());
        selection.apply(&[other], other, SelectionGesture::Toggle);
        assert_eq!(selection.group(), Some([other].as_slice()));
    }
}
