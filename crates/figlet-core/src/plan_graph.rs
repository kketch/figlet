//! Experimental structured execution graph. This is native Rust data, not a JSON IR.
//! The first compiler target intentionally supports a strict, pure subset.
use crate::ast::*;
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};

pub type NodeId = usize;

#[derive(Debug, Clone)]
pub struct PlanGraph {
    pub types: Vec<TypeDecl>,
    pub plans: Vec<GraphPlan>,
}

#[derive(Debug, Clone)]
pub struct GraphPlan {
    pub name: String,
    pub input: Type,
    pub output: Type,
    pub entry: Option<NodeId>,
    pub nodes: Vec<GraphNode>,
}

#[derive(Debug, Clone)]
pub enum GraphNode {
    Let {
        name: String,
        value: Expr,
        next: Option<NodeId>,
    },
    Call {
        step: String,
        plan: String,
        args: Expr,
        bind: String,
        next: Option<NodeId>,
    },
    Approval {
        step: String,
        prompt: Expr,
        bind: String,
        next: Option<NodeId>,
    },
    Branch {
        test: Expr,
        yes: Option<NodeId>,
        no: Option<NodeId>,
        join: Option<NodeId>,
    },
    Return {
        step: String,
        value: Expr,
    },
}

fn unsupported(at: Pos, message: impl Into<String>) -> Error {
    Error::new("rust-target-unsupported", message, at)
}
fn invalid(message: impl Into<String>) -> Error {
    Error::new("invalid-plan-graph", message, Pos(1, 1))
}

impl PlanGraph {
    pub fn from_document(doc: &Document) -> Result<Self> {
        if doc
            .sections
            .iter()
            .any(|s| matches!(s, Section::Data { .. } | Section::Ui(_)))
        {
            return Err(unsupported(
                Pos(1, 1),
                "only schema and plan sections are supported by this target",
            ));
        }
        let mut names = BTreeSet::new();
        let mut plans = Vec::new();
        for p in doc.plans() {
            let name = p
                .name
                .clone()
                .ok_or_else(|| unsupported(p.at, "a named plan is required"))?;
            if !names.insert(name.clone()) {
                return Err(invalid(format!("duplicate plan {name}")));
            }
            let input = p
                .input
                .clone()
                .ok_or_else(|| unsupported(p.at, "explicit input is required"))?;
            let output = p
                .output
                .clone()
                .ok_or_else(|| unsupported(p.at, "explicit output is required"))?;
            let mut nodes = Vec::new();
            let entry = lower(&p.body, None, &mut nodes)?;
            plans.push(GraphPlan {
                name,
                input,
                output,
                entry,
                nodes,
            });
        }
        if plans.is_empty() {
            return Err(invalid("no plans"));
        }
        let graph = Self {
            types: doc.types().cloned().collect(),
            plans,
        };
        graph.validate()?;
        Ok(graph)
    }

    /// Check graph structure and the non-recursive nested-plan call graph.
    /// Rust checks types of the ports during compilation; no second assignability checker.
    pub fn validate(&self) -> Result<()> {
        let mut types = BTreeSet::new();
        for decl in &self.types {
            validate_type_name(&decl.name)?;
            if !types.insert(&decl.name) {
                return Err(invalid("duplicate type declaration"));
            }
            validate_type(&decl.ty)?;
        }
        if self.plans.is_empty() {
            return Err(invalid("no plans"));
        }
        let mut plans = BTreeMap::new();
        for p in &self.plans {
            validate_ident(&p.name)?;
            validate_type(&p.input)?;
            validate_type(&p.output)?;
            if plans.insert(p.name.as_str(), p).is_some() {
                return Err(invalid("duplicate plan"));
            }
            p.statements()?;
            let mut steps = BTreeSet::new();
            for node in &p.nodes {
                let step = match node {
                    GraphNode::Call { step, .. }
                    | GraphNode::Approval { step, .. }
                    | GraphNode::Return { step, .. } => step,
                    _ => continue,
                };
                if !is_ident(step) || !steps.insert(step) {
                    return Err(invalid("invalid or duplicate durable step identity"));
                }
            }
        }
        fn visit<'a>(
            name: &'a str,
            plans: &BTreeMap<&'a str, &'a GraphPlan>,
            active: &mut BTreeSet<&'a str>,
            done: &mut BTreeSet<&'a str>,
        ) -> Result<()> {
            if done.contains(name) {
                return Ok(());
            }
            if !active.insert(name) {
                return Err(invalid(format!("recursive plan call: {name}")));
            }
            let p = plans
                .get(name)
                .ok_or_else(|| invalid(format!("unknown plan {name}")))?;
            for node in &p.nodes {
                if let GraphNode::Call { plan, .. } = node {
                    let child = plans
                        .get(plan.as_str())
                        .ok_or_else(|| invalid(format!("unknown plan {plan}")))?;
                    visit(&child.name, plans, active, done)?;
                }
            }
            active.remove(name);
            done.insert(name);
            Ok(())
        }
        let mut done = BTreeSet::new();
        for name in plans.keys() {
            visit(name, &plans, &mut BTreeSet::new(), &mut done)?;
        }
        Ok(())
    }

    /// Canonical Figlet text derived from edges, not from retained source text.
    pub fn to_figlet(&self) -> Result<String> {
        self.validate()?;
        let mut out = String::new();
        if !self.types.is_empty() {
            out.push_str("@mode schema\n");
            for t in &self.types {
                out.push_str(&format!("{t}\n"));
            }
        }
        for p in &self.plans {
            out.push_str(&format!(
                "\n@mode plan {}\n@input {}\n@output {}\n",
                p.name, p.input, p.output
            ));
            print_block(&p.statements()?, 0, &mut out)?;
        }
        // Types and expressions are editable AST values. Refuse any representation
        // that cannot be read back by the real Figlet parser rather than emitting
        // an invalid program that only the Rust backend happens to understand.
        crate::parse(&out).map_err(|e| invalid(format!("printed plan cannot be parsed: {e}")))?;
        Ok(out)
    }
}

