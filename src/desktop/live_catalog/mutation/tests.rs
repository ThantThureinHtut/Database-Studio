use super::*;
use crate::desktop::profile::Environment;
pub(in crate::desktop::live_catalog) async fn exercise(
    mut draft: ProfileDraft,
    session: impl Fn() -> ReadSession,
) {
    let insert = "INSERT INTO review_items (id,label,qty) VALUES (1,'A''s',10),(2,'B',20)";
    assert!(matches!(
        Request::new(draft.clone(), session(), insert),
        Err(Error::Denied)
    ));
    draft.reviewed_sql = true;
    draft.live_create = false;
    assert!(draft.allows_sql_changes() && !draft.allows_live_creation());
    let mut blocked = draft.clone();
    blocked.session.environment = Environment::Production;
    assert!(matches!(
        Request::new(blocked, session(), insert),
        Err(Error::Denied)
    ));
    if draft.engine != Engine::Sqlite {
        let mut no_pin = draft.clone();
        no_pin.query_schema = None;
        assert!(matches!(
            Request::new(no_pin, session(), insert),
            Err(Error::Target)
        ));
    }
    assert!(matches!(
        Request::new(draft.clone(), session(), "DELETE FROM other.review_items"),
        Err(Error::Target)
    ));
    let inspect = |text: &str| {
        Request::new(draft.clone(), session(), text)
            .unwrap()
            .start()
            .unwrap()
            .finish()
    };
    if draft.engine != Engine::Sqlite {
        let sql = "INSERT INTO auto_items(label) VALUES ('test')";
        let new = inspect(sql).await.expect("identity preview");
        assert_eq!(new.display(0)[0].1, "Generated");
        assert_eq!(new.approve("").unwrap().finish().await, Ok(1));
        let bad = inspect(sql).await.unwrap().approve("").unwrap();
        assert_eq!(bad.finish().await, Err(Error::RolledBack));
        let one = inspect("DELETE FROM auto_items").await.unwrap();
        assert_eq!(one.affected(), 1);
        assert_eq!(one.approve("auto_items").unwrap().finish().await, Ok(1));
    }
    let initial = inspect(insert).await.expect("inspect two inserts");
    assert_eq!(initial.affected(), 2);
    assert!(initial.typed());
    assert!(matches!(initial.approve("wrong"), Err(Error::Denied)));
    assert_eq!(
        inspect("DELETE FROM review_items")
            .await
            .unwrap()
            .affected(),
        0
    );
    let submit = |review: Review| review.approve("review_items").unwrap().finish();
    let first = inspect(insert).await.unwrap();
    let second = inspect(insert).await.unwrap();
    assert_eq!(submit(first).await, Ok(2));
    assert_eq!(submit(second).await, Err(Error::Duplicate));
    let stale = inspect("DELETE FROM review_items WHERE id=1")
        .await
        .unwrap();
    assert!(stale.typed());
    let change = inspect("UPDATE review_items SET qty=11 WHERE id=1")
        .await
        .unwrap();
    assert!(!change.typed());
    assert!(change.display(0).contains(&("10".into(), "11".into())));
    assert_eq!(submit(change).await, Ok(1));
    assert_eq!(submit(stale).await, Err(Error::Changed));
    let noop = inspect("UPDATE review_items SET qty=11 WHERE id=1")
        .await
        .unwrap();
    assert_eq!((noop.matched(), noop.affected()), (1, 0));
    assert!(matches!(noop.approve(""), Err(Error::Denied)));
    let bulk = inspect("UPDATE review_items SET qty=11").await.unwrap();
    assert_eq!(
        (bulk.matched(), bulk.affected(), bulk.typed()),
        (2, 1, true)
    );
    assert_eq!(submit(bulk).await, Ok(1));
    let later = inspect("DELETE FROM review_items WHERE qty=11")
        .await
        .unwrap();
    assert_eq!(
        submit(
            inspect("INSERT INTO review_items (id,label,qty) VALUES (3,'C',11)")
                .await
                .unwrap()
        )
        .await,
        Ok(1)
    );
    assert_eq!(submit(later).await, Err(Error::Changed));
    let delete = inspect("DELETE FROM review_items WHERE qty=11 AND id>0")
        .await
        .unwrap();
    assert_eq!(delete.matched(), 3);
    assert_eq!(submit(delete).await, Ok(3));
    assert_eq!(
        inspect("DELETE FROM review_items")
            .await
            .unwrap()
            .affected(),
        0
    );
    if draft.engine != Engine::Sqlite {
        joined(&draft, session).await;
    }
}

