use super::{Parser, is_dashed_char, is_ident_start};
use crate::ast::{Entry, Expr, ExprKind, Part};
use crate::error::{Error, Result};
use serde_json::Value;

/// Largest integer that every JSON parser reads back unchanged, 2^53 - 1
const MAX_INT: i64 = 9_007_199_254_740_991;

/// Number of arguments of each operator, minimum then maximum
fn arity(op: &str) -> Option<(usize, usize)> {
    Some(match op {
        "not" | "len" => (1, 1),
        "eq" | "ne" | "gt" | "gte" | "lt" | "lte" | "sub" | "mul" | "div" => (2, 2),
        "and" | "or" | "add" => (2, usize::MAX),
        _ => return None,
    })
}

/// The operators that can also be written as a symbol. The tree only has their names.
fn symbol(text: &str) -> Option<&'static str> {
    Some(match text {
        "==" => "eq",
        "!=" => "ne",
        ">" => "gt",
        ">=" => "gte",
        "<" => "lt",
        "<=" => "lte",
        "+" => "add",
        "-" => "sub",
        "*" => "mul",
        "/" => "div",
        _ => return None,
    })
}

fn is_symbol_char(c: char) -> bool {
    "=!<>+-*/".contains(c)
}

impl Parser {
    pub(super) fn expr(&mut self) -> Result<Expr> {
        self.enter()?;
        let at = self.here();
        let mut expr = Expr {
            kind: self.primary()?,
            at,
        };
        // Lists and maps are not followed by a path, so that `[["a"] ["b"]]` is never ambiguous
        let has_path = matches!(expr.kind, ExprKind::Name { .. } | ExprKind::Call { .. });
        if has_path {
            expr = self.path(expr)?;
        }
        self.leave();
        Ok(expr)
    }

    /// `.name` and `[index]`, without spaces
    fn path(&mut self, mut expr: Expr) -> Result<Expr> {
        let at = expr.at;
        loop {
            let kind = if self.peek() == Some('.') && self.peek_at(1).is_some_and(is_ident_start) {
                self.pos += 1;
                let name = self.expect_ident()?;
                let object = Box::new(expr);
                ExprKind::Field { object, name }
            } else if self.eat('[') {
                self.skip_blank();
                let index = Box::new(self.expr()?);
                self.skip_blank();
                self.expect(']')?;
                let object = Box::new(expr);
                ExprKind::Index { object, index }
            } else {
                return Ok(expr);
            };
            expr = Expr { kind, at };
        }
    }

    fn primary(&mut self) -> Result<ExprKind> {
        match self.peek() {
            Some('"') => {
                let mut parts = self.string(true)?;
                Ok(match parts.as_mut_slice() {
                    [] => literal(""),
                    [Part::Text(text)] => literal(std::mem::take(text)),
                    _ => ExprKind::String { parts },
                })
            }
            Some('[') => {
                self.pos += 1;
                let items = self.until(']', Self::expr)?;
                Ok(ExprKind::List { items })
            }
            Some('{') => self.map(),
            Some('(') => self.call(),
            Some('-' | '0'..='9') => Ok(literal(self.number()?)),
            Some('@') if self.eat_word("@data") => {
                self.skip_spaces();
                Ok(literal(self.data_value()?))
            }
            Some(c) if is_ident_start(c) => {
                let name = self.expect_ident()?;
                Ok(match name.as_str() {
                    "true" => literal(true),
                    "false" => literal(false),
                    "null" => literal(Value::Null),
                    _ => ExprKind::Name { name },
                })
            }
            _ => Err(self.unexpected("a value")),
        }
    }