fn lower(
    stmts: &[Stmt],
    stop: Option<NodeId>,
    nodes: &mut Vec<GraphNode>,
) -> Result<Option<NodeId>> {
    let mut next = stop;
    for (i, s) in stmts.iter().enumerate().rev() {
        let node = match &s.kind {
            StmtKind::Let { name, value } => GraphNode::Let {
                name: name.clone(),
                value: value.clone(),
                next,
            },
            StmtKind::Call {
                id,
                tool,
                args: Some(args),
                bind: Some(bind),
            } if tool.starts_with("plan.") => GraphNode::Call {
                step: id.clone(),
                plan: tool[5..].to_string(),
                args: args.clone(),
                bind: bind.clone(),
                next,
            },
            StmtKind::Approval { id, prompt, bind } => GraphNode::Approval {
                step: id.clone(),
                prompt: prompt.clone(),
                bind: bind.clone(),
                next,
            },
            StmtKind::If {
                test,
                then,
                otherwise,
            } => {
                let yes = lower(then, next, nodes)?;
                let no = lower(otherwise, next, nodes)?;
                GraphNode::Branch {
                    test: test.clone(),
                    yes,
                    no,
                    join: next,
                }
            }
            StmtKind::Return {
                id,
                value: Output::Expr(value),
            } => {
                if i + 1 != stmts.len() {
                    return Err(unsupported(s.at, "statements after return"));
                }
                GraphNode::Return {
                    step: id.clone(),
                    value: value.clone(),
                }
            }
            _ => {
                return Err(unsupported(
                    s.at,
                    "graph supports let, if/else, named plan calls, approval and value return only",
                ));
            }
        };
        let id = nodes.len();
        nodes.push(node);
        next = Some(id);
    }
    Ok(next)
}

impl GraphPlan {
    pub fn statements(&self) -> Result<Vec<Stmt>> {
        self.validate_edges()?;
        let mut seen = BTreeSet::new();
        let (stmts, _) = self.block(self.entry, None, &mut seen, 0)?;
        if seen.len() != self.nodes.len() {
            return Err(invalid("unreachable graph node"));
        }
        Ok(stmts)
    }

    // Branch.join is structural metadata, not an executable edge. Traverse only real
    // successors so a join cannot make dead code appear reachable. The explicit work
    // stack also handles long straight-line graphs without blowing the call stack.
    fn validate_edges(&self) -> Result<()> {
        let mut states = vec![0u8; self.nodes.len()];
        let mut work = Vec::new();
        if let Some(entry) = self.entry {
            work.push((entry, false));
        }
        while let Some((id, exit)) = work.pop() {
            let state = states.get_mut(id).ok_or_else(|| invalid("missing node"))?;
            if exit {
                *state = 2;
                continue;
            }
            match *state {
                1 => return Err(invalid("cycle in executable graph")),
                2 => continue,
                _ => *state = 1,
            }
            work.push((id, true));
            match &self.nodes[id] {
                GraphNode::Let { next, .. }
                | GraphNode::Call { next, .. }
                | GraphNode::Approval { next, .. } => {
                    if let Some(next) = next {
                        work.push((*next, false));
                    }
                }
                GraphNode::Branch { yes, no, join, .. } => {
                    if join.is_some_and(|j| j >= self.nodes.len()) {
                        return Err(invalid("missing branch join"));
                    }
                    if let Some(no) = no {
                        work.push((*no, false));
                    }
                    if let Some(yes) = yes {
                        work.push((*yes, false));
                    }
                }
                GraphNode::Return { .. } => {}
            }
        }
        if states.contains(&0) {
            return Err(invalid("unreachable graph node"));
        }
        Ok(())
    }

