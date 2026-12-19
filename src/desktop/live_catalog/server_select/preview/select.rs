//! Closed SELECT grammar. Physical sources are collected separately so every
//! adapter checks them, even inside a scalar, predicate or unused definition.
use super::*;
mod render;

/// Structural identities within one validated statement. A SELECT that starts
/// a UNION has both a single-member output and a combined output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum Stage {
    Query(usize),
    Member(usize),
    Join(usize),
}

mod window;
pub(in crate::desktop) use window::Window;

const MAX_BLOCKS: usize = 16;
const MAX_DEPTH: usize = 12;
const MAX_TABLES: usize = 8;
const MAX_INPUTS: usize = 32;

#[derive(Debug)]
pub(in crate::desktop) struct Statement {
    pub definitions: Vec<Definition>,
    pub root: Block,
    pub blocks: usize,
    dialect: Engine,
    pub nested: bool,
    pub advanced: bool,
    params: Vec<Literal>,
    // Anonymous placeholders follow emitted order after lifting nested WITH.
    bind_order: Vec<usize>,
}

#[derive(Debug)]
pub(in crate::desktop) struct Definition {
    pub id: usize,
    pub name: String,
    pub rename: Vec<String>,
    pub query: Block,
    pub recursive: bool,
}

#[derive(Clone, Debug)]
pub(in crate::desktop) struct Block {
    pub id: usize,
    pub span: std::ops::Range<usize>,
    pub arms: Vec<(bool, Block)>,
    pub distinct: bool,
    pub limit: Option<usize>,
    pub items: Vec<(Expr, Option<String>)>,
    pub inputs: Vec<Input>,
    pub filter: Option<Conditions>,
    pub group: Vec<Field>,
    pub having: Option<Conditions>,
    pub order: Vec<(Expr, bool)>,
}

#[derive(Clone, Debug)]
pub(in crate::desktop) struct Input {
    pub name: String,
    pub id: usize,
    pub source: Relation,
    pub join: &'static str,
    pub on: Option<Conditions>,
    pub using: Vec<String>,
}

#[derive(Clone, Debug)]
pub(in crate::desktop) enum Relation {
    Base(usize),
    Cte(usize),
    Derived(Box<Block>),
}

