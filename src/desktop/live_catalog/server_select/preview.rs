//! A separate, closed read grammar for preview. No editor fragment can be rendered
//! as executable SQL. The SET values are discarded during parsing.
use super::super::read::{MAX_COLUMNS, MAX_ROWS, ReadColumn};
use super::*;

pub(in crate::desktop) mod select;

type Checked<T> = Result<T, ReadIssue>;
const DENY: ReadIssue = ReadIssue::Unsupported;

#[derive(Debug)]
pub(in crate::desktop) struct Plan {
    pub sources: Vec<Source>,
    pub count: bool,
    select: Option<Box<select::Statement>>,
    stage: Option<select::Stage>,
    filters: Vec<(bool, Field, Test)>,
    assignments: Vec<String>,
}

#[derive(Debug)]
pub(in crate::desktop) struct Source {
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
}

#[derive(Clone, Debug)]
pub(in crate::desktop) struct Field {
    pub owner: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug)]
enum Test {
    Compare(Comparison, Literal),
    Null(bool),
}

impl Parser<'_> {
    fn preview_alias(&mut self) -> Checked<Option<String>> {
        let explicit = self.keyword("AS");
        if explicit
            || matches!(self.tokens.peek(), Some(Token::Identifier(_)))
            || matches!(self.tokens.peek(),Some(Token::Word(w)) if plain_identifier(w)
                && !["LEFT","INNER","OUTER","RIGHT","FULL","ON","CROSS","NATURAL","SET","USING","RETURNING","OUTPUT","DELETE","UPDATE","APPLY","WINDOW","UNION","INTERSECT","EXCEPT","QUALIFY"].iter().any(|q|w.eq_ignore_ascii_case(q)))
        {
            Ok(Some(self.identifier()?))
        } else {
            Ok(None)
        }
    }
    fn source(&mut self) -> Checked<Source> {
        let first = self.identifier()?;
        let (schema, name) = if self.symbol('.') {
            (Some(first), self.identifier()?)
        } else {
            (None, first)
        };
        let alias = self.preview_alias()?;
        Ok(Source {
            schema,
            name,
            alias,
        })
    }
    fn field_ref(&mut self, star: bool) -> Checked<Field> {
        if star && self.symbol('*') {
            return Ok(Field {
                owner: None,
                name: None,
            });
        }
        let first = self.identifier()?;
        if !self.symbol('.') {
            return Ok(Field {
                owner: None,
                name: Some(first),
            });
        }
        let name = if star && self.symbol('*') {
            None
        } else {
            Some(self.identifier()?)
        };
        Ok(Field {
            owner: Some(first),
            name,
        })
    }
    fn operator(&mut self) -> Checked<Comparison> {
        if let Some(Token::Comparison(op)) = self.tokens.next() {
            Ok(op)
        } else {
            Err(DENY)
        }
    }
    fn equality(&mut self) -> Checked<()> {
        if self.operator()? == Comparison::Equal {
            Ok(())
        } else {
            Err(DENY)
        }
    }
    fn bounded_rows(&mut self) -> Checked<usize> {
        let paren = self.symbol('(');
        let n = self.row_limit()?;
        if paren && !self.symbol(')') {
            return Err(DENY);
        }
        Ok(n)
    }
    fn skip_assignment(&mut self) -> Checked<()> {
        if self.keyword("NULL")
            || self.keyword("TRUE")
            || self.keyword("FALSE")
            || self.keyword("DEFAULT")
        {
            return Ok(());
        }
        if matches!(self.tokens.peek(), Some(Token::Identifier(_)))
            || matches!(self.tokens.peek(),Some(Token::Word(w)) if plain_identifier(w))
        {
            self.field_ref(false)?;
            if self.symbol('+') || self.symbol('-') || self.symbol('*') {
                self.literal()?;
            }
        } else {
            self.literal()?;
        }
        Ok(())
    }
}

impl Plan {
    pub fn statement(&self) -> Option<&select::Statement> {
        self.select.as_deref()
    }

