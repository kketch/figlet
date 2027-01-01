//! Experimental Cloudflare Dynamic Workflows target for the pure `PlanGraph` subset.
//!
//! Lowers a validated [`PlanGraph`] into a deterministic [`WorkflowModule`] IR and renders
//! TypeScript `WorkflowEntrypoint` classes compatible with both standalone Cloudflare Workflows
//! and `@cloudflare/dynamic-workflows` Dynamic Workers.
use crate::ast::*;
use crate::plan_graph::{GraphPlan, PlanGraph};
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

/// Maximum step name length documented for Cloudflare Workflows (`step.do` / `sleep` / `waitForEvent`).
pub const MAX_STEP_NAME_LEN: usize = 256;
/// Recommended maximum per-attempt `step.do` timeout (Rules of Workflows: 30 minutes or less).
pub const MAX_STEP_TIMEOUT_MS: u64 = 30 * 60 * 1000;
/// Maximum retries per step documented in Workflows Limits.
pub const MAX_RETRY_LIMIT: u32 = 10_000;
/// Maximum `step.waitForEvent` `type` length documented in Workflows Events and parameters.
pub const MAX_EVENT_TYPE_LEN: usize = 100;
/// Conservative upper bound for `step.sleep` and `step.waitForEvent` timeout duration (5 years).
pub const MAX_WAIT_DURATION_MS: u64 = 5 * 365 * 24 * 60 * 60 * 1000;
/// Minimum `step.waitForEvent` timeout duration (1 second).
pub const MIN_EVENT_TIMEOUT_MS: u64 = 1_000;
/// Maximum non-stream serialized step result size (1 MiB) documented in Workflows Limits.
pub const MAX_STEP_RESULT_BYTES: usize = 1_048_576;
/// Safe IEEE-754 integer bounds for JavaScript/TypeScript `number` values (matching Figlet's 53-bit rule).
pub const MAX_SAFE_INT: i64 = 9_007_199_254_740_991;
pub const MIN_SAFE_INT: i64 = -9_007_199_254_740_991;