#[derive(Clone, Debug)]
pub(in crate::desktop) enum Expr {
    Field(Field),
    Param(usize),
    Null,
    Ordinal(usize),
    Scalar(Box<Block>),
    Aggregate(&'static str, bool, Box<Expr>),
    Math(Box<Expr>, &'static str, Box<Expr>),
    Coalesce(Vec<Expr>),
    Window(Box<Window>),
}

pub(in crate::desktop) type Conditions = Vec<(&'static str, PredicateTerm)>;
#[derive(Clone, Debug)]
pub(in crate::desktop) enum PredicateTerm {
    Group(Conditions),
    Exists(bool, Box<Block>),
    In(bool, Expr, Box<Block>),
    List(bool, Expr, Vec<Expr>),
    Compare(Expr, Comparison, Expr),
    Null(Expr, bool),
    Like(Expr, bool, Expr),
    Between(Expr, bool, Expr, Expr),
}

#[derive(Default)]
struct State {
    sources: Vec<Source>,
    names: Vec<(String, usize)>,
    definitions: Vec<Definition>,
    uses: Vec<usize>,
    param_owners: Vec<Option<usize>>,
    owner: Option<usize>,
    offsets: Vec<usize>,
    nested: bool,
    advanced: bool,
    params: Vec<Literal>,
    blocks: usize,
    inputs: usize,
}

fn depth(n: usize) -> Checked<()> {
    if n > MAX_DEPTH {
        Err(ReadIssue::TooLarge)
    } else {
        Ok(())
    }
}

impl Parser<'_> {
    fn at_word(&mut self, word: &str) -> bool {
        matches!(self.tokens.peek(), Some(Token::Word(w)) if w.eq_ignore_ascii_case(word))
    }
    fn expect_symbol(&mut self, c: char) -> Checked<()> {
        self.symbol(c).then_some(()).ok_or(DENY)
    }
    fn cte_eq(&self, a: &str, b: &str) -> bool {
        a == b || self.engine != Engine::Postgres && a.eq_ignore_ascii_case(b)
    }
    fn join_kind(&mut self) -> Checked<Option<&'static str>> {
        let kind = if self.keyword("LEFT") {
            self.keyword("OUTER");
            " LEFT JOIN "
        } else if self.keyword("RIGHT") {
            self.keyword("OUTER");
            " RIGHT JOIN "
        } else if self.engine != Engine::Mysql && self.keyword("FULL") {
            self.keyword("OUTER");
            " FULL JOIN "
        } else if self.keyword("CROSS") {
            " CROSS JOIN "
        } else if self.keyword("INNER") {
            " INNER JOIN "
        } else if self.keyword("JOIN") {
            return Ok(Some(" INNER JOIN "));
        } else {
            return Ok(None);
        };
        self.require_keyword("JOIN")?;
        Ok(Some(kind))
    }
}

pub(super) fn parse(
    p: &mut Parser<'_>,
    mut offsets: Vec<usize>,
    end: usize,
) -> Checked<(Statement, Vec<Source>)> {
    offsets.push(end);
    let mut state = State {
        offsets,
        ..Default::default()
    };
    if p.engine == Engine::SqlServer && p.symbol(';') && !p.at_word("WITH") {
        return Err(DENY);
    }
    let root = state.block(p, 0)?;
    let mut bind_order = vec![];
    for owner in state.definitions.iter().map(|d| Some(d.id)).chain([None]) {
        bind_order.extend(
            state
                .param_owners
                .iter()
                .enumerate()
                .filter_map(|(i, &id)| (id == owner).then_some(i)),
        );
    }
    Ok((
        Statement {
            definitions: state.definitions,
            blocks: state.blocks,
            dialect: p.engine,
            root,
            nested: state.nested,
            advanced: state.advanced,
            params: state.params,
            bind_order,
        },
        state.sources,
    ))
}

impl State {
    fn offset(&self, p: &Parser<'_>) -> usize {
        self.offsets[self.offsets.len() - 1 - p.tokens.len()]
    }

