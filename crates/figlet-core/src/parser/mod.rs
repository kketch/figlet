//! Recursive descent over the characters of the source. Everything the four modes share is in
//! this file and in `expr`, then each mode has its own file.

mod data;
mod expr;
mod plan;
mod schema;
mod ui;

use crate::ast::{Document, Pos, Section};
use crate::error::{Error, Result};
use std::collections::BTreeSet;

const VERSION: &str = "0.1";

/// Deep enough for any real document, shallow enough to never overflow the stack
const MAX_DEPTH: usize = 128;

pub fn parse(source: &str) -> Result<Document> {
    let mut parser = Parser::new(source);
    let mut sections = Vec::new();
    while parser.line()?.is_some() {
        sections.push(parser.section()?);
    }
    if sections.is_empty() {
        return Err(parser.error("missing-mode", "expected `@mode data|schema|plan|ui`"));
    }
    Ok(Document {
        figlet: VERSION,
        sections,
    })
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    /// Position of the first character of each line
    lines: Vec<usize>,
    depth: usize,
    /// Durable steps seen so far in the current plan
    steps: usize,
    step_ids: BTreeSet<String>,
    /// Whether the parser is inside a `= parallel` block
    in_parallel: bool,
}

impl Parser {
    fn new(source: &str) -> Self {
        let chars: Vec<char> = source.replace("\r\n", "\n").chars().collect();
        let mut lines = vec![0];
        lines.extend(
            chars
                .iter()
                .enumerate()
                .filter(|(_, c)| **c == '\n')
                .map(|(i, _)| i + 1),
        );
        Self {
            chars,
            pos: 0,
            lines,
            depth: 0,
            steps: 0,
            step_ids: BTreeSet::new(),
            in_parallel: false,
        }
    }

    fn section(&mut self) -> Result<Section> {
        if !self.at_mode() {
            return Err(self.error("missing-mode", "expected `@mode data|schema|plan|ui`"));
        }
        let at = self.here();
        self.pos += "@mode".len();
        self.skip_spaces();
        let mode_at = self.here();
        let mode = self.ident().unwrap_or_default();
        match mode.as_str() {
            "data" => {
                self.end_of_line()?;
                let value = self.data_section()?;
                Ok(Section::Data { value })
            }
            "schema" => {
                self.end_of_line()?;
                let types = self.schema_section()?;
                Ok(Section::Schema { types })
            }
            "plan" => {
                self.skip_spaces();
                let name = self.ident();
                self.end_of_line()?;
                Ok(Section::Plan(self.plan_section(name, at)?))
            }
            "ui" => {
                self.end_of_line()?;
                Ok(Section::Ui(self.ui_section(at)?))
            }
            _ => Err(Error::new(
                "unknown-mode",
                "the modes are data, schema, plan and ui",
                mode_at,
            )),
        }
    }

    // Positions and errors

    fn at(&self, pos: usize) -> Pos {
        let line = self.lines.partition_point(|start| *start <= pos);
        Pos(line as u32, (pos - self.lines[line - 1] + 1) as u32)
    }

    fn here(&self) -> Pos {
        self.at(self.pos)
    }

    fn error(&self, code: &'static str, message: impl Into<String>) -> Error {
        Error::new(code, message, self.here())
    }

