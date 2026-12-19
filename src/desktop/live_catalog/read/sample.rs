//! Evaluate a fixed SELECT over small, local fixture snapshots. Only bound
//! values enter the temporary SQLite connection. No table is created.
use super::super::server_select::{Literal, preview};
use super::*;
use ::sqlx::{AssertSqlSafe, Connection, Row, SqliteConnection};
use futures_util::TryStreamExt;

pub(in crate::desktop) struct Sample {
    pub columns: Vec<(String, &'static str)>,
    pub rows: Vec<Vec<Option<String>>>,
}

impl ReadJob<ReadResults> {
    pub(in crate::desktop) fn sample(
        plan: preview::Plan,
        samples: Vec<Sample>,
    ) -> Result<Self, ReadIssue> {
        if samples.len() != plan.sources.len() {
            return Err(ReadIssue::InvalidQuery);
        }
        Self::server(async move { evaluate(plan, samples).await })
    }
}

async fn evaluate(plan: preview::Plan, samples: Vec<Sample>) -> Result<ReadResults, ReadIssue> {
    let mut tables = vec![];
    let mut ctes = vec![];
    let mut params = vec![];
    let mut bytes = 0;
    for (i, sample) in samples.iter().enumerate() {
        if sample.rows.len() > MAX_ROWS
            || sample.columns.is_empty()
            || sample.columns.len() > MAX_COLUMNS
        {
            return Err(ReadIssue::TooLarge);
        }
        let mut columns = vec![];
        let mut keys = vec![];
        for (k, (name, kind)) in sample.columns.iter().enumerate() {
            columns.push(preview::Column::local(
                format!("s{i}.c{k}"),
                name.clone(),
                kind,
            ));
            keys.push(format!("c{k}"));
        }
        let mut values = vec![];
        for row in &sample.rows {
            if row.len() != columns.len() {
                return Err(ReadIssue::InvalidQuery);
            }
            let mut fields = vec![];
            for (v, (_, kind)) in row.iter().zip(&sample.columns) {
                bytes += v.as_ref().map_or(0, String::len);
                if bytes > MAX_RESULT_BYTES || params.len() >= 4096 {
                    return Err(ReadIssue::TooLarge);
                }
                params.push(v.as_deref());
                fields.push(if matches!(*kind, "INT" | "INTEGER" | "BIGINT") {
                    "CAST(? AS INTEGER)"
                } else {
                    "?"
                });
            }
            values.push(format!("({})", fields.join(",")));
        }
        let body = if values.is_empty() {
            format!("SELECT {} WHERE 0", vec!["NULL"; columns.len()].join(","))
        } else {
            format!("VALUES {}", values.join(","))
        };
        ctes.push(format!("t{i}({}) AS ({body})", keys.join(",")));
        tables.push(preview::Table {
            sql: format!("t{i}"),
            columns,
        });
    }
    let q = plan.build(Engine::Sqlite, &tables, true, "")?;
    let body = q
        .sql
        .strip_prefix("WITH ")
        .map_or_else(|| format!(" {}", q.sql), |rest| format!(", {}", rest));
    let sql = if ctes.is_empty() {
        q.sql
    } else {
        format!("WITH {}{body}", ctes.join(","))
    };
    let mut db = SqliteConnection::connect("sqlite::memory:")
        .await
        .map_err(|_| ReadIssue::Unavailable)?;
    // A sort over a Cartesian product can outlive the async task. Bound the
    // work on SQLite's own worker even if the dialog is closed mid-query.
    let deadline = std::time::Instant::now() + SERVER_TIMEOUT;
    db.lock_handle()
        .await
        .map_err(|_| ReadIssue::Unavailable)?
        .set_progress_handler(10_000, move || std::time::Instant::now() < deadline);
    let mut statement = ::sqlx::query(AssertSqlSafe(sql)).persistent(false);
    for p in params {
        statement = statement.bind(p);
    }
    for value in q.params {
        statement = match value {
            Literal::Text(s) => statement.bind(s.as_str()),
            Literal::Integer(n) => statement.bind(*n),
        };
    }
    let mut stream = statement.fetch(&mut db);
    let mut rows = vec![];
    let mut limited = false;
    let mut size = 0;
    while let Some(row) = stream
        .try_next()
        .await
        .map_err(|_| ReadIssue::InvalidQuery)?
    {
        if rows.len() == MAX_ROWS {
            limited = true;
            break;
        }
        let mut cells = vec![];
        for idx in 0..q.header.len() {
            let v: Option<String> = if plan.count {
                Some(
                    row.try_get::<i64, _>(idx)
                        .map_err(|_| ReadIssue::InvalidQuery)?
                        .to_string(),
                )
            } else {
                row.try_get(idx).map_err(|_| ReadIssue::InvalidQuery)?
            };
            size += v.as_ref().map_or(0, String::len) + size_of::<Option<String>>();
            if size > MAX_RESULT_BYTES {
                return Err(ReadIssue::TooLarge);
            }
            cells.push(v);
        }
        rows.push(cells);
    }
    Ok(ReadResults {
        columns: q.header,
        rows,
        limited,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn people() -> Sample {
        Sample {
            columns: vec![("id".into(), "INT"), ("name".into(), "TEXT")],
            rows: vec![
                vec![Some("1".into()), Some("Ada".into())],
                vec![Some("2".into()), None],
            ],
        }
    }
    #[test]
    fn sample_preview_projects_top_joins_nulls_and_counts_without_mutations() {
        crate::desktop::live_catalog::tests::test_runtime().block_on(async {
            for (text, n) in [
                ("DELETE FROM customers WHERE name IS NULL", "1"),
                ("UPDATE customers SET name='Ada' WHERE id>=1", "2"),
            ] {
                let plan = preview::Plan::parse(Engine::SqlServer, text).unwrap();
                let result = evaluate(plan, vec![people()]).await.unwrap();
                assert_eq!(result.rows, [vec![Some(n.into())]]);
            }
            let sql = "SELECT TOP (1) a.id, b.name AS other FROM customers a
                       JOIN customers b ON a.id=b.id WHERE a.id>=1 ORDER BY b.id DESC";
            let plan = preview::Plan::parse(Engine::SqlServer, sql).unwrap();
            let result = evaluate(plan, vec![people(), people()]).await.unwrap();
            assert_eq!(result.rows, [vec![Some("2".into()), None]]);
            assert_eq!(result.columns[1].name, "other");
        })
    }
}

#[cfg(test)]
mod nested_tests {
    use super::*;

    fn sample() -> Sample {
        Sample {
            columns: vec![("id".into(), "INTEGER")],
            rows: (1..=20).map(|i| vec![Some(i.to_string())]).collect(),
        }
    }

    #[test]
    fn joins_all_source_rows_before_limiting_and_keeps_nested_values_bound() {
        crate::desktop::live_catalog::tests::test_runtime().block_on(async {
            let sql = "WITH all_pairs AS (SELECT a.id AS left_id, b.id AS right_id
                       FROM a CROSS JOIN b)
                       SELECT COUNT(*) AS n FROM all_pairs";
            let plan = preview::Plan::parse(Engine::Mysql, sql).unwrap();
            let result = evaluate(plan, vec![sample(), sample()]).await.unwrap();
            assert_eq!(result.rows, [vec![Some("400".into())]]);
            let sql = "WITH chosen AS (SELECT id FROM a WHERE id > 15)
                       SELECT TOP (2) (SELECT MAX(id) FROM b WHERE id < 7) AS peak, c.id
                       FROM chosen c JOIN (SELECT id FROM d WHERE id >= 16) x ON c.id=x.id
                       WHERE c.id <> 19 ORDER BY c.id DESC";
            let plan = preview::Plan::parse(Engine::SqlServer, sql).unwrap();
            let result = evaluate(plan, vec![sample(), sample(), sample()])
                .await
                .unwrap();
            assert_eq!(
                result.rows,
                [
                    vec![Some("6".into()), Some("20".into())],
                    vec![Some("6".into()), Some("18".into())]
                ]
            );
            let plan = preview::Plan::parse(
                Engine::Postgres,
                "WITH t AS (SELECT a.id FROM a CROSS JOIN b) SELECT * FROM t",
            )
            .unwrap();
            let result = evaluate(plan, vec![sample(), sample()]).await.unwrap();
            assert!(result.limited);
            assert_eq!(result.rows.len(), MAX_ROWS);
        });
    }

    #[test]
    fn advanced_samples_keep_parameters_duplicates_and_frame_boundaries() {
        crate::desktop::live_catalog::tests::test_runtime().block_on(async {
            for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
                let prefix = if engine == Engine::SqlServer { "WITH" } else { "WITH RECURSIVE" };
                let sql = format!("{prefix} seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<300)
                    SELECT n, COUNT(*) OVER () AS total FROM seq ORDER BY n DESC");
                let plan = preview::Plan::parse(engine, &sql).unwrap();
                let data = evaluate(plan, vec![]).await.unwrap();
                assert!(data.limited);
                assert_eq!(data.rows[0], [Some("300".into()),Some("300".into())]);
                let sql = "SELECT 8 AS k, x.id, SUM(x.id) OVER (ORDER BY x.id ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS s
                    FROM (WITH t AS (SELECT id FROM nums WHERE id<4 UNION ALL SELECT 2) SELECT id FROM t) x ORDER BY x.id";
                let plan = preview::Plan::parse(engine, sql).unwrap();
                let data = evaluate(plan, vec![sample()]).await.unwrap();
                assert_eq!(data.rows.len(),4);
                assert_eq!(data.rows[2], [Some("8".into()),Some("2".into()),Some("4".into())]);
                let sql = "SELECT id FROM nums WHERE id<4 UNION SELECT id FROM nums WHERE id>2 ORDER BY id DESC";
                let plan = preview::Plan::parse(engine, sql).unwrap();
                let data = evaluate(plan, vec![sample(),sample()]).await.unwrap();
                assert_eq!(data.rows.len(),20);
                assert_eq!(data.rows[0], [Some("20".into())]);
            }
        });
    }
}

#[cfg(test)]
mod step_tests {
    use super::*;
    use preview::select::Stage;
    use preview::select::Stage::*;

    async fn read(sql: &str, stage: Stage) -> ReadResults {
        let plan = preview::Plan::parse(Engine::Postgres, sql)
            .unwrap()
            .at(stage)
            .unwrap();
        let samples = plan
            .sources
            .iter()
            .map(|_| Sample {
                columns: vec![("id".into(), "INTEGER"), ("note".into(), "TEXT")],
                rows: (1..=20)
                    .map(|n| vec![Some(n.to_string()), Some("unused".into())])
                    .collect(),
            })
            .collect();
        evaluate(plan, samples).await.unwrap()
    }

    #[test]
    fn cte_union_members_and_join_have_independent_limits_and_aliases() {
        crate::desktop::live_catalog::tests::test_runtime().block_on(async {
            let sql = "WITH source(n) AS (SELECT id FROM a WHERE id>15 ORDER BY id DESC LIMIT 3),
                combined(v) AS (SELECT n FROM source UNION SELECT id FROM b WHERE id=19 ORDER BY 1 LIMIT 2)
                SELECT x.v FROM combined x LEFT JOIN c y ON x.v=y.id AND y.id>18 WHERE x.v>19";
            let r = read(sql,Query(0)).await;
            assert_eq!(r.columns[0].name,"n");
            assert_eq!(r.rows.len(),3);
            assert_eq!(r.rows[0][0].as_deref(),Some("20"));
            assert_eq!(read(sql,Member(1)).await.rows.len(),3);
            assert_eq!(read(sql,Member(2)).await.rows,[vec![Some("19".into())]]);
            let union = read(sql,Query(1)).await;
            assert_eq!(union.columns[0].name,"v");
            assert_eq!(union.rows,[vec![Some("18".into())],vec![Some("19".into())]]);
            let joined = read(sql,Join(4)).await;
            assert_eq!(joined.columns.iter().map(|c|c.name.as_str()).collect::<Vec<_>>(),["x.v","y.id"]);
            assert!(joined.rows.contains(&vec![Some("18".into()),None]));
            assert!(joined.rows.contains(&vec![Some("19".into()),Some("19".into())]));
            assert!(read(sql,Query(3)).await.rows.is_empty());
        });
    }

    #[test]
    fn nested_bindings_recursive_iterations_correlated_values_and_page_budget() {
        crate::desktop::live_catalog::tests::test_runtime().block_on(async {
            let sql = "SELECT 42, x.n FROM (WITH a(n) AS (SELECT id FROM t WHERE id=4) SELECT n+5 AS n FROM a) x WHERE x.n=8";
            assert_eq!(read(sql,Query(1)).await.rows,[vec![Some("4".into())]]);
            assert_eq!(read(sql,Query(2)).await.rows,[vec![Some("9".into())]]);
            let sql = "WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM seq WHERE n<4) SELECT n FROM seq WHERE n=4";
            assert_eq!(read(sql,Member(0)).await.rows,[vec![Some("1".into())]]);
            assert_eq!(read(sql,Member(1)).await.rows,[vec![Some("2".into())]]);
            assert_eq!(read(sql,Query(0)).await.rows.len(),4);
            let sql = "SELECT (SELECT MAX(b.id) FROM b WHERE b.id<a.id AND b.id>1) FROM a WHERE a.id=3";
            let r = read(sql,Query(1)).await;
            assert_eq!(r.columns[0].name,"a.id");
            assert!(r.rows.contains(&vec![Some("3".into()),Some("2".into())]));
            let r = read("SELECT COUNT(*) FROM x CROSS JOIN y",Join(1)).await;
            assert!(r.limited);
            assert_eq!(r.rows.len(),MAX_ROWS);
            assert_eq!(r.columns.len(),1);
        });
    }

    #[test]
    fn steps_keep_null_matches_distinct_from_missing_rows_and_honor_branch_top() {
        crate::desktop::live_catalog::tests::test_runtime().block_on(async {
            let sql = "SELECT b.id FROM a LEFT JOIN (SELECT id FROM t WHERE id=1) b USING (id)";
            let r = read(sql,Join(1)).await;
            assert_eq!(r.columns[1].name, "b.id");
            assert!(r.rows.contains(&vec![Some("2".into()),None]));
            let sql = "SELECT id FROM a WHERE EXISTS (SELECT b.id FROM b WHERE b.id=a.id AND b.id=3 LIMIT 1)";
            assert_eq!(read(sql,Query(1)).await.rows, [vec![Some("3".into()),Some("3".into())]]);
            let sql = "SELECT TOP (1) id FROM a UNION ALL SELECT TOP (2) id FROM b";
            for (stage,count) in [(Member(0),1), (Member(1),2), (Query(0),3)] {
                let plan = preview::Plan::parse(Engine::SqlServer,sql).unwrap().at(stage).unwrap();
                let samples = (0..2).map(|_|Sample{columns:vec![("id".into(),"INTEGER")],
                    rows:(1..=4).map(|i|vec![Some(i.to_string())]).collect()}).collect();
                assert_eq!(evaluate(plan,samples).await.unwrap().rows.len(),count);
            }
        });
    }
}
