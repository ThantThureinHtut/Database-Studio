//! Sample-only statements. Opening an example never replaces the user's editor.
use super::{Engine, QuerySource, Workbench};
use crate::desktop::chrome::{command, menu_command};
use gpui_kit::{
    Context, IntoElement, Styled,
    assets::IconName,
    component::{button::ButtonVariants, menu::DropdownMenu},
    px,
};

type Example = (&'static str, &'static str);

fn statements(engine: Engine) -> Vec<Example> {
    let mut examples = vec![
        (
            "Customers",
            "SELECT id, name, email FROM customers ORDER BY id;",
        ),
        (
            "Inner join",
            "SELECT c.name, o.id, o.status_code FROM customers c JOIN orders o ON o.customer_id = c.id ORDER BY o.id;",
        ),
        (
            "Left join · missing matches",
            "SELECT c.name, o.id FROM customers c LEFT JOIN orders o ON c.id = o.customer_id ORDER BY c.id;",
        ),
        (
            "Four tables · composite key",
            "SELECT o.id, c.name AS customer, w.name AS warehouse, s.label FROM orders o LEFT JOIN customers c ON c.id = o.customer_id LEFT JOIN warehouses w ON o.tenant_id = w.tenant_id AND o.warehouse_code = w.code LEFT JOIN order_statuses s ON o.status_code = s.code ORDER BY o.id;",
        ),
        (
            "CTE and nested SELECT",
            "WITH recent AS (SELECT id, customer_id FROM orders WHERE id > 101) SELECT c.name, x.id FROM customers c LEFT JOIN (SELECT customer_id, id FROM recent WHERE id < 103) x ON x.customer_id = c.id WHERE x.id IS NOT NULL;",
        ),
        (
            "Grouped totals",
            "SELECT customer_id, COUNT(*) AS order_count FROM orders GROUP BY customer_id;",
        ),
        (
            "Correlated subquery",
            "SELECT c.name, (SELECT MAX(o.id) FROM orders o WHERE o.customer_id = c.id) AS latest FROM customers c;",
        ),
        (
            "UNION · remove duplicates",
            "SELECT id FROM orders WHERE id < 104 UNION SELECT id FROM orders WHERE id > 101 ORDER BY id;",
        ),
        (
            "UNION ALL · keep duplicates",
            "SELECT id FROM orders WHERE id < 104 UNION ALL SELECT id FROM orders WHERE id > 101 ORDER BY id;",
        ),
    ];
    examples.push((
        "Nested WITH and window function",
        concat!(
            "WITH combined AS (WITH active_orders AS (SELECT customer_id, id FROM orders WHERE status_code = 'open') ",
            "SELECT customer_id, id FROM active_orders UNION SELECT customer_id, id FROM orders) ",
            "SELECT c.name, t.id, ROW_NUMBER() OVER (PARTITION BY c.id ORDER BY t.id DESC) AS position ",
            "FROM customers c JOIN combined t ON t.customer_id = c.id ORDER BY c.name, position;"
        ),
    ));
    examples.push((
        "Recursive CTE",
        if engine == Engine::SqlServer {
            "WITH seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 5) SELECT n FROM seq;"
        } else {
            "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < 5) SELECT n FROM seq;"
        },
    ));
    examples.extend([
        (
            "UPDATE · count only",
            "UPDATE orders SET status_code = 'closed' WHERE status_code = 'open';",
        ),
        (
            "DELETE · count only",
            "DELETE FROM orders WHERE customer_id IS NULL;",
        ),
    ]);
    examples
}

pub(in crate::desktop::workbench::query) fn examples_button(
    source: QuerySource,
    cx: &Context<Workbench>,
) -> impl IntoElement {
    let owner = cx.weak_entity();
    command("preview-examples", IconName::FileCode, "Examples")
        .ghost()
        .h(px(26.))
        .dropdown_menu(move |menu, _, _| {
            let mut menu = menu
                .accessibility_label("SQL Preview examples")
                .label("Sample data · Read only");
            for example in statements(source.key.engine()) {
                let owner = owner.clone();
                menu = menu.item(menu_command(IconName::ScanEye, example.0).on_click(
                    move |_, window, cx| {
                        let _ = owner.update(cx, |view, cx| {
                            view.open_preview(source, Some(example), window, cx)
                        });
                    },
                ));
            }
            menu
        })
}

#[cfg(test)]
mod tests {
    use super::{Engine, statements};
    use crate::desktop::live_catalog::{read::ReadJob, server_select::preview::Plan};
    #[test]
    fn sample_menu_reads_every_step_and_confirms_matching_counts() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        for engine in [
            Engine::Postgres,
            Engine::SqlServer,
            Engine::Mysql,
            Engine::Sqlite,
        ] {
            for (label, sql) in statements(engine) {
                let outline = super::super::describe(engine, sql, true)
                    .unwrap_or_else(|e| panic!("{engine:?} {label}: {e}"));
                let targets = super::super::steps::targets(&outline);
                for stage in
                    std::iter::once(None).chain(targets.iter().filter_map(|t| t.stage.map(Some)))
                {
                    let mut plan = Plan::parse(engine, sql)
                        .unwrap_or_else(|e| panic!("{engine:?} {label}: {e:?}"));
                    if let Some(s) = stage {
                        plan = plan.at(s).unwrap();
                    }
                    let samples = plan
                        .sources
                        .iter()
                        .map(|s| super::super::data::fixture_sample(&s.name).unwrap())
                        .collect();
                    let result = rt
                        .block_on(ReadJob::sample(plan, samples).unwrap().finish())
                        .unwrap_or_else(|e| panic!("{engine:?} {label} {stage:?}: {e:?}"));
                    assert!(!result.rows.is_empty(), "{engine:?} {label}");
                    if stage.is_none() {
                        if label.starts_with("UPDATE") {
                            assert_eq!(result.rows[0][0].as_deref(), Some("2"));
                        }
                        if label.starts_with("DELETE") {
                            assert_eq!(result.rows[0][0].as_deref(), Some("1"));
                        }
                        if label.starts_with("Four tables") {
                            assert_eq!(result.rows.len(), 4);
                        }
                        if label.starts_with("UNION ALL") {
                            assert_eq!(result.rows.len(), 6);
                        }
                    }
                }
            }
        }
    }
}