    // Return true only if this block has a path that falls through to its stop.
    fn block(
        &self,
        mut at: Option<NodeId>,
        stop: Option<NodeId>,
        seen: &mut BTreeSet<NodeId>,
        depth: usize,
    ) -> Result<(Vec<Stmt>, bool)> {
        if depth > 128 {
            return Err(invalid("graph nesting exceeds parser limit"));
        }
        let mut out = Vec::new();
        let mut bindings = BTreeSet::new();
        while at != stop {
            let id = at.ok_or_else(|| invalid("path ends before its join"))?;
            if !seen.insert(id) {
                return Err(invalid("cycle or overlapping branch"));
            }
            let node = self.nodes.get(id).ok_or_else(|| invalid("missing node"))?;
            let bind = match node {
                GraphNode::Let { name, .. } => Some(name),
                GraphNode::Call { bind, .. } | GraphNode::Approval { bind, .. } => Some(bind),
                _ => None,
            };
            if let Some(name) = bind {
                validate_binding(name)?;
                if !bindings.insert(name) {
                    return Err(invalid(format!("duplicate binding {name}")));
                }
            }
            let kind = match node {
                GraphNode::Let { name, value, next } => {
                    print_expr(value)?;
                    at = *next;
                    StmtKind::Let {
                        name: name.clone(),
                        value: value.clone(),
                    }
                }
                GraphNode::Call {
                    step,
                    plan,
                    args,
                    bind,
                    next,
                } => {
                    validate_ident(plan)?;
                    print_expr(args)?;
                    at = *next;
                    StmtKind::Call {
                        id: step.clone(),
                        tool: format!("plan.{plan}"),
                        args: Some(args.clone()),
                        bind: Some(bind.clone()),
                    }
                }
                GraphNode::Approval {
                    step,
                    prompt,
                    bind,
                    next,
                } => {
                    print_expr(prompt)?;
                    at = *next;
                    StmtKind::Approval {
                        id: step.clone(),
                        prompt: prompt.clone(),
                        bind: bind.clone(),
                    }
                }
                GraphNode::Branch {
                    test,
                    yes,
                    no,
                    join,
                } => {
                    print_expr(test)?;
                    if *yes == *join {
                        return Err(invalid("empty true branch"));
                    }
                    let (then, yes_falls) = self.block(*yes, *join, seen, depth + 1)?;
                    let (otherwise, no_falls) = self.block(*no, *join, seen, depth + 1)?;
                    let kind = StmtKind::If {
                        test: test.clone(),
                        then,
                        otherwise,
                    };
                    if !yes_falls && !no_falls {
                        // A join equal to the enclosing stop is only a shared outer
                        // continuation, not a local edge. Otherwise neither branch
                        // can reach the purported local join.
                        if join.is_some() && *join != stop {
                            return Err(invalid("neither branch reaches its join"));
                        }
                        out.push(Stmt { at: test.at, kind });
                        return Ok((out, false));
                    }
                    at = *join;
                    kind
                }
                GraphNode::Return { step, value } => {
                    print_expr(value)?;
                    out.push(Stmt {
                        at: value.at,
                        kind: StmtKind::Return {
                            id: step.clone(),
                            value: Output::Expr(value.clone()),
                        },
                    });
                    return Ok((out, false));
                }
            };
            let at = match node {
                GraphNode::Let { value, .. } | GraphNode::Return { value, .. } => value.at,
                GraphNode::Call { args, .. } => args.at,
                GraphNode::Approval { prompt, .. } => prompt.at,
                GraphNode::Branch { test, .. } => test.at,
            };
            out.push(Stmt { at, kind });
        }
        Ok((out, true))
    }
}

