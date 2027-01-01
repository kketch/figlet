//! A deliberately narrow explicit continuation compiler. A generated enum has
//! one typed variant for each graph node and each outstanding approval. It
//! carries lexical values, not a replay log or a dynamically typed stack.
use crate::Result;
use crate::ast::*;
use crate::plan_graph::{GraphNode, GraphPlan, NodeId, PlanGraph};
use crate::rust_target::{Types, emit_record, err, expr, ident, ty};
use std::collections::{BTreeMap, BTreeSet};

type Env = BTreeMap<String, Type>;

// Discover only the storage shape of captured bindings. The Rust compiler
// validates all actual expressions, assignments, conditions and returns.
fn storage_type(e: &Expr, env: &Env, decls: &Types<'_>) -> Result<Type> {
    match &e.kind {
        ExprKind::Literal { value } if value.is_boolean() => Ok(Prim::Bool.into()),
        ExprKind::Literal { value } if value.is_i64() => Ok(Prim::Int.into()),
        ExprKind::Literal { value } if value.is_string() => Ok(Prim::Str.into()),
        ExprKind::Name { name } => env
            .get(name)
            .cloned()
            .ok_or_else(|| err(e.at, "unknown captured binding")),
        ExprKind::Field { object, name } => {
            let Type::Ref { name: record, .. } = storage_type(object, env, decls)? else {
                return Err(err(e.at, "capture a field of a named record"));
            };
            let Some(Type::Object { fields }) = decls.get(record.as_str()) else {
                return Err(err(e.at, "unknown captured record"));
            };
            fields
                .iter()
                .find(|f| f.name == *name && !f.optional)
                .map(|f| f.ty.clone())
                .ok_or_else(|| err(e.at, "unknown or optional captured field"))
        }
        ExprKind::Call { op, .. } if matches!(op.as_str(), "not" | "and" | "or" | "eq" | "ne") => {
            Ok(Prim::Bool.into())
        }
        _ => Err(err(
            e.at,
            "continuation capture requires a primitive, a named binding or record field, or a boolean operator",
        )),
    }
}

fn analyse(
    p: &GraphPlan,
    mut at: Option<NodeId>,
    stop: Option<NodeId>,
    mut env: Env,
    environments: &mut [Option<Env>],
    decls: &Types<'_>,
) -> Result<bool> {
    while at != stop {
        let id = at.ok_or_else(|| err(Pos(1, 1), "path ends without a return"))?;
        if environments[id].replace(env.clone()).is_some() {
            return Err(err(Pos(1, 1), "overlapping continuation blocks"));
        }
        match &p.nodes[id] {
            GraphNode::Let { name, value, next } => {
                let shape = storage_type(value, &env, decls)?;
                ty(&shape)?;
                env.insert(name.clone(), shape);
                at = *next;
            }
            GraphNode::Approval { bind, next, .. } => {
                env.insert(bind.clone(), Prim::Bool.into());
                at = *next;
            }
            GraphNode::Branch { yes, no, join, .. } => {
                let a = analyse(p, *yes, *join, env.clone(), environments, decls)?;
                let b = analyse(p, *no, *join, env.clone(), environments, decls)?;
                if !a && !b {
                    return Ok(false);
                }
                at = *join;
            }
            GraphNode::Return { .. } => return Ok(false),
            GraphNode::Call { .. } => {
                return Err(err(
                    Pos(1, 1),
                    "nested plans need a typed call continuation; not implemented",
                ));
            }
        }
    }
    Ok(true)
}

