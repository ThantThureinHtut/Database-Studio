//! Exercise the published SQL files through the same diagram, stage, and
//! read-only change inspection paths used by the native workbench.
use super::{Engine, describe, steps};
use crate::desktop::{
    live_catalog::{
        Credentials,
        completion::ColumnJob,
        create_plan::CreatePlan,
        mutation::{Error, Request},
        read::{ReadJob, ReadSession},
        server_select::{mutation::Statement, preview::Plan},
    },
    profile::{Environment, Field, ProfileDraft},
};
use std::{fs, path::PathBuf, sync::Arc};

fn cases(engine: Engine) -> Vec<(String, String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/sql-preview/Queries");
    let specific = match engine {
        Engine::Postgres => "PostgreSQL",
        Engine::Mysql => "MySQL",
        Engine::SqlServer => "SQLServer",
        _ => unreachable!(),
    };
    let mut cases = vec![];
    for file in [
        "StartHere",
        "CreateObjects",
        "JoinPaths",
        "DataFlow",
        "WindowsAndSets",
        "RecursiveQueries",
        "SafetyChecks",
        "RowChanges",
        "InsertSelect",
        "JoinedUpdates",
        "JoinedDeletes",
    ] {
        let mut path = dir.join(format!("{file}.sql"));
        if !path.exists() {
            path = dir.join(specific).join(format!("{file}.sql"));
        }
        let text = fs::read_to_string(path).unwrap();
        for (i, part) in text.trim().split_terminator(';').enumerate() {
            let mut rows = part.trim().lines();
            let expected = rows
                .by_ref()
                .find_map(|line| {
                    line.strip_prefix("-- ")?
                        .split_once(" | ")
                        .map(|(tag, _)| tag)
                })
                .unwrap();
            let sql = rows.collect::<Vec<_>>().join("\n");
            cases.push((format!("{file} #{}", i + 1), expected.to_owned(), sql));
        }
    }
    cases
}

#[test]
fn workspace_examples_follow_the_app_grammar() {
    for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
        for (label, tag, sql) in cases(engine) {
            if tag.starts_with("Create") {
                CreatePlan::parse(engine, &sql)
                    .unwrap_or_else(|e| panic!("{engine:?} {label} {e:?}"));
            } else if tag.contains("row") {
                describe(engine, &sql, false).unwrap_or_else(|e| panic!("{engine:?} {label} {e}"));
                Plan::parse(engine, &sql).unwrap_or_else(|e| panic!("{engine:?} {label} {e:?}"));
            } else {
                Statement::parse(engine, &sql)
                    .unwrap_or_else(|e| panic!("{engine:?} {label} {e:?}"));
            }
        }
    }
}

#[test]
#[ignore = "Run with tests/sql-preview/OpenSqlPreview.command --check"]
fn sample_workspace_on_disposable_servers() {
    let root = PathBuf::from(std::env::var_os("DATASTUDIO_PREVIEW_FIXTURE").unwrap());
    let password = fs::read_to_string(root.join("preview.secret")).unwrap();
    let auth = Arc::new(Credentials::new("preview".into(), password));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for (engine, key, base) in [
        (Engine::Postgres, "postgres", "public"),
        (Engine::Mysql, "mysql", "retail"),
        (Engine::SqlServer, "sqlserver", "dbo"),
    ] {
        let mut d = ProfileDraft::default();
        d.select_engine(engine);
        d.live = true;
        d.session.environment = Environment::Local;
        d.session.local_read_only = false;
        d.reviewed_sql = true;
        d.set(Field::Host, "127.0.0.1".into());
        d.set(
            Field::Port,
            fs::read_to_string(root.join(format!("{key}.port")))
                .unwrap()
                .trim()
                .into(),
        );
        d.set_sample_ca(Some(root.join("ca.pem").to_str().unwrap()))
            .unwrap();
        let session = || ReadSession::Server(auth.clone());
        rt.block_on(async {
            for (db, offset) in [("retailcopy", 200), ("retail", 0)] {
                d.set(Field::Database, db.into());
                let schemas = if engine == Engine::Mysql {
                    vec![(db, offset)]
                } else {
                    vec![("archive", offset + 100), (base, offset)]
                };
                for (schema, n) in schemas {
                    d.query_schema = Some(schema.into());
                    let result = ReadJob::query(
                        d.clone(),
                        session(),
                        "SELECT id, name, qty FROM items ORDER BY id".into(),
                    )
                    .unwrap()
                    .finish()
                    .await
                    .unwrap();
                    assert_eq!(result.rows[0][2], Some((10 + n).to_string()));
                    let preview = Request::new(
                        d.clone(),
                        session(),
                        "UPDATE items SET qty=qty+5 WHERE id=1",
                    )
                    .unwrap()
                    .start()
                    .unwrap()
                    .finish()
                    .await
                    .unwrap();
                    assert_eq!(
                        preview.display(0)[2],
                        ((10 + n).to_string(), (15 + n).to_string())
                    );
                }
            }
            let columns = ColumnJob::start(d.clone(), auth.clone(), None)
                .unwrap()
                .finish()
                .await
                .unwrap();
            assert!(
                columns
                    .iter()
                    .any(|c| c.relation == "orders" && c.keys.iter().any(|k| k.pairs.len() == 2))
            );
            let mut stages = 0;
            let mut checks = 0;
            for (label, tag, sql) in cases(engine) {
                let expected = tag.split_whitespace().next().unwrap().parse::<usize>().ok();
                if tag.starts_with("Create") {
                    continue;
                }
                checks += 1;
                if tag.contains("row") {
                    let outline = describe(engine, &sql, false).unwrap();
                    let job = ReadJob::preview(d.clone(), session(), &sql, false).unwrap();
                    let result = job
                        .finish()
                        .await
                        .unwrap_or_else(|e| panic!("{key} {label} {e:?}"));
                    assert_eq!(Some(result.rows.len()), expected, "{key} {label}");
                    for stage in steps::targets(&outline).into_iter().filter_map(|t| t.stage) {
                        ReadJob::preview_step(d.clone(), session(), &sql, stage)
                            .unwrap()
                            .finish()
                            .await
                            .unwrap_or_else(|e| panic!("{key} {label} {stage:?} {e:?}"));
                        stages += 1;
                    }
                } else {
                    let review =
                        match Request::new(d.clone(), session(), &sql).and_then(Request::start) {
                            Ok(job) => job.finish().await,
                            Err(e) => Err(e),
                        };
                    if tag == "Blocked" {
                        let cause = match label.as_str() {
                            "SafetyChecks #3" => Error::Duplicate,
                            "SafetyChecks #4" => Error::Ambiguous,
                            "SafetyChecks #5" => Error::Target,
                            "SafetyChecks #6" => Error::Rejected,
                            "SafetyChecks #7" => Error::Limit,
                            _ => panic!("Missing expected failure for {label}"),
                        };
                        assert_eq!(review.err(), Some(cause), "{key} {label}");
                    } else {
                        let review = review.unwrap_or_else(|e| panic!("{key} {label} {e:?}"));
                        assert_eq!(Some(review.affected()), expected, "{key} {label}");
                        if label == "RowChanges #5" {
                            assert_eq!(review.display(0)[1], ("22.50".into(), "20.48".into()));
                        }
                        if label == "RowChanges #7" {
                            assert_eq!(review.display(0)[0].1, "Generated");
                        }
                        if label == "JoinedUpdates #1" {
                            assert_eq!(review.matched(), 2);
                        }
                    }
                }
            }
            assert!(stages > 10);
            println!("{key} verified {checks} statements and {stages} diagram steps");
        });
    }
}
