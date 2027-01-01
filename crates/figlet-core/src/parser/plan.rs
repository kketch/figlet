use super::Parser;
use crate::ast::{Arm, Expr, Output, Plan, Pos, Prim, Stmt, StmtKind, Type};
use crate::error::{Error, Result};

impl Parser {
    pub(super) fn plan_section(&mut self, name: Option<String>, at: Pos) -> Result<Plan> {
        self.steps = 0;
        self.step_ids.clear();
        let mut input = None;
        let mut output = None;
        while self.line()?.is_some() && self.peek() == Some('@') && !self.at_mode() {
            let header_at = self.here();
            let slot = if self.eat_word("@input") {
                &mut input
            } else if self.eat_word("@output") {
                &mut output
            } else {
                return Err(self.unexpected("`@input` or `@output`"));
            };
            if slot.is_some() {
                return Err(duplicate_header(header_at));
            }
            self.skip_spaces();
            *slot = Some(self.type_expr()?);
            self.end_of_line()?;
        }
        let body = self.block(0, Self::stmt)?;
        check_bindings(&body)?;
        Ok(Plan {
            name,
            input,
            output,
            body,
            at,
        })
    }

    fn stmts(&mut self, indent: usize) -> Result<Vec<Stmt>> {
        let body = self.body(indent, Self::stmt)?;
        check_bindings(&body)?;
        Ok(body)
    }

    fn stmt(&mut self, indent: usize, stmts: &mut Vec<Stmt>) -> Result<()> {
        let at = self.here();
        let kind = if self.eat('=') {
            self.skip_spaces();
            self.step(indent)?
        } else if self.eat_word("let") {
            self.skip_spaces();
            let name = self.expect_ident()?;
            self.skip_spaces();
            self.expect('=')?;
            self.skip_spaces();
            let value = self.expr()?;
            self.end_of_line()?;
            StmtKind::Let { name, value }
        } else if self.eat_word("if") {
            self.if_stmt(indent)?
        } else if self.eat_word("match") {
            self.match_stmt(indent)?
        } else if self.at_word("else") {
            return Err(self.error("unexpected-else", "this `else` has no `if` or `match`"));
        } else {
            return Err(self.unexpected("`=`, `let`, `if` or `match`"));
        };
        stmts.push(Stmt { kind, at });
        Ok(())
    }

    /// What follows the `=` of a durable step
    fn step(&mut self, indent: usize) -> Result<StmtKind> {
        self.steps += 1;
        // Preserve the implicit, positional IDs of ordinary Figlet source. A graph
        // printer can opt into explicit IDs so edits no longer renumber its steps.
        let at = self.here();
        let id = if self.eat_word("@step") {
            self.expect('(')?;
            let id = self.expect_ident()?;
            self.expect(')')?;
            self.skip_spaces();
            id
        } else {
            format!("s{}", self.steps)
        };
        if !self.step_ids.insert(id.clone()) {
            return Err(Error::new(
                "duplicate-step-id",
                format!("step `{id}` is already declared"),
                at,
            ));
        }

        if self.eat_word("let") {
            self.skip_spaces();
            self.expect('(')?;
            self.skip_blank();
            let (tool, args) = self.tool_call(')')?;
            self.skip_blank();
            self.expect(')')?;
            let bind = Some(self.binding()?);
            self.end_of_line()?;
            return Ok(StmtKind::Call {
                id,
                tool,
                args,
                bind,
            });
        }
        if self.at_word("each") || self.at_word("parallel") {
            let parallel = self.expect_ident()? == "parallel";
            self.skip_spaces();
            let items = self.expr()?;
            let bind = self.binding()?;
            let outer = self.in_parallel;
            self.in_parallel |= parallel;
            let body = self.stmts(indent)?;
            self.in_parallel = outer;
            return Ok(StmtKind::Each {
                id,
                parallel,
                items,
                bind,
                body,
            });
        }
        if self.eat_word("await_approval") {
            self.skip_spaces();
            let prompt = self.expr()?;
            let bind = self.binding()?;
            self.end_of_line()?;
            return Ok(StmtKind::Approval { id, prompt, bind });
        }
        if self.at_word("return") {
            // Which iteration ends first would decide the result
            if self.in_parallel {
                return Err(
                    self.error("return-in-parallel", "a parallel block cannot end the plan")
                );
            }
            self.eat_word("return");
            self.skip_spaces();
            let value = if self.eat_word("@ui") {
                Output::Ui(self.embedded_ui(indent)?)
            } else {
                let value = self.expr()?;
                self.end_of_line()?;
                Output::Expr(value)
            };
            return Ok(StmtKind::Return { id, value });
        }

        let (tool, args) = self.tool_call('\n')?;
        self.end_of_line()?;
        Ok(StmtKind::Call {
            id,
            tool,
            args,
            bind: None,
        })
    }