    pub fn at(mut self, stage: select::Stage) -> Checked<Self> {
        if self.count || self.select.is_none() {
            return Err(DENY);
        }
        self.stage = Some(stage);
        Ok(self)
    }

    pub fn parse(engine: Engine, text: &str) -> Checked<Self> {
        if text.len() > MAX_SQL_BYTES {
            return Err(ReadIssue::TooLarge);
        }
        let mut offsets = vec![];
        let mut p = Parser {
            engine,
            tokens: tokenize_at(engine, text, |start| offsets.push(start))?
                .into_iter()
                .peekable(),
        };
        // Counts retain their narrower grammar. A subquery or JOIN in a
        // mutation must never disappear from the filter we actually count.
        let update = p.keyword("UPDATE");
        let delete = !update && p.keyword("DELETE");
        if !update && !delete {
            let (query, sources) = select::parse(&mut p, offsets, text.len())?;
            p.symbol(';');
            if p.tokens.next().is_some() || (sources.is_empty() && !query.advanced) {
                return Err(DENY);
            }
            return Ok(Self {
                sources,
                count: false,
                select: Some(Box::new(query)),
                stage: None,
                filters: vec![],
                assignments: vec![],
            });
        }
        if delete {
            p.require_keyword("FROM")?;
        }
        let sources = vec![p.source()?];
        let mut assignments = vec![];
        if update {
            p.require_keyword("SET")?;
            loop {
                assignments.push(p.identifier()?);
                p.equality()?;
                p.skip_assignment()?;
                if !p.symbol(',') {
                    break;
                }
            }
        }
        let mut filters = vec![];
        if p.keyword("WHERE") {
            let mut or = false;
            loop {
                let field = p.field_ref(false)?;
                let test = if p.keyword("IS") {
                    let neg = p.keyword("NOT");
                    p.require_keyword("NULL")?;
                    Test::Null(neg)
                } else {
                    Test::Compare(p.operator()?, p.literal()?)
                };
                filters.push((or, field, test));
                if filters.len() > 32 {
                    return Err(ReadIssue::TooLarge);
                }
                or = p.keyword("OR");
                if !or && !p.keyword("AND") {
                    break;
                }
            }
        }
        p.symbol(';');
        if p.tokens.next().is_some() {
            return Err(DENY);
        }
        Ok(Self {
            sources,
            count: true,
            select: None,
            stage: None,
            filters,
            assignments,
        })
    }
}