fn field_names(env: &Env) -> Result<String> {
    env.keys()
        .map(|name| ident("v_", name, Pos(1, 1)))
        .collect::<Result<Vec<_>>>()
        .map(|names| names.join(", "))
}
fn field_types(env: &Env) -> Result<String> {
    env.iter()
        .map(|(name, t)| Ok(format!("{}: {}", ident("v_", name, Pos(1, 1))?, ty(t)?)))
        .collect::<Result<Vec<_>>>()
        .map(|fields| fields.join(", "))
}
fn transition(to: Option<NodeId>, envs: &[Option<Env>]) -> Result<String> {
    let id = to.ok_or_else(|| err(Pos(1, 1), "every continuation path must end in return"))?;
    Ok(format!(
        "State::At{id} {{ {} }}",
        field_names(
            envs[id]
                .as_ref()
                .ok_or_else(|| err(Pos(1, 1), "missing target environment"))?
        )?
    ))
}
fn wait_pattern(id: usize, env: &Env) -> Result<String> {
    Ok(format!(
        "State::Wait{id} {{ {}, pending_prompt }}",
        field_names(env)?
    ))
}
fn codecs(out: &mut String, pattern: &str, tag: usize, env: &Env, waiting: bool) -> Result<()> {
    out.push_str(&format!("{pattern} => {{ ({tag}i64).encode(out)?;"));
    for name in env.keys() {
        out.push_str(&format!("{}.encode(out)?;", ident("v_", name, Pos(1, 1))?));
    }
    if waiting {
        out.push_str("pending_prompt.encode(out)?;");
    }
    out.push_str("Ok(()) },\n");
    Ok(())
}
fn decoded_fields(env: &Env) -> Result<String> {
    Ok(env
        .keys()
        .map(|name| {
            Ok(format!(
                "{}: Codec::decode(input)?",
                ident("v_", name, Pos(1, 1))?
            ))
        })
        .collect::<Result<Vec<_>>>()?
        .join(", "))
}