    /// `github.list_issues { repo: input.repo }`, the arguments are optional
    fn tool_call(&mut self, end: char) -> Result<(String, Option<Expr>)> {
        let mut tool = self.expect_ident()?;
        while self.eat('.') {
            tool.push('.');
            tool.push_str(&self.expect_ident()?);
        }
        self.skip_spaces();
        let has_args = self.peek().is_some_and(|c| c != end);
        let args = has_args.then(|| self.expr()).transpose()?;
        Ok((tool, args))
    }

    fn if_stmt(&mut self, indent: usize) -> Result<StmtKind> {
        self.enter()?;
        self.skip_spaces();
        let test = self.expr()?;
        let then = self.stmts(indent)?;
        let mut otherwise = Vec::new();
        if self.line()? == Some(indent) && self.eat_word("else") {
            self.skip_spaces();
            let at = self.here();
            otherwise = if self.eat_word("if") {
                let kind = self.if_stmt(indent)?;
                vec![Stmt { kind, at }]
            } else {
                self.stmts(indent)?
            };
        }
        self.leave();
        Ok(StmtKind::If {
            test,
            then,
            otherwise,
        })
    }

    fn match_stmt(&mut self, indent: usize) -> Result<StmtKind> {
        self.skip_spaces();
        let value = self.expr()?;
        let list = self.body(indent, |parser, indent, arms| {
            let at = parser.here();
            let patterns = if parser.eat_word("else") {
                None
            } else {
                Some(parser.patterns()?)
            };
            arms.push((at, patterns, parser.stmts(indent)?));
            Ok(())
        })?;
        let mut arms = Vec::new();
        let mut otherwise = None;
        for (at, patterns, body) in list {
            if otherwise.is_some() {
                return Err(Error::new(
                    "unreachable-arm",
                    "`else` has to be the last arm",
                    at,
                ));
            }
            match patterns {
                Some(patterns) => arms.push(Arm { patterns, body }),
                None => otherwise = Some(body),
            }
        }
        Ok(StmtKind::Match {
            value,
            arms,
            otherwise,
        })
    }

    /// `"open" | "closed"` or `int | null`, a pattern is a literal or the name of a built-in type
    fn patterns(&mut self) -> Result<Vec<Type>> {
        let at = self.here();
        let patterns = match self.type_expr()? {
            Type::Union { members } => members,
            single => vec![single],
        };
        let is_pattern = |ty: &Type| match ty {
            Type::Literal { .. } => true,
            Type::Prim { name, constraints } => *name != Prim::Any && constraints.is_empty(),
            _ => false,
        };
        if !patterns.iter().all(is_pattern) {
            return Err(Error::new(
                "invalid-pattern",
                "a pattern is a literal or a built-in type",
                at,
            ));
        }
        Ok(patterns)
    }
}

pub(super) fn duplicate_header(at: Pos) -> Error {
    Error::new("duplicate-header", "this is already declared", at)
}

/// Bindings are immutable, the same block cannot bind a name twice
fn check_bindings(stmts: &[Stmt]) -> Result<()> {
    let mut names: Vec<&str> = Vec::new();
    for stmt in stmts {
        let name = match &stmt.kind {
            StmtKind::Let { name, .. } => name,
            StmtKind::Call {
                bind: Some(name), ..
            } => name,
            StmtKind::Approval { bind: name, .. } => name,
            _ => continue,
        };
        if names.contains(&name.as_str()) {
            return Err(Error::new(
                "duplicate-binding",
                format!("`{name}` is already bound in this block"),
                stmt.at,
            ));
        }
        names.push(name);
    }
    Ok(())
}
