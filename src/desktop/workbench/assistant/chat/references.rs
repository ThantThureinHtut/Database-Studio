//! Search only the current explorer snapshot. A reference never opens a file or runs SQL.
use super::*;

fn matches(token: &str, label: &str, filter: &str, exact: bool) -> bool {
    if exact {
        return token == filter;
    }
    filter.is_empty()
        || token.to_lowercase().contains(filter)
        || label.to_lowercase().contains(filter)
}

impl Chat {
    // Breadcrumbs are local UI only. Never include a filesystem path in the prompt.
    pub(super) fn query_parent(&self, view: &Workbench, token: &str) -> Option<String> {
        let id = token
            .strip_prefix("@query:")
            .or_else(|| token.strip_prefix("@folder:"))?
            .parse()
            .ok()?;
        let entries = &view.profiles.get(self.index?)?.query_files.entries;
        let mut at = entries.get(&QueryId(id))?.parent;
        let mut parts = vec![];
        for _ in 0..8 {
            let Some(parent) = at.and_then(|i| entries.get(&i)) else {
                break;
            };
            parts.push(parent.name());
            at = parent.parent;
        }
        parts.push("Query Files".into());
        parts.reverse();
        Some(parts.join(" › "))
    }

    pub(super) fn references(
        &self,
        view: &Workbench,
        filter: &str,
        exact: bool,
    ) -> Vec<(String, String)> {
        let mut refs = Vec::new();
        let mut add = |token: String, label: String| {
            if matches(&token, &label, filter, exact) {
                refs.push((token, label));
                return exact || refs.len() >= 64;
            }
            false
        };
        if let Some(profile) = self.index.and_then(|i| view.profiles.get(i)) {
            let db = profile.draft.value(Field::Database);
            let label = if self.engine == Engine::Sqlite || db.is_empty() {
                &self.profile
            } else {
                db
            };
            if safe_label(label) && add("@database".into(), label.to_owned()) {
                return refs;
            }
            if profile.query_open
                && let Some(draft) = &profile.queries[self.engine as usize]
            {
                let name = draft.file_label(self.engine);
                if safe_label(name) && add("@file".into(), name.into()) {
                    return refs;
                }
            }
            if add("@folder:queries".into(), "Query Files".into()) {
                return refs;
            }
            if demo::relational(self.engine) {
                if add("@folder:tables".into(), "Tables".into()) {
                    return refs;
                }
                if !profile.draft.live {
                    for (i, name) in profile.table_folders[self.engine as usize]
                        .names()
                        .enumerate()
                    {
                        if safe_label(name) && add(format!("@group:{i}"), name.into()) {
                            return refs;
                        }
                    }
                    for i in 0..=profile.tables[self.engine as usize].len() {
                        let name = profile.table_name(TableId(i));
                        if safe_label(name) && add(format!("@table:{i}"), name.into()) {
                            return refs;
                        }
                    }
                }
            }
            for (id, entry) in profile.query_files.listed() {
                let name = entry.name();
                let kind = if entry.folder { "folder" } else { "query" };
                if safe_label(&name) && add(format!("@{kind}:{}", id.0), name) {
                    return refs;
                }
            }
            if let Some((relations, columns)) = profile.live_completion_schema() {
                for relation in relations {
                    let ns = &relation.namespace;
                    let table = &relation.name;
                    if !assistant::identifier(ns) || !assistant::identifier(table) {
                        continue;
                    }
                    let token = format!("@{ns}.{table}");
                    if !matches(&token, "table", filter, exact) {
                        continue;
                    }
                    let names = columns
                        .names
                        .get(ns)
                        .and_then(|tables| tables.get(table))
                        .into_iter()
                        .flatten()
                        .filter(|s| assistant::identifier(s))
                        .take(16)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ");
                    let detail = if names.is_empty() {
                        "Table or view".into()
                    } else {
                        format!("Table or view · First visible columns: {names}")
                    };
                    if add(token, detail) {
                        return refs;
                    }
                }
                for (i, name) in profile.assistant_collections().enumerate() {
                    if safe_label(name) && add(format!("@collection:{i}"), name.into()) {
                        return refs;
                    }
                }
            }
        }
        if matches("@last", "Previous chat draft", filter, exact)
            && let Some(last) = self.history.iter().rev().find(|t| t.source != "MCP")
        {
            let excerpt = last.plan.preview(self.engine);
            if excerpt.len() <= 2400 {
                refs.push(("@last".into(), excerpt));
            }
        }
        refs
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn filter_names_but_resolve_only_exact_tokens() {
        assert!(super::matches("@query:1", "Orders.sql", "orders", false));
        assert!(!super::matches("@query:10", "Orders.sql", "@query:1", true));
        assert!(super::matches("@folder:2", "My folder", "@folder:2", true));
    }
}
