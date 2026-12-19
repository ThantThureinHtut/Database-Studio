//! Strict grammar shared by manual edit review and apply. No raw SQL fragments escape.
use super::{
    Comparison, Engine, Literal, MAX_SQL_BYTES, Parser, ReadIssue, Token, skip_comment, tokenize,
};
use std::collections::BTreeSet;
pub(in crate::desktop) mod sourced;

pub(in crate::desktop) const LIMIT: usize = 100;
const DENY: ReadIssue = ReadIssue::Unsupported;
type Result<T> = std::result::Result<T, ReadIssue>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop) enum Kind {
    Insert,
    Update,
    Delete,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
        }
    }
}
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::desktop) enum Value {
    Null,
    Int(i64),
    Decimal(String),
    Text(String),
}

pub(in crate::desktop) struct Filter {
    pub column: String,
    pub op: Comparison,
    pub value: Value,
    pub or: bool,
}

pub(in crate::desktop) struct Statement {
    pub kind: Kind,
    pub schema: Option<String>,
    pub table: String,
    pub names: Vec<String>,
    pub values: Vec<Vec<Value>>,
    pub filters: Vec<Filter>,
    pub input: Option<sourced::Input>,
}

// Only route to review here. The complete parser below is the authorization boundary.
pub(in crate::desktop) fn candidate(mut sql: &str) -> bool {
    loop {
        sql = sql.trim_start();
        if let Ok(Some(next)) = skip_comment(sql) {
            sql = next;
        } else {
            break;
        }
    }
    let first = sql
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("");
    ["INSERT", "UPDATE", "DELETE"]
        .iter()
        .any(|w| w.eq_ignore_ascii_case(first))
}