mod outer;

async fn joined(draft: &ProfileDraft, session: impl Fn() -> ReadSession) {
    let request = |sql: &str| Request::new(draft.clone(), session(), sql);
    let inspect = |sql: &str| request(sql).unwrap().start().unwrap().finish();
    let submit = |review: Review| review.approve("review_items").unwrap().finish();
    assert!(matches!(
        request("INSERT INTO review_items SELECT * FROM other.input_rows"),
        Err(Error::Target)
    ));
    let seed =
        inspect("INSERT INTO input_rows(id,label,qty) VALUES (1,'A',10),(2,'B',20),(3,'B',30)")
            .await
            .unwrap();
    assert_eq!(seed.approve("input_rows").unwrap().finish().await, Ok(3));

    outer::exercise(draft, &session).await;
    let insert = "INSERT INTO review_items (label,qty,id) SELECT s.label, 0, s.id FROM input_rows AS s WHERE s.id<=2";
    let review = inspect(insert).await.expect("read selected values");
    assert_eq!(review.affected(), 2);
    assert_eq!(review.display(0)[1], ("—".into(), "'A'".into()));
    assert_eq!(review.display(1)[2], ("—".into(), "0".into()));
    assert!(review.typed() && !review.req.unfiltered());
    assert_eq!(
        inspect("DELETE FROM review_items")
            .await
            .unwrap()
            .affected(),
        0
    );
    assert_eq!(submit(review).await, Ok(2));
    assert!(matches!(inspect(insert).await, Err(Error::Duplicate)));
    let empty = inspect("INSERT INTO review_items SELECT * FROM input_rows WHERE id>5")
        .await
        .unwrap();
    assert_eq!(empty.affected(), 0);
    assert!(matches!(empty.approve(""), Err(Error::Denied)));
    assert!(matches!(
        inspect("INSERT INTO review_items(id) SELECT * FROM input_rows").await,
        Err(Error::Column)
    ));
    let qualified=inspect("INSERT INTO review_items SELECT s.* FROM input_rows s JOIN input_rows b ON s.id=b.id WHERE b.id=3").await.unwrap();
    assert_eq!(qualified.affected(), 1);
    assert_eq!(qualified.display(0)[2].1, "30");
    let joined_insert = "INSERT INTO auto_items(label) SELECT s.label FROM input_rows s JOIN review_items r ON s.id=r.id";
    let auto = inspect(joined_insert).await.unwrap();
    assert_eq!(auto.display(1)[0].1, "Generated");
    assert_eq!(auto.approve("auto_items").unwrap().finish().await, Ok(2));
    let clear = inspect("DELETE FROM auto_items").await.unwrap();
    assert_eq!(clear.approve("auto_items").unwrap().finish().await, Ok(2));
    let repeated = inspect("INSERT INTO auto_items(label) SELECT label FROM input_rows")
        .await
        .unwrap();
    assert_eq!(
        repeated.approve("auto_items").unwrap().finish().await,
        Err(Error::RolledBack)
    );
    assert_eq!(
        inspect("DELETE FROM auto_items").await.unwrap().affected(),
        0
    );

    let (update, delete) = match draft.engine {
        Engine::Postgres => (
            "UPDATE review_items AS r SET qty=s.qty FROM input_rows s WHERE r.id=s.id AND s.qty>0",
            "DELETE FROM review_items r USING input_rows s WHERE r.label=s.label AND s.id>1",
        ),
        Engine::Mysql => (
            "UPDATE review_items r JOIN input_rows s ON r.id=s.id SET r.qty=s.qty WHERE s.qty>0",
            "DELETE r FROM review_items r JOIN input_rows s ON r.label=s.label WHERE s.id>1",
        ),
        Engine::SqlServer => (
            "UPDATE r SET qty=s.qty FROM review_items r INNER JOIN input_rows s ON r.id=s.id WHERE s.qty>0",
            "DELETE r FROM review_items r JOIN input_rows s ON r.label=s.label WHERE s.id>1",
        ),
        _ => unreachable!(),
    };
    assert!(matches!(
        inspect(&update.replace("r.id=s.id", "r.id=r.id")).await,
        Err(Error::Join)
    ));
    assert!(matches!(
        inspect(&update.replace("r.id=s.id", "r.label=s.label")).await,
        Err(Error::Ambiguous)
    ));
    assert!(matches!(
        inspect(&update.replace("=s.qty", "=qty")).await,
        Err(Error::Join)
    ));
    let two_sources = if draft.engine == Engine::Postgres {
        update.replace(
            "input_rows s",
            "input_rows s JOIN input_rows b ON s.id=b.id",
        )
    } else {
        update.replace(
            "ON r.id=s.id",
            "ON r.id=s.id JOIN input_rows b ON s.id=b.id",
        )
    }
    .replace("=s.qty", "=b.qty");
    let many = inspect(&two_sources).await.unwrap();
    assert_eq!(many.display(1)[2].1, "20");
    assert_eq!(many.req.sources().unwrap().matches("input_rows").count(), 2);
    let pending = inspect(update).await.expect("joined update");
    assert_eq!((pending.matched(), pending.affected()), (2, 2));
    assert_eq!(pending.display(0)[2], ("0".into(), "10".into()));
    assert_eq!(pending.display(1)[2], ("0".into(), "20".into()));
    assert!(!pending.req.unfiltered());
    let edit = inspect("UPDATE input_rows SET qty=25 WHERE id=2")
        .await
        .unwrap();
    assert_eq!(edit.approve("").unwrap().finish().await, Ok(1));
    assert_eq!(submit(pending).await, Err(Error::Changed));
    let current = inspect(update).await.unwrap();
    assert_eq!(current.display(1)[2], ("0".into(), "25".into()));
    assert_eq!(submit(current).await, Ok(2));
    let noop = inspect(update).await.unwrap();
    assert_eq!((noop.matched(), noop.affected()), (2, 0));
    // Two B matches delete just one target. A change in an unused source cell must still invalidate this review.
    let removal = inspect(delete).await.expect("joined delete");
    assert_eq!(
        (removal.matched(), removal.affected(), removal.typed()),
        (1, 1, true)
    );
    assert_eq!(removal.display(0)[2], ("25".into(), "—".into()));
    let edit = inspect("UPDATE input_rows SET qty=31 WHERE id=3")
        .await
        .unwrap();
    assert_eq!(edit.approve("").unwrap().finish().await, Ok(1));
    assert_eq!(submit(removal).await, Err(Error::Changed));
    assert_eq!(submit(inspect(delete).await.unwrap()).await, Ok(1));
    assert_eq!(inspect(delete).await.unwrap().affected(), 0);
    let remaining = inspect("DELETE FROM review_items").await.unwrap();
    assert_eq!(remaining.affected(), 1);
    assert_eq!(remaining.display(0)[2].0, "10");
    assert_eq!(submit(remaining).await, Ok(1));
    // A bounded target does not permit an unbounded set of source matches.
    let more = inspect("INSERT INTO input_rows(id,label) VALUES (4,'B'),(5,'B'),(6,'B'),(7,'B')")
        .await
        .unwrap();
    assert_eq!(more.approve("input_rows").unwrap().finish().await, Ok(4));
    assert!(matches!(inspect("INSERT INTO review_items SELECT a.* FROM input_rows a JOIN input_rows b ON a.label=b.label JOIN input_rows c ON c.label=b.label").await,Err(Error::Limit)));
    assert_eq!(
        inspect("DELETE FROM input_rows").await.unwrap().affected(),
        7
    );
}