    fn unexpected(&self, expected: &str) -> Error {
        let found = match self.peek() {
            None => "the end of the file".into(),
            Some('\n') => "the end of the line".into(),
            Some(c) => format!("`{c}`"),
        };
        self.error(
            "unexpected-token",
            format!("expected {expected}, found {found}"),
        )
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("nesting-limit", "too many nested levels"));
        }
        Ok(())
    }

    fn leave(&mut self) {
        self.depth -= 1;
    }

    // Characters

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<char> {
        self.chars.get(self.pos + offset).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.pos += 1;
        }
        found
    }

    fn expect(&mut self, c: char) -> Result<()> {
        if self.eat(c) {
            return Ok(());
        }
        Err(self.unexpected(&format!("`{c}`")))
    }

    /// Whether `word` is next, and not just the start of a longer word
    fn at_word(&self, word: &str) -> bool {
        word.chars()
            .enumerate()
            .all(|(i, c)| self.peek_at(i) == Some(c))
            && !self.peek_at(word.len()).is_some_and(is_ident_char)
    }

    fn eat_word(&mut self, word: &str) -> bool {
        let found = self.at_word(word);
        if found {
            self.pos += word.len();
        }
        found
    }

    fn at_mode(&self) -> bool {
        self.at_word("@mode")
    }

    fn ident(&mut self) -> Option<String> {
        self.peek().filter(|c| is_ident_start(*c))?;
        Some(self.take_while(is_ident_char))
    }

    fn expect_ident(&mut self) -> Result<String> {
        self.ident().ok_or_else(|| self.unexpected("a name"))
    }

    fn take_while(&mut self, accept: fn(char) -> bool) -> String {
        let start = self.pos;
        while self.peek().is_some_and(accept) {
            self.pos += 1;
        }
        self.chars[start..self.pos].iter().collect()
    }

    // Spaces and lines

    /// Skips spaces and a comment, stays on the line
    fn skip_spaces(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t')) {
            self.pos += 1;
        }
        if self.peek() == Some('/') && self.peek_at(1) == Some('/') {
            while self.peek().is_some_and(|c| c != '\n') {
                self.pos += 1;
            }
        }
    }

    /// Skips spaces, comments and line breaks, for what is inside brackets
    fn skip_blank(&mut self) {
        loop {
            self.skip_spaces();
            if !matches!(self.peek(), Some('\n' | '\r')) {
                break;
            }
            self.pos += 1;
        }
    }

    fn at_end_of_line(&self) -> bool {
        matches!(self.peek(), None | Some('\n'))
    }

    fn end_of_line(&mut self) -> Result<()> {
        self.skip_spaces();
        if !self.at_end_of_line() {
            return Err(self.unexpected("the end of the line"));
        }
        Ok(())
    }

    /// Moves to the next line that is not blank and returns its indentation. Does nothing when
    /// the parser is already at the start of such a line.
    fn line(&mut self) -> Result<Option<usize>> {
        loop {
            self.skip_spaces();
            match self.peek() {
                None => return Ok(None),
                Some('\n') => self.pos += 1,
                Some(_) => break,
            }
        }
        Ok(Some(self.indent()?))
    }

    /// Indentation of the current line
    fn indent(&self) -> Result<usize> {
        let start = self.lines[self.here().0 as usize - 1];
        let mut end = start;
        while self.chars.get(end) == Some(&' ') {
            end += 1;
        }
        if self.chars.get(end) == Some(&'\t') {
            return Err(Error::new(
                "tab-indentation",
                "indent with 2 spaces, not tabs",
                self.at(end),
            ));
        }
        Ok(end - start)
    }

    fn bad_indent(&self) -> Error {
        self.error("bad-indentation", "each block is indented by 2 spaces")
    }

    /// Reads all the lines at `indent`. `item` reads one line, with the block below it if it has
    /// one.
    fn block<T>(
        &mut self,
        indent: usize,
        item: fn(&mut Self, usize, &mut Vec<T>) -> Result<()>,
    ) -> Result<Vec<T>> {
        self.enter()?;
        let mut items = Vec::new();
        while let Some(found) = self.line()? {
            if found < indent || (found == 0 && self.at_mode()) {
                break;
            }
            if found > indent {
                return Err(self.bad_indent());
            }
            item(self, indent, &mut items)?;
        }
        self.leave();
        Ok(items)
    }

    /// Same as `block`, for the lines under one that needs a body
    fn body<T>(
        &mut self,
        indent: usize,
        item: fn(&mut Self, usize, &mut Vec<T>) -> Result<()>,
    ) -> Result<Vec<T>> {
        self.end_of_line()?;
        let end = self.here();
        let items = self.block(indent + 2, item)?;
        if items.is_empty() {
            return Err(Error::new(
                "missing-block",
                "expected an indented block below this line",
                end,
            ));
        }
        Ok(items)
    }

    /// `as |name|`
    fn binding(&mut self) -> Result<String> {
        self.skip_spaces();
        if !self.eat_word("as") {
            return Err(self.unexpected("`as |name|`"));
        }
        self.skip_spaces();
        self.expect('|')?;
        let name = self.expect_ident()?;
        self.expect('|')?;
        Ok(name)
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Characters of map keys, attributes and tags, which can also contain dashes
fn is_dashed_char(c: char) -> bool {
    is_ident_char(c) || c == '-'
}
