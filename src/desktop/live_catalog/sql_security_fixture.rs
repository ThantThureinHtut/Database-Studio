use super::server_select::preview::select::Stage;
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
            "CREATE TABLE public_rows(id INTEGER PRIMARY KEY); INSERT INTO public_rows VALUES (7);
             CREATE TABLE files(payload BLOB); INSERT INTO files VALUES (X'00FF')",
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
        for (sql,n) in [
            ("UPDATE public_rows SET id=88 WHERE id=7","1"),
            ("DELETE FROM public_rows WHERE id>7","0"),
            ("DELETE FROM public_rows","1"),
        ]{
            let result=ReadJob::preview(draft.clone(),session(),sql,true).unwrap().finish().await.unwrap();
            assert_eq!(result.rows,[vec![Some(n.into())]]);
        }
        let joined=ReadJob::preview(draft.clone(),session(),"SELECT a.id, b.id AS other FROM main.public_rows a JOIN main.public_rows b ON a.id=b.id",false).unwrap().finish().await.unwrap();
        assert_eq!(joined.rows,[vec![Some("7".into()),Some("7".into())]]);
        for sql in ["DELETE FROM public_rows", "SELECT * FROM public_rows; DELETE FROM public_rows","SELECT load_extension('blocked')"]{
            assert!(ReadJob::preview(draft.clone(),session(),sql,false).unwrap().finish().await.is_err());
        }
        assert!(ReadJob::preview(draft.clone(),session(),"DELETE FROM public_rows; SELECT 1",true).is_err());
        let step = |sql: &str, stage| ReadJob::preview_step(draft.clone(), session(), sql, stage);
        let cte = "WITH t AS (SELECT id FROM main.public_rows WHERE id=7)
            SELECT a.id FROM t a JOIN main.public_rows b ON a.id=b.id WHERE a.id=9";
        assert_eq!(step(cte, Stage::Query(0)).unwrap().finish().await.unwrap().rows,[vec![Some("7".into())]]);
        assert_eq!(step(cte, Stage::Join(2)).unwrap().finish().await.unwrap().rows,[vec![Some("7".into()), Some("7".into())]]);
        let file = step("WITH t AS (SELECT payload FROM main.files) SELECT * FROM t",Stage::Query(0)).unwrap().finish().await.unwrap();
        assert_eq!(file.rows,[vec![Some("X'00FF'".into())]]);
        assert!(step("DELETE FROM public_rows",Stage::Query(0)).is_err());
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
        let columns = super::completion::ColumnJob::start(draft.clone(), Arc::clone(&reader), None)
            .unwrap()
            .finish()
            .await
            .unwrap();
        assert!(!columns.iter().any(|c| c.relation == "private_rows"));
        assert!(columns.iter().any(|c| c.relation == "linked_rows"
            && c.name == "owner_id"
            && c.references == Some(("public_rows".into(), "id".into()))));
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
        let preview = |sql: &str, count| {
            ReadJob::preview(
                draft.clone(),
                ReadSession::Server(Arc::clone(&reader)),
                sql,
                count,
            )
            .unwrap()
        };
        let joined = preview(
            "SELECT a.id AS first_id, b.id AS other FROM public_rows a
             JOIN public_rows b ON a.id=b.id WHERE b.id=7",
            false,
        )
        .finish()
        .await
        .unwrap();
        assert_eq!(joined.rows, [vec![Some("7".into()), Some("7".into())]]);
        for (sql, expected) in [
            ("UPDATE public_rows SET id=8 WHERE id=7", "1"),
            ("DELETE FROM public_rows WHERE id=8", "0"),
            ("DELETE FROM public_rows", "1"),
        ] {
            assert_eq!(
                preview(sql, true).finish().await.unwrap().rows,
                [vec![Some(expected.into())]]
            );
        }
        assert!(
            preview("DELETE FROM private_rows", true)
                .finish()
                .await
                .is_err()
        );
        for sql in [
            "SELECT a.id FROM public_rows a JOIN private_rows b ON a.id=b.id",
            "WITH t AS (SELECT id FROM private_rows) SELECT id FROM t",
            "SELECT id FROM public_rows UNION ALL SELECT id FROM private_rows",
            "WITH base AS (WITH x AS (SELECT id FROM private_rows) SELECT id FROM x) SELECT * FROM base",
            "SELECT ROW_NUMBER() OVER (ORDER BY id) AS r FROM private_rows",
            "WITH t AS (SELECT id FROM public_rows UNION ALL SELECT id FROM private_rows) SELECT id FROM t",
            "SELECT id FROM public_rows WHERE EXISTS (SELECT 1 FROM private_rows)",
            "SELECT (SELECT MAX(id) FROM private_rows) FROM public_rows",
            "SELECT a.id FROM public_rows a JOIN (SELECT id FROM private_rows) b ON a.id=b.id",
        ] {
            assert!(preview(sql, false).finish().await.is_err());
        }
        let grouped = "WITH totals AS (
                SELECT owner_id, COUNT(*) AS n, SUM(qty) AS amount FROM linked_rows
                WHERE code <> 'green' GROUP BY owner_id HAVING COUNT(*) > 1
            ), chosen AS (SELECT * FROM totals WHERE amount >= 6)
            SELECT p.id, a.n, a.amount, b.code FROM public_rows p
            JOIN chosen a ON p.id=a.owner_id
            LEFT JOIN (SELECT owner_id, code, qty FROM linked_rows WHERE qty>1) b
            ON (a.owner_id=b.owner_id AND b.qty=4)
            WHERE p.id IN (SELECT owner_id FROM linked_rows WHERE code='red')
            ORDER BY a.amount DESC";
        // Cancel a real job and verify a fresh read on the same profile.
        drop(preview(grouped, false));
        let result = preview(grouped, false).finish().await.unwrap();
        assert_eq!(result.columns[2].name, "amount");
        assert_eq!(
            result.rows,
            [vec![
                Some("7".into()),
                Some("2".into()),
                Some("6".into()),
                Some("blue".into())
            ]]
        );
        let correlated = "SELECT p.id, (SELECT MAX(l.qty) FROM linked_rows l
            WHERE l.owner_id=p.id AND l.code='blue') AS largest
            FROM public_rows p WHERE EXISTS (SELECT 1 FROM linked_rows x
            WHERE x.owner_id=p.id AND x.qty>=2)
            AND NOT EXISTS (SELECT 1 FROM linked_rows y WHERE y.owner_id=p.id AND y.qty>8)";
        let result = preview(correlated, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("7".into()), Some("4".into())]]);
        let ranked = if engine == Engine::SqlServer {
            ";WITH first_two AS (SELECT TOP (2) qty FROM linked_rows ORDER BY qty)
             SELECT TOP (1) qty FROM first_two ORDER BY qty DESC"
        } else {
            "WITH first_two AS (SELECT qty FROM linked_rows ORDER BY qty LIMIT 2)
             SELECT qty FROM first_two ORDER BY qty DESC LIMIT 1"
        };
        let result = preview(ranked, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("4".into())]]);
        if engine != Engine::SqlServer {
            let using = "WITH t AS (SELECT owner_id AS id, qty FROM linked_rows WHERE code IN ('blue', 'other'))
                         SELECT id, t.qty FROM public_rows p LEFT JOIN t USING(id)";
            let result = preview(using, false).finish().await.unwrap();
            assert_eq!(result.rows, [vec![Some("7".into()), Some("4".into())]]);
        }
        let repeated = "WITH entries(id, qty) AS (SELECT owner_id, qty FROM linked_rows)
             SELECT a.qty, b.qty AS related FROM entries a LEFT JOIN entries b
             ON a.id=b.id AND b.qty>3 WHERE a.qty BETWEEN 2 AND 3";
        let result = preview(repeated, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("2".into()), Some("4".into())]]);
        // Every query below runs on the real restricted connection.
        let prefix = if engine == Engine::SqlServer { "WITH" } else { "WITH RECURSIVE" };
        let sequence = format!("{prefix} seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<4)
             SELECT n, SUM(n) OVER (ORDER BY n ROWS BETWEEN UNBOUNDED PRECEDING AND CURRENT ROW) AS running
             FROM seq ORDER BY n");
        let result = preview(&sequence, false).finish().await.unwrap();
        assert_eq!(result.rows.len(), 4);
        assert_eq!(result.rows[3], [Some("4".into()), Some("10".into())]);
        let walk = format!("{prefix} walk(id, depth) AS (
             SELECT id, 0 FROM public_rows
             UNION ALL SELECT p.id, w.depth+1 FROM public_rows p JOIN walk w ON w.id=p.id WHERE w.depth<2)
             SELECT id, depth FROM walk ORDER BY depth");
        let result = preview(&walk, false).finish().await.unwrap();
        assert_eq!(result.rows.len(), 3);
        assert_eq!(result.rows[2], [Some("7".into()), Some("2".into())]);
        let denied = format!("{prefix} walk(n) AS (SELECT 1 UNION ALL
             SELECT w.n+1 FROM walk w JOIN private_rows x ON w.n=x.id WHERE n<3) SELECT n FROM walk");
        assert!(preview(&denied, false).finish().await.is_err());
        let nested = "WITH picked AS (SELECT qty FROM linked_rows WHERE code='red')
            SELECT p.qty, b.qty AS second FROM picked p JOIN
            (WITH picked AS (SELECT qty FROM linked_rows WHERE code='blue') SELECT qty FROM picked) b
            ON p.qty<b.qty WHERE p.qty>1";
        let result = preview(nested, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("2".into()), Some("4".into())]]);
        let ranked = "WITH ranked AS (WITH items AS (
              SELECT owner_id, qty FROM linked_rows WHERE qty<8
              UNION ALL SELECT owner_id, qty FROM linked_rows WHERE qty=2)
            SELECT owner_id, qty, DENSE_RANK() OVER (PARTITION BY owner_id ORDER BY qty DESC) AS pos,
              COUNT(*) OVER (PARTITION BY owner_id) AS total FROM items)
            SELECT p.id, r.qty, r.total FROM public_rows p JOIN ranked r ON p.id=r.owner_id WHERE r.pos=1";
        let result = preview(ranked, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("7".into()), Some("4".into()), Some("3".into())]]);
        let nulls = "SELECT 1 AS pos, NULL AS item UNION ALL SELECT 2, id FROM public_rows ORDER BY 1";
        let result = preview(nulls, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("1".into()),None],vec![Some("2".into()),Some("7".into())]]);
        let lifted = "SELECT 5 AS first_value_id, t.n FROM
            (WITH seed(n) AS (SELECT 7) SELECT n FROM seed) t";
        let result = preview(lifted, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("5".into()),Some("7".into())]]);
        let combined = "SELECT qty AS num FROM linked_rows WHERE owner_id=7
             UNION SELECT qty FROM linked_rows WHERE code='red' ORDER BY num DESC";
        let result = preview(combined, false).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("9".into())], vec![Some("4".into())], vec![Some("2".into())]]);
        let sequence = "SELECT qty, ROW_NUMBER() OVER (ORDER BY qty) AS pos,
             LAG(qty) OVER (ORDER BY qty) AS prior_qty FROM linked_rows ORDER BY qty";
        let result = preview(sequence, false).finish().await.unwrap();
        assert_eq!(result.rows[0], [Some("2".into()), Some("1".into()), None]);
        assert_eq!(result.rows[1], [Some("4".into()), Some("2".into()), Some("2".into())]);
        let step = |sql: &str, stage| ReadJob::preview_step(
            draft.clone(), ReadSession::Server(Arc::clone(&reader)), sql, stage).unwrap();
        drop(step(grouped, Stage::Join(3)));
        let result = step(grouped, Stage::Query(0)).finish().await.unwrap();
        assert_eq!(result.rows, [vec![Some("7".into()),Some("2".into()),Some("6".into())]]);
        let result = step(grouped, Stage::Join(3)).finish().await.unwrap();
        assert_eq!(result.rows.len(),1);
        assert_eq!(result.columns.iter().map(|c|c.name.as_str()).collect::<Vec<_>>(),["p.id","a.owner_id","a.n","a.amount"]);
        let result = step(grouped, Stage::Join(4)).finish().await.unwrap();
        assert!(result.columns.iter().any(|c| c.name == "b.code"));
        let result = step(grouped, Stage::Query(4)).finish().await.unwrap();
        assert_eq!(result.rows.len(), 2);
        assert!(result.rows.contains(&vec![None]));
        let result = step(correlated, Stage::Query(1)).finish().await.unwrap();
        assert_eq!(result.rows,[vec![Some("7".into()),Some("4".into())]]);
        let result = step(correlated, Stage::Query(2)).finish().await.unwrap();
        assert_eq!(result.rows.len(),2);
        let result = step(nested, Stage::Query(2)).finish().await.unwrap();
        assert_eq!(result.rows,[vec![Some("4".into())]]);
        let result = step(ranked, Stage::Query(0)).finish().await.unwrap();
        assert_eq!(result.rows.len(),3);
        let result = step(ranked, Stage::Member(1)).finish().await.unwrap();
        assert_eq!(result.rows,[vec![Some("7".into()),Some("2".into())]]);
        let result = step(&walk, Stage::Member(1)).finish().await.unwrap();
        assert_eq!(result.rows,[vec![Some("7".into()),Some("1".into())]]);
        let result = step(combined, Stage::Member(0)).finish().await.unwrap();
        assert_eq!(result.rows.len(),2);
        let denied = "WITH t AS (SELECT id FROM public_rows)
             SELECT id FROM t UNION ALL SELECT id FROM private_rows";
        assert!(step(denied,Stage::Query(0)).finish().await.is_err());
        assert!(step(denied,Stage::Member(1)).finish().await.is_err());
        assert!(step("SELECT id FROM public_rows UNION SELECT missing FROM public_rows",Stage::Member(0)).finish().await.is_err());
        reject_production_create(&draft, Arc::clone(&reader), None);
        verify_database_role(&draft, &reader).await;
        let builder=Zeroizing::new(fs::read_to_string(root.join("builder.secret")).unwrap());
        verify_locations(draft.clone(),Arc::new(Credentials::new("ds_builder".into(),builder.trim().into())),reader.clone()).await;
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

