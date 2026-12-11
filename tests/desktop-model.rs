// The fixture model uses the same dependencies as the desktop build.
#![allow(dead_code)]

#[path = "../src/desktop/catalog.rs"]
mod catalog;
#[path = "../src/desktop/demo.rs"]
mod demo;
#[path = "../src/desktop/driver_limits.rs"]
mod driver_limits;
#[path = "../src/desktop/profile.rs"]
mod profile;

use demo::Action;
use profile::{Engine, Environment, Field, ProfileDraft, TransactionMode};

#[test]
fn every_profile_opens_matching_fixture_and_conversion_route() {
    let mut profile = ProfileDraft::default();
    for engine in Engine::ALL {
        profile.select_engine(engine);
        assert_eq!(profile.validate(), Ok(()));
        let (_, language, source) = engine.editor();
        let fixture = demo::fixture(engine);
        match engine {
            Engine::Mongo => {
                assert_eq!(language, "json");
                assert_eq!(fixture.headers, &["_id", "Document"]);
            }
            Engine::Redis => {
                assert_eq!(language, "text");
                assert_eq!(fixture.headers, &["Key", "Type", "Value"]);
            }
            _ => {
                assert_eq!(language, "sql");
                assert_eq!(fixture.headers, &["id", "name", "email"]);
                let target = if engine == Engine::Mysql {
                    Engine::SqlServer
                } else {
                    Engine::Mysql
                };
                let output = demo::translate(source, engine, target, false).unwrap();
                assert!(demo::translate(&output, target, engine, false).is_ok());
            }
        }
    }
}

#[test]
fn demo_endpoint_edits_stay_isolated_and_open_with_a_normalized_target() {
    let saved = ProfileDraft::default();
    let mut edit = saved.clone();
    edit.url_mode = true;
    edit.set(Field::Url, "PostgreSQL://LOCALHOST:05433/Sample".into());
    edit.set(Field::User, "demo_user".into());
    assert_eq!(
        edit.endpoint_preview().as_deref(),
        Some("postgresql://localhost:5433/Sample")
    );

    // Dropping an edit represents Cancel. The original profile still has its endpoint.
    drop(edit.clone());
    assert_eq!(saved.value(Field::Port), "5432");
    assert_eq!(saved.value(Field::Database), "");
    assert_eq!(saved.value(Field::User), "");
    assert_eq!(saved.value(Field::Url), "");

    let opened = edit.clone().normalized().unwrap();
    assert!(!opened.url_mode);
    assert_eq!(opened.value(Field::Host), "localhost");
    assert_eq!(opened.value(Field::Port), "5433");
    assert_eq!(opened.value(Field::Database), "Sample");
    assert_eq!(opened.value(Field::Url), "");
    assert_eq!(opened.endpoint_preview(), edit.endpoint_preview());

    edit.select_engine(Engine::Sqlite);
    assert!(!edit.url_mode);
    assert_eq!(edit.value(Field::Host), "");
    assert_eq!(edit.value(Field::Port), "");
    assert_eq!(edit.value(Field::User), "");
    edit.set(Field::File, "/tmp/demo fixtures/Local sample.db".into());
    assert_eq!(edit.endpoint_preview().as_deref(), Some("Local sample.db"));
    assert_eq!(
        edit.clone().normalized().unwrap().value(Field::File),
        "/tmp/demo fixtures/Local sample.db"
    );

    edit.select_engine(Engine::Redis);
    assert_eq!(edit.value(Field::File), "");
    assert_eq!(edit.value(Field::Host), "localhost");
    assert_eq!(edit.value(Field::Port), "6379");
    assert_eq!(
        edit.endpoint_preview().as_deref(),
        Some("rediss://localhost:6379")
    );
}

#[test]
fn session_draft_changes_only_affect_access_after_save() {
    for engine in Engine::ALL {
        let mut saved = ProfileDraft::default();
        saved.select_engine(engine);
        let saved = saved.normalized().unwrap();
        assert!(Action::Create.allowed(engine, saved.is_read_only()));

        let mut draft = saved.clone();
        draft.session.environment = Environment::Production;
        draft.session.transaction_mode = TransactionMode::Manual;
        draft.session.keep_alive = true;
        draft.set(Field::KeepAlive, "120".into());
        assert!(draft.matches_workspace_settings(&saved));
        assert_eq!(saved.session.environment, Environment::Local);
        assert!(!saved.is_read_only());

        let production = draft.normalized().unwrap();
        assert!(production.is_read_only());
        assert_eq!(production.environment_label(), "Production · read only");
        for write in [
            Action::Namespace,
            Action::Create,
            Action::AddField,
            Action::Add,
            Action::Edit(0),
            Action::Delete(0),
            Action::Drop,
            Action::Seed,
        ] {
            assert!(!write.allowed(engine, production.is_read_only()));
        }
        assert!(Action::Convert.allowed(engine, production.is_read_only()));

        let mut local = production.clone();
        local.session.environment = Environment::Local;
        local.session.local_read_only = true;
        assert!(local.is_read_only());
        assert_eq!(local.environment_label(), "Local / Test · read only");
        assert!(!Action::Create.allowed(engine, local.is_read_only()));

        local.set(Field::Name, "Different demo".into());
        assert!(!local.matches_workspace_settings(&saved));
    }
}