fn is_ident(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn validate_ident(name: &str) -> Result<()> {
    if !is_ident(name) {
        return Err(invalid(format!("invalid identifier {name:?}")));
    }
    Ok(())
}

fn validate_binding(name: &str) -> Result<()> {
    validate_ident(name)?;
    if matches!(name, "true" | "false" | "null") {
        return Err(invalid(format!("reserved literal name {name}")));
    }
    Ok(())
}

fn validate_type_name(name: &str) -> Result<()> {
    validate_ident(name)?;
    if !name.starts_with(|c: char| c.is_ascii_uppercase()) {
        return Err(invalid(format!(
            "type name starts with an uppercase letter: {name}"
        )));
    }
    Ok(())
}

fn validate_type(ty: &Type) -> Result<()> {
    match ty {
        Type::Ref { name, .. } => validate_type_name(name)?,
        Type::Object { fields } => {
            let mut names = BTreeSet::new();
            for field in fields {
                if !names.insert(&field.name) {
                    return Err(invalid(format!("duplicate type field {}", field.name)));
                }
                validate_type(&field.ty)?;
            }
        }
        Type::Array { item } => validate_type(item)?,
        Type::Union { members } => {
            if members.len() < 2 {
                return Err(invalid("union requires at least two members"));
            }
            for ty in members {
                validate_type(ty)?;
            }
        }
        Type::Prim { .. } | Type::Literal { .. } => {}
    }
    Ok(())
}

fn print_expr(e: &Expr) -> Result<String> {
    Ok(match &e.kind {
        ExprKind::Literal { value }
            if value.is_boolean() || value.is_i64() || value.is_string() =>
        {
            const MAX_INT: i64 = 9_007_199_254_740_991;
            if value
                .as_i64()
                .is_some_and(|v| !(-MAX_INT..=MAX_INT).contains(&v))
            {
                return Err(invalid("integer is outside Figlet's exact integer domain"));
            }
            // JSON escaping handles the quote, slash, control and Unicode forms;
            // additionally escape interpolation delimiters in Figlet string literals.
            if value.is_string() {
                value.to_string().replace('{', "\\{").replace('}', "\\}")
            } else {
                value.to_string()
            }
        }
        ExprKind::Name { name } => {
            validate_binding(name)?;
            name.clone()
        }
        ExprKind::Field { object, name } => {
            validate_ident(name)?;
            if !matches!(
                object.kind,
                ExprKind::Name { .. } | ExprKind::Field { .. } | ExprKind::Call { .. }
            ) {
                return Err(invalid("field path has a non-path expression root"));
            }
            format!("{}.{}", print_expr(object)?, name)
        }
        ExprKind::Map { entries } => {
            let mut fields = Vec::new();
            let mut names = BTreeSet::new();
            for entry in entries {
                if !names.insert(&entry.key) {
                    return Err(invalid(format!("duplicate map key {}", entry.key)));
                }
                if !is_key(&entry.key) {
                    return Err(unsupported(e.at, "unsupported record field"));
                }
                fields.push(format!("{}: {}", entry.key, print_expr(&entry.value)?));
            }
            format!("{{ {} }}", fields.join(", "))
        }
        ExprKind::Call { op, args } => {
            let valid = match op.as_str() {
                "not" | "len" => args.len() == 1,
                "eq" | "ne" | "gt" | "gte" | "lt" | "lte" | "sub" | "mul" | "div" => {
                    args.len() == 2
                }
                "and" | "or" | "add" => args.len() >= 2,
                _ => false,
            };
            if !valid {
                return Err(invalid(format!("invalid operator or arity: {op}")));
            }
            let args = args.iter().map(print_expr).collect::<Result<Vec<_>>>()?;
            format!("({op} {})", args.join(" "))
        }
        _ => {
            return Err(unsupported(
                e.at,
                "expression not supported by first target",
            ));
        }
    })
}

fn print_block(stmts: &[Stmt], depth: usize, out: &mut String) -> Result<()> {
    let pad = "  ".repeat(depth);
    for s in stmts {
        match &s.kind {
            StmtKind::Let { name, value } => {
                out.push_str(&format!("{pad}let {name} = {}\n", print_expr(value)?))
            }
            StmtKind::Call {
                id,
                tool,
                args: Some(args),
                bind: Some(bind),
            } => out.push_str(&format!(
                "{pad}= @step({id}) let ({tool} {}) as |{bind}|\n",
                print_expr(args)?
            )),
            StmtKind::Approval { id, prompt, bind } => out.push_str(&format!(
                "{pad}= @step({id}) await_approval {} as |{bind}|\n",
                print_expr(prompt)?
            )),
            StmtKind::If {
                test,
                then,
                otherwise,
            } => {
                out.push_str(&format!("{pad}if {}\n", print_expr(test)?));
                print_block(then, depth + 1, out)?;
                if !otherwise.is_empty() {
                    out.push_str(&format!("{pad}else\n"));
                    print_block(otherwise, depth + 1, out)?;
                }
            }
            StmtKind::Return {
                id,
                value: Output::Expr(value),
            } => out.push_str(&format!(
                "{pad}= @step({id}) return {}\n",
                print_expr(value)?
            )),
            _ => return Err(unsupported(s.at, "unsupported statement")),
        }
    }
    Ok(())
}
