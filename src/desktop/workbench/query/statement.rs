use super::{Engine, policy::MAX_QUERY_BYTES};
use std::ops::Range;

const MAX_STATEMENTS: usize = 16;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    Ambiguous,
    SelectionTooLarge,
    TooMany,
}

impl Error {
    pub(super) fn message(&self) -> &'static str {
        match self {
            Self::Ambiguous => "Select complete SQL statements separated by semicolons.",
            Self::SelectionTooLarge => "Run supports up to 4 KiB of highlighted SQL.",
            Self::TooMany => "Run supports up to 16 selected statements at a time.",
        }
    }
}

pub(super) fn split(engine: Engine, source: &str) -> Result<Vec<String>, Error> {
    if source.len() > MAX_QUERY_BYTES {
        return Err(Error::SelectionTooLarge);
    }
    let mut scan = Scan::new(engine, source);
    let mut statements = Vec::new();
    while let Some(range) = scan.next()? {
        if statements.len() == MAX_STATEMENTS {
            return Err(Error::TooMany);
        }
        statements.push(scan.text(range).to_owned());
    }
    Ok(statements)
}

/// The generic grammar rejects some engine-specific forms such as DELETE alias FROM.
/// Mask only complete statements accepted by our dialect parsers. Preserve offsets
/// and keep errors in adjacent statements visible.
pub(super) fn mask_supported_dialect(engine: Engine, source: &str) -> Option<String> {
    use crate::desktop::live_catalog::server_select::mutation;
    let mut scan = Scan::new(engine, source);
    let mut masked = None;
    while let Ok(Some(range)) = scan.next() {
        let sql = scan.text(range.clone());
        let dialect_select = engine == Engine::SqlServer
            && (sql.contains('[')
                || sql
                    .split_ascii_whitespace()
                    .nth(1)
                    .is_some_and(|word| word.eq_ignore_ascii_case("TOP")))
            && (crate::desktop::demo::is_demo_select(sql, engine)
                || crate::desktop::live_catalog::read::is_supported_tsql_read(sql));
        let dialect_write = mutation::candidate(sql)
            && mutation::Statement::parse(engine, sql).is_ok_and(|s| s.input.is_some());
        if dialect_select
            || dialect_write
            || engine == Engine::SqlServer
                && crate::desktop::live_catalog::create_plan::CreatePlan::parse(engine, sql).is_ok()
        {
            let bytes = masked.get_or_insert_with(|| source.as_bytes().to_vec());
            for byte in &mut bytes[range] {
                if !matches!(*byte, b'\r' | b'\n') {
                    *byte = b' ';
                }
            }
        }
    }
    masked.map(|bytes| String::from_utf8(bytes).expect("masked SQL stays UTF-8"))
}

struct Scan {
    engine: Engine,
    text: Vec<u8>,
    offset: usize,
}

pub(super) struct CompletionToken<'a> {
    pub text: &'a str,
    pub range: Range<usize>,
}

/// Collect top-level tokens from just the statement containing the caret.
/// The partial statement is accepted without altering the rules for Run.
pub(super) fn completion_tokens(
    engine: Engine,
    source: &str,
    caret: usize,
) -> Option<Vec<CompletionToken<'_>>> {
    scan_tokens(engine, source, caret, false)
}

/// Keep tokens at every depth for the preview grammar, including nested TOP.
/// Use the same quote and comment boundaries as the editor.
pub(super) fn preview_tokens(engine: Engine, source: &str) -> Option<Vec<CompletionToken<'_>>> {
    scan_tokens(engine, source, source.len(), true)
}

fn scan_tokens(
    engine: Engine,
    source: &str,
    caret: usize,
    nested: bool,
) -> Option<Vec<CompletionToken<'_>>> {
    const MAX_TOKENS: usize = 512;
    let mut scan = Scan::new(engine, source);
    let mut tokens = Vec::new();
    let mut parentheses = 0usize;
    let mut overflow = false;
    while let Some(&byte) = scan.text.get(scan.offset) {
        let start = scan.offset;
        match scan.skip_trivia() {
            Ok(true) => {
                let range = start..scan.offset;
                let comment = !byte.is_ascii_whitespace();
                let line_comment = comment && byte != b'/';
                if (range.contains(&caret) && (comment || parentheses != 0))
                    || (line_comment && caret == range.end)
                {
                    return None;
                }
                continue;
            }
            Ok(false) => {}
            Err(_) if start > caret => break,
            Err(_) => return None,
        }
        if byte == b';' && parentheses == 0 {
            if start >= caret {
                break;
            }
            tokens.clear();
            overflow = false;
            scan.offset += 1;
            continue;
        }
        let end = if byte.is_ascii_alphabetic() || byte == b'_' || !byte.is_ascii() {
            start
                + scan.text[start..]
                    .iter()
                    .take_while(|&&byte| identifier_byte(byte))
                    .count()
        } else {
            match scan.token_end(byte) {
                Ok(end) => end,
                Err(_) if start > caret => break,
                Err(_) => return None,
            }
        };
        let range = start..end;
        let quoted = matches!(byte, b'\'' | b'"' | b'`' | b'[' | b'$') && end > start + 1;
        if (range.contains(&caret) && parentheses != 0) || (quoted && start < caret && caret < end)
        {
            return None;
        }
        if byte == b')' {
            parentheses = parentheses.checked_sub(1)?;
        }
        if nested || parentheses == 0 {
            if tokens.len() == MAX_TOKENS {
                overflow = true;
            } else {
                tokens.push(CompletionToken {
                    text: &source[range.clone()],
                    range,
                });
            }
        }
        if byte == b'(' {
            parentheses += 1;
        }
        scan.offset = end;
    }
    (!overflow && (caret != source.len() || parentheses == 0)).then_some(tokens)
}

