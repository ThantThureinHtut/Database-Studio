use super::{
    Catalog, CreateJob, Credentials, Engine, Field, Job, Kind, Object, ProfileDraft, WriteIssue,
    create_plan::CreatePlan,
};
use crate::desktop::profile::Environment;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

#[test]
#[ignore = "requires the disposable Kiri SQL Server TLS fixture"]
fn live_sql_server_discovers_tables_views_and_server_objects() {
    let root = fixture_directory();
    let runtime = runtime();
    let mut draft = fixture_profile(&root);
    let reader = fixture_auth(&root, "ds_catalog_fixture", "fixture-password");
    let catalog = runtime.block_on(discover(&draft, &reader));
    assert_expected_objects(&catalog);
    draft.set_sample_ca(None).unwrap();
    assert!(
        runtime
            .block_on(async { Job::start(draft, reader)?.finish().await })
            .is_err(),
        "verify the TLS peer"
    );
}

#[test]
#[ignore = "requires the disposable Kiri SQL Server TLS fixture and creator credentials"]
fn live_sql_server_reviewed_creates_appear_in_the_correct_catalog_scope() {
    let root = fixture_directory();
    let runtime = runtime();
    let mut draft = fixture_profile(&root);
    let reader = fixture_auth(&root, "ds_catalog_fixture", "fixture-password");
    let creator = fixture_auth(&root, "ds_creator_fixture", "fixture-creator-password");
    let suffix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let table = format!("ds_reviewed_orders_{suffix}");
    let view = format!("ds_reviewed_summary_{suffix}");
    let graphical = format!("ds_designed_orders_{suffix}");
    let table_sql = format!("CREATE TABLE [app].[{table}] ([id] INT NOT NULL PRIMARY KEY);");
    let view_sql = format!("CREATE VIEW [app].[{view}] AS SELECT [id] FROM [app].[{table}];");
    let table_plan = || CreatePlan::parse(Engine::SqlServer, &table_sql).unwrap();

    let before = runtime.block_on(discover(&draft, &reader));
    assert!(!before.database.iter().any(|object| object.name == table));
    assert!(matches!(
        CreateJob::start(draft.clone(), Arc::clone(&creator), table_plan(), None),
        Err(WriteIssue::Denied)
    ));
    draft.live_create = true;
    let mut protected = draft.clone();
    protected.session.environment = Environment::Production;
    assert!(matches!(
        CreateJob::start(protected, Arc::clone(&creator), table_plan(), None),
        Err(WriteIssue::Denied)
    ));
    let graphical_plan = CreatePlan::table(
        Engine::SqlServer,
        Some("app"),
        &graphical,
        &[("id".into(), "INT".into(), true)],
    )
    .unwrap();

    for (kind, name, reviewed) in [
        (Kind::Table, table, table_plan()),
        (
            Kind::View,
            view,
            CreatePlan::parse(Engine::SqlServer, &view_sql).unwrap(),
        ),
        (Kind::Table, graphical, graphical_plan),
    ] {
        let created = runtime
            .block_on(async {
                CreateJob::start(draft.clone(), Arc::clone(&creator), reviewed, None)?
                    .finish()
                    .await
            })
            .expect("reviewed CREATE in the isolated SQL Server database");
        assert_eq!(
            created,
            Object {
                namespace: "app".into(),
                kind,
                name
            }
        );
        let refreshed = runtime.block_on(discover(&draft, &reader));
        assert!(refreshed.database.contains(&created));
        assert!(!refreshed.server.contains(&created));
        assert_expected_objects(&refreshed);
    }

    // This database has a case-sensitive collation and the creator defaults to
    // `app`. Naming the missing `App` must not silently choose that default.
    draft.set(
        Field::Database,
        "datastudio_kiri_sqlserver_scope_fixture".into(),
    );
    let name = format!("ds_schema_routing_{suffix}");
    let wrong = CreatePlan::parse(
        Engine::SqlServer,
        &format!("CREATE TABLE [App].[{name}] ([id] INT PRIMARY KEY);"),
    )
    .unwrap();
    assert!(matches!(
        runtime.block_on(async {
            CreateJob::start(draft.clone(), Arc::clone(&creator), wrong, None)?
                .finish()
                .await
        }),
        Err(WriteIssue::Denied)
    ));
    assert!(
        !runtime
            .block_on(discover(&draft, &creator))
            .database
            .iter()
            .any(|object| object.name == name)
    );
    let defaulted = CreatePlan::parse(
        Engine::SqlServer,
        &format!("CREATE TABLE [{name}] ([id] INT PRIMARY KEY);"),
    )
    .unwrap();
    let created = runtime
        .block_on(async {
            CreateJob::start(draft.clone(), Arc::clone(&creator), defaulted, None)?
                .finish()
                .await
        })
        .expect("an unqualified CREATE uses the fixture user's app schema");
    assert_eq!(
        created,
        Object {
            namespace: "app".into(),
            kind: Kind::Table,
            name,
        }
    );
    assert!(
        runtime
            .block_on(discover(&draft, &creator))
            .database
            .contains(&created)
    );
}

fn fixture_directory() -> PathBuf {
    std::env::var_os("DATASTUDIO_KIRI_SQLSERVER_FIXTURE")
        .map(PathBuf::from)
        .expect("disposable SQL Server fixture directory")
}

fn fixture_profile(root: &Path) -> ProfileDraft {
    let mut draft = ProfileDraft::default();
    draft.select_engine(Engine::SqlServer);
    draft.live = true;
    draft.set(Field::Host, "127.0.0.1".into());
    draft.set(Field::Port, "44761".into());
    draft.set(Field::Database, "datastudio_kiri_sqlserver_fixture".into());
    draft
        .set_sample_ca(Some(root.join("ca.pem").to_str().unwrap()))
        .unwrap();
    draft
}

fn fixture_auth(root: &Path, user: &str, file: &str) -> Arc<Credentials> {
    let password =
        Zeroizing::new(std::fs::read_to_string(root.join(file)).expect("fixture authentication"));
    Arc::new(Credentials::new(user.into(), password.trim().into()))
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

async fn discover(draft: &ProfileDraft, credentials: &Arc<Credentials>) -> Catalog {
    Job::start(draft.clone(), Arc::clone(credentials))
        .expect("start SQL Server discovery")
        .finish()
        .await
        .expect("verified Kiri SQL Server catalog")
}

fn assert_expected_objects(catalog: &Catalog) {
    for schema in ["app", "reporting"] {
        assert!(catalog.database.iter().any(|object| {
            object.namespace == schema
                && object.kind == Kind::Table
                && object.name == "ds_fixture_orders"
        }));
    }
    assert!(catalog.database.iter().any(|object| {
        object.namespace == "reporting"
            && object.kind == Kind::View
            && object.name == "ds_fixture_summary"
    }));
    assert!(catalog.has_server_groups);
    assert!(!catalog.server_limited);
    assert!(catalog.server.iter().any(|object| {
        object.namespace.is_empty()
            && object.kind == Kind::Role
            && object.name == "ds_fixture_server_role"
    }));
    assert!(catalog.server.iter().any(|object| {
        object.namespace.is_empty()
            && object.kind == Kind::Login
            && object.name == "ds_catalog_fixture"
    }));
}
