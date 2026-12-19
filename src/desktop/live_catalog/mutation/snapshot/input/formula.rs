//! Compile the checked scalar tree into one read-only projection per value.
//! Preserve the engine's arithmetic, rounding and NULL rules. Only the decoded
//! result is eligible for the later primary-key write.
use super::*;
use sourced::{Function, Op, Test};

#[derive(PartialEq, Eq, Clone, Copy)]
enum Type {
    Number,
    Text,
    Null,
}
impl Type {
    fn column(c: &Column) -> Self {
        if c.integer || c.decimal.is_some() {
            Self::Number
        } else {
            Self::Text
        }
    }
    fn merge(self, other: Self) -> Result<Self> {
        if self == Self::Null {
            Ok(other)
        } else if other == Self::Null || self == other {
            Ok(self)
        } else {
            Err(Error::Column)
        }
    }
}

struct Scalar(String, Type);
impl Scalar {
    // Reference each parameter only once. A 513th character is enough
    // for decode() to reject the entire snapshot, even for multi-byte text.
    fn project(self, e: Engine, c: &Column) -> Result<String> {
        let Self(sql, ty) = self;
        Type::column(c).merge(ty)?;
        let value = if let Some((p, s)) = c.decimal {
            format!("CAST(({sql}) AS DECIMAL({p},{s}))")
        } else if c.integer {
            let int = if e == Engine::Mysql {
                "SIGNED"
            } else {
                "BIGINT"
            };
            format!("CAST(({sql}) AS {int})")
        } else {
            sql
        };
        Ok(match e {
            Engine::Postgres => format!("'v'||LEFT(({value})::text,513)"),
            Engine::Mysql => {
                format!("CONCAT('v',LEFT(CAST(({value}) AS CHAR CHARACTER SET utf8mb4),513))")
            }
            Engine::SqlServer => format!("N'v'+CONVERT(nvarchar(1024),({value}))"),
            _ => return Err(Error::Denied),
        })
    }
}

impl Scope<'_> {
    fn cell(&self, r: &Request, i: usize) -> Scalar {
        Scalar(self.sql(r, i), Type::column(self.columns[i].1))
    }
    pub(super) fn projections(
        &self,
        r: &Request,
        input: &Input,
        target: &[Column],
        indexes: &[usize],
        q: &mut Query,
    ) -> Result<Vec<String>> {
        let values = if let Some(star) = &input.wildcard {
            let owner = match star {
                Wildcard::All => None,
                Wildcard::Relation(a) => Some(
                    self.aliases
                        .iter()
                        .position(|v| *v == a)
                        .ok_or(Error::Column)?,
                ),
            };
            self.columns
                .iter()
                .enumerate()
                .filter(|(_, (t, _))| owner.is_none_or(|o| o == *t))
                .map(|(i, _)| self.cell(r, i))
                .collect()
        } else {
            input
                .values
                .iter()
                .map(|x| self.scalar(r, q, x))
                .collect::<Result<Vec<_>>>()?
        };
        if values.len() != indexes.len() {
            return Err(Error::Column);
        }
        values
            .into_iter()
            .zip(indexes)
            .map(|(v, &i)| v.project(r.draft.engine, &target[i]))
            .collect()
    }
    pub(super) fn condition(&self, r: &Request, q: &mut Query, t: &Test) -> Result<String> {
        let Scalar(a, left) = self.scalar(r, q, &t.lhs)?;
        if matches!(t.rhs, Expr::Constant(Value::Null)) {
            let op = if t.op == Comparison::Equal {
                "IS NULL"
            } else {
                "IS NOT NULL"
            };
            return Ok(format!("{a} {op}"));
        }
        let Scalar(b, right) = self.scalar(r, q, &t.rhs)?;
        left.merge(right)?;
        Ok(format!("{a}{}{b}", t.op.sql()))
    }
    fn scalar(&self, r: &Request, q: &mut Query, x: &Expr) -> Result<Scalar> {
        let e = r.draft.engine;
        Ok(match x {
            Expr::Field(f) => self.cell(r, self.resolve(f)?),
            Expr::Constant(v) => {
                let param = q.bind(e, v);
                match v {
                    Value::Null => Scalar(param, Type::Null),
                    Value::Text(_) => Scalar(
                        if e == Engine::Postgres {
                            format!("CAST({param} AS text)")
                        } else {
                            param
                        },
                        Type::Text,
                    ),
                    Value::Int(_) => Scalar(
                        if e == Engine::Mysql {
                            format!("CAST({param} AS SIGNED)")
                        } else {
                            param
                        },
                        Type::Number,
                    ),
                    Value::Decimal(_) => Scalar(param, Type::Number),
                }
            }
            Expr::Binary(a, op, b) => {
                let Scalar(a, l) = self.scalar(r, q, a)?;
                let Scalar(b, h) = self.scalar(r, q, b)?;
                let ty = l.merge(h)?;
                let (operator, result) = match op {
                    Op::Concat => ("||", Type::Text),
                    Op::Add if e == Engine::SqlServer && ty == Type::Text => ("+", Type::Text),
                    Op::Add => ("+", Type::Number),
                    Op::Sub => ("-", Type::Number),
                    Op::Mul => ("*", Type::Number),
                    Op::Div => ("/", Type::Number),
                    Op::Mod => ("%", Type::Number),
                };
                result.merge(ty)?;
                Scalar(format!("({a} {operator} {b})"), result)
            }
            Expr::Case(test, a, b) => {
                let when = self.condition(r, q, test)?;
                let Scalar(a, l) = self.scalar(r, q, a)?;
                let Scalar(b, h) = self.scalar(r, q, b)?;
                Scalar(
                    format!("(CASE WHEN {when} THEN {a} ELSE {b} END)"),
                    l.merge(h)?,
                )
            }
            Expr::Call(fun, args) => {
                use Function::*;
                let (name, mut result) = match fun {
                    Coalesce => ("COALESCE", Type::Null),
                    NullIf => ("NULLIF", Type::Null),
                    Abs => ("ABS", Type::Number),
                    Round => ("ROUND", Type::Number),
                    Upper => ("UPPER", Type::Text),
                    Lower => ("LOWER", Type::Text),
                    Concat => ("CONCAT", Type::Text),
                };
                let mut params = vec![];
                for (i, arg) in args.iter().enumerate() {
                    let Scalar(mut sql, ty) = self.scalar(r, q, arg)?;
                    if !matches!(fun, Concat) {
                        result = result.merge(ty)?;
                    }
                    if matches!(fun, Round) && i == 1 && e == Engine::Postgres {
                        sql = format!("CAST({sql} AS INTEGER)");
                    }
                    params.push(sql);
                }
                Scalar(format!("{name}({})", params.join(",")), result)
            }
        })
    }
}