fn err(at: Pos, message: impl Into<String>) -> Error {
    Error::new("cf-workflows-unsupported", message, at)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backoff {
    Constant,
    Linear,
    Exponential,
}

impl Backoff {
    pub fn as_str(self) -> &'static str {
        match self {
            Backoff::Constant => "constant",
            Backoff::Linear => "linear",
            Backoff::Exponential => "exponential",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryConfig {
    pub limit: u32,
    pub delay_ms: u64,
    pub backoff: Backoff,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepConfig {
    pub retries: RetryConfig,
    pub timeout_ms: u64,
}

impl Default for StepConfig {
    /// Matches Cloudflare Workflows documented defaults:
    /// 5 retries, 10s delay, exponential backoff, and a 10-minute per-attempt timeout.
    fn default() -> Self {
        Self {
            retries: RetryConfig {
                limit: 5,
                delay_ms: 10_000,
                backoff: Backoff::Exponential,
            },
            timeout_ms: 10 * 60 * 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowModule {
    pub types: Vec<WorkflowTypeDecl>,
    pub workflows: Vec<WorkflowDef>,
    pub default_step_config: StepConfig,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowTypeDecl {
    pub name: String,
    pub fields: Vec<WorkflowField>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowField {
    pub name: String,
    pub ty: WorkflowType,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WorkflowType {
    Bool,
    Int,
    Str,
    Ref(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowDef {
    pub name: String,
    pub class_name: String,
    pub input: WorkflowType,
    pub output: WorkflowType,
    pub body: Vec<WorkflowStmt>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WorkflowStmt {
    Let {
        name: String,
        value: WorkflowExpr,
    },
    /// Durable `step.do(name, config, callback)` binding its serialized result to `bind`.
    StepDo {
        step: String,
        config: StepConfig,
        value: WorkflowExpr,
        bind: String,
    },
    /// Durable `step.sleep(name, duration)` (does not count toward the Workflow step limit).
    Sleep {
        step: String,
        duration_ms: u64,
    },
    /// Durable `step.waitForEvent(name, { type, timeout })` binding event `payload` to `bind`.
    WaitForEvent {
        step: String,
        event_type: String,
        timeout_ms: u64,
        bind: String,
    },
    /// Calls a non-recursive workflow helper directly with a deterministic step prefix so inner
    /// durable steps are never nested inside an outer `step.do()`.
    CallWorkflow {
        step: String,
        workflow: String,
        args: WorkflowExpr,
        bind: String,
    },
    If {
        test: WorkflowExpr,
        then: Vec<WorkflowStmt>,
        otherwise: Vec<WorkflowStmt>,
    },
    /// Durable return wrapped in `step.do(name, config, async () => value)`.
    Return {
        step: String,
        config: StepConfig,
        value: WorkflowExpr,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum WorkflowExpr {
    Bool(bool),
    Int(i64),
    Str(String),
    Var(String),
    Field {
        object: Box<WorkflowExpr>,
        name: String,
    },
    Record {
        type_name: String,
        fields: Vec<(String, WorkflowExpr)>,
    },
    Not(Box<WorkflowExpr>),
    And(Box<WorkflowExpr>, Box<WorkflowExpr>),
    Or(Box<WorkflowExpr>, Box<WorkflowExpr>),
    Eq(Box<WorkflowExpr>, Box<WorkflowExpr>),
    Ne(Box<WorkflowExpr>, Box<WorkflowExpr>),
}

/// Lowers a `PlanGraph` to a validated Cloudflare Workflows IR using default step config.
pub fn to_workflow_ir(graph: &PlanGraph) -> Result<WorkflowModule> {
    to_workflow_ir_with_config(graph, StepConfig::default())
}

/// Lowers a `PlanGraph` to a validated Cloudflare Workflows IR using the given default step config.
pub fn to_workflow_ir_with_config(
    graph: &PlanGraph,
    default_step_config: StepConfig,
) -> Result<WorkflowModule> {
    graph.validate()?;
    validate_step_config(&default_step_config, Pos(1, 1))?;

    let mut decls = BTreeMap::new();
    let mut types = Vec::new();
    for d in &graph.types {
        validate_ident(&d.name, d.at)?;
        if decls.insert(d.name.as_str(), &d.ty).is_some() {
            return Err(err(d.at, format!("duplicate declaration `{}`", d.name)));
        }
        let Type::Object { fields } = &d.ty else {
            return Err(err(d.at, "only named record declarations are supported"));
        };
        let mut seen = BTreeSet::new();
        let mut wf_fields = Vec::with_capacity(fields.len());
        for f in fields {
            if f.optional {
                return Err(err(d.at, "optional fields are unsupported"));
            }
            if !is_key(&f.name) {
                return Err(err(d.at, format!("unsupported field name `{}`", f.name)));
            }
            if !seen.insert(&f.name) {
                return Err(err(d.at, format!("duplicate field `{}`", f.name)));
            }
            wf_fields.push(WorkflowField {
                name: f.name.clone(),
                ty: lower_type(&f.ty)?,
            });
        }
        types.push(WorkflowTypeDecl {
            name: d.name.clone(),
            fields: wf_fields,
        });
    }

    let mut plans = BTreeMap::new();
    for p in &graph.plans {
        validate_ident(&p.name, Pos(1, 1))?;
        plans.insert(p.name.as_str(), p);
    }

    let mut workflows = Vec::with_capacity(graph.plans.len());
    for p in &graph.plans {
        let input = lower_type(&p.input)?;
        let output = lower_type(&p.output)?;
        let body = lower_block(
            &p.statements()?,
            &p.output,
            &decls,
            &plans,
            &default_step_config,
        )?;
        workflows.push(WorkflowDef {
            name: p.name.clone(),
            class_name: format!("Wf_{}", p.name),
            input,
            output,
            body,
        });
    }

    let module = WorkflowModule {
        types,
        workflows,
        default_step_config,
    };
    validate_module(&module)?;
    Ok(module)
}

/// Generates deterministic TypeScript Worker source from a `PlanGraph`.
pub fn to_cf_workflow(graph: &PlanGraph) -> Result<String> {
    render_typescript(&to_workflow_ir(graph)?)
}

/// Generates deterministic TypeScript Worker source from a `PlanGraph` with custom step config.
pub fn to_cf_workflow_with_config(
    graph: &PlanGraph,
    default_step_config: StepConfig,
) -> Result<String> {
    render_typescript(&to_workflow_ir_with_config(graph, default_step_config)?)
}

/// Validates a [`WorkflowModule`] against Cloudflare Workflows constraints and acyclicity.
pub fn validate_module(module: &WorkflowModule) -> Result<()> {
    validate_step_config(&module.default_step_config, Pos(1, 1))?;

    let mut type_names = BTreeSet::new();
    for decl in &module.types {
        validate_ident(&decl.name, Pos(1, 1))?;
        if !type_names.insert(decl.name.as_str()) {
            return Err(err(
                Pos(1, 1),
                format!("duplicate type declaration `{}`", decl.name),
            ));
        }
        let mut field_names = BTreeSet::new();
        for field in &decl.fields {
            if !is_key(&field.name) {
                return Err(err(
                    Pos(1, 1),
                    format!("unsupported field name `{}`", field.name),
                ));
            }
            if !field_names.insert(field.name.as_str()) {
                return Err(err(Pos(1, 1), format!("duplicate field `{}`", field.name)));
            }
        }
    }

    for decl in &module.types {
        for field in &decl.fields {
            validate_wf_type(&field.ty, &type_names)?;
        }
    }

    let mut workflows = BTreeMap::new();
    let mut class_names = BTreeSet::new();
    for wf in &module.workflows {
        validate_ident(&wf.name, Pos(1, 1))?;
        validate_ident(&wf.class_name, Pos(1, 1))?;
        validate_wf_type(&wf.input, &type_names)?;
        validate_wf_type(&wf.output, &type_names)?;
        if workflows.insert(wf.name.as_str(), wf).is_some() {
            return Err(err(Pos(1, 1), format!("duplicate workflow `{}`", wf.name)));
        }
        if !class_names.insert(wf.class_name.as_str()) {
            return Err(err(
                Pos(1, 1),
                format!("duplicate workflow class `{}`", wf.class_name),
            ));
        }
    }

    for wf in &module.workflows {
        let mut steps = BTreeSet::new();
        validate_stmts(&wf.body, &workflows, &type_names, &mut steps)?;
    }

    // Verify call graph is acyclic and every reachable step name fits within Cloudflare's 256-char limit.
    let mut max_suffix = BTreeMap::new();
    for wf in &module.workflows {
        let suffix = compute_max_step_suffix(
            wf.name.as_str(),
            &workflows,
            &mut BTreeSet::new(),
            &mut max_suffix,
        )?;
        let root_len = wf.name.len() + 1 + suffix;
        if root_len > MAX_STEP_NAME_LEN {
            return Err(err(
                Pos(1, 1),
                format!(
                    "workflow `{}` step name length {root_len} exceeds Cloudflare limit of {MAX_STEP_NAME_LEN}",
                    wf.name
                ),
            ));
        }
    }

    Ok(())
}

/// Renders a validated [`WorkflowModule`] into deterministic TypeScript source.
pub fn render_typescript(module: &WorkflowModule) -> Result<String> {
    validate_module(module)?;

    let (needs_truthy, needs_eq) = scan_helpers(module);
    let mut out = String::from(
        "// Generated by Figlet (experimental Cloudflare Dynamic Workflows target).\n\
         // Compatible with @cloudflare/dynamic-workflows Worker Loader entrypoints.\n\
         import {\n\
         \x20\x20WorkflowEntrypoint,\n\
         \x20\x20type WorkflowEvent,\n\
         \x20\x20type WorkflowStep,\n\
         \x20\x20type WorkflowStepConfig,\n\
         } from \"cloudflare:workers\";\n\n\
         export type Env = Record<string, never>;\n\n",
    );

    let _ = write!(
        out,
        "const DEFAULT_STEP_CONFIG: WorkflowStepConfig = {};\n\n",
        format_step_config(&module.default_step_config, 0)
    );

    if needs_truthy {
        out.push_str(
            "function figletTruthy(value: unknown): boolean {\n\
             \x20\x20return value !== false && value !== null && value !== undefined;\n\
             }\n\n",
        );
    }
    if needs_eq {
        out.push_str(
            "function figletEq(a: unknown, b: unknown): boolean {\n\
             \x20\x20if (a === b) return true;\n\
             \x20\x20if (a === null || b === null || typeof a !== \"object\" || typeof b !== \"object\") {\n\
             \x20\x20\x20\x20return false;\n\
             \x20\x20}\n\
             \x20\x20if (Array.isArray(a) || Array.isArray(b)) {\n\
             \x20\x20\x20\x20if (!Array.isArray(a) || !Array.isArray(b) || a.length !== b.length) return false;\n\
             \x20\x20\x20\x20return a.every((item, i) => figletEq(item, b[i]));\n\
             \x20\x20}\n\
             \x20\x20const ka = Object.keys(a as Record<string, unknown>);\n\
             \x20\x20const kb = Object.keys(b as Record<string, unknown>);\n\
             \x20\x20if (ka.length !== kb.length) return false;\n\
             \x20\x20return ka.every(\n\
             \x20\x20\x20\x20(k) =>\n\
             \x20\x20\x20\x20\x20\x20Object.prototype.hasOwnProperty.call(b, k) &&\n\
             \x20\x20\x20\x20\x20\x20figletEq((a as Record<string, unknown>)[k], (b as Record<string, unknown>)[k]),\n\
             \x20\x20);\n\
             }\n\n",
        );
    }

    for decl in &module.types {
        let _ = writeln!(out, "export interface T_{} {{", decl.name);
        for field in &decl.fields {
            let _ = writeln!(
                out,
                "  {}: {};",
                format_field_key(&field.name),
                render_type(&field.ty)
            );
        }
        out.push_str("}\n\n");
    }

    for (idx, wf) in module.workflows.iter().enumerate() {
        let _ = writeln!(
            out,
            "async function run_{}(\n  v_input: {},\n  step: WorkflowStep,\n  stepPrefix: string,\n): Promise<{}> {{",
            wf.name,
            render_type(&wf.input),
            render_type(&wf.output)
        );
        if !stmts_use_var(&wf.body, "input") {
            out.push_str("  void v_input;\n");
        }
        render_stmts(&wf.body, 1, wf, &module.default_step_config, &mut out);
        out.push_str("}\n\n");

        let _ = writeln!(
            out,
            "export class {} extends WorkflowEntrypoint<Env, {}> {{\n  async run(event: WorkflowEvent<{}>, step: WorkflowStep): Promise<{}> {{\n    return await run_{}(event.payload, step, \"{}/\");\n  }}\n}}",
            wf.class_name,
            render_type(&wf.input),
            render_type(&wf.input),
            render_type(&wf.output),
            wf.name,
            wf.name
        );
        if idx + 1 < module.workflows.len() {
            out.push('\n');
        }
    }

    Ok(out)
}

fn validate_ident(name: &str, at: Pos) -> Result<()> {
    let mut chars = name.chars();
    let ok = chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !ok {
        return Err(err(at, format!("identifier not supported: {name}")));
    }
    Ok(())
}

fn validate_wf_type(ty: &WorkflowType, type_names: &BTreeSet<&str>) -> Result<()> {
    if let WorkflowType::Ref(name) = ty {
        validate_ident(name, Pos(1, 1))?;
        if !type_names.contains(name.as_str()) {
            return Err(err(Pos(1, 1), format!("unknown record type `{name}`")));
        }
    }
    Ok(())
}

fn validate_step_config(config: &StepConfig, at: Pos) -> Result<()> {
    if config.retries.limit > MAX_RETRY_LIMIT {
        return Err(err(
            at,
            format!(
                "retry limit {} exceeds Cloudflare limit of {MAX_RETRY_LIMIT}",
                config.retries.limit
            ),
        ));
    }
    if config.timeout_ms == 0 || config.timeout_ms > MAX_STEP_TIMEOUT_MS {
        return Err(err(
            at,
            format!(
                "step timeout {}ms must be between 1ms and {MAX_STEP_TIMEOUT_MS}ms (30 minutes)",
                config.timeout_ms
            ),
        ));
    }
    Ok(())
}

fn validate_event_type(event_type: &str, at: Pos) -> Result<()> {
    if event_type.is_empty() || event_type.len() > MAX_EVENT_TYPE_LEN {
        return Err(err(
            at,
            format!("waitForEvent type must be 1..={MAX_EVENT_TYPE_LEN} characters"),
        ));
    }
    if !event_type
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(err(
            at,
            format!(
                "waitForEvent type `{event_type}` only allows ASCII letters, digits, `-`, and `_`"
            ),
        ));
    }
    Ok(())
}

fn lower_type(t: &Type) -> Result<WorkflowType> {
    Ok(match t {
        Type::Prim { name, constraints } if constraints.is_empty() => match name {
            Prim::Int => WorkflowType::Int,
            Prim::Bool => WorkflowType::Bool,
            Prim::Str => WorkflowType::Str,
            _ => return Err(err(Pos(1, 1), "only int, bool and str are supported")),
        },
        Type::Ref { name, at } => {
            validate_ident(name, *at)?;
            WorkflowType::Ref(name.clone())
        }
        _ => {
            return Err(err(
                Pos(1, 1),
                "use a named record or unconstrained primitive",
            ));
        }
    })
}

type Types<'a> = BTreeMap<&'a str, &'a Type>;
type Plans<'a> = BTreeMap<&'a str, &'a GraphPlan>;

fn lower_expr(e: &Expr, expected: Option<&Type>, decls: &Types<'_>) -> Result<WorkflowExpr> {
    Ok(match &e.kind {
        ExprKind::Literal { value } if value.is_boolean() => {
            WorkflowExpr::Bool(value.as_bool().unwrap())
        }
        ExprKind::Literal { value } if value.is_i64() => {
            let n = value.as_i64().unwrap();
            if !(MIN_SAFE_INT..=MAX_SAFE_INT).contains(&n) {
                return Err(err(
                    e.at,
                    format!("integer {n} exceeds 53-bit JavaScript safe range"),
                ));
            }
            WorkflowExpr::Int(n)
        }
        ExprKind::Literal { value } if value.is_string() => {
            WorkflowExpr::Str(value.as_str().unwrap().to_owned())
        }
        ExprKind::Name { name } => {
            validate_ident(name, e.at)?;
            WorkflowExpr::Var(name.clone())
        }
        ExprKind::Field { object, name } => {
            if !is_key(name) {
                return Err(err(e.at, format!("unsupported field name `{name}`")));
            }
            WorkflowExpr::Field {
                object: Box::new(lower_expr(object, None, decls)?),
                name: name.clone(),
            }
        }
        ExprKind::Map { entries } => {
            let Some(Type::Ref { name, .. }) = expected else {
                return Err(err(
                    e.at,
                    "record construction requires a named expected type",
                ));
            };
            let Some(Type::Object { fields }) = decls.get(name.as_str()).copied() else {
                return Err(err(e.at, format!("unknown record type `{name}`")));
            };
            let mut lowered = Vec::with_capacity(entries.len());
            for entry in entries {
                let field = fields
                    .iter()
                    .find(|f| f.name == entry.key)
                    .ok_or_else(|| err(e.at, format!("unknown record field `{}`", entry.key)))?;
                lowered.push((
                    entry.key.clone(),
                    lower_expr(&entry.value, Some(&field.ty), decls)?,
                ));
            }
            WorkflowExpr::Record {
                type_name: name.clone(),
                fields: lowered,
            }
        }
        ExprKind::Call { op, args } => match (op.as_str(), args.as_slice()) {
            ("not", [a]) => WorkflowExpr::Not(Box::new(lower_expr(a, None, decls)?)),
            ("and", [a, b]) => WorkflowExpr::And(
                Box::new(lower_expr(a, None, decls)?),
                Box::new(lower_expr(b, None, decls)?),
            ),
            ("or", [a, b]) => WorkflowExpr::Or(
                Box::new(lower_expr(a, None, decls)?),
                Box::new(lower_expr(b, None, decls)?),
            ),
            ("eq", [a, b]) => WorkflowExpr::Eq(
                Box::new(lower_expr(a, None, decls)?),
                Box::new(lower_expr(b, None, decls)?),
            ),
            ("ne", [a, b]) => WorkflowExpr::Ne(
                Box::new(lower_expr(a, None, decls)?),
                Box::new(lower_expr(b, None, decls)?),
            ),
            _ => return Err(err(e.at, format!("unsupported operator or arity: {op}"))),
        },
        _ => return Err(err(e.at, "unsupported expression")),
    })
}

fn lower_block(
    stmts: &[Stmt],
    output: &Type,
    decls: &Types<'_>,
    plans: &Plans<'_>,
    default_step_config: &StepConfig,
) -> Result<Vec<WorkflowStmt>> {
    let mut out = Vec::with_capacity(stmts.len());
    for s in stmts {
        let stmt = match &s.kind {
            StmtKind::Let { name, value } => {
                validate_ident(name, s.at)?;
                WorkflowStmt::Let {
                    name: name.clone(),
                    value: lower_expr(value, None, decls)?,
                }
            }
            StmtKind::Call {
                id,
                tool,
                args: Some(args),
                bind: Some(bind),
            } => {
                validate_ident(id, s.at)?;
                validate_ident(bind, s.at)?;
                let name = tool
                    .strip_prefix("plan.")
                    .ok_or_else(|| err(s.at, "external tool calls are not yet in PlanGraph"))?;
                let target = plans
                    .get(name)
                    .ok_or_else(|| err(s.at, format!("unknown nested plan `{name}`")))?;
                WorkflowStmt::CallWorkflow {
                    step: id.clone(),
                    workflow: name.to_owned(),
                    args: lower_expr(args, Some(&target.input), decls)?,
                    bind: bind.clone(),
                }
            }
            StmtKind::If {
                test,
                then,
                otherwise,
            } => WorkflowStmt::If {
                test: lower_expr(test, None, decls)?,
                then: lower_block(then, output, decls, plans, default_step_config)?,
                otherwise: lower_block(otherwise, output, decls, plans, default_step_config)?,
            },
            StmtKind::Return {
                id,
                value: Output::Expr(value),
            } => {
                validate_ident(id, s.at)?;
                WorkflowStmt::Return {
                    step: id.clone(),
                    config: default_step_config.clone(),
                    value: lower_expr(value, Some(output), decls)?,
                }
            }
            _ => return Err(err(s.at, "unsupported statement")),
        };
        out.push(stmt);
    }
    Ok(out)
}

fn validate_stmts<'a>(
    stmts: &'a [WorkflowStmt],
    workflows: &BTreeMap<&str, &WorkflowDef>,
    type_names: &BTreeSet<&str>,
    steps: &mut BTreeSet<&'a str>,
) -> Result<()> {
    for stmt in stmts {
        match stmt {
            WorkflowStmt::Let { name, value } => {
                validate_ident(name, Pos(1, 1))?;
                validate_expr(value, type_names)?;
            }
            WorkflowStmt::StepDo {
                step,
                config,
                value,
                bind,
            } => {
                validate_ident(step, Pos(1, 1))?;
                validate_ident(bind, Pos(1, 1))?;
                if !steps.insert(step.as_str()) {
                    return Err(err(Pos(1, 1), format!("duplicate step id `{step}`")));
                }
                validate_step_config(config, Pos(1, 1))?;
                validate_expr(value, type_names)?;
            }
            WorkflowStmt::Sleep { step, duration_ms } => {
                validate_ident(step, Pos(1, 1))?;
                if !steps.insert(step.as_str()) {
                    return Err(err(Pos(1, 1), format!("duplicate step id `{step}`")));
                }
                if *duration_ms > MAX_WAIT_DURATION_MS {
                    return Err(err(
                        Pos(1, 1),
                        format!("sleep duration {duration_ms}ms exceeds 5-year limit"),
                    ));
                }
            }
            WorkflowStmt::WaitForEvent {
                step,
                event_type,
                timeout_ms,
                bind,
            } => {
                validate_ident(step, Pos(1, 1))?;
                validate_ident(bind, Pos(1, 1))?;
                if !steps.insert(step.as_str()) {
                    return Err(err(Pos(1, 1), format!("duplicate step id `{step}`")));
                }
                validate_event_type(event_type, Pos(1, 1))?;
                if *timeout_ms < MIN_EVENT_TIMEOUT_MS || *timeout_ms > MAX_WAIT_DURATION_MS {
                    return Err(err(
                        Pos(1, 1),
                        format!(
                            "waitForEvent timeout {timeout_ms}ms must be between {MIN_EVENT_TIMEOUT_MS}ms and {MAX_WAIT_DURATION_MS}ms"
                        ),
                    ));
                }
            }
            WorkflowStmt::CallWorkflow {
                step,
                workflow,
                args,
                bind,
            } => {
                validate_ident(step, Pos(1, 1))?;
                validate_ident(bind, Pos(1, 1))?;
                if !steps.insert(step.as_str()) {
                    return Err(err(Pos(1, 1), format!("duplicate step id `{step}`")));
                }
                if !workflows.contains_key(workflow.as_str()) {
                    return Err(err(Pos(1, 1), format!("unknown workflow `{workflow}`")));
                }
                validate_expr(args, type_names)?;
            }
            WorkflowStmt::If {
                test,
                then,
                otherwise,
            } => {
                validate_expr(test, type_names)?;
                validate_stmts(then, workflows, type_names, steps)?;
                validate_stmts(otherwise, workflows, type_names, steps)?;
            }
            WorkflowStmt::Return {
                step,
                config,
                value,
            } => {
                validate_ident(step, Pos(1, 1))?;
                if !steps.insert(step.as_str()) {
                    return Err(err(Pos(1, 1), format!("duplicate step id `{step}`")));
                }
                validate_step_config(config, Pos(1, 1))?;
                validate_expr(value, type_names)?;
            }
        }
    }
    Ok(())
}

fn validate_expr(expr: &WorkflowExpr, type_names: &BTreeSet<&str>) -> Result<()> {
    match expr {
        WorkflowExpr::Bool(_) | WorkflowExpr::Str(_) => Ok(()),
        WorkflowExpr::Int(n) => {
            if !(MIN_SAFE_INT..=MAX_SAFE_INT).contains(n) {
                return Err(err(
                    Pos(1, 1),
                    format!("integer {n} exceeds 53-bit JavaScript safe range"),
                ));
            }
            Ok(())
        }
        WorkflowExpr::Var(name) => validate_ident(name, Pos(1, 1)),
        WorkflowExpr::Field { object, name } => {
            if !is_key(name) {
                return Err(err(Pos(1, 1), format!("unsupported field name `{name}`")));
            }
            validate_expr(object, type_names)
        }
        WorkflowExpr::Record { type_name, fields } => {
            if !type_names.contains(type_name.as_str()) {
                return Err(err(Pos(1, 1), format!("unknown record type `{type_name}`")));
            }
            for (k, v) in fields {
                if !is_key(k) {
                    return Err(err(Pos(1, 1), format!("unsupported field name `{k}`")));
                }
                validate_expr(v, type_names)?;
            }
            Ok(())
        }
        WorkflowExpr::Not(a) => validate_expr(a, type_names),
        WorkflowExpr::And(a, b)
        | WorkflowExpr::Or(a, b)
        | WorkflowExpr::Eq(a, b)
        | WorkflowExpr::Ne(a, b) => {
            validate_expr(a, type_names)?;
            validate_expr(b, type_names)
        }
    }
}

fn compute_max_step_suffix<'a>(
    name: &'a str,
    workflows: &BTreeMap<&'a str, &'a WorkflowDef>,
    active: &mut BTreeSet<&'a str>,
    memo: &mut BTreeMap<&'a str, usize>,
) -> Result<usize> {
    if let Some(&len) = memo.get(name) {
        return Ok(len);
    }
    if !active.insert(name) {
        return Err(err(Pos(1, 1), format!("recursive workflow call: `{name}`")));
    }
    let wf = workflows
        .get(name)
        .ok_or_else(|| err(Pos(1, 1), format!("unknown workflow `{name}`")))?;
    let max_len = max_suffix_in_stmts(&wf.body, workflows, active, memo)?;
    active.remove(name);
    memo.insert(name, max_len);
    Ok(max_len)
}

fn max_suffix_in_stmts<'a>(
    stmts: &'a [WorkflowStmt],
    workflows: &BTreeMap<&'a str, &'a WorkflowDef>,
    active: &mut BTreeSet<&'a str>,
    memo: &mut BTreeMap<&'a str, usize>,
) -> Result<usize> {
    let mut best = 0;
    for stmt in stmts {
        let len = match stmt {
            WorkflowStmt::Let { .. } => 0,
            WorkflowStmt::StepDo { step, .. }
            | WorkflowStmt::Sleep { step, .. }
            | WorkflowStmt::WaitForEvent { step, .. }
            | WorkflowStmt::Return { step, .. } => step.len(),
            WorkflowStmt::CallWorkflow { step, workflow, .. } => {
                let child = compute_max_step_suffix(workflow.as_str(), workflows, active, memo)?;
                // `${stepPrefix}${step}/${workflow}/${child}`
                step.len() + 1 + workflow.len() + 1 + child
            }
            WorkflowStmt::If {
                then, otherwise, ..
            } => {
                let a = max_suffix_in_stmts(then, workflows, active, memo)?;
                let b = max_suffix_in_stmts(otherwise, workflows, active, memo)?;
                a.max(b)
            }
        };
        best = best.max(len);
    }
    Ok(best)
}

fn scan_helpers(module: &WorkflowModule) -> (bool, bool) {
    let mut needs_truthy = false;
    let mut needs_eq = false;
    for wf in &module.workflows {
        scan_stmts(&wf.body, &mut needs_truthy, &mut needs_eq);
    }
    (needs_truthy, needs_eq)
}

fn scan_stmts(stmts: &[WorkflowStmt], truthy: &mut bool, eq: &mut bool) {
    for stmt in stmts {
        match stmt {
            WorkflowStmt::Let { value, .. }
            | WorkflowStmt::StepDo { value, .. }
            | WorkflowStmt::CallWorkflow { args: value, .. }
            | WorkflowStmt::Return { value, .. } => scan_expr(value, truthy, eq),
            WorkflowStmt::If {
                test,
                then,
                otherwise,
            } => {
                *truthy = true;
                scan_expr(test, truthy, eq);
                scan_stmts(then, truthy, eq);
                scan_stmts(otherwise, truthy, eq);
            }
            WorkflowStmt::Sleep { .. } | WorkflowStmt::WaitForEvent { .. } => {}
        }
    }
}

fn scan_expr(expr: &WorkflowExpr, truthy: &mut bool, eq: &mut bool) {
    match expr {
        WorkflowExpr::Bool(_)
        | WorkflowExpr::Int(_)
        | WorkflowExpr::Str(_)
        | WorkflowExpr::Var(_) => {}
        WorkflowExpr::Field { object, .. } => scan_expr(object, truthy, eq),
        WorkflowExpr::Record { fields, .. } => {
            for (_, v) in fields {
                scan_expr(v, truthy, eq);
            }
        }
        WorkflowExpr::Not(a) => {
            *truthy = true;
            scan_expr(a, truthy, eq);
        }
        WorkflowExpr::And(a, b) | WorkflowExpr::Or(a, b) => {
            *truthy = true;
            scan_expr(a, truthy, eq);
            scan_expr(b, truthy, eq);
        }
        WorkflowExpr::Eq(a, b) | WorkflowExpr::Ne(a, b) => {
            *eq = true;
            scan_expr(a, truthy, eq);
            scan_expr(b, truthy, eq);
        }
    }
}

fn stmts_use_var(stmts: &[WorkflowStmt], target: &str) -> bool {
    stmts.iter().any(|s| match s {
        WorkflowStmt::Let { value, .. }
        | WorkflowStmt::StepDo { value, .. }
        | WorkflowStmt::CallWorkflow { args: value, .. }
        | WorkflowStmt::Return { value, .. } => expr_uses_var(value, target),
        WorkflowStmt::If {
            test,
            then,
            otherwise,
        } => {
            expr_uses_var(test, target)
                || stmts_use_var(then, target)
                || stmts_use_var(otherwise, target)
        }
        WorkflowStmt::Sleep { .. } | WorkflowStmt::WaitForEvent { .. } => false,
    })
}

fn expr_uses_var(expr: &WorkflowExpr, target: &str) -> bool {
    match expr {
        WorkflowExpr::Var(name) => name == target,
        WorkflowExpr::Bool(_) | WorkflowExpr::Int(_) | WorkflowExpr::Str(_) => false,
        WorkflowExpr::Field { object, .. } => expr_uses_var(object, target),
        WorkflowExpr::Record { fields, .. } => fields.iter().any(|(_, v)| expr_uses_var(v, target)),
        WorkflowExpr::Not(a) => expr_uses_var(a, target),
        WorkflowExpr::And(a, b)
        | WorkflowExpr::Or(a, b)
        | WorkflowExpr::Eq(a, b)
        | WorkflowExpr::Ne(a, b) => expr_uses_var(a, target) || expr_uses_var(b, target),
    }
}

fn render_type(ty: &WorkflowType) -> String {
    match ty {
        WorkflowType::Bool => "boolean".into(),
        WorkflowType::Int => "number".into(),
        WorkflowType::Str => "string".into(),
        WorkflowType::Ref(name) => format!("T_{name}"),
    }
}

fn is_js_ident(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn format_field_key(name: &str) -> String {
    if is_js_ident(name) {
        name.to_owned()
    } else {
        serde_json::to_string(name).expect("string serializes")
    }
}

fn format_field_access(object: &str, name: &str) -> String {
    if is_js_ident(name) {
        format!("{object}.{name}")
    } else {
        format!(
            "{object}[{}]",
            serde_json::to_string(name).expect("string serializes")
        )
    }
}

fn format_duration(ms: u64) -> String {
    const UNITS: &[(u64, &str, &str)] = &[
        (86_400_000, "day", "days"),
        (3_600_000, "hour", "hours"),
        (60_000, "minute", "minutes"),
        (1_000, "second", "seconds"),
    ];
    if ms > 0 {
        for &(unit_ms, singular, plural) in UNITS {
            if ms.is_multiple_of(unit_ms) {
                let count = ms / unit_ms;
                let label = if count == 1 { singular } else { plural };
                return serde_json::to_string(&format!("{count} {label}"))
                    .expect("string serializes");
            }
        }
    }
    ms.to_string()
}

fn format_step_config(config: &StepConfig, depth: usize) -> String {
    let pad = "  ".repeat(depth);
    let inner = "  ".repeat(depth + 1);
    let inner2 = "  ".repeat(depth + 2);
    format!(
        "{{\n{inner}retries: {{\n{inner2}limit: {},\n{inner2}delay: {},\n{inner2}backoff: \"{}\",\n{inner}}},\n{inner}timeout: {},\n{pad}}}",
        config.retries.limit,
        format_duration(config.retries.delay_ms),
        config.retries.backoff.as_str(),
        format_duration(config.timeout_ms),
    )
}

fn render_expr(expr: &WorkflowExpr) -> String {
    match expr {
        WorkflowExpr::Bool(b) => b.to_string(),
        WorkflowExpr::Int(n) => n.to_string(),
        WorkflowExpr::Str(s) => serde_json::to_string(s).expect("string serializes"),
        WorkflowExpr::Var(name) => format!("v_{name}"),
        WorkflowExpr::Field { object, name } => {
            format_field_access(&format!("({})", render_expr(object)), name)
        }
        WorkflowExpr::Record { fields, .. } => {
            let pairs: Vec<_> = fields
                .iter()
                .map(|(k, v)| format!("{}: {}", format_field_key(k), render_expr(v)))
                .collect();
            format!("{{ {} }}", pairs.join(", "))
        }
        WorkflowExpr::Not(a) => format!("!figletTruthy({})", render_expr(a)),
        WorkflowExpr::And(a, b) => format!(
            "(() => {{ const _l = {}; return figletTruthy(_l) ? {} : _l; }})()",
            render_expr(a),
            render_expr(b)
        ),
        WorkflowExpr::Or(a, b) => format!(
            "(() => {{ const _l = {}; return figletTruthy(_l) ? _l : {}; }})()",
            render_expr(a),
            render_expr(b)
        ),
        WorkflowExpr::Eq(a, b) => format!("figletEq({}, {})", render_expr(a), render_expr(b)),
        WorkflowExpr::Ne(a, b) => format!("!figletEq({}, {})", render_expr(a), render_expr(b)),
    }
}

fn render_expr_concise(expr: &WorkflowExpr) -> String {
    match expr {
        WorkflowExpr::Field { object, name } => {
            if matches!(
                object.as_ref(),
                WorkflowExpr::Var(_) | WorkflowExpr::Field { .. }
            ) {
                format_field_access(&render_expr_concise(object), name)
            } else {
                render_expr(expr)
            }
        }
        WorkflowExpr::Record { fields, .. } => {
            let pairs: Vec<_> = fields
                .iter()
                .map(|(k, v)| format!("{}: {}", format_field_key(k), render_expr_concise(v)))
                .collect();
            format!("{{ {} }}", pairs.join(", "))
        }
        WorkflowExpr::Not(a) => format!("!figletTruthy({})", render_expr_concise(a)),
        WorkflowExpr::And(a, b) => format!(
            "(() => {{ const _l = {}; return figletTruthy(_l) ? {} : _l; }})()",
            render_expr_concise(a),
            render_expr_concise(b)
        ),
        WorkflowExpr::Or(a, b) => format!(
            "(() => {{ const _l = {}; return figletTruthy(_l) ? _l : {}; }})()",
            render_expr_concise(a),
            render_expr_concise(b)
        ),
        WorkflowExpr::Eq(a, b) => format!(
            "figletEq({}, {})",
            render_expr_concise(a),
            render_expr_concise(b)
        ),
        WorkflowExpr::Ne(a, b) => format!(
            "!figletEq({}, {})",
            render_expr_concise(a),
            render_expr_concise(b)
        ),
        _ => render_expr(expr),
    }
}

fn render_callback_body(value: &WorkflowExpr) -> String {
    let rendered = render_expr_concise(value);
    if matches!(value, WorkflowExpr::Record { .. }) {
        format!("({rendered})")
    } else {
        rendered
    }
}

fn render_stmts(
    stmts: &[WorkflowStmt],
    depth: usize,
    wf: &WorkflowDef,
    default_config: &StepConfig,
    out: &mut String,
) {
    let pad = "  ".repeat(depth);
    for (idx, stmt) in stmts.iter().enumerate() {
        match stmt {
            WorkflowStmt::Let { name, value } => {
                let _ = writeln!(out, "{pad}const v_{name} = {};", render_expr_concise(value));
                if !stmts_use_var(&stmts[idx + 1..], name) {
                    let _ = writeln!(out, "{pad}void v_{name};");
                }
            }
            WorkflowStmt::StepDo {
                step,
                config,
                value,
                bind,
            } => {
                let cfg = if config == default_config {
                    "DEFAULT_STEP_CONFIG".to_owned()
                } else {
                    format_step_config(config, depth)
                };
                let _ = writeln!(
                    out,
                    "{pad}const v_{bind} = await step.do(\n{pad}  `${{stepPrefix}}{step}`,\n{pad}  {cfg},\n{pad}  async () => {},\n{pad});",
                    render_callback_body(value)
                );
                if !stmts_use_var(&stmts[idx + 1..], bind) {
                    let _ = writeln!(out, "{pad}void v_{bind};");
                }
            }
            WorkflowStmt::Sleep { step, duration_ms } => {
                let _ = writeln!(
                    out,
                    "{pad}await step.sleep(`${{stepPrefix}}{step}`, {});",
                    format_duration(*duration_ms)
                );
            }
            WorkflowStmt::WaitForEvent {
                step,
                event_type,
                timeout_ms,
                bind,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}const v_{bind} = (await step.waitForEvent(\n{pad}  `${{stepPrefix}}{step}`,\n{pad}  {{ type: {}, timeout: {} }},\n{pad})).payload;",
                    serde_json::to_string(event_type).expect("string serializes"),
                    format_duration(*timeout_ms)
                );
                if !stmts_use_var(&stmts[idx + 1..], bind) {
                    let _ = writeln!(out, "{pad}void v_{bind};");
                }
            }
            WorkflowStmt::CallWorkflow {
                step,
                workflow,
                args,
                bind,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}const v_{bind} = await run_{workflow}({}, step, `${{stepPrefix}}{step}/{workflow}/`);",
                    render_expr_concise(args)
                );
                if !stmts_use_var(&stmts[idx + 1..], bind) {
                    let _ = writeln!(out, "{pad}void v_{bind};");
                }
            }
            WorkflowStmt::If {
                test,
                then,
                otherwise,
            } => {
                let _ = writeln!(
                    out,
                    "{pad}if (figletTruthy({})) {{",
                    render_expr_concise(test)
                );
                render_stmts(then, depth + 1, wf, default_config, out);
                let _ = write!(out, "{pad}}}");
                if !otherwise.is_empty() {
                    out.push_str(" else {\n");
                    render_stmts(otherwise, depth + 1, wf, default_config, out);
                    let _ = write!(out, "{pad}}}");
                }
                out.push('\n');
            }
            WorkflowStmt::Return {
                step,
                config,
                value,
            } => {
                let cfg = if config == default_config {
                    "DEFAULT_STEP_CONFIG".to_owned()
                } else {
                    format_step_config(config, depth)
                };
                let _ = writeln!(
                    out,
                    "{pad}return await step.do<{}>(\n{pad}  `${{stepPrefix}}{step}`,\n{pad}  {cfg},\n{pad}  async () => {},\n{pad});",
                    render_type(&wf.output),
                    render_callback_body(value)
                );
            }
        }
    }
}