impl Scan {
    fn new(engine: Engine, source: &str) -> Self {
        Self {
            engine,
            text: source.as_bytes().to_vec(),
            offset: 0,
        }
    }

    fn text(&self, range: Range<usize>) -> &str {
        // The input is UTF-8. We cut at ASCII syntax and replace entire comments.
        std::str::from_utf8(&self.text[range]).expect("SQL statement stays UTF-8")
    }

    fn next(&mut self) -> Result<Option<Range<usize>>, Error> {
        let mut start = None;
        let mut end = self.offset;
        let mut parentheses = 0usize;
        while let Some(&byte) = self.text.get(self.offset) {
            if self.skip_trivia()? {
                continue;
            }
            if byte == b';' && parentheses == 0 {
                self.offset += 1;
                if let Some(start) = start {
                    return Ok(Some(start..self.offset));
                }
                continue;
            }
            start.get_or_insert(self.offset);
            if byte.is_ascii_alphabetic() || byte == b'_' || !byte.is_ascii() {
                let token = &self.text[self.offset..];
                let len = token
                    .iter()
                    .position(|&byte| !identifier_byte(byte))
                    .unwrap_or(token.len());
                self.offset += len;
                end = self.offset;
                continue;
            }
            match byte {
                b'(' => parentheses += 1,
                b')' => parentheses = parentheses.checked_sub(1).ok_or(Error::Ambiguous)?,
                _ => {}
            }
            self.offset = self.token_end(byte)?;
            end = self.offset;
        }
        if parentheses != 0 {
            return Err(Error::Ambiguous);
        }
        Ok(start.map(|start| start..end))
    }

    fn skip_trivia(&mut self) -> Result<bool, Error> {
        let rest = &self.text[self.offset..];
        let mysql = self.engine == Engine::Mysql;
        let line_comment = rest.starts_with(b"--")
            && (!mysql || rest.get(2).is_none_or(|byte| *byte <= b' '))
            || mysql && rest.starts_with(b"#");
        let len = if rest[0].is_ascii_whitespace() {
            self.offset += 1;
            return Ok(true);
        } else if line_comment {
            // MySQL and SQLite require LF to end a line comment.
            let cr_ends_comment = !matches!(self.engine, Engine::Mysql | Engine::Sqlite);
            rest.iter()
                .position(|&byte| byte == b'\n' || cr_ends_comment && byte == b'\r')
                .unwrap_or(rest.len())
        } else if rest.starts_with(b"/*") {
            if mysql
                && [b"/*!".as_slice(), b"/*M!", b"/*m!", b"/*+"]
                    .iter()
                    .any(|prefix| rest.starts_with(prefix))
            {
                return Err(Error::Ambiguous);
            }
            let nested = matches!(self.engine, Engine::Postgres | Engine::SqlServer);
            block_comment_end(rest, nested).ok_or(Error::Ambiguous)?
        } else {
            return Ok(false);
        };
        // Spaces preserve token boundaries and byte offsets in the selected text.
        for byte in &mut self.text[self.offset..self.offset + len] {
            if !matches!(*byte, b'\r' | b'\n') {
                *byte = b' ';
            }
        }
        self.offset += len;
        Ok(true)
    }

    fn token_end(&self, byte: u8) -> Result<usize, Error> {
        let rest = &self.text[self.offset..];
        let mysql = self.engine == Engine::Mysql;
        let closing = match byte {
            b'\'' | b'"' => byte,
            b'`' if mysql || self.engine == Engine::Sqlite => byte,
            b'[' if matches!(self.engine, Engine::SqlServer | Engine::Sqlite) => b']',
            b'$' if self.engine == Engine::Postgres && self.prefix_boundary(self.offset) => {
                return Ok(self.offset + dollar_end(rest)?.unwrap_or(1));
            }
            _ => return Ok(self.offset + 1),
        };
        let escape_string = self.engine == Engine::Postgres
            && byte == b'\''
            && self.offset > 0
            && matches!(self.text[self.offset - 1], b'E' | b'e')
            && self.prefix_boundary(self.offset - 1);
        let doubled = byte != b'[' || self.engine == Engine::SqlServer;
        let backslash = escape_string || mysql && matches!(byte, b'\'' | b'"');
        quote_end(rest, closing, doubled, backslash)
            .map(|end| self.offset + end)
            .ok_or(Error::Ambiguous)
    }