// Only adapters supply SQL identifiers and conversion expressions. Source aliases
// are generated by index. User aliases are labels or lookup keys only.
pub(in crate::desktop::live_catalog) struct Table {
    pub sql: String,
    pub columns: Vec<Column>,
}
pub(in crate::desktop::live_catalog) struct Column {
    pub name: String,
    pub raw: String,
    pub display: String,
    pub truncation: Option<String>,
    pub label: &'static str,
    pub hidden: bool,
    pub usable: bool,
    pub comparable: bool,
    pub integer: bool,
    pub text: bool,
}
pub(in crate::desktop::live_catalog) struct Query<'a> {
    pub sql: String,
    pub header: Vec<ReadColumn>,
    pub params: Vec<&'a Literal>,
}
impl Plan {
    pub(in crate::desktop::live_catalog) fn build(
        &self,
        engine: Engine,
        tables: &[Table],
        ignore_case: bool,
        guard: &str,
    ) -> Checked<Query<'_>> {
        if tables.len() != self.sources.len() {
            return Err(DENY);
        }
        if let Some(query) = &self.select {
            return query.build(engine, tables, ignore_case, guard, self.stage);
        }
        let [table] = tables else { return Err(DENY) };
        let eq = |a: &str, b: &str| a == b || ignore_case && a.eq_ignore_ascii_case(b);
        let source = &self.sources[0];
        let owner = source.alias.as_ref().unwrap_or(&source.name);
        let resolve = |name: &str| -> Checked<&Column> {
            let mut matching = table.columns.iter().filter(|c| eq(&c.name, name));
            let c = matching.next().ok_or(ReadIssue::InvalidQuery)?;
            if matching.next().is_some() {
                return Err(ReadIssue::InvalidQuery);
            }
            if !c.usable {
                return Err(ReadIssue::UnsupportedObject);
            }
            Ok(c)
        };
        for name in &self.assignments {
            resolve(name)?;
        }
        let count = match engine {
            Engine::SqlServer => "CONVERT(nvarchar(32), COUNT_BIG(*)), CONVERT(bit, 0)",
            Engine::Postgres => "pg_catalog.count(*)::pg_catalog.text",
            Engine::Mysql => "CAST(COUNT(*) AS CHAR CHARACTER SET utf8mb4)",
            _ => "COUNT(*)",
        };
        let header = vec![ReadColumn {
            name: "matches".into(),
            data_type: "INTEGER",
        }];
        let mut sql = format!("SELECT {count} FROM {} AS s0", table.sql);
        let mut params = vec![];
        if !guard.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(guard);
        }
        if !self.filters.is_empty() {
            sql.push_str(if guard.is_empty() {
                " WHERE ("
            } else {
                " AND ("
            });
            for (idx, (or, f, t)) in self.filters.iter().enumerate() {
                if idx > 0 {
                    sql.push_str(if *or { " OR " } else { " AND " });
                }
                if f.owner.as_ref().is_some_and(|q| !eq(q, owner)) {
                    return Err(ReadIssue::InvalidQuery);
                }
                let c = resolve(f.name.as_deref().ok_or(DENY)?)?;
                sql.push_str(&c.raw);
                match t {
                    Test::Null(neg) => sql.push_str(if *neg { " IS NOT NULL" } else { " IS NULL" }),
                    Test::Compare(cmp, v) => {
                        if !match v {
                            Literal::Text(_) => c.text,
                            Literal::Integer(_) => c.integer,
                        } {
                            return Err(DENY);
                        }
                        params.push(v);
                        let bind = placeholder(engine, tables.len(), params.len());
                        sql.push_str(&format!(" {} {bind}", operator(engine, cmp.sql())));
                    }
                }
            }
            sql.push(')');
        }
        Ok(Query {
            sql,
            header,
            params,
        })
    }
}

fn operator(engine: Engine, op: &str) -> String {
    if engine == Engine::Postgres {
        format!("OPERATOR(pg_catalog.{op})")
    } else {
        op.to_owned()
    }
}

fn placeholder(engine: Engine, tables: usize, index: usize) -> String {
    match engine {
        Engine::Postgres => format!("${index}"),
        // SQL Server reserves an identity triple per physical source.
        Engine::SqlServer => format!("@P{}", tables * 3 + index),
        _ => "?".into(),
    }
}

