//! Engine-backed release checks. tests/nosql-security/run.py creates the targets.
use super::{
    Credentials, Engine, Field, Issue, Job, Kind, Object, Probe, ProfileDraft,
    read::{ReadIssue, ReadJob},
    runtime,
};
use crate::desktop::profile::Environment;
use std::{env, fs, path::PathBuf, sync::Arc};

struct Fixture {
    root: PathBuf,
    draft: ProfileDraft,
}

impl Fixture {
    fn new(engine: Engine, port_file: &str) -> Self {
        let root = PathBuf::from(env::var_os("DATASTUDIO_NOSQL_SECURITY_FIXTURE").unwrap());
        let port: u16 = fs::read_to_string(root.join(port_file))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut draft = ProfileDraft::default();
        draft.select_engine(engine);
        draft.live = true;
        draft.session.environment = Environment::Production;
        draft.set(Field::Host, "localhost".into());
        draft.set(Field::Port, port.to_string());
        if engine == Engine::Mongo {
            draft.set(Field::Database, "fixture".into());
        }
        draft.set_sample_ca(root.join("ca.pem").to_str()).unwrap();
        Self { root, draft }
    }

    fn reader(&self) -> Credentials {
        Credentials::new(
            "fixture_reader".into(),
            fs::read_to_string(self.root.join("reader-password")).unwrap(),
        )
    }

    async fn check_login(&self) {
        let probe = |draft, credentials| async move {
            Probe::start(draft, credentials).unwrap().finish().await
        };
        assert_eq!(probe(self.draft.clone(), self.reader()).await, Ok(()));
        let wrong = Credentials::new("fixture_reader".into(), "incorrect-fixture-value".into());
        assert_eq!(
            probe(self.draft.clone(), wrong).await,
            Err(Issue::Authentication)
        );
        let mut untrusted = self.draft.clone();
        untrusted
            .set_sample_ca(self.root.join("unrelated-ca.pem").to_str())
            .unwrap();
        let mut wrong_host = self.draft.clone();
        wrong_host.set(Field::Host, "127.0.0.1".into());
        for invalid in [untrusted, wrong_host] {
            let error = probe(invalid, self.reader()).await.unwrap_err();
            match self.draft.engine {
                Engine::Mongo => assert!(matches!(error, Issue::Tls | Issue::Unavailable)),
                Engine::Redis => assert_eq!(error, Issue::Tls),
                _ => unreachable!(),
            }
        }
        assert_eq!(probe(self.draft.clone(), self.reader()).await, Ok(()));
    }
}

#[test]
#[ignore = "run python3 tests/nosql-security/run.py"]
fn redis_restricts_production_to_authorized_exact_keys() {
    let fixture = Fixture::new(Engine::Redis, "redis-port");
    runtime().unwrap().block_on(async {
        fixture.check_login().await;
        let reader = Arc::new(fixture.reader());
        let catalog = Job::start(fixture.draft.clone(), reader.clone())
            .unwrap()
            .finish()
            .await
            .unwrap();
        assert!(catalog.database.is_empty() && catalog.server.is_empty());
        for (prefix, cursor) in [("", 0), ("allowed:", 17)] {
            assert!(matches!(
                ReadJob::keys(fixture.draft.clone(), reader.clone(), prefix.into(), cursor),
                Err(ReadIssue::KeyListingDisabled)
            ));
        }
        let preview = |name: &str| {
            ReadJob::key(fixture.draft.clone(), reader.clone(), name.into())
                .unwrap()
                .finish()
        };
        let key = preview("allowed:one").await.unwrap();
        assert_eq!(key.kind, "string");
        assert_eq!(key.value.unwrap().text, "fixture-value");
        for name in ["private:one", "allowed:absent"] {
            assert_eq!(preview(name).await.unwrap_err(), ReadIssue::KeyUnavailable);
        }
    });
}

#[test]
#[ignore = "run python3 tests/nosql-security/run.py"]
fn mongo_limits_the_catalog_and_documents_to_the_reader_role() {
    let fixture = Fixture::new(Engine::Mongo, "mongo-port");
    runtime().unwrap().block_on(async {
        fixture.check_login().await;
        let reader = Arc::new(fixture.reader());
        let catalog = Job::start(fixture.draft.clone(), reader.clone())
            .unwrap()
            .finish()
            .await
            .unwrap();
        let object = |name: &str| Object {
            namespace: "fixture".into(),
            kind: Kind::Collection,
            name: name.into(),
        };
        assert_eq!(catalog.database, [object("allowed")]);
        let documents = |name: &str| {
            ReadJob::documents(fixture.draft.clone(), reader.clone(), object(name), "", 0)
                .unwrap()
                .finish()
        };
        let page = documents("allowed").await.unwrap();
        assert_eq!(page.documents.len(), 1);
        assert!(page.documents[0].contains("fixture-value"));
        assert_eq!(
            documents("private").await.unwrap_err(),
            ReadIssue::Catalog(Issue::Permission)
        );
    });
}

#[test]
#[ignore = "run python3 tests/nosql-security/run.py"]
fn redis_local_prefix_search_uses_the_scan_account() {
    let mut fixture = Fixture::new(Engine::Redis, "redis-port");
    fixture.draft.session.environment = Environment::Local;
    let lister = Arc::new(Credentials::new(
        "fixture_lister".into(),
        fs::read_to_string(fixture.root.join("lister-password")).unwrap(),
    ));
    runtime().unwrap().block_on(async {
        let page = ReadJob::keys(fixture.draft.clone(), lister, "allowed:".into(), 0)
            .unwrap()
            .finish()
            .await
            .unwrap();
        assert_eq!(page.keys, ["allowed:one"]);
        assert!(page.next_cursor.is_none());
    });
}