    // Resolve scoped names before lifting definitions into dependency order.
    fn definitions(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<()> {
        let recursive = p.engine != Engine::SqlServer && p.keyword("RECURSIVE");
        let start = self.names.len();
        let first_source = self.sources.len();
        self.nested |= level != 0;
        self.advanced |= self.nested || recursive;
        loop {
            let name = p.identifier()?;
            if self.names[start..].iter().any(|(n, _)| p.cte_eq(&name, n))
                || self.sources[first_source..]
                    .iter()
                    .any(|s| s.schema.is_none() && p.cte_eq(&name, &s.name))
            {
                return Err(DENY);
            }
            let mut rename = vec![];
            if p.symbol('(') {
                loop {
                    let label = p.identifier()?;
                    if rename.iter().any(|n: &String| p.cte_eq(n, &label)) {
                        return Err(DENY);
                    }
                    rename.push(label);
                    if !p.symbol(',') {
                        break;
                    }
                }
                p.expect_symbol(')')?;
            }
            p.require_keyword("AS")?;
            p.expect_symbol('(')?;
            let id = self.uses.len();
            if id >= MAX_BLOCKS {
                return Err(ReadIssue::TooLarge);
            }
            self.uses.push(0);
            self.names.push((name.clone(), id));
            let parent = self.owner.replace(id);
            let query = self.block(p, level + 1)?;
            self.owner = parent;
            p.expect_symbol(')')?;
            let cycle = self.uses[id] > 0;
            if cycle {
                // Only one direct self reference in the second UNION member.
                let [(all, step)] = query.arms.as_slice() else {
                    return Err(DENY);
                };
                if self.uses[id] != 1
                    || (!recursive && !matches!(p.engine, Engine::SqlServer | Engine::Sqlite))
                    || (p.engine == Engine::SqlServer && !all)
                    || !step
                        .inputs
                        .iter()
                        .any(|i| matches!(i.source, Relation::Cte(k) if k == id))
                    || (*all && step.inputs.len() == 1 && step.filter.is_none())
                    || query.limit.is_some()
                    || step.limit.is_some()
                    || !query.order.is_empty()
                    || step.distinct
                    || !step.group.is_empty()
                    || step.having.is_some()
                {
                    return Err(DENY);
                }
            }
            self.definitions.push(Definition {
                id,
                name,
                rename,
                query,
                recursive: cycle,
            });
            if !p.symbol(',') {
                break;
            }
        }
        Ok(())
    }

    fn block(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<Block> {
        depth(level)?;
        let visible = self.names.len();
        if p.keyword("WITH") {
            self.definitions(p, level)?;
        }
        let mut first = self.member(p, level)?;
        while p.keyword("UNION") {
            self.advanced = true;
            let all = p.keyword("ALL");
            if !all && p.engine != Engine::SqlServer {
                p.keyword("DISTINCT");
            }
            let next = self.member(p, level)?;
            first.arms.push((all, next));
        }
        self.tail(p, level, &mut first)?;
        let end = self.offset(p);
        if let Some((_, last)) = first.arms.last_mut() {
            last.span.end = end;
        } else {
            first.span.end = end;
        }
        self.names.truncate(visible);
        Ok(first)
    }

    fn member(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<Block> {
        let id = self.blocks;
        self.blocks += 1;
        if self.blocks > MAX_BLOCKS {
            return Err(ReadIssue::TooLarge);
        }
        let start = self.offset(p);
        p.require_keyword("SELECT")?;
        let distinct = p.keyword("DISTINCT");
        let limit = if p.engine == Engine::SqlServer && p.keyword("TOP") {
            Some(p.bounded_rows()?)
        } else {
            None
        };
        let mut items = vec![];
        loop {
            let expr = self.expr(p, level)?;
            let alias = if matches!(&expr, Expr::Field(f) if f.name.is_none()) {
                None
            } else {
                p.preview_alias()?
            };
            items.push((expr, alias));
            if items.len() > MAX_COLUMNS {
                return Err(ReadIssue::TooLarge);
            }
            if !p.symbol(',') {
                break;
            }
        }
        let mut inputs = vec![];
        if p.keyword("FROM") {
            inputs.push(self.input(p, level, "")?);
            while let Some(join) = p.join_kind()? {
                inputs.push(self.input(p, level, join)?);
            }
        }
        let filter = p
            .keyword("WHERE")
            .then(|| self.conditions(p, level))
            .transpose()?;
        let mut group = vec![];
        if p.keyword("GROUP") {
            p.require_keyword("BY")?;
            loop {
                group.push(p.field_ref(false)?);
                if !p.symbol(',') {
                    break;
                }
            }
        }
        let having = p
            .keyword("HAVING")
            .then(|| self.conditions(p, level))
            .transpose()?;
        let mut block = Block {
            id,
            span: start..self.offset(p),
            distinct,
            limit,
            items,
            inputs,
            filter,
            group,
            having,
            order: vec![],
            arms: vec![],
        };
        self.windows(p, &mut block)?;
        block.span.end = self.offset(p);
        Ok(block)
    }

    fn tail(&mut self, p: &mut Parser<'_>, level: usize, block: &mut Block) -> Checked<()> {
        let mut order = vec![];
        if p.keyword("ORDER") {
            p.require_keyword("BY")?;
            loop {
                // Hidden sort keys move to the SELECT list. Reject new
                // parameters here to preserve anonymous placeholder order.
                let count = self.params.len();
                let expr = if matches!(p.tokens.peek(), Some(Token::Word(w)) if w.as_bytes()[0].is_ascii_digit())
                {
                    Expr::Ordinal(p.row_limit()?.checked_sub(1).ok_or(DENY)?)
                } else {
                    self.expr(p, level)?
                };
                if self.params.len() != count
                    || !matches!(
                        expr,
                        Expr::Field(_) | Expr::Aggregate(..) | Expr::Ordinal(_)
                    )
                {
                    return Err(DENY);
                }
                let desc = p.keyword("DESC");
                if !desc {
                    p.keyword("ASC");
                }
                order.push((expr, desc));
                if !p.symbol(',') {
                    break;
                }
            }
        }
        if p.engine != Engine::SqlServer && p.keyword("LIMIT") {
            block.limit = Some(p.row_limit()?);
        }
        block.order = order;
        Ok(())
    }

    fn input(&mut self, p: &mut Parser<'_>, level: usize, join: &'static str) -> Checked<Input> {
        let id = self.inputs;
        self.inputs += 1;
        if self.inputs > MAX_INPUTS {
            return Err(ReadIssue::TooLarge);
        }
        let (name, source) = if p.symbol('(') {
            let block = self.block(p, level + 1)?;
            p.expect_symbol(')')?;
            (
                p.preview_alias()?.ok_or(DENY)?,
                Relation::Derived(Box::new(block)),
            )
        } else {
            let src = p.source()?;
            let name = src.alias.as_ref().unwrap_or(&src.name).clone();
            let cte =
                self.names.iter().rev().find_map(|(n, i)| {
                    (src.schema.is_none() && p.cte_eq(n, &src.name)).then_some(*i)
                });
            let source = if let Some(i) = cte {
                self.uses[i] += 1;
                Relation::Cte(i)
            } else {
                if self.sources.len() >= MAX_TABLES {
                    return Err(ReadIssue::TooLarge);
                }
                let i = self.sources.len();
                self.sources.push(src);
                Relation::Base(i)
            };
            (name, source)
        };
        let mut using = Vec::new();
        let on = if join.is_empty() || join == " CROSS JOIN " {
            None
        } else if p.engine != Engine::SqlServer
            && matches!(join, " INNER JOIN " | " LEFT JOIN ")
            && p.keyword("USING")
        {
            p.expect_symbol('(')?;
            loop {
                let name = p.identifier()?;
                if using.iter().any(|n: &String| p.cte_eq(n, &name)) {
                    return Err(ReadIssue::InvalidQuery);
                }
                using.push(name);
                if !p.symbol(',') {
                    break;
                }
            }
            p.expect_symbol(')')?;
            None
        } else {
            p.require_keyword("ON")?;
            Some(self.conditions(p, level)?)
        };
        Ok(Input {
            name,
            id,
            source,
            join,
            on,
            using,
        })
    }

    fn expr(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<Expr> {
        depth(level)?;
        let mut expr = self.product(p, level)?;
        for _ in 0..12 {
            let op = if p.symbol('+') {
                "+"
            } else if p.symbol('-') {
                "-"
            } else {
                break;
            };
            expr = Expr::Math(Box::new(expr), op, Box::new(self.product(p, level)?));
        }
        Ok(expr)
    }

    fn product(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<Expr> {
        let mut expr = self.atom(p, level)?;
        for _ in 0..12 {
            if !p.symbol('*') {
                break;
            }
            expr = Expr::Math(Box::new(expr), "*", Box::new(self.atom(p, level)?));
        }
        Ok(expr)
    }

    fn atom(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<Expr> {
        if p.symbol('(') {
            let expr = if p.at_word("SELECT") || p.at_word("WITH") {
                Expr::Scalar(Box::new(self.block(p, level + 1)?))
            } else {
                self.expr(p, level + 1)?
            };
            p.expect_symbol(')')?;
            return Ok(expr);
        }
        if p.keyword("NULL") {
            return Ok(Expr::Null);
        }
        if matches!(p.tokens.peek(), Some(Token::Text(_) | Token::Symbol('-')))
            || matches!(p.tokens.peek(), Some(Token::Word(w)) if w.as_bytes()[0].is_ascii_digit())
        {
            let index = self.params.len();
            if index >= 128 {
                return Err(ReadIssue::TooLarge);
            }
            self.params.push(p.literal()?);
            self.param_owners.push(self.owner);
            return Ok(Expr::Param(index));
        }
        if let Some(window) = self.window_function(p, level)? {
            return Ok(window);
        }
        let function = ["COUNT", "SUM", "AVG", "MIN", "MAX", "COALESCE"]
            .into_iter()
            .find(|name| p.at_word(name));
        if let Some(name) = function {
            let mut rest = p.tokens.clone();
            if matches!(rest.nth(1), Some(Token::Symbol('('))) {
                p.tokens.next();
                p.expect_symbol('(')?;
                if name == "COALESCE" {
                    let mut args = vec![self.expr(p, level + 1)?];
                    while p.symbol(',') {
                        args.push(self.expr(p, level + 1)?);
                    }
                    p.expect_symbol(')')?;
                    if args.len() < 2 {
                        return Err(DENY);
                    }
                    return Ok(Expr::Coalesce(args));
                }
                let distinct = p.keyword("DISTINCT");
                let arg = self.expr(p, level + 1)?;
                p.expect_symbol(')')?;
                if p.keyword("OVER") {
                    if distinct {
                        return Err(DENY);
                    }
                    return self.over(p, name, vec![arg], None);
                }
                return Ok(Expr::Aggregate(name, distinct, Box::new(arg)));
            }
        }
        Ok(Expr::Field(p.field_ref(true)?))
    }

    fn conditions(&mut self, p: &mut Parser<'_>, level: usize) -> Checked<Conditions> {
        depth(level)?;
        let mut terms = vec![];
        let mut join = "";
        loop {
            let term = if p.at_word("EXISTS") || p.at_word("NOT") {
                let neg = p.keyword("NOT");
                p.require_keyword("EXISTS")?;
                p.expect_symbol('(')?;
                let q = self.block(p, level + 1)?;
                p.expect_symbol(')')?;
                PredicateTerm::Exists(neg, Box::new(q))
            } else if matches!(p.tokens.peek(), Some(Token::Symbol('(')))
                && !matches!(p.tokens.clone().nth(1), Some(Token::Word(w)) if w.eq_ignore_ascii_case("SELECT") || w.eq_ignore_ascii_case("WITH"))
            {
                p.tokens.next();
                let group = self.conditions(p, level + 1)?;
                p.expect_symbol(')')?;
                PredicateTerm::Group(group)
            } else {
                let left = self.expr(p, level)?;
                if p.keyword("IS") {
                    let neg = p.keyword("NOT");
                    p.require_keyword("NULL")?;
                    PredicateTerm::Null(left, neg)
                } else {
                    let neg = p.keyword("NOT");
                    if p.keyword("IN") {
                        p.expect_symbol('(')?;
                        let term = if p.at_word("SELECT") || p.at_word("WITH") {
                            PredicateTerm::In(neg, left, Box::new(self.block(p, level + 1)?))
                        } else {
                            let mut values = Vec::new();
                            loop {
                                let value = self.expr(p, level + 1)?;
                                if !matches!(value, Expr::Param(_)) {
                                    return Err(DENY);
                                }
                                values.push(value);
                                if !p.symbol(',') {
                                    break;
                                }
                            }
                            PredicateTerm::List(neg, left, values)
                        };
                        p.expect_symbol(')')?;
                        term
                    } else if p.keyword("LIKE") {
                        PredicateTerm::Like(left, neg, self.expr(p, level)?)
                    } else if p.keyword("BETWEEN") {
                        let low = self.expr(p, level)?;
                        p.require_keyword("AND")?;
                        PredicateTerm::Between(left, neg, low, self.expr(p, level)?)
                    } else if !neg {
                        PredicateTerm::Compare(left, p.operator()?, self.expr(p, level)?)
                    } else {
                        return Err(DENY);
                    }
                }
            };
            terms.push((join, term));
            if terms.len() > 32 {
                return Err(ReadIssue::TooLarge);
            }
            join = if p.keyword("AND") {
                " AND "
            } else if p.keyword("OR") {
                " OR "
            } else {
                break;
            };
        }
        Ok(terms)
    }
}
