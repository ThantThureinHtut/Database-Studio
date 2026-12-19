use super::{Action, Engine, QuerySource, ToastMessage, ToastWindowExt, Workbench, policy};
use crate::desktop::{demo, profile::ProfileDraft};
use gpui_kit::{Context, Window};

/// Only accept definitions the offline table model can represent exactly.
fn plan_create_table(
    profile: &ProfileDraft,
    target: &demo::structure::Target,
    sql: &str,
) -> Result<demo::structure::Plan, &'static str> {
    use crate::desktop::live_catalog::{Kind, create_plan::CreatePlan};
    use demo::structure::{Draft, FieldDraft};
    let engine = profile.engine;
    if !Action::Create.allowed_for(profile) || engine != target.engine {
        return Err("This demo connection does not allow creating tables.");
    }
    if sql.len() > policy::MAX_QUERY_BYTES {
        return Err(policy::Denial::TooLarge.message());
    }
    let mut columns = Vec::new();
    let plan = CreatePlan::parse_with_columns(engine, sql, |column| columns.push(column))
        .map_err(|error| error.message())?;
    if plan.kind() != Kind::Table {
        return Err("Select one CREATE TABLE statement for the demo.");
    }
    if plan.namespace().is_some_and(|name| {
        if engine == Engine::Postgres {
            name != target.namespace
        } else {
            !name.eq_ignore_ascii_case(target.namespace)
        }
    }) {
        return Err("Use the demo schema or leave the schema name out.");
    }
    if !columns
        .first()
        .is_some_and(|c| c.primary && c.required != Some(false))
    {
        return Err("In the demo, declare PRIMARY KEY on the first column.");
    }
    let mut fields = Vec::new();
    for column in columns {
        let spelling = match column.data_type.as_str() {
            "pg_catalog.int4" => "INTEGER",
            "pg_catalog.bool" => "BOOLEAN",
            other => other.strip_prefix("pg_catalog.").unwrap_or(other),
        };
        let kind = demo::object_types(engine)
            .iter()
            .copied()
            .find(|kind| kind.eq_ignore_ascii_case(spelling))
            .ok_or("Use a column type listed in the demo table designer.")?;
        fields.push(FieldDraft {
            name: column.name,
            kind,
            required: column.primary || column.required == Some(true),
        });
    }
    Draft::Create {
        name: plan.name().to_owned(),
        fields,
    }
    .prepare(target)
    .map_err(|error| error.message())
}

impl Workbench {
    pub(super) fn review_demo_table(
        &mut self,
        source: QuerySource,
        sql: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        use crate::desktop::dialog::{ReviewButton, review_plan};
        use gpui_kit::component::WindowExt;
        let profile = &self.profiles[source.profile];
        if window.has_active_dialog(cx) || profile.tool.is_some() {
            return Err("Close the open tool or table design before creating a table.");
        }
        let table = profile.table_ref(source.profile);
        let target = profile.target_for(table.id);
        let plan = plan_create_table(&profile.draft, &target, sql)?;
        let (name, _) = plan
            .table_definition()
            .ok_or("Select a CREATE TABLE statement.")?;
        if profile.name_in_use(name, None) {
            return Err("That table name is already used in this demo schema.");
        }
        let stamp = self
            .query_document(source)
            .ok_or("Reopen the query.")?
            .edit_stamp();
        let revision = profile.definition_revision.capture();
        let path = format!(
            "{} → {} → Tables → {name}",
            target.connection,
            profile.catalog_namespace_name()
        );
        let response = review_plan(
            "Create demo table",
            path,
            Some(self.preferences.sql_preview(plan.text(), cx)),
            ReviewButton::Primary("Create"),
            window,
            cx,
        );
        cx.spawn_in(window, async move |view, cx| {
            if response.recv().await != Ok(true) {
                return;
            }
            let _ = view.update_in(cx, |view, window, cx| {
                if !revision.is_current()
                    || view
                        .query_document(source)
                        .is_none_or(|draft| draft.edit_stamp() != stamp)
                    || view.profiles[source.profile].tool.is_some()
                    || !Action::Create.allowed_for(&view.profiles[source.profile].draft)
                {
                    window.show_toast(
                        ToastMessage::warning(
                            "The connection or script changed. Review the table again.",
                        ),
                        cx,
                    );
                    return;
                }
                // SQL always starts at Tables, independent of Explorer selection.
                if let Err(message) = view.apply_table_definition(table, &plan, None, window, cx) {
                    window.show_toast(ToastMessage::error(message), cx);
                }
            });
        })
        .detach();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::desktop::profile::{Engine, Environment, ProfileDraft};
    #[test]
    fn sql_tables_use_the_demo_designer_and_the_connections_schema() {
        use crate::desktop::demo::structure::Target;
        for (engine, name, key, label) in [
            (Engine::SqlServer, "[dbo].[orders]", "INT", "NVARCHAR(255)"),
            (Engine::Postgres, "public.orders", "INTEGER", "TEXT"),
            (Engine::Mysql, "orders", "INT", "VARCHAR(255)"),
            (Engine::Sqlite, "main.orders", "INTEGER", "TEXT"),
        ] {
            let mut profile = ProfileDraft::default();
            profile.select_engine(engine);
            let target = Target::from_profile(&profile);
            let sql = format!(
                "CREATE TABLE {name} (id {key} PRIMARY KEY, label {label}, other {key} NOT NULL);"
            );
            let plan = super::plan_create_table(&profile, &target, &sql).unwrap();
            let (table, fields) = plan.table_definition().unwrap();
            assert_eq!(table, "orders");
            assert_eq!(fields[1].kind, label);
            assert!(fields[0].required && !fields[1].required && fields[2].required);
            profile.session.environment = Environment::Production;
            assert!(super::plan_create_table(&profile, &target, &sql).is_err());
        }
    }

    #[test]
    fn demo_create_refuses_batch_wrong_schema_and_incompatible_definitions() {
        let profile = ProfileDraft::default();
        let target = crate::desktop::demo::structure::Target::from_profile(&profile);
        for sql in [
            "CREATE TABLE other.orders (id INT PRIMARY KEY)",
            "CREATE TABLE orders (id INT PRIMARY KEY); DELETE FROM customers",
            "CREATE TABLE orders (id INT, label TEXT PRIMARY KEY)",
            "CREATE TABLE orders (id INT NULL PRIMARY KEY)",
            "CREATE TABLE orders (id INT PRIMARY KEY, amount DECIMAL(5,2))",
            "CREATE VIEW v AS SELECT id FROM customers",
        ] {
            assert!(
                super::plan_create_table(&profile, &target, sql).is_err(),
                "{sql}"
            );
        }
    }
}
