use super::expr::duplicate_key;
use super::{Parser, is_ident_start};
use crate::error::Result;
use serde_json::{Map, Value};

impl Parser {
    pub(super) fn data_section(&mut self) -> Result<Value> {
        let Some(indent) = self.line()? else {
            return Err(self.unexpected("a value"));
        };
        if indent != 0 {
            return Err(self.bad_indent());
        }
        let value = if self.at_key() {
            self.data_block(0)?
        } else {
            self.data_value()?
        };
        self.end_of_line()?;
        if self.line()?.is_some() && !self.at_mode() {
            return Err(self.unexpected("the end of the data"));
        }
        Ok(value)
    }

    pub(super) fn data_value(&mut self) -> Result<Value> {
        self.enter()?;
        let value = match self.peek() {
            Some('"') => Value::String(self.plain_string()?),
            Some('-' | '0'..='9') => self.number()?,
            Some('[') => {
                self.pos += 1;
                Value::Array(self.until(']', Self::data_value)?)
            }
            Some('{') => {
                self.pos += 1;
                self.data_map()?
            }
            _ if self.eat_word("true") => true.into(),
            _ if self.eat_word("false") => false.into(),
            _ if self.eat_word("null") => Value::Null,
            Some('(') => return Err(self.not_data()),
            Some(c) if is_ident_start(c) => return Err(self.not_data()),
            _ => return Err(self.unexpected("a value")),
        };
        self.leave();
        Ok(value)
    }

    fn not_data(&self) -> crate::Error {
        self.error("expression-in-data", "data cannot contain expressions")
    }

    fn data_map(&mut self) -> Result<Value> {
        let mut map = Map::new();
        self.skip_blank();
        while !self.eat('}') {
            self.data_entry(&mut map)?;
            self.skip_blank();
            self.eat(',');
            self.skip_blank();
        }
        Ok(Value::Object(map))
    }

    fn data_entry(&mut self, map: &mut Map<String, Value>) -> Result<()> {
        let at = self.here();
        let indent = self.indent();
        let key = self.key()?;
        if map.contains_key(&key) {
            return Err(duplicate_key(&key, at));
        }
        self.skip_blank();
        let on_next_line = self.here().0 != at.0;
        let value = if on_next_line && self.at_key() {
            // A map without braces, written as an indented block
            let expected = indent? + 2;
            if self.indent()? != expected {
                return Err(self.bad_indent());
            }
            self.data_block(expected)?
        } else {
            self.data_value()?
        };
        map.insert(key, value);
        Ok(())
    }

    /// Entries of a map without braces, one per line
    fn data_block(&mut self, indent: usize) -> Result<Value> {
        self.enter()?;
        let mut map = Map::new();
        loop {
            self.data_entry(&mut map)?;
            let end = self.pos;
            self.skip_spaces();
            self.eat(',');
            self.skip_spaces();
            if !self.at_end_of_line() {
                // Only the end of what the block is in can follow on the same line
                if matches!(self.peek(), Some('}' | ']')) {
                    break;
                }
                return Err(self.unexpected("the end of the line"));
            }
            self.skip_blank();
            if self.peek().is_none() || !self.at_key() || self.indent()? < indent {
                // The line break is left for the caller to check
                self.pos = end;
                break;
            }
            if self.indent()? > indent {
                return Err(self.bad_indent());
            }
        }
        self.leave();
        Ok(Value::Object(map))
    }

    /// Whether a key and its colon are next
    fn at_key(&mut self) -> bool {
        let start = self.pos;
        let found = self.key().is_ok();
        self.pos = start;
        found
    }
}
