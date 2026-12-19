//! Closed window operations. Named specifications are local to one SELECT.
//! Only parsed keys and validated frame boundaries reach the renderer.
use super::*;

#[derive(Clone, Debug)]
pub(in crate::desktop) struct Window {
    pub function: &'static str,
    pub args: Vec<Expr>,
    pub offset: Option<u32>,
    pub spec: Spec,
    named: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub(in crate::desktop) struct Spec {
    pub partition: Vec<Field>,
    pub order: Vec<(Field, bool)>,
    pub frame: String,
}

impl State {
    pub(super) fn window_function(
        &mut self,
        p: &mut Parser<'_>,
        level: usize,
    ) -> Checked<Option<Expr>> {
        let Some(name) = [
            "ROW_NUMBER",
            "RANK",
            "DENSE_RANK",
            "PERCENT_RANK",
            "CUME_DIST",
            "NTILE",
            "LAG",
            "LEAD",
            "FIRST_VALUE",
            "LAST_VALUE",
            "NTH_VALUE",
        ]
        .into_iter()
        .find(|s| p.at_word(s)) else {
            return Ok(None);
        };
        if !matches!(p.tokens.clone().nth(1), Some(Token::Symbol('('))) {
            return Ok(None);
        }
        p.tokens.next();
        p.expect_symbol('(')?;
        let mut args = vec![];
        let mut offset = None;
        match name {
            "NTILE" => offset = Some(p.positive_index()?),
            "LAG" | "LEAD" | "FIRST_VALUE" | "LAST_VALUE" | "NTH_VALUE" => {
                args.push(self.expr(p, level + 1)?);
                if name == "NTH_VALUE" {
                    p.expect_symbol(',')?;
                    offset = Some(p.positive_index()?);
                } else if matches!(name, "LAG" | "LEAD") && p.symbol(',') {
                    offset = Some(p.positive_index()?);
                    if p.symbol(',') {
                        args.push(self.expr(p, level + 1)?);
                    }
                }
            }
            _ => {}
        }
        p.expect_symbol(')')?;
        p.require_keyword("OVER")?;
        self.over(p, name, args, offset).map(Some)
    }

    pub(super) fn over(
        &mut self,
        p: &mut Parser<'_>,
        function: &'static str,
        args: Vec<Expr>,
        offset: Option<u32>,
    ) -> Checked<Expr> {
        self.advanced = true;
        let (spec, named) = if p.symbol('(') {
            (p.spec()?, None)
        } else {
            (Spec::default(), Some(p.identifier()?))
        };
        Ok(Expr::Window(Box::new(Window {
            function,
            args,
            offset,
            spec,
            named,
        })))
    }

    pub(super) fn windows(&mut self, p: &mut Parser<'_>, block: &mut Block) -> Checked<()> {
        let mut specs = Vec::new();
        if p.keyword("WINDOW") {
            loop {
                let name = p.identifier()?;
                if specs
                    .iter()
                    .any(|(n, _): &(String, Spec)| p.cte_eq(n, &name))
                {
                    return Err(DENY);
                }
                p.require_keyword("AS")?;
                p.expect_symbol('(')?;
                specs.push((name, p.spec()?));
                if !p.symbol(',') {
                    break;
                }
            }
        }
        let mut used = vec![false; specs.len()];
        let mut pending: Vec<_> = block.items.iter_mut().map(|(e, _)| e).collect();
        while let Some(e) = pending.pop() {
            match e {
                Expr::Window(w) => {
                    if let Some(name) = w.named.take() {
                        let i = specs
                            .iter()
                            .position(|(n, _)| p.cte_eq(n, &name))
                            .ok_or(DENY)?;
                        used[i] = true;
                        w.spec = specs[i].1.clone();
                    }
                    if p.engine == Engine::SqlServer
                        && (w.function == "NTH_VALUE"
                            || w.spec.order.is_empty()
                                && !matches!(w.function, "COUNT" | "SUM" | "AVG" | "MIN" | "MAX"))
                    {
                        return Err(DENY);
                    }
                }
                Expr::Math(l, _, r) => pending.extend([l.as_mut(), r.as_mut()]),
                Expr::Coalesce(args) => pending.extend(args),
                _ => {}
            }
        }
        if used.contains(&false) {
            return Err(DENY);
        }
        Ok(())
    }
}

impl Parser<'_> {
    fn positive_index(&mut self) -> Checked<u32> {
        let n = self.unsigned_number()?;
        if !(1..=1_000_000).contains(&n) {
            return Err(DENY);
        }
        Ok(n as u32)
    }

    fn spec(&mut self) -> Checked<Spec> {
        let mut w = Spec::default();
        if self.keyword("PARTITION") {
            self.require_keyword("BY")?;
            loop {
                w.partition.push(self.field_ref(false)?);
                if !self.symbol(',') {
                    break;
                }
            }
        }
        if self.keyword("ORDER") {
            self.require_keyword("BY")?;
            loop {
                let field = self.field_ref(false)?;
                let desc = self.keyword("DESC");
                if !desc {
                    self.keyword("ASC");
                }
                w.order.push((field, desc));
                if !self.symbol(',') {
                    break;
                }
            }
        }
        let unit = if self.keyword("ROWS") {
            "ROWS"
        } else if self.keyword("RANGE") {
            "RANGE"
        } else {
            ""
        };
        if !unit.is_empty() {
            w.frame = if self.keyword("BETWEEN") {
                let start = self.frame_bound()?;
                self.require_keyword("AND")?;
                let end = self.frame_bound()?;
                if start == "UNBOUNDED FOLLOWING" || end == "UNBOUNDED PRECEDING" {
                    return Err(DENY);
                }
                format!("{unit} BETWEEN {start} AND {end}")
            } else {
                let bound = self.frame_bound()?;
                if bound.ends_with("FOLLOWING") {
                    return Err(DENY);
                }
                format!("{unit} {bound}")
            };
        }
        self.expect_symbol(')')?;
        Ok(w)
    }

    fn frame_bound(&mut self) -> Checked<String> {
        if self.keyword("CURRENT") {
            self.require_keyword("ROW")?;
            return Ok("CURRENT ROW".into());
        }
        let n = if self.keyword("UNBOUNDED") {
            "UNBOUNDED".to_owned()
        } else {
            self.row_limit()?.to_string()
        };
        if self.keyword("PRECEDING") {
            Ok(format!("{n} PRECEDING"))
        } else {
            self.require_keyword("FOLLOWING")?;
            Ok(format!("{n} FOLLOWING"))
        }
    }
}
