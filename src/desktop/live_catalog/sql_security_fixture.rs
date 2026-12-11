use super::{
    CreateJob, Credentials, Engine, Field, Issue, Job, Kind, Probe, ProfileDraft, WriteIssue,
    create_plan::CreatePlan,
    read::{ReadIssue, ReadJob, ReadSession},
    relational,
};
use crate::desktop::profile::Environment;
use std::{fs, path::PathBuf, sync::Arc};
use zeroize::Zeroizing;

fn production(engine: Engine) -> ProfileDraft {
    let mut draft = ProfileDraft::default();
    draft.select_engine(engine);
    draft.live = true;
    draft.session.environment = Environment::Production;
    // Production must override even an old local profile with creation enabled.
    draft.session.local_read_only = false;
    draft.live_create = true;
    draft
}

fn reject_production_create(
    draft: &ProfileDraft,
    auth: Arc<Credentials>,
    file: Option<super::sqlite_read::FileIdentity>,
) {
    let plan = CreatePlan::parse(draft.engine, "CREATE TABLE denied_fixture (id INT)").unwrap();
    assert!(matches!(
        CreateJob::start(draft.clone(), auth, plan, file),
        Err(WriteIssue::Denied)
    ));
}

#[cfg(any(unix, windows))]
#[test]
fn sqlite_production_keeps_fixture_unchanged_after_denied_writes() {
    use sqlx::{ConnectOptions, Connection};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("ds-sql-security-{}-{stamp}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let fixture = Fixture(root);
    let path = fixture.0.join("synthetic.sqlite");
    let mut draft = production(Engine::Sqlite);
    draft.set(Field::File, path.to_str().unwrap().into());
    super::tests::test_runtime().block_on(async {
        let mut setup = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true)
            .connect()
            .await
            .unwrap();
        sqlx::raw_sql(
            "CREATE TABLE public_rows(id INTEGER PRIMARY KEY); INSERT INTO public_rows VALUES (7)",
        )
        .execute(&mut setup)
        .await
        .unwrap();
        setup.close().await.unwrap();
        let before = fs::read(&path).unwrap();
        let auth = Arc::new(Credentials::new(String::new(), String::new()));
        let identity = Job::start(draft.clone(), Arc::clone(&auth))
            .unwrap()
            .finish()
            .await
            .unwrap()
            .sqlite_identity
            .unwrap();
        let session = || ReadSession::Sqlite(identity);
        let select = || {
            ReadJob::query(
                draft.clone(),
                session(),
                "SELECT id FROM main.public_rows".into(),
            )
            .unwrap()
        };
        assert_eq!(
            select().finish().await.unwrap().rows,
            [vec![Some("7".into())]]
        );
        let denied = ReadJob::query(
            draft.clone(),
            session(),
            "UPDATE public_rows SET id = 8".into(),
        )
        .unwrap();
        assert!(matches!(denied.finish().await, Err(ReadIssue::Unsupported)));
        reject_production_create(&draft, auth, Some(identity));
        assert_eq!(
            select().finish().await.unwrap().rows,
            [vec![Some("7".into())]]
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        #[cfg(windows)]
        {
            // A replacement containing identical bytes must still have a different
            // identity. Both SQLx and the raw read path must reject it.
            let original = fixture.0.join("original.sqlite");
            fs::rename(&path, &original).unwrap();
            fs::copy(&original, &path).unwrap();
            let mut replaced = relational::connect_sqlite(&draft, true).await.unwrap();
            assert_eq!(
                identity.verify_sqlx(&mut replaced).await,
                Err(Issue::FileChanged)
            );
            replaced.close().await.unwrap();
            assert!(matches!(
                select().finish().await,
                Err(ReadIssue::ChangedFile)
            ));
            let mut local = draft.clone();
            local.session.environment = Environment::Local;
            reject_production_create(
                &local,
                Arc::new(Credentials::new(String::new(), String::new())),
                Some(identity),
            );
        }
    });
}

#[test]
#[ignore = "run through tests/sql-security/run.sh against its disposable loopback database"]
fn network_sql_security_fixture() {
    let root =
        PathBuf::from(std::env::var_os("DATASTUDIO_SQL_SECURITY_DIR").expect("fixture directory"));
    let name = fs::read_to_string(root.join("engine")).unwrap();
    let engine = match name.trim() {
        "postgres" => Engine::Postgres,
        "mysql" => Engine::Mysql,
        "sqlserver" => Engine::SqlServer,
        _ => panic!("unknown SQL fixture engine"),
    };
    let port: u16 = fs::read_to_string(root.join("port"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let password = Zeroizing::new(fs::read_to_string(root.join("reader.secret")).unwrap());
    let mut draft = production(engine);
    draft.set(Field::Host, "127.0.0.1".into());
    draft.set(Field::Port, port.to_string());
    draft.set(Field::Database, "ds_security".into());
    let auth = || Credentials::new("ds_reader".into(), password.trim().into());
    let ca = root.join("ca.pem");
    draft.set_sample_ca(Some(ca.to_str().unwrap())).unwrap();

    super::tests::test_runtime().block_on(async {
        assert_eq!(
            Probe::start(draft.clone(), auth()).unwrap().finish().await,
            Ok(())
        );
        // Both names reach the same fixture. Only its IP address is in the SAN.
        drop(
            tokio::net::TcpStream::connect(("localhost", port))
                .await
                .unwrap(),
        );
        let mut wrong_name = draft.clone();
        wrong_name.set(Field::Host, "localhost".into());
        assert_eq!(
            Probe::start(wrong_name, auth()).unwrap().finish().await,
            Err(Issue::Tls)
        );
        let mut untrusted = draft.clone();
        untrusted.set_sample_ca(None).unwrap();
        assert_eq!(
            Probe::start(untrusted, auth()).unwrap().finish().await,
            Err(Issue::Tls)
        );
        let invalid = Credentials::new("ds_reader".into(), "intentionally-incorrect".into());
        assert_eq!(
            Probe::start(draft.clone(), invalid).unwrap().finish().await,
            Err(Issue::Authentication)
        );
        let reader = Arc::new(auth());
        let catalog = Job::start(draft.clone(), Arc::clone(&reader))
            .unwrap()
            .finish()
            .await
            .unwrap();
        assert!(
            catalog
                .database
                .iter()
                .any(|o| o.kind == Kind::Table && o.name == "public_rows")
        );
        assert!(!catalog.database.iter().any(|o| o.name == "private_rows"));
        let query = |sql: &str| {
            ReadJob::query(
                draft.clone(),
                ReadSession::Server(Arc::clone(&reader)),
                sql.into(),
            )
        };
        assert_eq!(
            query("SELECT id FROM public_rows")
                .unwrap()
                .finish()
                .await
                .unwrap()
                .rows,
            [vec![Some("7".into())]]
        );
        assert_eq!(
            query("SELECT id FROM private_rows")
                .unwrap()
                .finish()
                .await
                .unwrap_err(),
            match engine {
                Engine::Postgres => ReadIssue::UnsupportedObject,
                Engine::Mysql | Engine::SqlServer => ReadIssue::MissingObject,
                _ => unreachable!(),
            }
        );
        assert!(matches!(
            query("UPDATE public_rows SET id = 8"),
            Err(ReadIssue::Unsupported)
        ));
        reject_production_create(&draft, Arc::clone(&reader), None);
        verify_database_role(&draft, &reader).await;
        assert_eq!(
            query("SELECT id FROM public_rows")
                .unwrap()
                .finish()
                .await
                .unwrap()
                .rows,
            [vec![Some("7".into())]]
        );
    });
}

async fn verify_database_role(draft: &ProfileDraft, reader: &Credentials) {
    // The server must reject this write even though its predicate matches zero rows.
    const CHECK_PERMISSION: &str = "UPDATE public_rows SET id = 8 WHERE 1 = 0";
    let denied = match draft.engine {
        Engine::Postgres => {
            let mut conn = relational::connect_postgres(draft, reader).await.unwrap();
            let error = sqlx::query(CHECK_PERMISSION)
                .execute(&mut conn)
                .await
                .unwrap_err();
            relational::sql_issue(error)
        }
        Engine::Mysql => {
            let mut conn = relational::connect_mysql(draft, reader).await.unwrap();
            let error = sqlx::query(CHECK_PERMISSION)
                .execute(&mut conn)
                .await
                .unwrap_err();
            relational::sql_issue(error)
        }
        Engine::SqlServer => {
            let mut conn = relational::connect_sql_server(draft, reader).await.unwrap();
            let result = async {
                conn.simple_query(CHECK_PERMISSION)
                    .await?
                    .into_results()
                    .await
            }
            .await;
            relational::tds_issue(result.unwrap_err())
        }
        _ => unreachable!(),
    };
    assert_eq!(denied, Issue::Permission);
}