#[test]
fn transport_fixtures_keep_database_identity_and_draft_settings_separate() {
    use profile::TransportError;

    let saved = ProfileDraft::default();
    let mut edit = saved.clone();
    edit.url_mode = true;
    edit.set(
        Field::Url,
        "postgresql://db.example.test:5432/sample".into(),
    );
    edit.set(Field::Gateway, "gateway.example.test".into());
    edit.set_sample_ca(Some("fixtures/sample-ca.pem")).unwrap();
    assert!(!edit.matches_workspace_settings(&saved));
    assert_eq!(edit.database_hostname(), Some("db.example.test"));
    assert_eq!(
        edit.transport_fixture(Some(TransportError::SshHostKey)),
        Ok(())
    );

    edit.ssh = true;
    assert_eq!(edit.validate(), Ok(()));
    for failure in TransportError::ALL {
        assert_eq!(edit.transport_fixture(Some(failure)), Err(failure));
    }
    assert_eq!(edit.transport_fixture(None), Ok(()));
    assert_eq!(edit.value(Field::Gateway), "gateway.example.test");
    assert_eq!(edit.database_hostname(), Some("db.example.test"));
    assert_eq!(saved.database_hostname(), Some("localhost"));
    assert!(!saved.has_sample_ca());

    edit.select_engine(Engine::Sqlite);
    assert!(edit.value(Field::Gateway).is_empty());
    assert!(!edit.ssh);
    assert!(!edit.has_sample_ca());
    assert_eq!(edit.database_hostname(), None);
    assert_eq!(edit.transport_fixture(Some(TransportError::Tcp)), Ok(()));
}

#[test]
fn catalog_scope_saves_empty_visibility_without_changing_action_permissions() {
    let original = ProfileDraft::default().normalized().unwrap();
    let mut draft = original.clone();
    let fixture = catalog::fixture(draft.engine);
    draft
        .catalog_scope
        .set_leaf(0, &fixture.branches[0], 0, false);
    assert!(original.catalog_scope.includes_default());

    let mut saved = draft.normalized().unwrap();
    assert!(!saved.catalog_scope.includes_default());
    assert!(saved.matches_workspace_settings(&original));
    assert!(Action::Create.allowed(saved.engine, saved.is_read_only()));

    saved.session.environment = Environment::Production;
    let before = saved.is_read_only();
    saved.catalog_scope.set_group(0, &fixture.branches[0], true);
    assert!(saved.catalog_scope.includes_default());
    assert!(before && saved.is_read_only());
    assert!(!Action::Create.allowed(saved.engine, saved.is_read_only()));
    saved
        .catalog_scope
        .set_group(0, &fixture.branches[0], false);
    saved.select_engine(Engine::Mongo);
    assert!(saved.catalog_scope.includes_default());
}

#[test]
fn driver_limit_edits_validate_before_replacing_the_saved_profile() {
    let mut edit = ProfileDraft::default();
    edit.set(Field::Timeout, "020".into());
    let saved = edit.normalized().unwrap();
    assert_eq!(saved.value(Field::Timeout), "20");

    let mut edit = saved.clone();
    edit.set(Field::ResponseTimeout, "121".into());
    let issue = edit.clone().normalized().err().unwrap();
    assert_eq!(issue.section, profile::Section::Limits);
    assert_eq!(issue.field, Field::ResponseTimeout);
    assert_eq!(saved.value(Field::Timeout), "20");
    assert!(saved.value(Field::ResponseTimeout).is_empty());
    assert_eq!(saved.validate(), Ok(()));

    edit.set(Field::ResponseTimeout, String::new());
    edit.set(Field::Timeout, String::new());
    let reset = edit.clone().normalized().unwrap();
    assert!(reset.value(Field::Timeout).is_empty());
    assert_eq!(driver_limits::specs(Engine::Postgres)[0].default, 10);
    assert!(!reset.matches_workspace_settings(&saved));

    edit.set(Field::ResponseTimeout, "45".into());
    edit.select_engine(Engine::Mongo);
    assert_eq!(edit.value(Field::ResponseTimeout), "45");
    edit.set(Field::ServerSelectionTimeout, "20".into());
    edit.select_engine(Engine::Sqlite);
    assert!(edit.value(Field::ResponseTimeout).is_empty());
    assert!(edit.value(Field::ServerSelectionTimeout).is_empty());
    assert_eq!(
        driver_limits::specs(Engine::Sqlite)[0].field,
        Field::BusyTimeout
    );
    edit.set(Field::BusyTimeout, "0".into());
    assert_eq!(edit.normalized().unwrap().value(Field::BusyTimeout), "0");
}