#[cfg(unix)]
#[test]
fn sqlite_direct_changes_recheck_and_rollback() {
    let _serial = super::super::create_adapters::SQLITE_WRITE_TEST
        .lock()
        .unwrap();
    super::super::tests::test_runtime().block_on(sqlite_scenario());
}

#[cfg(unix)]
async fn sqlite_scenario() {
    use super::super::{relational::open_sqlite_file, sqlite_read::FileIdentity};
    let path = std::env::temp_dir().join(format!(
        "manual-{}.sqlite",
        crate::desktop::assistant::inbox::code().unwrap()
    ));
    std::fs::File::create_new(&path).unwrap();
    let mut db = open_sqlite_file(&path, false).await.unwrap();
    sqlx::query(
        "CREATE TABLE review_items (id INTEGER PRIMARY KEY,label TEXT NOT NULL UNIQUE,qty INTEGER)",
    )
    .execute(&mut db)
    .await
    .unwrap();
    let id = FileIdentity::read(&path).await.unwrap().unwrap();
    let mut d = ProfileDraft::default();
    d.select_engine(Engine::Sqlite);
    d.live = true;
    d.session.environment = Environment::Local;
    d.session.local_read_only = false;
    d.set(Field::File, path.to_string_lossy().into_owned());
    let session = || ReadSession::Sqlite(id);
    exercise(d.clone(), session).await;
    d.reviewed_sql = true;
    let review = |text| {
        Request::new(d.clone(), session(), text)
            .unwrap()
            .start()
            .unwrap()
            .finish()
    };
    let bad = review("INSERT INTO review_items(id,label) VALUES (1,'dup'),(2,'dup')")
        .await
        .unwrap();
    assert_eq!(
        bad.approve("review_items").unwrap().finish().await,
        Err(Error::RolledBack)
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM review_items")
            .fetch_one(&mut db)
            .await
            .unwrap(),
        0
    );
    let generated = review("INSERT INTO review_items(label) VALUES ('new')")
        .await
        .unwrap();
    assert_eq!(generated.approve("").unwrap().finish().await, Ok(1));
    let mut expired = review("DELETE FROM review_items").await.unwrap();
    expired.at -= Duration::from_secs(121);
    assert!(matches!(
        expired.approve("review_items"),
        Err(Error::Changed)
    ));
    sqlx::query("WITH RECURSIVE r(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM r WHERE i<100) INSERT INTO review_items(id,label) SELECT i+1,'R'||i FROM r").execute(&mut db).await.unwrap();
    assert!(matches!(
        review("DELETE FROM review_items").await,
        Err(Error::Limit)
    ));
    sqlx::query("CREATE TRIGGER stop_change AFTER UPDATE ON review_items BEGIN SELECT 1; END")
        .execute(&mut db)
        .await
        .unwrap();
    assert!(matches!(
        review("UPDATE review_items SET qty=4 WHERE id=1").await,
        Err(Error::Unsupported)
    ));
    sqlx::query("DROP TRIGGER stop_change")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TABLE children (item INTEGER REFERENCES review_items(id) ON DELETE CASCADE)",
    )
    .execute(&mut db)
    .await
    .unwrap();
    assert!(matches!(
        review("DELETE FROM review_items WHERE id=1").await,
        Err(Error::Unsupported)
    ));
    drop(db);
    std::fs::remove_file(path).unwrap();
}