    fn prefix_boundary(&self, offset: usize) -> bool {
        offset == 0 || !identifier_byte(self.text[offset - 1])
    }
}

fn identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || !byte.is_ascii() || matches!(byte, b'_' | b'$')
}

fn quote_end(rest: &[u8], closing: u8, doubled: bool, backslash: bool) -> Option<usize> {
    let mut index = 1;
    while let Some(&byte) = rest.get(index) {
        if byte == closing {
            if !doubled || rest.get(index + 1) != Some(&closing) {
                return Some(index + 1);
            }
            index += 1;
        } else if byte == b'\\' && backslash {
            index += 1;
        }
        index += 1;
    }
    None
}

fn block_comment_end(rest: &[u8], nested: bool) -> Option<usize> {
    let mut index = 2;
    let mut depth = 1;
    while let Some(pair) = rest.get(index..index + 2) {
        match pair {
            b"*/" => {
                depth -= 1;
                index += 2;
                if depth == 0 {
                    return Some(index);
                }
            }
            b"/*" if nested => {
                depth += 1;
                index += 2;
            }
            _ => index += 1,
        }
    }
    None
}

fn dollar_end(rest: &[u8]) -> Result<Option<usize>, Error> {
    let Some(first) = rest.get(1) else {
        return Ok(None);
    };
    let end = if *first == b'$' {
        2
    } else {
        if first.is_ascii_digit() || !identifier_byte(*first) {
            return Ok(None);
        }
        let Some(close) = rest[1..]
            .iter()
            .position(|&byte| byte == b'$' || !identifier_byte(byte))
        else {
            return Ok(None);
        };
        if rest[close + 1] != b'$' {
            return Ok(None);
        }
        close + 2
    };
    if end > 65 {
        return Err(Error::Ambiguous);
    }
    rest[end..]
        .windows(end)
        .position(|candidate| candidate == &rest[..end])
        .map(|index| Some(index + 2 * end))
        .ok_or(Error::Ambiguous)
}

#[cfg(test)]
mod tests {
    use super::{Engine, Error, split};

    #[test]
    fn ignores_quoted_and_commented_semicolons_in_each_dialect() {
        for (engine, prefix) in [
            (
                Engine::Postgres,
                "SELECT $é$inside;body$é$, E'escaped\\';quote' /* outer; /* nested; */ end */;",
            ),
            (
                Engine::SqlServer,
                "SELECT [a]];b] FROM [t]; -- comment;\r\n",
            ),
            (
                Engine::Mysql,
                "SELECT `a``;b`, 'a\\';b' FROM t; # comment;\n",
            ),
            (Engine::Sqlite, "SELECT \"a\"\";b\", [a;b], 'it''s;fine';"),
        ] {
            let text = format!("{prefix}\nSELECT name FROM customers");
            let parts = split(engine, &text).unwrap();
            assert_eq!(parts.len(), 2);
            assert_eq!(parts[1], "SELECT name FROM customers");
        }
        let text = ";; -- ignore;\n SELECT/* เดือน; */id FROM customers; ;";
        let statements = split(Engine::Postgres, text).unwrap();
        assert_eq!(statements.len(), 1);
        assert_eq!(
            statements[0].split_ascii_whitespace().collect::<Vec<_>>(),
            ["SELECT", "id", "FROM", "customers;"],
        );
    }

    #[test]
    fn rejects_ambiguous_selections_after_a_complete_statement() {
        for (engine, text) in [
            (
                Engine::Postgres,
                "SELECT id FROM customers;\nSELECT 'unterminated;",
            ),
            (
                Engine::Mysql,
                "SELECT id FROM customers;\n/*!99999 SELECT name FROM customers */;",
            ),
            (
                Engine::Mysql,
                "SELECT id FROM customers;\n/*M! SELECT name FROM customers */;",
            ),
        ] {
            assert_eq!(split(engine, text), Err(Error::Ambiguous));
        }
    }

    #[test]
    fn caps_the_script_and_skips_empty_statements() {
        assert!(split(Engine::Postgres, "-- empty\n;;").unwrap().is_empty());
        let script = "SELECT id FROM customers;\n".repeat(17);
        assert_eq!(split(Engine::Postgres, &script), Err(Error::TooMany));
        let large = format!("{}SELECT name FROM customers", " \n".repeat(2100));
        assert_eq!(
            split(Engine::Postgres, &large),
            Err(Error::SelectionTooLarge)
        );
    }

    #[test]
    fn mysql_and_sqlite_keep_bare_carriage_returns_inside_line_comments() {
        for engine in [Engine::Mysql, Engine::Sqlite] {
            let source = "-- comment\r SELECT id FROM customers;";
            assert!(split(engine, source).unwrap().is_empty());
            let source = "-- comment\r\nSELECT id FROM customers;";
            assert_eq!(
                split(engine, source).unwrap(),
                ["SELECT id FROM customers;"]
            );
        }
    }
}
