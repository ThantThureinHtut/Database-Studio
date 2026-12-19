//! Normalize the three dialects to one destination and a connected join tree.
//! Only identifiers, typed literals and comparison operators leave this parser.
use super::{BTreeSet, Comparison, DENY, Engine, Kind, Parser, Result, Statement, Token, Value};

mod expression;
pub(in crate::desktop) use expression::{Expr, Function, Op};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::desktop) enum Join {
    First,
    Inner,
    Left,
    Right,
}
impl Join {
    pub fn outer(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

pub(in crate::desktop) struct Relation {
    pub join: Join,
    pub schema: Option<String>,
    pub table: String,
    pub alias: String,
}

pub(in crate::desktop) struct FieldRef {
    pub owner: Option<String>,
    pub name: String,
}

pub(in crate::desktop) struct Test {
    pub lhs: Expr,
    pub on_sources: Option<usize>,
    pub op: Comparison,
    pub rhs: Expr,
}

pub(in crate::desktop) struct Input {
    pub target: Option<String>,
    pub sources: Vec<Relation>,
    pub tests: Vec<Test>,
    pub values: Vec<Expr>,
    pub wildcard: Option<Wildcard>,
    pub filtered: bool,
}
pub(in crate::desktop) enum Wildcard {
    All,
    Relation(String),
}

impl Parser<'_> {
    fn reference(&mut self) -> Result<FieldRef> {
        let first = self.identifier()?;
        if self.symbol('.') {
            Ok(FieldRef {
                owner: Some(first),
                name: self.identifier()?,
            })
        } else {
            Ok(FieldRef {
                owner: None,
                name: first,
            })
        }
    }

    fn relation(&mut self, alias: bool) -> Result<Relation> {
        let FieldRef {
            owner: schema,
            name: table,
        } = self.reference()?;
        let has_alias = alias
            && (self.keyword("AS")
                || match self.tokens.peek() {
                    Some(Token::Identifier(_)) => true,
                    Some(Token::Word(word)) => ![
                        "ON",
                        "JOIN",
                        "INNER",
                        "FULL",
                        "OUTER",
                        "LEFT",
                        "RIGHT",
                        "CROSS",
                        "NATURAL",
                        "FROM",
                        "USING",
                        "WHERE",
                        "SET",
                        "ORDER",
                        "LIMIT",
                        "RETURNING",
                        "OUTPUT",
                        "GROUP",
                        "FOR",
                        "UNION",
                        "WITH",
                        "HAVING",
                    ]
                    .iter()
                    .any(|w| word.eq_ignore_ascii_case(w)),
                    _ => false,
                });
        let alias = if has_alias {
            self.identifier()?
        } else {
            table.clone()
        };
        Ok(Relation {
            join: Join::First,
            schema,
            table,
            alias,
        })
    }

    fn conditions(&mut self, input: &mut Input) -> Result<()> {
        loop {
            if input.tests.len() >= 16 {
                return Err(DENY);
            }
            let mut test = self.test(0)?;
            test.on_sources = (!input.filtered).then_some(input.sources.len());
            input.tests.push(test);
            if !self.keyword("AND") {
                break;
            }
        }
        Ok(())
    }

    fn joins(&mut self, input: &mut Input) -> Result<()> {
        loop {
            let join = if self.keyword("LEFT") {
                Join::Left
            } else if self.keyword("RIGHT") {
                Join::Right
            } else if self.keyword("INNER")
                || matches!(self.tokens.peek(), Some(Token::Word(w)) if w.eq_ignore_ascii_case("JOIN"))
            {
                Join::Inner
            } else {
                break;
            };
            if join.outer() {
                self.keyword("OUTER");
            }
            self.require_keyword("JOIN")?;
            if input.sources.len() >= 4 {
                return Err(DENY);
            }
            let mut s = self.relation(true)?;
            s.join = join;
            input.sources.push(s);
            self.require_keyword("ON")?;
            self.conditions(input)?;
        }
        Ok(())
    }

    fn assignments(&mut self, input: &mut Input) -> Result<Vec<FieldRef>> {
        self.require_keyword("SET")?;
        let mut names = vec![];
        loop {
            names.push(self.reference()?);
            if self.comparison()? != Comparison::Equal {
                return Err(DENY);
            }
            input.values.push(self.expression()?);
            if !self.symbol(',') {
                break;
            }
        }
        Ok(names)
    }

    fn projection(&mut self, input: &mut Input) -> Result<()> {
        self.require_keyword("SELECT")?;
        if self.symbol('*') {
            input.wildcard = Some(Wildcard::All);
        } else if matches!(self.tokens.clone().nth(1), Some(Token::Symbol('.')))
            && matches!(self.tokens.clone().nth(2), Some(Token::Symbol('*')))
        {
            input.wildcard = Some(Wildcard::Relation(self.identifier()?));
            self.need('.')?;
            self.need('*')?;
        } else {
            loop {
                input.values.push(self.expression()?);
                if self.keyword("AS") {
                    self.identifier()?;
                }
                if !self.symbol(',') {
                    break;
                }
            }
        }
        self.require_keyword("FROM")?;
        input.sources.push(self.relation(true)?);
        self.joins(input)
    }

    // In DELETE t FROM ... and T-SQL UPDATE t SET ... FROM ... the
    // leading identifier is a reference to the first joined relation.
    fn joined_target(&mut self, head: Relation, input: &mut Input) -> Result<Relation> {
        let mut t = self.relation(true)?;
        self.joins(input)?;
        if head.schema.is_none() {
            input.orient_target(&mut t, &head.table);
        }
        if head.table != t.alias
            || head.schema.is_some() && (head.schema != t.schema || t.table != t.alias)
        {
            return Err(DENY);
        }
        Ok(t)
    }
}

impl Input {
    pub fn outer(&self) -> bool {
        self.sources.iter().any(|s| s.join.outer())
    }
    // Reverse the outer join when the named destination is the second table.
    // Swap the first pair only. Later joins keep their original scope.
    fn orient_target(&mut self, t: &mut Relation, alias: &str) {
        if let Some(s) = self.sources.first_mut()
            && s.join.outer()
            && s.alias == alias
            && t.alias != alias
        {
            std::mem::swap(t, s);
            s.join = if t.join == Join::Right {
                Join::Left
            } else {
                Join::Right
            };
            t.join = Join::First;
        }
    }
}

pub(super) fn parse(mut p: Parser<'_>) -> Result<Statement> {
    let mut input = Input {
        target: None,
        sources: vec![],
        tests: vec![],
        values: vec![],
        wildcard: None,
        filtered: false,
    };
    let mut names = vec![];
    let (kind, target) = if p.keyword("INSERT") {
        p.require_keyword("INTO")?;
        let t = p.relation(false)?;
        if p.symbol('(') {
            names = p.fields()?;
            if names.is_empty() {
                return Err(DENY);
            }
            p.need(')')?;
        }
        p.projection(&mut input)?;
        if input.wildcard.is_none() && !names.is_empty() && input.values.len() != names.len() {
            return Err(DENY);
        }
        (Kind::Insert, t)
    } else if p.keyword("UPDATE") {
        let mut t = p.relation(p.engine != Engine::SqlServer)?;
        if p.engine == Engine::Mysql {
            p.joins(&mut input)?;
        }
        let assigned = p.assignments(&mut input)?;
        let engine = p.engine;
        match engine {
            Engine::Postgres if p.keyword("FROM") => {
                input.sources.push(p.relation(true)?);
                p.joins(&mut input)?;
            }
            Engine::SqlServer if p.keyword("FROM") => {
                t = p.joined_target(t, &mut input)?;
            }
            Engine::Mysql => {
                if let Some(alias) = assigned[0].owner.as_deref()
                    && assigned
                        .iter()
                        .all(|field| field.owner.as_deref() == Some(alias))
                {
                    input.orient_target(&mut t, alias);
                }
            }
            Engine::Postgres | Engine::SqlServer => {}
            _ => return Err(DENY),
        }
        for field in assigned {
            if field
                .owner
                .is_some_and(|o| o != t.alias || p.engine == Engine::Postgres)
            {
                return Err(DENY);
            }
            names.push(field.name);
        }
        (Kind::Update, t)
    } else {
        p.require_keyword("DELETE")?;
        let from = p.keyword("FROM");
        let t = match p.engine {
            Engine::Postgres if from => {
                let t = p.relation(true)?;
                if p.keyword("USING") {
                    input.sources.push(p.relation(true)?);
                    p.joins(&mut input)?;
                }
                t
            }
            Engine::SqlServer | Engine::Mysql => {
                let head = p.relation(false)?;
                if p.keyword(if from && p.engine == Engine::Mysql {
                    "USING"
                } else {
                    "FROM"
                }) {
                    p.joined_target(head, &mut input)?
                } else if from {
                    head
                } else {
                    return Err(DENY);
                }
            }
            _ => return Err(DENY),
        };
        (Kind::Delete, t)
    };
    if kind != Kind::Insert {
        input.target = Some(target.alias);
    }
    input.filtered = p.keyword("WHERE");
    if input.filtered {
        p.conditions(&mut input)?;
    }
    p.symbol(';');
    let mut aliases = BTreeSet::new();
    if p.tokens.next().is_some()
        || input.sources.is_empty()
            && !input.values.iter().any(Expr::calculated)
            && !input
                .tests
                .iter()
                .any(|t| t.lhs.calculated() || t.rhs.calculated())
        || input.values.len() > 32
        || names.len() > 32
        || names.iter().collect::<BTreeSet<_>>().len() != names.len()
        || input
            .target
            .iter()
            .chain(input.sources.iter().map(|s| &s.alias))
            .any(|a| !aliases.insert(a.to_lowercase()))
        || kind != Kind::Insert
            && !input.sources.is_empty()
            && !input.tests.iter().any(|t| {
                matches!(t.lhs, Expr::Field(_))
                    && matches!(t.rhs, Expr::Field(_))
                    && t.op == Comparison::Equal
            })
    {
        return Err(DENY);
    }
    Ok(Statement {
        kind,
        schema: target.schema,
        table: target.table,
        names,
        values: vec![],
        filters: vec![],
        input: Some(input),
    })
}
