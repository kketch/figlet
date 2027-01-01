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
        let mut plans = BTreeMap::new();
        for p in &self.plans {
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
                if step.is_empty()
                    || !step.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    || !steps.insert(step)
                {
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
        let mut seen = BTreeSet::new();
        let stmts = self.block(self.entry, None, &mut seen)?;
        if seen.len() != self.nodes.len() {
            return Err(invalid("unreachable graph node"));
        }
        Ok(stmts)
    }

    fn block(
        &self,
        mut at: Option<NodeId>,
        stop: Option<NodeId>,
        seen: &mut BTreeSet<NodeId>,
    ) -> Result<Vec<Stmt>> {
        let mut out = Vec::new();
        while at != stop {
            let id = at.ok_or_else(|| invalid("path ends before its join"))?;
            if !seen.insert(id) {
                return Err(invalid("cycle or overlapping branch"));
            }
            let node = self.nodes.get(id).ok_or_else(|| invalid("missing node"))?;
            let kind = match node {
                GraphNode::Let { name, value, next } => {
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
                    if *yes == *join {
                        return Err(invalid("empty true branch"));
                    }
                    let then = self.block(*yes, *join, seen)?;
                    let otherwise = self.block(*no, *join, seen)?;
                    at = *join;
                    StmtKind::If {
                        test: test.clone(),
                        then,
                        otherwise,
                    }
                }
                GraphNode::Return { step, value } => {
                    out.push(Stmt {
                        at: value.at,
                        kind: StmtKind::Return {
                            id: step.clone(),
                            value: Output::Expr(value.clone()),
                        },
                    });
                    return Ok(out);
                }
            };
            out.push(Stmt {
                at: Pos(1, 1),
                kind,
            });
        }
        Ok(out)
    }
}

fn print_expr(e: &Expr) -> Result<String> {
    Ok(match &e.kind {
        ExprKind::Literal { value }
            if value.is_boolean() || value.is_i64() || value.is_string() =>
        {
            if let Some(s) = value.as_str()
                && (s.contains('{') || s.contains('}'))
            {
                return Err(unsupported(e.at, "braces in strings not supported"));
            }
            value.to_string()
        }
        ExprKind::Name { name } => name.clone(),
        ExprKind::Field { object, name } => format!("{}.{}", print_expr(object)?, name),
        ExprKind::Map { entries } => {
            let mut fields = Vec::new();
            for entry in entries {
                if !is_key(&entry.key) {
                    return Err(unsupported(e.at, "unsupported record field"));
                }
                fields.push(format!("{}: {}", entry.key, print_expr(&entry.value)?));
            }
            format!("{{ {} }}", fields.join(", "))
        }
        ExprKind::Call { op, args } => {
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
                tool,
                args: Some(args),
                bind: Some(bind),
                ..
            } => out.push_str(&format!(
                "{pad}= let ({tool} {}) as |{bind}|\n",
                print_expr(args)?
            )),
            StmtKind::Approval { prompt, bind, .. } => out.push_str(&format!(
                "{pad}= await_approval {} as |{bind}|\n",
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
                value: Output::Expr(value),
                ..
            } => out.push_str(&format!("{pad}= return {}\n", print_expr(value)?)),
            _ => return Err(unsupported(s.at, "unsupported statement")),
        }
    }
    Ok(())
}
