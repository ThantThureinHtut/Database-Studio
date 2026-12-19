//! Closed, bounded scalar grammar. No function name or operator comes from SQL text.
use super::{Comparison, DENY, Engine, FieldRef, Parser, Result, Test, Token, Value};

pub(in crate::desktop) enum Expr {
    Field(FieldRef),
    Constant(Value),
    Binary(Box<Expr>, Op, Box<Expr>),
    Call(Function, Vec<Expr>),
    Case(Box<Test>, Box<Expr>, Box<Expr>),
}
impl Expr {
    pub(super) fn calculated(&self) -> bool {
        !matches!(
            self,
            Self::Field(_) | Self::Constant(Value::Int(_) | Value::Null | Value::Text(_))
        )
    }
}
#[derive(Clone, Copy)]
pub(in crate::desktop) enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Concat,
}
#[derive(Clone, Copy)]
pub(in crate::desktop) enum Function {
    Coalesce,
    NullIf,
    Abs,
    Round,
    Upper,
    Lower,
    Concat,
}

impl Parser<'_> {
    pub(super) fn expression(&mut self) -> Result<Expr> {
        self.formula(0, 0)
    }
    pub(super) fn test(&mut self, depth: usize) -> Result<Test> {
        let lhs = self.formula(depth, 0)?;
        if matches!(lhs, Expr::Constant(_)) {
            return Err(DENY);
        }
        let (op, rhs) = if self.keyword("IS") {
            let neg = self.keyword("NOT");
            self.require_keyword("NULL")?;
            (
                if neg {
                    Comparison::NotEqual
                } else {
                    Comparison::Equal
                },
                Expr::Constant(Value::Null),
            )
        } else {
            let op = self.comparison()?;
            let rhs = self.formula(depth, 0)?;
            if matches!(rhs, Expr::Constant(Value::Null)) {
                return Err(DENY);
            }
            (op, rhs)
        };
        Ok(Test {
            lhs,
            op,
            rhs,
            on_sources: None,
        })
    }
    fn formula(&mut self, depth: usize, min: u8) -> Result<Expr> {
        if depth >= 12 {
            return Err(DENY);
        }
        let mut left = self.atom(depth + 1)?;
        let mut count = 0;
        loop {
            let (op, prec) = match self.tokens.peek() {
                Some(Token::Symbol('+')) => (Op::Add, 2),
                Some(Token::Symbol('-')) => (Op::Sub, 2),
                Some(Token::Symbol('*')) => (Op::Mul, 3),
                Some(Token::Symbol('/')) => (Op::Div, 3),
                Some(Token::Symbol('%')) => (Op::Mod, 3),
                Some(Token::Symbol('|')) if self.engine == Engine::Postgres => (Op::Concat, 1),
                _ => break,
            };
            if prec < min {
                break;
            }
            count += 1;
            if count > 16 {
                return Err(DENY);
            }
            self.tokens.next();
            if matches!(op, Op::Concat) {
                self.need('|')?;
            }
            let right = self.formula(depth + 1, prec + 1)?;
            left = Expr::Binary(Box::new(left), op, Box::new(right));
        }
        Ok(left)
    }
    fn atom(&mut self, depth: usize) -> Result<Expr> {
        if self.symbol('(') {
            let v = self.formula(depth, 0)?;
            self.need(')')?;
            return Ok(v);
        }
        if self.keyword("CASE") {
            self.require_keyword("WHEN")?;
            let test = self.test(depth)?;
            self.require_keyword("THEN")?;
            let yes = self.formula(depth, 0)?;
            let no = if self.keyword("ELSE") {
                self.formula(depth, 0)?
            } else {
                Expr::Constant(Value::Null)
            };
            self.require_keyword("END")?;
            return Ok(Expr::Case(Box::new(test), Box::new(yes), Box::new(no)));
        }
        if self.symbol('-') {
            if !matches!(self.tokens.peek(),Some(Token::Word(w)) if w.as_bytes()[0].is_ascii_digit())
            {
                return Ok(Expr::Binary(
                    Box::new(Expr::Constant(Value::Int(-1))),
                    Op::Mul,
                    Box::new(self.formula(depth, 4)?),
                ));
            }
            return self.number(true);
        }
        if matches!(self.tokens.peek(),Some(Token::Word(w)) if w.as_bytes()[0].is_ascii_digit()) {
            return self.number(false);
        }
        if matches!(self.tokens.peek(), Some(Token::Text(_)))
            || matches!(self.tokens.peek(),Some(Token::Word(w)) if w.eq_ignore_ascii_case("NULL"))
            || self.engine == Engine::SqlServer
                && matches!(self.tokens.peek(),Some(Token::Word(w)) if w.eq_ignore_ascii_case("N"))
                && matches!(self.tokens.clone().nth(1), Some(Token::Text(_)))
        {
            return Ok(Expr::Constant(self.change_value()?));
        }
        if !matches!(self.tokens.clone().nth(1), Some(Token::Symbol('('))) {
            return Ok(Expr::Field(self.reference()?));
        }
        let Some(Token::Word(word)) = self.tokens.next() else {
            return Err(DENY);
        };
        use Function::*;
        let (fun, min, max) = match word.to_ascii_uppercase().as_str() {
            "COALESCE" => (Coalesce, 2, 8),
            "NULLIF" => (NullIf, 2, 2),
            "ABS" => (Abs, 1, 1),
            "ROUND" => (
                Round,
                if self.engine == Engine::SqlServer {
                    2
                } else {
                    1
                },
                2,
            ),
            "UPPER" => (Upper, 1, 1),
            "LOWER" => (Lower, 1, 1),
            "CONCAT" => (Concat, 2, 8),
            _ => return Err(DENY),
        };
        self.need('(')?;
        let mut args = vec![];
        loop {
            if args.len() >= max {
                return Err(DENY);
            }
            args.push(self.formula(depth, 0)?);
            if !self.symbol(',') {
                break;
            }
        }
        self.need(')')?;
        if args.len() < min
            || matches!(fun, Round)
                && args.len() == 2
                && !matches!(args[1], Expr::Constant(Value::Int(-38..=38)))
        {
            return Err(DENY);
        }
        Ok(Expr::Call(fun, args))
    }
    fn number(&mut self, negative: bool) -> Result<Expr> {
        let Some(Token::Word(whole)) = self.tokens.next() else {
            return Err(DENY);
        };
        if !whole.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DENY);
        }
        let sign = if negative { "-" } else { "" };
        let value = if self.symbol('.') {
            let Some(Token::Word(fraction)) = self.tokens.next() else {
                return Err(DENY);
            };
            if !fraction.bytes().all(|b| b.is_ascii_digit())
                || fraction.len() > 30
                || whole.len() + fraction.len() > 38
            {
                return Err(DENY);
            }
            Value::Decimal(format!("{sign}{whole}.{fraction}"))
        } else {
            Value::Int(format!("{sign}{whole}").parse().map_err(|_| DENY)?)
        };
        Ok(Expr::Constant(value))
    }
}