impl Parser<'_> {
    fn change_value(&mut self) -> Result<Value> {
        if self.keyword("NULL") {
            return Ok(Value::Null);
        }
        if self.engine == Engine::SqlServer
            && self.keyword("N")
            && !matches!(self.tokens.peek(), Some(Token::Text(_)))
        {
            return Err(DENY);
        }
        match self.literal()? {
            Literal::Integer(n) => Ok(Value::Int(n)),
            Literal::Text(s)
                if s.len() <= 512
                    && !s.chars().any(crate::desktop::live_catalog::unsafe_control) =>
            {
                Ok(Value::Text(s))
            }
            _ => Err(DENY),
        }
    }
    fn need(&mut self, s: char) -> Result<()> {
        self.symbol(s).then_some(()).ok_or(DENY)
    }
    fn comparison(&mut self) -> Result<Comparison> {
        match self.tokens.next() {
            Some(Token::Comparison(c)) => Ok(c),
            _ => Err(DENY),
        }
    }
}
impl Statement {
    pub fn parse(engine: Engine, sql: &str) -> Result<Self> {
        if sql.len() > MAX_SQL_BYTES {
            return Err(ReadIssue::TooLarge);
        }
        let tokens = tokenize(engine, sql)?;
        let parser = || Parser {
            engine,
            tokens: tokens.clone().into_iter().peekable(),
        };
        match Self::simple(parser()) {
            Err(_) if matches!(engine, Engine::Postgres | Engine::Mysql | Engine::SqlServer) => {
                sourced::parse(parser())
            }
            result => result,
        }
    }
    fn simple(mut p: Parser<'_>) -> Result<Self> {
        let kind = if p.keyword("INSERT") {
            p.require_keyword("INTO")?;
            Kind::Insert
        } else if p.keyword("UPDATE") {
            Kind::Update
        } else {
            p.require_keyword("DELETE")?;
            p.require_keyword("FROM")?;
            Kind::Delete
        };
        let first = p.identifier()?;
        let (schema, table) = if p.symbol('.') {
            (Some(first), p.identifier()?)
        } else {
            (None, first)
        };
        let mut names = Vec::new();
        let mut values = Vec::new();
        let mut filters = Vec::new();
        if kind == Kind::Insert {
            p.need('(')?;
            names = p.fields()?;
            p.need(')')?;
            p.require_keyword("VALUES")?;
            loop {
                p.need('(')?;
                let mut row = vec![p.change_value()?];
                while p.symbol(',') {
                    row.push(p.change_value()?);
                }
                p.need(')')?;
                if row.len() != names.len() || values.len() >= LIMIT {
                    return Err(DENY);
                }
                values.push(row);
                if !p.symbol(',') {
                    break;
                }
            }
        } else {
            if kind == Kind::Update {
                p.require_keyword("SET")?;
                let mut row = Vec::new();
                loop {
                    names.push(p.identifier()?);
                    if p.comparison()? != Comparison::Equal {
                        return Err(DENY);
                    }
                    row.push(p.change_value()?);
                    if !p.symbol(',') {
                        break;
                    }
                }
                values.push(row);
            }
            if p.keyword("WHERE") {
                let mut or = false;
                loop {
                    let column = p.identifier()?;
                    let (op, value) = if p.keyword("IS") {
                        let not = p.keyword("NOT");
                        p.require_keyword("NULL")?;
                        (
                            if not {
                                Comparison::NotEqual
                            } else {
                                Comparison::Equal
                            },
                            Value::Null,
                        )
                    } else {
                        let op = p.comparison()?;
                        let v = p.change_value()?;
                        if v == Value::Null {
                            return Err(DENY);
                        }
                        (op, v)
                    };
                    filters.push(Filter {
                        column,
                        op,
                        value,
                        or,
                    });
                    if filters.len() > 16 {
                        return Err(DENY);
                    }
                    or = p.keyword("OR");
                    if !or && !p.keyword("AND") {
                        break;
                    }
                }
            }
        }
        p.symbol(';');
        if p.tokens.next().is_some()
            || names.len() > 32
            || names.iter().collect::<BTreeSet<_>>().len() != names.len()
        {
            return Err(DENY);
        }
        Ok(Self {
            kind,
            schema,
            table,
            names,
            values,
            filters,
            input: None,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn server_join_grammar_is_single_target_and_dialect_specific() {
        use Engine::*;
        for e in [Postgres, Mysql, SqlServer] {
            for sql in [
                "INSERT INTO t SELECT * FROM x",
                "INSERT INTO t(a) SELECT x.a * 1.50 + COALESCE(y.b,0) FROM x LEFT OUTER JOIN y ON x.id=y.id",
                "INSERT INTO t(a) SELECT CASE WHEN x.id IS NULL THEN 0 ELSE x.a END FROM x RIGHT JOIN y ON x.id=y.id",
                "UPDATE t SET a=ROUND((a + 1) * 2.5, 2) WHERE a % 3 = 1",
                "DELETE FROM t WHERE ABS(a-1)>3",
                "INSERT INTO t (a,b) SELECT x.a, y.b AS name FROM x JOIN y ON x.id=y.id WHERE y.b IS NOT NULL",
                "INSERT INTO t (a,b) SELECT -2,NULL FROM x WHERE x.a=1",
            ] {
                assert!(Statement::parse(e, sql).unwrap().input.is_some());
                assert!(Statement::parse(Sqlite, sql).is_err());
            }
            for sql in [
                "INSERT INTO t(a) SELECT a FROM x; DELETE FROM x",
                "INSERT INTO t(a) SELECT f(a) FROM x",
                "UPDATE t SET a=COALESCE(a, pg_sleep(2))",
                "UPDATE t SET a=ROUND(a,999999)",
                "UPDATE t SET a=(SELECT a FROM s)",
                "UPDATE t SET a=1.2.3",
                "DELETE FROM t WHERE a/2=1; UPDATE t SET a=0",
                "INSERT INTO t SELECT * FROM x LEFT JOIN y WHERE y.a IS NULL",
                "INSERT INTO t(a) SELECT a FROM x FULL JOIN y ON x.id=y.id",
                "INSERT INTO t(a) SELECT a FROM x JOIN y x ON x.id=x.id",
                "INSERT INTO t(a) SELECT a,b FROM x",
                "INSERT INTO t(a) SELECT a FROM x WHERE a=1 OR b=1",
                "UPDATE a JOIN b ON a.id=b.id SET b.val=1",
                "UPDATE t SET a=1 FROM t JOIN x ON t.id=x.id OUTPUT inserted.id",
                "DELETE a,b FROM a JOIN b ON a.id=b.id",
                "DELETE a FROM b JOIN a ON b.id=a.id",
                "DELETE FROM t USING s WHERE s.id=1",
            ] {
                assert!(Statement::parse(e, sql).is_err(), "{sql}");
            }
        }
        for (e, sql) in [
            (
                Mysql,
                "UPDATE t a JOIN s b ON a.id=b.id SET a.val=b.val WHERE a.flag=0",
            ),
            (Mysql, "DELETE FROM a USING t a JOIN s ON a.id=s.id"),
            (
                SqlServer,
                "UPDATE a SET val=s.val FROM dbo.t AS a JOIN dbo.s AS s ON a.id=s.id",
            ),
            (SqlServer, "DELETE FROM a FROM t a JOIN s ON a.id=s.id"),
            (
                Postgres,
                "UPDATE t a SET val=b.val FROM s b WHERE a.id=b.id",
            ),
            (Postgres, "DELETE FROM t a USING s b WHERE a.id=b.id"),
        ] {
            assert_eq!(Statement::parse(e, sql).unwrap().table, "t");
            for other in [Postgres, Mysql, SqlServer, Sqlite] {
                if other != e {
                    assert!(Statement::parse(other, sql).is_err(), "{sql}");
                }
            }
        }
    }
    #[test]
    fn outer_joins_keep_the_named_destination() {
        use Engine::*;
        use sourced::Join;
        for (engine, sql, expected) in [
            (
                Mysql,
                "UPDATE s LEFT JOIN items i ON i.id=s.id SET i.qty=s.qty+1",
                Join::Right,
            ),
            (
                SqlServer,
                "UPDATE i SET qty=s.qty+1 FROM s RIGHT JOIN items i ON i.id=s.id",
                Join::Left,
            ),
            (
                Mysql,
                "DELETE i FROM s RIGHT JOIN items i ON i.id=s.id WHERE s.id IS NULL",
                Join::Left,
            ),
            (
                SqlServer,
                "DELETE i FROM s LEFT JOIN items i ON i.id=s.id",
                Join::Right,
            ),
        ] {
            let plan = Statement::parse(engine, sql).unwrap();
            assert_eq!(plan.table, "items");
            let input = plan.input.unwrap();
            assert_eq!(input.target.as_deref(), Some("i"));
            assert_eq!(input.sources[0].table, "s");
            assert!(input.sources[0].join == expected);
        }
    }
    #[test]
    fn exact_literal_changes_only() {
        for e in [
            Engine::Postgres,
            Engine::Mysql,
            Engine::SqlServer,
            Engine::Sqlite,
        ] {
            for s in [
                "-- selected\nINSERT INTO t (id,n) VALUES (1,'A''s;'),(2,NULL);",
                "UPDATE t SET n = 'Next', qty=-2 WHERE id=5 OR n IS NOT NULL",
                "DELETE FROM t WHERE id > 1 AND id < 3",
                "DELETE FROM t",
            ] {
                assert!(candidate(s) && Statement::parse(e, s).is_ok(), "{s}");
            }
            for s in [
                "INSERT INTO t(id) SELECT id FROM x UNION SELECT id FROM y",
                "UPDATE t SET n = n+",
                "UPDATE t SET n=1,n=2",
                "DELETE FROM t WHERE id=1; DELETE FROM t",
                "DELETE FROM t WHERE id=NULL",
                "UPDATE t SET n=1 RETURNING id",
                "DELETE FROM t USING x",
                "DELETE FROM d.s.t",
                "UPDATE t SET a=1 WHERE x=2 OR 1=1",
                "INSERT INTO t(id) VALUES (1,2)",
                "DELETE FROM t /*! WHERE x */",
                "UPDATE t SET n=now()",
                "UPDATE t SET n=1 WHERE",
            ] {
                assert!(Statement::parse(e, s).is_err(), "{s}");
            }
        }
    }
}