    /// Reads items up to `close`, commas between them are optional
    pub(super) fn until<T>(
        &mut self,
        close: char,
        item: fn(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let mut items = Vec::new();
        self.skip_blank();
        while !self.eat(close) {
            if self.peek().is_none() {
                return Err(self.unexpected(&format!("`{close}`")));
            }
            items.push(item(self)?);
            self.skip_blank();
            self.eat(',');
            self.skip_blank();
        }
        Ok(items)
    }

    fn map(&mut self) -> Result<ExprKind> {
        self.expect('{')?;
        let list = self.until('}', |parser| {
            let at = parser.here();
            let key = parser.key()?;
            parser.skip_blank();
            Ok((
                at,
                Entry {
                    key,
                    value: parser.expr()?,
                },
            ))
        })?;
        let mut entries: Vec<Entry> = Vec::new();
        for (at, entry) in list {
            if entries.iter().any(|other| other.key == entry.key) {
                return Err(duplicate_key(&entry.key, at));
            }
            entries.push(entry);
        }
        Ok(ExprKind::Map { entries })
    }

    /// A map key and its colon
    pub(super) fn key(&mut self) -> Result<String> {
        let key = match self.peek() {
            Some('"') => self.plain_string()?,
            Some(c) if is_ident_start(c) => self.take_while(is_dashed_char),
            _ => return Err(self.unexpected("a key")),
        };
        self.skip_blank();
        self.expect(':')?;
        Ok(key)
    }

    fn call(&mut self) -> Result<ExprKind> {
        self.expect('(')?;
        self.skip_blank();
        let at = self.here();
        let op = self.operator()?;
        let Some((min, max)) = arity(&op) else {
            return Err(Error::new(
                "unknown-operator",
                format!("`{op}` is not an operator"),
                at,
            ));
        };
        let args = self.until(')', Self::expr)?;
        if args.len() < min || args.len() > max {
            let expected = if min == max {
                format!("{min}")
            } else {
                format!("at least {min}")
            };
            return Err(Error::new(
                "wrong-arity",
                format!("`{op}` takes {expected} arguments, found {}", args.len()),
                at,
            ));
        }
        Ok(ExprKind::Call { op, args })
    }

    fn operator(&mut self) -> Result<String> {
        let text = self.take_while(is_symbol_char);
        if text.is_empty() {
            return self.expect_ident();
        }
        // `(-1 2)` would look like a negative number
        if !matches!(self.peek(), None | Some(' ' | '\t' | '\n' | '\r')) {
            return Err(self.unexpected("a space after the operator"));
        }
        Ok(symbol(&text).map_or(text, String::from))
    }

    pub(super) fn number(&mut self) -> Result<Value> {
        let at = self.here();
        let start = self.pos;
        let invalid = || Error::new("invalid-number", "not a valid JSON number", at);

        self.eat('-');
        let digits = self.take_while(|c| c.is_ascii_digit());
        if digits.is_empty() || (digits.len() > 1 && digits.starts_with('0')) {
            return Err(invalid());
        }
        let mut is_int = true;
        if self.peek() == Some('.') {
            self.pos += 1;
            is_int = false;
            if self.take_while(|c| c.is_ascii_digit()).is_empty() {
                return Err(invalid());
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.pos += 1;
            is_int = false;
            if matches!(self.peek(), Some('+' | '-')) {
                self.pos += 1;
            }
            if self.take_while(|c| c.is_ascii_digit()).is_empty() {
                return Err(invalid());
            }
        }
        if self.peek().is_some_and(is_ident_start) {
            return Err(invalid());
        }

        let text: String = self.chars[start..self.pos].iter().collect();
        if is_int {
            return match text.parse::<i64>() {
                Ok(int) if int.abs() <= MAX_INT => Ok(int.into()),
                _ => Err(Error::new(
                    "number-out-of-range",
                    "integers are limited to 53 bits, use a string",
                    at,
                )),
            };
        }
        let float: f64 = text.parse().map_err(|_| invalid())?;
        if !float.is_finite() {
            return Err(Error::new(
                "number-out-of-range",
                "this number is too large",
                at,
            ));
        }
        Ok(float.into())
    }

    /// A string where `{` has no special meaning, for keys, types and data
    pub(super) fn plain_string(&mut self) -> Result<String> {
        Ok(match self.string(false)?.pop() {
            Some(Part::Text(text)) => text,
            _ => String::new(),
        })
    }

    pub(super) fn string(&mut self, interpolate: bool) -> Result<Vec<Part>> {
        let at = self.here();
        self.expect('"')?;
        let mut parts = Vec::new();
        let mut text = String::new();
        loop {
            match self.peek() {
                None => return Err(Error::new("unclosed-string", "missing closing `\"`", at)),
                Some('"') => {
                    self.pos += 1;
                    break;
                }
                Some('\\') => text.push(self.escape()?),
                Some('{') if interpolate => {
                    push_text(&mut parts, &mut text);
                    parts.push(Part::Expr(self.interpolation()?));
                }
                Some(c) => {
                    self.pos += 1;
                    text.push(c);
                }
            }
        }
        push_text(&mut parts, &mut text);
        Ok(parts)
    }

    fn interpolation(&mut self) -> Result<Expr> {
        self.expect('{')?;
        self.skip_blank();
        let expr = self.expr()?;
        self.skip_blank();
        self.expect('}')?;
        Ok(expr)
    }

    fn escape(&mut self) -> Result<char> {
        let at = self.here();
        let invalid = || Error::new("invalid-escape", "not a valid escape sequence", at);
        self.pos += 1;
        let c = self.peek().ok_or_else(invalid)?;
        self.pos += 1;
        Ok(match c {
            '"' | '\\' | '/' | '{' | '}' => c,
            'b' => '\u{8}',
            'f' => '\u{c}',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'u' => {
                let first = self.hex().ok_or_else(invalid)?;
                let mut units = vec![first];
                // Characters above U+FFFF are written as two escapes, as in JSON
                if (0xd800..0xdc00).contains(&first) && self.eat('\\') && self.eat('u') {
                    units.push(self.hex().ok_or_else(invalid)?);
                }
                let text = String::from_utf16(&units).map_err(|_| invalid())?;
                text.chars().next().ok_or_else(invalid)?
            }
            _ => return Err(invalid()),
        })
    }

    fn hex(&mut self) -> Option<u16> {
        let digits: String = (0..4).map_while(|i| self.peek_at(i)).collect();
        if digits.len() != 4 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        self.pos += 4;
        u16::from_str_radix(&digits, 16).ok()
    }

    /// The rest of the line as text, with `{expr}` in it
    pub(super) fn inline_text(&mut self) -> Result<Vec<Part>> {
        let mut parts = Vec::new();
        let mut text = String::new();
        while !self.at_end_of_line() {
            match self.peek() {
                Some(' ' | '\t') => {
                    // Spaces before a comment or the end of the line are not part of the text
                    let start = self.pos;
                    self.skip_spaces();
                    if !self.at_end_of_line() {
                        text.extend(&self.chars[start..self.pos]);
                    }
                }
                Some('\\') => text.push(self.escape()?),
                Some('{') => {
                    push_text(&mut parts, &mut text);
                    parts.push(Part::Expr(self.interpolation()?));
                }
                Some(c) => {
                    self.pos += 1;
                    text.push(c);
                }
                None => break,
            }
        }
        push_text(&mut parts, &mut text);
        Ok(parts)
    }
}

pub(super) fn duplicate_key(key: &str, at: crate::ast::Pos) -> Error {
    Error::new("duplicate-key", format!("`{key}` is already set"), at)
}

fn literal(value: impl Into<Value>) -> ExprKind {
    ExprKind::Literal {
        value: value.into(),
    }
}

fn push_text(parts: &mut Vec<Part>, text: &mut String) {
    if !text.is_empty() {
        parts.push(Part::Text(std::mem::take(text)));
    }
}