impl Column {
    pub(in crate::desktop::live_catalog) fn local(
        raw: String,
        name: String,
        label: &'static str,
    ) -> Self {
        Self {
            name,
            display: format!("CAST({raw} AS TEXT)"),
            raw,
            truncation: None,
            label,
            hidden: false,
            usable: true,
            comparable: true,
            integer: true,
            text: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn table(i: usize) -> Table {
        Table {
            sql: format!("table_{i}"),
            columns: ["id", "owner_id", "name"]
                .into_iter()
                .map(|n| Column::local(format!("s{i}.{n}"), n.into(), "INT"))
                .collect(),
        }
    }
    #[test]
    fn binds_filters_and_uses_only_catalog_fields_in_chained_joins() {
        for e in [Engine::Mysql, Engine::Postgres, Engine::SqlServer] {
            let sql = "SELECT a.name AS label, b.id, c.name FROM accounts a
                       JOIN orders b ON a.id=b.owner_id
                       LEFT JOIN lines c ON c.owner_id=b.id AND c.id=b.owner_id
                       WHERE a.name='O''Brien' AND c.id>=7 ORDER BY label DESC;";
            let p = Plan::parse(e, sql).unwrap();
            let q = p
                .build(e, &[table(0), table(1), table(2)], true, "")
                .unwrap();
            assert_eq!(q.header[0].name, "label");
            assert!(q.sql.contains("LEFT JOIN table_2 AS s2 ON"));
            assert!(q.sql.contains("ORDER BY ds_out.c0 DESC"));
            assert!(!q.sql.contains("Brien") && !q.sql.contains("accounts"));
            assert_eq!(q.params.len(), 2);
            if e == Engine::SqlServer {
                assert!(q.sql.contains("@P10") && q.sql.contains("@P11"));
            }
        }
    }
    #[test]
    fn preview_never_renders_set_values_or_mutations() {
        for e in [
            Engine::Postgres,
            Engine::Mysql,
            Engine::SqlServer,
            Engine::Sqlite,
        ] {
            for text in [
                "UPDATE t SET name='DELETE WHERE id = 1', id=id+1 WHERE id < -5 OR owner_id IS NULL",
                "DELETE FROM t WHERE id < -5 OR owner_id IS NULL",
            ] {
                let p = Plan::parse(e, text).unwrap();
                let q = p.build(e, &[table(0)], true, "").unwrap();
                assert!(p.count && q.sql.starts_with("SELECT ") && q.sql.contains("WHERE (s0.id"));
                assert!(
                    !q.sql.contains("DELETE")
                        && !q.sql.contains("UPDATE")
                        && !q.sql.contains("LIMIT")
                );
                assert_eq!(q.params, [&Literal::Integer(-5)]);
                if e == Engine::SqlServer {
                    assert!(q.sql.contains("COUNT_BIG(*)"));
                }
            }
        }
    }
    #[test]
    fn preview_rejects_unsafe_or_partial_shapes() {
        for sql in [
            "SELECT * FROM x; DELETE FROM y",
            "SELECT nextval('s') FROM x",
            "SELECT * INTO out FROM t",
            "SELECT * FROM t FOR UPDATE",
            "SELECT * FROM t /*! INTO OUTFILE 'file' */",
            "UPDATE t SET id=1 WHERE id=2 LIMIT 1",
            "DELETE FROM t USING x WHERE t.id=x.id",
            "DELETE FROM t WHERE id IN (SELECT id FROM x)",
            "DELETE FROM t WHERE id=1 OR 1=1",
            "UPDATE t SET id=f()",
            "DELETE FROM t;SELECT 1",
            "DELETE FROM t RETURNING id",
            "UPDATE t SET id=1 FROM x WHERE x.id=t.id",
        ] {
            assert!(Plan::parse(Engine::Postgres, sql).is_err(), "{sql}");
        }
        let p = Plan::parse(
            Engine::SqlServer,
            "SELECT TOP (25) id, name, emai jj FROM customers",
        )
        .unwrap();
        assert!(matches!(
            p.build(Engine::SqlServer, &[table(0)], true, ""),
            Err(ReadIssue::InvalidQuery)
        ));
        let p = Plan::parse(
            Engine::SqlServer,
            "SELECT TOP (25) id, name AS label FROM customers",
        )
        .unwrap();
        let q = p.build(Engine::SqlServer, &[table(0)], true, "").unwrap();
        assert!(q.sql.starts_with("SELECT TOP (25) "));
        assert_eq!(q.header[1].name, "label");
    }
}

#[cfg(test)]
mod nested_tests {
    use super::*;

    #[test]
    fn nested_admission_denies_mutations_hidden_functions_invalid_cycles_and_locks() {
        for engine in [Engine::Postgres, Engine::Mysql, Engine::SqlServer] {
            for sql in [
                "WITH t AS (DELETE FROM a RETURNING id) SELECT * FROM t",
                "WITH t AS (SELECT * FROM a) UPDATE a SET id=1",
                "WITH t AS (SELECT * FROM a) SELECT * INTO b FROM t",
                "WITH t AS (SELECT * FROM a) SELECT * FROM t; DELETE FROM a",
                "WITH RECURSIVE t(n) AS (SELECT 1 UNION ALL SELECT n FROM t) SELECT * FROM t",
                "WITH t AS (SELECT id FROM t) SELECT * FROM t",
                "WITH t AS (SELECT * FROM u), u AS (SELECT * FROM a) SELECT * FROM t",
                "SELECT id FROM (SELECT id FROM a FOR UPDATE) x",
                "SELECT (SELECT nextval('seq') FROM a) AS n FROM b",
                "SELECT * FROM a WHERE EXISTS (SELECT 1 FROM b WITH (UPDLOCK))",
                "SELECT * FROM a WHERE id IN (SELECT id FROM b INTO OUTFILE 'x')",
                "SELECT id FROM a WHERE EXISTS (SELECT 1 FROM b /*! FOR UPDATE */)",
                "SELECT * FROM a WHERE id IN (UPDATE b SET id=0)",
                "SELECT * FROM a JOIN (SELECT * FROM b) x ON x.id=a.id; CALL f()",
                "SELECT * FROM a JOIN f() t ON a.id=t.id",
                "DELETE FROM t WHERE id IN (SELECT id FROM x)",
            ] {
                assert!(Plan::parse(engine, sql).is_err(), "{sql}");
            }
        }
        let mut sql = "SELECT id FROM a".to_owned();
        for _ in 0..20 {
            sql = format!("SELECT id FROM ({sql}) a");
        }
        assert!(matches!(
            Plan::parse(Engine::Postgres, &sql),
            Err(ReadIssue::TooLarge)
        ));
    }

    fn source(i: usize) -> Table {
        Table {
            sql: format!("catalog_{i}"),
            columns: vec![Column::local(format!("s{i}.id"), "id".into(), "INTEGER")],
        }
    }

    #[test]
    fn checks_output_names_scope_and_subquery_width_before_reading() {
        for sql in [
            "WITH t(a,b) AS (SELECT id FROM x) SELECT a FROM t",
            "WITH t AS (SELECT id AS a FROM x) SELECT id FROM t",
            "SELECT x.id FROM a x JOIN b y ON x.id=y.id WHERE id=1",
            "SELECT x.id FROM a x JOIN b x ON x.id=x.id",
            "SELECT id FROM a WHERE id IN (SELECT id, id FROM b)",
            "SELECT (SELECT id, id FROM b) FROM a",
            "SELECT id FROM a x WHERE EXISTS (SELECT 1 FROM (SELECT id AS n FROM b) x WHERE x.id=1)",
            "SELECT id FROM a x WHERE EXISTS (SELECT 1 FROM (SELECT x.id FROM b) y)",
        ] {
            let plan = Plan::parse(Engine::Postgres, sql).unwrap();
            let tables: Vec<_> = (0..plan.sources.len()).map(source).collect();
            assert!(
                plan.build(Engine::Postgres, &tables, false, "").is_err(),
                "{sql}"
            );
        }
    }

    #[test]
    fn nested_literals_are_bound_in_sql_order_and_the_cap_only_applies_to_results() {
        let sql = "WITH picked AS (SELECT id FROM t WHERE id > 1)
                   SELECT (SELECT MAX(id) FROM u WHERE id<2) AS peak, p.id FROM picked p
                   JOIN (SELECT id FROM v WHERE id >= 3) x ON x.id=p.id WHERE p.id<>4";
        let plan = Plan::parse(Engine::Mysql, sql).unwrap();
        assert_eq!(
            plan.sources
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>(),
            ["t", "u", "v"]
        );
        let q = plan
            .build(Engine::Mysql, &[source(0), source(1), source(2)], true, "")
            .unwrap();
        assert_eq!(
            q.params,
            [
                &Literal::Integer(1),
                &Literal::Integer(2),
                &Literal::Integer(3),
                &Literal::Integer(4)
            ]
        );
        assert_eq!(q.sql.matches('?').count(), 4);
        assert_eq!(q.sql.matches("LIMIT").count(), 1);
        assert!(q.sql.ends_with("LIMIT 257"));
        assert!(!q.sql.contains("picked") && !q.sql.contains("peak"));
        assert_eq!(q.header[0].name, "peak");
    }
}

#[cfg(test)]
mod advanced_tests {
    use super::*;

    #[test]
    fn every_operand_must_be_an_allowed_read() {
        for engine in [Engine::Mysql, Engine::Postgres, Engine::SqlServer] {
            for sql in [
                "SELECT id FROM a UNION ALL DELETE FROM a",
                "WITH x AS (WITH y AS (UPDATE a SET id=1 RETURNING id) SELECT * FROM y) SELECT * FROM x",
                "SELECT id FROM a UNION SELECT id INTO b FROM a",
                "SELECT id FROM a UNION SELECT nextval('x') FROM b",
                "SELECT id FROM a UNION SELECT id FROM b FOR UPDATE",
                "SELECT id FROM a UNION SELECT id FROM b; INSERT INTO a VALUES (1)",
                "SELECT id FROM a UNION (SELECT id FROM b INTO OUTFILE 'f')",
                "SELECT dangerous(id) OVER (ORDER BY id) FROM a",
                "SELECT SUM(id) OVER (ORDER BY dangerous(id)) FROM a",
                "SELECT LAG(id,1, dangerous()) OVER (ORDER BY id) FROM a",
                "SELECT RANK() OVER missing FROM a",
                "SELECT AVG(id) OVER (ORDER BY id ROWS BETWEEN 1 PRECEDING AND DELETE) FROM a",
                "WITH x AS (SELECT id FROM x UNION ALL SELECT id FROM x) SELECT * FROM x",
                "WITH x AS (SELECT 1 UNION ALL SELECT id FROM x a JOIN x b ON a.id=b.id) SELECT * FROM x",
                "WITH x AS (SELECT id FROM a UNION ALL SELECT id FROM b) DELETE FROM x",
                "DELETE FROM a WHERE id IN (SELECT id FROM a UNION SELECT id FROM b)",
            ] {
                assert!(Plan::parse(engine, sql).is_err(), "{engine:?}: {sql}");
            }
            let too_many = vec!["SELECT 1"; 17].join(" UNION ALL ");
            assert!(matches!(
                Plan::parse(engine, &too_many),
                Err(ReadIssue::TooLarge)
            ));
        }
    }

    #[test]
    fn derived_and_set_names_do_not_escape_their_scope() {
        for sql in [
            "SELECT 1 AS a UNION SELECT 2, 3",
            "SELECT 1 AS a UNION ALL SELECT 2 AS b ORDER BY b",
            "WITH x(n) AS (SELECT 1 UNION ALL SELECT n+1, n FROM x WHERE n<3) SELECT * FROM x",
            "SELECT * FROM (WITH x(n) AS (SELECT 1) SELECT n FROM x) y JOIN x ON x.n=y.n",
        ] {
            let plan = Plan::parse(Engine::SqlServer, sql).unwrap();
            assert!(
                plan.build(Engine::SqlServer, &[], true, "").is_err(),
                "{sql}"
            );
        }
        let sql = "SELECT 5 AS external_value, x.id FROM (WITH inner_cte(id) AS (SELECT 7) SELECT id FROM inner_cte) x";
        let plan = Plan::parse(Engine::Mysql, sql).unwrap();
        let q = plan.build(Engine::Mysql, &[], true, "").unwrap();
        assert_eq!(q.params, [&Literal::Integer(7), &Literal::Integer(5)]);
        assert!(!q.sql.contains("inner_cte"));
        assert_eq!(q.sql.matches('?').count(), 2);
        let q = plan.build(Engine::Postgres, &[], false, "").unwrap();
        assert_eq!(q.params, [&Literal::Integer(5), &Literal::Integer(7)]);
        assert!(q.sql.find("$2") < q.sql.find("$1"));
    }
}