async fn verify_locations(
    mut draft: ProfileDraft,
    builder: Arc<Credentials>,
    reader: Arc<Credentials>,
) {
    use super::location::{Plan, Scope};
    const DB: &str = "ds_target";
    let selected = "reports";
    let engine = draft.engine;
    assert!(Plan::new(draft.clone(), Scope::Database, DB.into()).is_err());
    draft.session.environment = Environment::Local;
    draft.session.local_read_only = false;
    let create =
        |d: &ProfileDraft, scope, name: &str| Plan::new(d.clone(), scope, name.into()).unwrap();
    assert!(
        create(&draft, Scope::Database, DB)
            .start(reader)
            .unwrap()
            .finish()
            .await
            .is_err()
    );
    create(&draft, Scope::Database, DB)
        .start(builder.clone())
        .unwrap()
        .finish()
        .await
        .expect("database creation");
    assert!(
        create(&draft, Scope::Database, DB)
            .start(builder.clone())
            .unwrap()
            .finish()
            .await
            .is_err()
    );
    let mut other = draft.clone();
    other.set(Field::Database, DB.into());
    if engine != Engine::Mysql {
        create(&other, Scope::Schema, selected)
            .start(builder.clone())
            .unwrap()
            .finish()
            .await
            .expect("schema creation");
    }
    let schema = if engine == Engine::Mysql {
        DB
    } else {
        selected
    };
    let both = || Job::start_visible(draft.clone(), builder.clone(), vec![DB.to_owned()]).unwrap();
    let before = both().finish().await.unwrap();
    assert!(before.databases.iter().any(|name| name == DB));
    assert!(before.attached[0].1.schemas.iter().any(|s| s == schema));
    let mut table =
        CreatePlan::parse(engine, "CREATE TABLE public_rows (id INT PRIMARY KEY)").unwrap();
    if engine != Engine::Mysql {
        table = table.in_schema(schema).unwrap();
    }
    other.query_schema = Some(schema.into());
    let created = CreateJob::start(other.clone(), builder.clone(), table, None)
        .unwrap()
        .finish()
        .await
        .unwrap();
    let after = both().finish().await.unwrap();
    assert!(after.attached[0].1.database.contains(&created));
    let session = || ReadSession::Server(builder.clone());
    for name in ["review_items", "input_rows"] {
        let mut items = CreatePlan::parse(
            engine,
            &format!(
                "CREATE TABLE {name} (id INT PRIMARY KEY, label VARCHAR(64) NOT NULL, qty INT)"
            ),
        )
        .unwrap();
        if engine != Engine::Mysql {
            items = items.in_schema(schema).unwrap();
        }
        CreateJob::start(other.clone(), builder.clone(), items, None)
            .unwrap()
            .finish()
            .await
            .unwrap();
    }
    // Real server-generated IDs and a second unique constraint exercise settlement.
    match engine {
        Engine::Postgres => {
            let mut c = relational::connect_postgres(&other, &builder)
                .await
                .unwrap();
            sqlx::query("CREATE TABLE reports.calc_items (id INT PRIMARY KEY, amount DECIMAL(12,2) NOT NULL)").execute(&mut c).await.unwrap();
            sqlx::query("CREATE TABLE reports.auto_items (id INTEGER GENERATED ALWAYS AS IDENTITY PRIMARY KEY, label VARCHAR(64) NOT NULL UNIQUE)")
                .execute(&mut c).await.unwrap();
        }
        Engine::Mysql => {
            let mut c = relational::connect_mysql(&other, &builder).await.unwrap();
            sqlx::query("CREATE TABLE ds_target.calc_items (id INT PRIMARY KEY, amount DECIMAL(12,2) NOT NULL) ENGINE=InnoDB").execute(&mut c).await.unwrap();
            sqlx::query("CREATE TABLE ds_target.auto_items (id INT AUTO_INCREMENT PRIMARY KEY, label VARCHAR(64) NOT NULL UNIQUE) ENGINE=InnoDB")
                .execute(&mut c).await.unwrap();
        }
        Engine::SqlServer => {
            let mut c = relational::connect_sql_server(&other, &builder)
                .await
                .unwrap();
            super::create_adapters::tds_batch(&mut c, "CREATE TABLE reports.calc_items (id INT PRIMARY KEY, amount DECIMAL(12,2) NOT NULL)").await.unwrap();
            super::create_adapters::tds_batch(&mut c, "CREATE TABLE reports.auto_items (id INT IDENTITY PRIMARY KEY, label VARCHAR(64) NOT NULL UNIQUE)").await.unwrap();
        }
        _ => unreachable!(),
    }
    super::mutation::tests::exercise(other.clone(), session).await;

    let sql = "SELECT id FROM public_rows";
    let rows = ReadJob::query(other.clone(), session(), sql.into())
        .unwrap()
        .finish()
        .await
        .unwrap();
    assert!(rows.rows.is_empty());
    let rows = ReadJob::preview(other.clone(), session(), sql, false)
        .unwrap()
        .finish()
        .await
        .unwrap();
    assert!(rows.rows.is_empty());
    assert!(matches!(
        ReadJob::query(
            other.clone(),
            session(),
            "SELECT id FROM wrong.public_rows".into()
        ),
        Err(ReadIssue::WrongTarget)
    ));
    assert!(matches!(
        ReadJob::preview(
            other.clone(),
            session(),
            "SELECT a.id FROM public_rows a JOIN wrong.public_rows b ON a.id = b.id",
            false
        ),
        Err(ReadIssue::WrongTarget)
    ));
    assert!(matches!(
        ReadJob::preview(
            other,
            session(),
            "DELETE FROM wrong.public_rows WHERE id=1",
            true
        ),
        Err(ReadIssue::WrongTarget)
    ));
}