pub fn to_continuation_rust(graph: &PlanGraph) -> Result<String> {
    graph.validate()?;
    let [p] = graph.plans.as_slice() else {
        return Err(err(
            Pos(1, 1),
            "the first continuation target accepts one root plan",
        ));
    };
    let entry = p
        .entry
        .ok_or_else(|| err(Pos(1, 1), "empty continuation"))?;
    let mut bindings = BTreeSet::from(["input"]);
    for node in &p.nodes {
        let bind = match node {
            GraphNode::Let { name, .. } => name,
            GraphNode::Approval { bind, .. } => bind,
            GraphNode::Call { .. } => {
                return Err(err(
                    Pos(1, 1),
                    "nested plans need a typed call continuation; not implemented",
                ));
            }
            _ => continue,
        };
        // Do not pretend a branch-local shadow can be captured and restored
        // without separate lexical slot IDs. The replay target is unchanged.
        if !bindings.insert(bind) {
            return Err(err(
                Pos(1, 1),
                "continuation target requires unique binding names across the plan",
            ));
        }
    }
    let decls: Types<'_> = graph
        .types
        .iter()
        .map(|d| (d.name.as_str(), &d.ty))
        .collect();
    let mut envs = vec![None; p.nodes.len()];
    let input = ty(&p.input)?;
    let output = ty(&p.output)?;
    let env = BTreeMap::from([("input".to_owned(), p.input.clone())]);
    if analyse(p, Some(entry), None, env, &mut envs, &decls)? {
        return Err(err(Pos(1, 1), "every continuation path must end in return"));
    }
    if envs.iter().any(Option::is_none) {
        return Err(err(Pos(1, 1), "missing reachable continuation environment"));
    }
    let n = p.nodes.len();
    let mut out = String::from(
        "// Generated by Figlet (experimental typed continuation target).\n#![allow(non_camel_case_types, unused_variables, dead_code)]\n",
    );
    for d in &graph.types {
        emit_record(d, true, &mut out)?;
    }
    out.push_str(&format!(
        "type PlanOutput = {output};\nconst PLAN_NAME:&str={:?};\nconst NODE_COUNT:i64={n};\n",
        p.name
    ));
    out.push_str("#[derive(Clone, Debug, PartialEq, Eq)]\nenum State {\n");
    for (id, node) in p.nodes.iter().enumerate() {
        let env = envs[id].as_ref().unwrap();
        let fields = field_types(env)?;
        out.push_str(&format!("At{id} {{ {fields} }},\n"));
        if matches!(node, GraphNode::Approval { .. }) {
            out.push_str(&format!(
                "Wait{id} {{ {fields}, pending_prompt: String }},\n"
            ));
        }
    }
    out.push_str("Done(PlanOutput),\n}\nimpl State {\nfn step(self)->Result<Self,StateError>{ Ok(match self {\n");
    for (id, node) in p.nodes.iter().enumerate() {
        let env = envs[id].as_ref().unwrap();
        out.push_str(&format!(
            "State::At{id} {{ {} }} => {{\n",
            field_names(env)?
        ));
        match node {
            GraphNode::Let { name, value, next } => out.push_str(&format!(
                "let {} = {};\n{}\n",
                ident("v_", name, value.at)?,
                expr(value, None, &decls)?,
                transition(*next, &envs)?
            )),
            GraphNode::Branch { test, yes, no, .. } => out.push_str(&format!(
                "if {} {{ {} }} else {{ {} }}\n",
                expr(test, None, &decls)?,
                transition(*yes, &envs)?,
                transition(*no, &envs)?
            )),
            GraphNode::Approval { prompt, .. } => out.push_str(&format!(
                "let pending_prompt:String={};\n{}\n",
                expr(prompt, None, &decls)?,
                wait_pattern(id, env)?
            )),
            GraphNode::Return { value, .. } => out.push_str(&format!(
                "State::Done({})\n",
                expr(value, Some(&p.output), &decls)?
            )),
            GraphNode::Call { .. } => unreachable!("calls rejected above"),
        }
        out.push_str("},\n");
    }
    out.push_str("_ => return Err(StateError::Divergence) }) }\nfn pending(&self)->Option<(&'static str,&str)>{match self {\n");
    let mut steps = Vec::new();
    for (id, node) in p.nodes.iter().enumerate() {
        if let GraphNode::Approval { step, .. } = node {
            let path = format!("{}/{step}", p.name);
            out.push_str(&format!(
                "State::Wait{id} {{ pending_prompt,.. }} => Some(({path:?},pending_prompt)),\n"
            ));
            steps.push(path);
        }
    }
    out.push_str(
        "_=>None } }\nfn accept(self,accepted:bool)->Result<Self,StateError>{Ok(match self {\n",
    );
    for (id, node) in p.nodes.iter().enumerate() {
        if let GraphNode::Approval { bind, next, .. } = node {
            let env = envs[id].as_ref().unwrap();
            out.push_str(&format!(
                "State::Wait{id} {{ {}, .. }} => {{ let {}=accepted; {} }},\n",
                field_names(env)?,
                ident("v_", bind, Pos(1, 1))?,
                transition(*next, &envs)?
            ));
        }
    }
    out.push_str("_ => return Err(StateError::WrongApproval) }) }\n}\nimpl Codec for State {\nfn encode(&self,out:&mut Vec<u8>)->Result<(),StateError>{match self {\n");
    for (id, node) in p.nodes.iter().enumerate() {
        let env = envs[id].as_ref().unwrap();
        codecs(
            &mut out,
            &format!("State::At{id} {{ {} }}", field_names(env)?),
            id,
            env,
            false,
        )?;
        if matches!(node, GraphNode::Approval { .. }) {
            codecs(&mut out, &wait_pattern(id, env)?, n + id, env, true)?;
        }
    }
    out.push_str(&format!("State::Done(value) => {{ ({}i64).encode(out)?; value.encode(out) }}\n}} }}\nfn decode(input:&mut &[u8])->Result<Self,StateError>{{Ok(match i64::decode(input)? {{\n",2*n));
    for (id, node) in p.nodes.iter().enumerate() {
        let env = envs[id].as_ref().unwrap();
        let fields = decoded_fields(env)?;
        out.push_str(&format!("{id} => State::At{id} {{ {fields} }},\n"));
        if matches!(node, GraphNode::Approval { .. }) {
            out.push_str(&format!(
                "{} => State::Wait{id} {{ {fields}, pending_prompt:Codec::decode(input)? }},\n",
                n + id
            ));
        }
    }
    out.push_str(&format!("{}=>State::Done(Codec::decode(input)?),\n_=>return Err(StateError::BadCheckpoint) }}) }} }}\n",2*n));
    out.push_str("fn known_step(step:&str)->bool { ");
    if steps.is_empty() {
        out.push_str("false");
    } else {
        out.push_str(&format!(
            "matches!(step,{})",
            steps
                .iter()
                .map(|s| format!("{s:?}"))
                .collect::<Vec<_>>()
                .join("|")
        ));
    }
    out.push_str(" }\n");
    let start = ident("start_", &p.name, Pos(1, 1))?;
    let advance = ident("advance_", &p.name, Pos(1, 1))?;
    out.push_str(&format!("pub fn {start}(run_id:String,input:{input})->Result<Checkpoint,StateError>{{Checkpoint::start(run_id,State::At{entry}{{v_input:input}})}}\npub fn {advance}(checkpoint:&mut Checkpoint)->Result<Run<{output}>,StateError>{{checkpoint.advance()}}\n"));
    let runtime = concat!(
        include_str!("continuation_header.inc"),
        include_str!("checkpoint_codec.inc"),
        include_str!("continuation_runtime.inc")
    );
    let version = format!("figlet-continuation-v1\n{out}\n{runtime}");
    out.push_str(&format!("const PLAN_VERSION:&str={version:?};\n"));
    out.push_str(runtime);
    Ok(out)
}
