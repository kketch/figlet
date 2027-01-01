use figlet_core::{
    ast::{Expr, ExprKind},
    cf_workflows_target::{
        Backoff, MAX_STEP_NAME_LEN, MAX_STEP_RESULT_BYTES, MAX_STEP_TIMEOUT_MS, RetryConfig,
        StepConfig, WorkflowDef, WorkflowExpr, WorkflowField, WorkflowModule, WorkflowStmt,
        WorkflowType, WorkflowTypeDecl, render_typescript, to_cf_workflow,
        to_cf_workflow_with_config, to_workflow_ir, validate_module,
    },
    parse,
    plan_graph::{GraphNode, NodeId, PlanGraph},
    rust_target::to_rust,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, path::PathBuf};

const RUST_PLAN: &str = include_str!("../../../examples/rust-plan.figlet");
const GOLDEN_RUST_PLAN_TS: &str = include_str!("fixtures/rust-plan.workflow.ts");
const PLAN_FIXTURE: &str = include_str!("../../../tests/cases/plan.figlet");
const REPORT_FIXTURE: &str = include_str!("../../../tests/cases/report.figlet");
const OPERATORS_FIXTURE: &str = include_str!("../../../tests/cases/operators.figlet");

fn graph(source: &str) -> PlanGraph {
    PlanGraph::from_document(&parse(source).unwrap()).unwrap()
}

// ---------------------------------------------------------------------------
// Direct PlanGraph edge-walking reference interpreter (no WorkflowModule IR)
// ---------------------------------------------------------------------------

fn figlet_truthy(value: &Value) -> bool {
    !matches!(value, Value::Bool(false) | Value::Null)
}

fn eval_figlet_expr(expr: &Expr, env: &BTreeMap<String, Value>) -> Result<Value, String> {
    match &expr.kind {
        ExprKind::Literal { value } => Ok(value.clone()),
        ExprKind::Name { name } => env
            .get(name)
            .cloned()
            .ok_or_else(|| format!("unbound variable `{name}`")),
        ExprKind::Field { object, name } => {
            let obj = eval_figlet_expr(object, env)?;
            match obj {
                Value::Object(map) => Ok(map.get(name).cloned().unwrap_or(Value::Null)),
                Value::Null => Err(format!("cannot read field `{name}` of null")),
                _ => Err(format!("cannot read field `{name}` of non-object")),
            }
        }
        ExprKind::Map { entries } => {
            let mut map = Map::new();
            for entry in entries {
                map.insert(entry.key.clone(), eval_figlet_expr(&entry.value, env)?);
            }
            Ok(Value::Object(map))
        }
        ExprKind::Call { op, args } => match (op.as_str(), args.as_slice()) {
            ("not", [a]) => Ok(Value::Bool(!figlet_truthy(&eval_figlet_expr(a, env)?))),
            ("and", [a, b]) => {
                let left = eval_figlet_expr(a, env)?;
                if figlet_truthy(&left) {
                    eval_figlet_expr(b, env)
                } else {
                    Ok(left)
                }
            }
            ("or", [a, b]) => {
                let left = eval_figlet_expr(a, env)?;
                if figlet_truthy(&left) {
                    Ok(left)
                } else {
                    eval_figlet_expr(b, env)
                }
            }
            ("eq", [a, b]) => Ok(Value::Bool(
                eval_figlet_expr(a, env)? == eval_figlet_expr(b, env)?,
            )),
            ("ne", [a, b]) => Ok(Value::Bool(
                eval_figlet_expr(a, env)? != eval_figlet_expr(b, env)?,
            )),
            _ => Err(format!("unsupported reference op `{op}`")),
        },
        _ => Err("unsupported reference expression".into()),
    }
}

fn eval_plan_graph(graph: &PlanGraph, plan_name: &str, input: Value) -> Result<Value, String> {
    let plans: BTreeMap<_, _> = graph.plans.iter().map(|p| (p.name.as_str(), p)).collect();
    let plan = plans
        .get(plan_name)
        .ok_or_else(|| format!("unknown plan `{plan_name}`"))?;
    let mut env = BTreeMap::new();
    env.insert("input".to_owned(), input);
    eval_graph_nodes(plan.entry, None, &plan.nodes, &mut env, graph)
}

fn eval_graph_nodes(
    mut at: Option<NodeId>,
    stop: Option<NodeId>,
    nodes: &[GraphNode],
    env: &mut BTreeMap<String, Value>,
    graph: &PlanGraph,
) -> Result<Value, String> {
    while at != stop {
        let id = at.ok_or_else(|| "path ended without return".to_owned())?;
        let node = nodes.get(id).ok_or_else(|| format!("missing node {id}"))?;
        match node {
            GraphNode::Let { name, value, next } => {
                let val = eval_figlet_expr(value, env)?;
                env.insert(name.clone(), val);
                at = *next;
            }
            GraphNode::Call {
                plan,
                args,
                bind,
                next,
                ..
            } => {
                let arg_val = eval_figlet_expr(args, env)?;
                let res = eval_plan_graph(graph, plan, arg_val)?;
                env.insert(bind.clone(), res);
                at = *next;
            }
            GraphNode::Branch {
                test,
                yes,
                no,
                join,
            } => {
                let cond = figlet_truthy(&eval_figlet_expr(test, env)?);
                let branch_start = if cond { *yes } else { *no };
                // Stop at `join` unless the branch returns directly.
                if branch_start != *join {
                    let mut branch_env = env.clone();
                    let mut cur = branch_start;
                    while cur != *join {
                        let bid = cur.ok_or_else(|| "branch ended without join".to_owned())?;
                        match &nodes[bid] {
                            GraphNode::Return { value, .. } => {
                                return eval_figlet_expr(value, &branch_env);
                            }
                            GraphNode::Let { name, value, next } => {
                                let v = eval_figlet_expr(value, &branch_env)?;
                                branch_env.insert(name.clone(), v);
                                cur = *next;
                            }
                            GraphNode::Call {
                                plan,
                                args,
                                bind,
                                next,
                                ..
                            } => {
                                let arg_val = eval_figlet_expr(args, &branch_env)?;
                                let res = eval_plan_graph(graph, plan, arg_val)?;
                                branch_env.insert(bind.clone(), res);
                                cur = *next;
                            }
                            GraphNode::Branch {
                                test: nested_test,
                                yes: nested_yes,
                                no: nested_no,
                                join: nested_join,
                            } => {
                                let nested_cond =
                                    figlet_truthy(&eval_figlet_expr(nested_test, &branch_env)?);
                                let next_id = if nested_cond { *nested_yes } else { *nested_no };
                                if next_id != *nested_join {
                                    let val = eval_graph_nodes(
                                        next_id,
                                        *nested_join,
                                        nodes,
                                        &mut branch_env,
                                        graph,
                                    )?;
                                    if nested_join.is_none() {
                                        return Ok(val);
                                    }
                                }
                                cur = *nested_join;
                            }
                        }
                    }
                }
                at = *join;
            }
            GraphNode::Return { value, .. } => return eval_figlet_expr(value, env),
        }
    }
    Err("plan exited without return".into())
}

// ---------------------------------------------------------------------------
// Fake Cloudflare Workflows step runtime (step.do / step.sleep / step.waitForEvent)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StoredStepKind {
    Do,
    Sleep,
    WaitForEvent,
}

#[derive(Debug, Clone, PartialEq)]
struct StoredStep {
    kind: StoredStepKind,
    value: Value,
}

#[derive(Debug, Clone, PartialEq)]
enum StepError {
    Retryable(String),
    NonRetryable(String),
}

#[derive(Debug, Clone, PartialEq)]
enum RunOutcome {
    Done(Value),
    Crashed {
        after_step: String,
    },
    WaitingForEvent {
        step_name: String,
        event_type: String,
        timeout_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq)]
enum RuntimeError {
    InvalidModule(String),
    StepMismatch {
        step_name: String,
        expected: StoredStepKind,
        actual: StoredStepKind,
    },
    StepFailed {
        step_name: String,
        attempts: u32,
        message: String,
        non_retryable: bool,
    },
    StepResultTooLarge {
        step_name: String,
        bytes: usize,
    },
    StepLimitExceeded {
        limit: usize,
    },
    EventTimeout {
        step_name: String,
        event_type: String,
    },
    Eval(String),
}

#[derive(Debug, Default)]
struct RunTrace {
    /// Steps whose body actually ran during this invocation: `(step_name, kind, attempts)`.
    executed_steps: Vec<(String, StoredStepKind, u32)>,
    /// Steps served from the persisted journal without re-running during this invocation.
    replayed_steps: Vec<String>,
    /// All steps encountered in logical execution order during this invocation.
    encountered_steps: Vec<String>,
    /// Newly executed sleeps: `(step_name, duration_ms)`.
    sleeps: Vec<(String, u64)>,
    /// Retry backoff delays scheduled after failed attempts: `(step_name, attempt, delay_ms)`.
    backoff_delays_ms: Vec<(String, u32, u64)>,
}

struct FakeStepRuntime {
    journal: BTreeMap<String, StoredStep>,
    now_ms: u64,
    pending_events: VecDeque<(String, Value)>,
    waiting_since_ms: BTreeMap<String, u64>,
    fail_plan: BTreeMap<String, VecDeque<StepError>>,
    crash_after_new_steps: Option<usize>,
    step_limit: usize,
    trace: RunTrace,
    new_durable_steps: usize,
}

impl Default for FakeStepRuntime {
    fn default() -> Self {
        Self {
            journal: BTreeMap::new(),
            now_ms: 0,
            pending_events: VecDeque::new(),
            waiting_since_ms: BTreeMap::new(),
            fail_plan: BTreeMap::new(),
            crash_after_new_steps: None,
            step_limit: 1_024, // Workers Free default step limit
            trace: RunTrace::default(),
            new_durable_steps: 0,
        }
    }
}

impl FakeStepRuntime {
    fn inject_failures(&mut self, step_name: impl Into<String>, errors: Vec<StepError>) {
        self.fail_plan
            .insert(step_name.into(), VecDeque::from(errors));
    }

    fn send_event(&mut self, event_type: impl Into<String>, payload: Value) {
        self.pending_events.push_back((event_type.into(), payload));
    }

    fn advance_time(&mut self, ms: u64) {
        self.now_ms = self.now_ms.saturating_add(ms);
    }

    fn reset_invocation(&mut self) {
        self.trace = RunTrace::default();
        self.new_durable_steps = 0;
        self.crash_after_new_steps = None;
    }

    fn durable_step_count(&self) -> usize {
        self.journal
            .values()
            .filter(|s| s.kind != StoredStepKind::Sleep)
            .count()
    }

    fn check_cached(
        &mut self,
        step_name: &str,
        expected: StoredStepKind,
    ) -> Result<Option<Value>, RuntimeError> {
        let Some(stored) = self.journal.get(step_name) else {
            return Ok(None);
        };
        if stored.kind != expected {
            return Err(RuntimeError::StepMismatch {
                step_name: step_name.to_owned(),
                expected,
                actual: stored.kind,
            });
        }
        self.trace.replayed_steps.push(step_name.to_owned());
        Ok(Some(stored.value.clone()))
    }

    fn compute_backoff_ms(config: &StepConfig, failed_attempt: u32) -> u64 {
        let base = config.retries.delay_ms;
        match config.retries.backoff {
            Backoff::Constant => base,
            Backoff::Linear => base.saturating_mul(u64::from(failed_attempt)),
            Backoff::Exponential => {
                let shift = failed_attempt.saturating_sub(1).min(63);
                base.saturating_mul(1u64.checked_shl(shift).unwrap_or(u64::MAX))
            }
        }
    }

    fn step_do<F>(
        &mut self,
        step_name: &str,
        config: &StepConfig,
        op: F,
    ) -> Result<Option<Value>, RuntimeError>
    where
        F: FnOnce() -> Result<Value, RuntimeError>,
    {
        self.trace.encountered_steps.push(step_name.to_owned());
        if let Some(cached) = self.check_cached(step_name, StoredStepKind::Do)? {
            return Ok(Some(cached));
        }
        if self.durable_step_count() >= self.step_limit {
            return Err(RuntimeError::StepLimitExceeded {
                limit: self.step_limit,
            });
        }

        let max_attempts = config.retries.limit.saturating_add(1);
        let mut attempt = 0u32;
        let result = loop {
            attempt += 1;
            let injected = self
                .fail_plan
                .get_mut(step_name)
                .and_then(VecDeque::pop_front);
            match injected {
                Some(StepError::NonRetryable(msg)) => {
                    self.trace.executed_steps.push((
                        step_name.to_owned(),
                        StoredStepKind::Do,
                        attempt,
                    ));
                    return Err(RuntimeError::StepFailed {
                        step_name: step_name.to_owned(),
                        attempts: attempt,
                        message: msg,
                        non_retryable: true,
                    });
                }
                Some(StepError::Retryable(msg)) => {
                    if attempt >= max_attempts {
                        self.trace.executed_steps.push((
                            step_name.to_owned(),
                            StoredStepKind::Do,
                            attempt,
                        ));
                        return Err(RuntimeError::StepFailed {
                            step_name: step_name.to_owned(),
                            attempts: attempt,
                            message: msg,
                            non_retryable: false,
                        });
                    }
                    let delay = Self::compute_backoff_ms(config, attempt);
                    self.now_ms = self.now_ms.saturating_add(delay);
                    self.trace
                        .backoff_delays_ms
                        .push((step_name.to_owned(), attempt, delay));
                }
                None => break op()?,
            }
        };

        let bytes = serde_json::to_vec(&result).unwrap().len();
        if bytes > MAX_STEP_RESULT_BYTES {
            return Err(RuntimeError::StepResultTooLarge {
                step_name: step_name.to_owned(),
                bytes,
            });
        }

        self.journal.insert(
            step_name.to_owned(),
            StoredStep {
                kind: StoredStepKind::Do,
                value: result.clone(),
            },
        );
        self.trace
            .executed_steps
            .push((step_name.to_owned(), StoredStepKind::Do, attempt));
        self.new_durable_steps += 1;
        Ok(Some(result))
    }

    fn step_sleep(&mut self, step_name: &str, duration_ms: u64) -> Result<(), RuntimeError> {
        self.trace.encountered_steps.push(step_name.to_owned());
        if self
            .check_cached(step_name, StoredStepKind::Sleep)?
            .is_some()
        {
            return Ok(());
        }
        // Cloudflare Workflows does not count `step.sleep` toward the max step limit.
        self.now_ms = self.now_ms.saturating_add(duration_ms);
        self.trace.sleeps.push((step_name.to_owned(), duration_ms));
        self.trace
            .executed_steps
            .push((step_name.to_owned(), StoredStepKind::Sleep, 1));
        self.journal.insert(
            step_name.to_owned(),
            StoredStep {
                kind: StoredStepKind::Sleep,
                value: Value::Null,
            },
        );
        Ok(())
    }

    fn step_wait_for_event(
        &mut self,
        step_name: &str,
        event_type: &str,
        timeout_ms: u64,
    ) -> Result<Option<Value>, RuntimeError> {
        self.trace.encountered_steps.push(step_name.to_owned());
        if let Some(cached) = self.check_cached(step_name, StoredStepKind::WaitForEvent)? {
            return Ok(Some(cached));
        }
        if self.durable_step_count() >= self.step_limit {
            return Err(RuntimeError::StepLimitExceeded {
                limit: self.step_limit,
            });
        }

        if let Some(pos) = self
            .pending_events
            .iter()
            .position(|(ty, _)| ty == event_type)
        {
            let (_, payload) = self.pending_events.remove(pos).unwrap();
            self.waiting_since_ms.remove(step_name);
            self.journal.insert(
                step_name.to_owned(),
                StoredStep {
                    kind: StoredStepKind::WaitForEvent,
                    value: payload.clone(),
                },
            );
            self.trace
                .executed_steps
                .push((step_name.to_owned(), StoredStepKind::WaitForEvent, 1));
            self.new_durable_steps += 1;
            return Ok(Some(payload));
        }

        let started = *self
            .waiting_since_ms
            .entry(step_name.to_owned())
            .or_insert(self.now_ms);
        if self.now_ms.saturating_sub(started) >= timeout_ms {
            return Err(RuntimeError::EventTimeout {
                step_name: step_name.to_owned(),
                event_type: event_type.to_owned(),
            });
        }
        Ok(None)
    }

    fn should_crash(&self) -> bool {
        self.crash_after_new_steps
            .is_some_and(|limit| self.new_durable_steps >= limit)
    }

    fn run_workflow(
        &mut self,
        module: &WorkflowModule,
        workflow_name: &str,
        input: Value,
    ) -> Result<RunOutcome, RuntimeError> {
        validate_module(module).map_err(|e| RuntimeError::InvalidModule(e.to_string()))?;
        let workflows: BTreeMap<_, _> = module
            .workflows
            .iter()
            .map(|wf| (wf.name.as_str(), wf))
            .collect();
        let wf = workflows
            .get(workflow_name)
            .ok_or_else(|| RuntimeError::Eval(format!("unknown workflow `{workflow_name}`")))?;
        let prefix = format!("{workflow_name}/");
        match self.run_wf_body(wf, input, &prefix, &workflows)? {
            Flow::Returned(v) => Ok(RunOutcome::Done(v)),
            Flow::Crashed(step_name) => Ok(RunOutcome::Crashed {
                after_step: step_name,
            }),
            Flow::Waiting {
                step_name,
                event_type,
                timeout_ms,
            } => Ok(RunOutcome::WaitingForEvent {
                step_name,
                event_type,
                timeout_ms,
            }),
            Flow::Next => Err(RuntimeError::Eval("workflow exited without return".into())),
        }
    }

    fn run_wf_body(
        &mut self,
        wf: &WorkflowDef,
        input: Value,
        prefix: &str,
        workflows: &BTreeMap<&str, &WorkflowDef>,
    ) -> Result<Flow, RuntimeError> {
        let mut env = BTreeMap::new();
        env.insert("input".to_owned(), input);
        self.exec_stmts(&wf.body, &mut env, prefix, workflows)
    }

    fn exec_stmts(
        &mut self,
        stmts: &[WorkflowStmt],
        env: &mut BTreeMap<String, Value>,
        prefix: &str,
        workflows: &BTreeMap<&str, &WorkflowDef>,
    ) -> Result<Flow, RuntimeError> {
        for stmt in stmts {
            match stmt {
                WorkflowStmt::Let { name, value } => {
                    let v = eval_wf_expr(value, env)?;
                    env.insert(name.clone(), v);
                }
                WorkflowStmt::StepDo {
                    step,
                    config,
                    value,
                    bind,
                } => {
                    let step_name = format!("{prefix}{step}");
                    let env_snapshot = env.clone();
                    let val = self
                        .step_do(&step_name, config, || eval_wf_expr(value, &env_snapshot))?
                        .expect("step_do returns value");
                    env.insert(bind.clone(), val);
                    if self.should_crash() {
                        return Ok(Flow::Crashed(step_name));
                    }
                }
                WorkflowStmt::Sleep { step, duration_ms } => {
                    let step_name = format!("{prefix}{step}");
                    self.step_sleep(&step_name, *duration_ms)?;
                }
                WorkflowStmt::WaitForEvent {
                    step,
                    event_type,
                    timeout_ms,
                    bind,
                } => {
                    let step_name = format!("{prefix}{step}");
                    match self.step_wait_for_event(&step_name, event_type, *timeout_ms)? {
                        Some(payload) => {
                            env.insert(bind.clone(), payload);
                            if self.should_crash() {
                                return Ok(Flow::Crashed(step_name));
                            }
                        }
                        None => {
                            return Ok(Flow::Waiting {
                                step_name,
                                event_type: event_type.clone(),
                                timeout_ms: *timeout_ms,
                            });
                        }
                    }
                }
                WorkflowStmt::CallWorkflow {
                    step,
                    workflow,
                    args,
                    bind,
                } => {
                    let arg_val = eval_wf_expr(args, env)?;
                    let callee = workflows.get(workflow.as_str()).ok_or_else(|| {
                        RuntimeError::Eval(format!("unknown workflow `{workflow}`"))
                    })?;
                    let child_prefix = format!("{prefix}{step}/{workflow}/");
                    match self.run_wf_body(callee, arg_val, &child_prefix, workflows)? {
                        Flow::Returned(v) => {
                            env.insert(bind.clone(), v);
                        }
                        other => return Ok(other),
                    }
                }
                WorkflowStmt::If {
                    test,
                    then,
                    otherwise,
                } => {
                    let branch = if figlet_truthy(&eval_wf_expr(test, env)?) {
                        then
                    } else {
                        otherwise
                    };
                    let mut branch_env = env.clone();
                    match self.exec_stmts(branch, &mut branch_env, prefix, workflows)? {
                        Flow::Next => {}
                        other => return Ok(other),
                    }
                }
                WorkflowStmt::Return {
                    step,
                    config,
                    value,
                } => {
                    let step_name = format!("{prefix}{step}");
                    let env_snapshot = env.clone();
                    let val = self
                        .step_do(&step_name, config, || eval_wf_expr(value, &env_snapshot))?
                        .expect("step_do returns value");
                    if self.should_crash() {
                        return Ok(Flow::Crashed(step_name));
                    }
                    return Ok(Flow::Returned(val));
                }
            }
        }
        Ok(Flow::Next)
    }
}

enum Flow {
    Next,
    Returned(Value),
    Crashed(String),
    Waiting {
        step_name: String,
        event_type: String,
        timeout_ms: u64,
    },
}

fn eval_wf_expr(expr: &WorkflowExpr, env: &BTreeMap<String, Value>) -> Result<Value, RuntimeError> {
    match expr {
        WorkflowExpr::Bool(b) => Ok(Value::Bool(*b)),
        WorkflowExpr::Int(n) => Ok(json!(n)),
        WorkflowExpr::Str(s) => Ok(Value::String(s.clone())),
        WorkflowExpr::Var(name) => env
            .get(name)
            .cloned()
            .ok_or_else(|| RuntimeError::Eval(format!("unbound var `{name}`"))),
        WorkflowExpr::Field { object, name } => {
            let obj = eval_wf_expr(object, env)?;
            match obj {
                Value::Object(map) => Ok(map.get(name).cloned().unwrap_or(Value::Null)),
                _ => Err(RuntimeError::Eval(format!(
                    "cannot read field `{name}` of non-object"
                ))),
            }
        }
        WorkflowExpr::Record { fields, .. } => {
            let mut map = Map::new();
            for (k, v) in fields {
                map.insert(k.clone(), eval_wf_expr(v, env)?);
            }
            Ok(Value::Object(map))
        }
        WorkflowExpr::Not(a) => Ok(Value::Bool(!figlet_truthy(&eval_wf_expr(a, env)?))),
        WorkflowExpr::And(a, b) => {
            let left = eval_wf_expr(a, env)?;
            if figlet_truthy(&left) {
                eval_wf_expr(b, env)
            } else {
                Ok(left)
            }
        }
        WorkflowExpr::Or(a, b) => {
            let left = eval_wf_expr(a, env)?;
            if figlet_truthy(&left) {
                Ok(left)
            } else {
                eval_wf_expr(b, env)
            }
        }
        WorkflowExpr::Eq(a, b) => Ok(Value::Bool(eval_wf_expr(a, env)? == eval_wf_expr(b, env)?)),
        WorkflowExpr::Ne(a, b) => Ok(Value::Bool(eval_wf_expr(a, env)? != eval_wf_expr(b, env)?)),
    }
}

// Helper for cross-checking against compiled rust_target output
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "figlet-cf-target-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn run_rust_target_choose(g: &PlanGraph, available: bool, label: &str) -> Value {
    let dir = Temp::new();
    let src = dir.0.join("plan.rs");
    let bin = dir.0.join("plan");
    let code = format!(
        "{}\nfn main() {{\n    let v = p_choose(T_Request {{ f_available: {available}, f_label: {label:?}.to_owned() }});\n    println!(\"{{{{ \\\"accepted\\\": {{}}, \\\"label\\\": {{:?}} }}}}\", v.f_accepted, v.f_label);\n}}\n",
        to_rust(g).unwrap()
    );
    fs::write(&src, code).unwrap();
    let compile = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()))
        .args(["--edition=2024", "-o"])
        .arg(&bin)
        .arg(&src)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "{}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let exec = Command::new(&bin).output().unwrap();
    assert!(exec.status.success());
    serde_json::from_slice(&exec.stdout).unwrap()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[test]
fn golden_typescript_output_for_example_plan() {
    let g = graph(RUST_PLAN);
    let generated = to_cf_workflow(&g).unwrap();
    assert_eq!(generated, GOLDEN_RUST_PLAN_TS);
}

#[test]
fn generation_is_byte_for_byte_deterministic() {
    let g = graph(RUST_PLAN);
    let first = to_cf_workflow(&g).unwrap();
    let second = to_cf_workflow(&g).unwrap();
    let round_tripped = to_cf_workflow(&graph(&g.to_figlet().unwrap())).unwrap();
    assert_eq!(first, second);
    assert_eq!(first, round_tripped);
    assert!(!first.contains("Date.now"));
    assert!(!first.contains("Math.random"));
    assert!(!first.contains("randomUUID"));
}

#[test]
fn equivalence_with_plan_graph_reference_and_rust_target() {
    let g = graph(RUST_PLAN);
    let module = to_workflow_ir(&g).unwrap();

    for (available, expected_eval_step) in [(true, "s1"), (false, "s2")] {
        let input = json!({ "available": available, "label": "alpha" });
        let ref_eval = eval_plan_graph(&g, "evaluate", input.clone()).unwrap();
        let ref_choose = eval_plan_graph(&g, "choose", input.clone()).unwrap();
        let rust_choose = run_rust_target_choose(&g, available, "alpha");

        let mut rt_eval = FakeStepRuntime::default();
        let wf_eval = rt_eval
            .run_workflow(&module, "evaluate", input.clone())
            .unwrap();
        assert_eq!(wf_eval, RunOutcome::Done(ref_eval));
        assert_eq!(
            rt_eval.trace.encountered_steps,
            vec![format!("evaluate/{expected_eval_step}")]
        );

        let mut rt_choose = FakeStepRuntime::default();
        let wf_choose = rt_choose.run_workflow(&module, "choose", input).unwrap();
        assert_eq!(wf_choose, RunOutcome::Done(ref_choose.clone()));
        assert_eq!(ref_choose, rust_choose);
        assert_eq!(
            rt_choose.trace.encountered_steps,
            vec![
                format!("choose/s1/evaluate/{expected_eval_step}"),
                "choose/s2".to_owned(),
            ]
        );
    }
}

#[test]
fn edge_edit_changes_generated_workflow_and_execution() {
    let mut g = graph(RUST_PLAN);
    let node = g.plans[0]
        .nodes
        .iter_mut()
        .find(|n| matches!(n, GraphNode::Branch { .. }))
        .unwrap();
    if let GraphNode::Branch { yes, no, .. } = node {
        std::mem::swap(yes, no);
    }
    let original_ts = to_cf_workflow(&graph(RUST_PLAN)).unwrap();
    let edited_ts = to_cf_workflow(&g).unwrap();
    let reparsed = graph(&g.to_figlet().unwrap());
    let reparsed_ts = to_cf_workflow(&reparsed).unwrap();
    assert_ne!(original_ts, edited_ts);
    // Swapping edges preserves each node's step ID in the graph (`s2` now under `then`, `s1` under `else`);
    // reparsing `to_figlet()` reassigns sequential step IDs (`s1`, `s2`), changing only the step keys.
    assert_eq!(
        edited_ts
            .replace("`${stepPrefix}s2`,\n      DEFAULT_STEP_CONFIG,\n      async () => ({ accepted: false", "`${stepPrefix}s1`,\n      DEFAULT_STEP_CONFIG,\n      async () => ({ accepted: false")
            .replace("`${stepPrefix}s1`,\n      DEFAULT_STEP_CONFIG,\n      async () => ({ accepted: true", "`${stepPrefix}s2`,\n      DEFAULT_STEP_CONFIG,\n      async () => ({ accepted: true"),
        reparsed_ts
    );

    let module = to_workflow_ir(&g).unwrap();
    let reparsed_module = to_workflow_ir(&reparsed).unwrap();
    for available in [true, false] {
        let input = json!({ "available": available, "label": "flipped" });
        let expected = eval_plan_graph(&g, "choose", input.clone()).unwrap();
        let mut rt = FakeStepRuntime::default();
        let outcome = rt.run_workflow(&module, "choose", input.clone()).unwrap();
        assert_eq!(outcome, RunOutcome::Done(expected.clone()));
        assert_eq!(
            outcome,
            RunOutcome::Done(json!({ "accepted": !available, "label": "flipped" }))
        );
        let mut reparsed_rt = FakeStepRuntime::default();
        assert_eq!(
            reparsed_rt
                .run_workflow(&reparsed_module, "choose", input)
                .unwrap(),
            RunOutcome::Done(expected)
        );
    }
}

#[test]
fn multi_call_and_boolean_operator_equivalence() {
    let src = "\
@mode schema
type Pair = { a: bool, b: bool, tag: str }
type ResultRec = { ok: bool, same: bool, diff: bool, tag: str }

@mode plan flip
@input Pair
@output Pair
= return { a: (not input.a), b: (and input.a input.b), tag: input.tag }

@mode plan combine
@input Pair
@output ResultRec
= let (plan.flip input) as |first|
= let (plan.flip first) as |second|
let ok = (or second.a (and first.a first.b))
let same = (eq first.tag second.tag)
let diff = (ne first.a second.a)
= return { ok: ok, same: same, diff: diff, tag: second.tag }
";
    let g = graph(src);
    let ts = to_cf_workflow(&g).unwrap();
    assert!(ts.contains("function figletTruthy("));
    assert!(ts.contains("function figletEq("));
    assert!(ts.contains("${stepPrefix}s1/flip/"));
    assert!(ts.contains("${stepPrefix}s2/flip/"));

    let module = to_workflow_ir(&g).unwrap();
    for a in [false, true] {
        for b in [false, true] {
            let input = json!({ "a": a, "b": b, "tag": "t" });
            let expected = eval_plan_graph(&g, "combine", input.clone()).unwrap();
            let mut rt = FakeStepRuntime::default();
            let actual = rt.run_workflow(&module, "combine", input).unwrap();
            assert_eq!(actual, RunOutcome::Done(expected));
            assert_eq!(
                rt.trace.encountered_steps,
                vec!["combine/s1/flip/s1", "combine/s2/flip/s1", "combine/s3"]
            );
            assert!(rt.trace.replayed_steps.is_empty());
        }
    }
}

#[test]
fn replay_after_mid_run_crash_skips_completed_steps() {
    let g = graph(RUST_PLAN);
    let module = to_workflow_ir(&g).unwrap();
    let input = json!({ "available": true, "label": "durable" });

    let mut clean = FakeStepRuntime::default();
    let expected = clean
        .run_workflow(&module, "choose", input.clone())
        .unwrap();

    // Crash immediately after the first durable step (`choose/s1/evaluate/s1`) commits.
    let mut rt = FakeStepRuntime {
        crash_after_new_steps: Some(1),
        ..Default::default()
    };
    let first = rt.run_workflow(&module, "choose", input.clone()).unwrap();
    assert_eq!(
        first,
        RunOutcome::Crashed {
            after_step: "choose/s1/evaluate/s1".to_owned(),
        }
    );
    assert_eq!(
        rt.trace
            .executed_steps
            .iter()
            .map(|(n, _, _)| n.as_str())
            .collect::<Vec<_>>(),
        vec!["choose/s1/evaluate/s1"]
    );

    // Resume from persisted journal: first step must be replayed, never re-executed.
    rt.reset_invocation();
    let resumed = rt.run_workflow(&module, "choose", input.clone()).unwrap();
    assert_eq!(resumed, expected);
    assert_eq!(rt.trace.replayed_steps, vec!["choose/s1/evaluate/s1"]);
    assert_eq!(
        rt.trace
            .executed_steps
            .iter()
            .map(|(n, _, _)| n.as_str())
            .collect::<Vec<_>>(),
        vec!["choose/s2"]
    );

    // Replaying a completed instance re-executes zero steps.
    rt.reset_invocation();
    let replay_all = rt.run_workflow(&module, "choose", input).unwrap();
    assert_eq!(replay_all, expected);
    assert_eq!(
        rt.trace.replayed_steps,
        vec!["choose/s1/evaluate/s1", "choose/s2"]
    );
    assert!(rt.trace.executed_steps.is_empty());
}

#[test]
fn retry_backoff_and_non_retryable_errors() {
    let g = graph(RUST_PLAN);
    let input = json!({ "available": true, "label": "retry" });

    // Exponential backoff: fails twice, succeeds on attempt 3 with delays [10s, 20s].
    let exp_module = to_workflow_ir(&g).unwrap();
    let mut rt = FakeStepRuntime::default();
    rt.inject_failures(
        "choose/s1/evaluate/s1",
        vec![
            StepError::Retryable("transient 1".into()),
            StepError::Retryable("transient 2".into()),
        ],
    );
    let outcome = rt
        .run_workflow(&exp_module, "choose", input.clone())
        .unwrap();
    assert_eq!(
        outcome,
        RunOutcome::Done(json!({ "accepted": true, "label": "retry" }))
    );
    assert_eq!(
        rt.trace.executed_steps[0],
        ("choose/s1/evaluate/s1".to_owned(), StoredStepKind::Do, 3)
    );
    assert_eq!(
        rt.trace.backoff_delays_ms,
        vec![
            ("choose/s1/evaluate/s1".to_owned(), 1, 10_000),
            ("choose/s1/evaluate/s1".to_owned(), 2, 20_000),
        ]
    );
    assert_eq!(rt.now_ms, 30_000);

    // Linear and constant backoff configs.
    for (backoff, expected_delays) in [
        (Backoff::Constant, vec![1_000, 1_000]),
        (Backoff::Linear, vec![1_000, 2_000]),
    ] {
        let cfg = StepConfig {
            retries: RetryConfig {
                limit: 2,
                delay_ms: 1_000,
                backoff,
            },
            timeout_ms: 60_000,
        };
        let ts = to_cf_workflow_with_config(&g, cfg.clone()).unwrap();
        assert!(ts.contains(&format!("backoff: \"{}\"", backoff.as_str())));
        let mut rt = FakeStepRuntime::default();
        rt.inject_failures(
            "choose/s1/evaluate/s1",
            vec![
                StepError::Retryable("e1".into()),
                StepError::Retryable("e2".into()),
            ],
        );
        let module = figlet_core::cf_workflows_target::to_workflow_ir_with_config(&g, cfg).unwrap();
        assert!(rt.run_workflow(&module, "choose", input.clone()).is_ok());
        assert_eq!(
            rt.trace
                .backoff_delays_ms
                .iter()
                .map(|(_, _, d)| *d)
                .collect::<Vec<_>>(),
            expected_delays
        );
    }

    // Retry exhaustion stops after `1 + limit` attempts.
    let cfg = StepConfig {
        retries: RetryConfig {
            limit: 2,
            delay_ms: 500,
            backoff: Backoff::Constant,
        },
        timeout_ms: 60_000,
    };
    let module = figlet_core::cf_workflows_target::to_workflow_ir_with_config(&g, cfg).unwrap();
    let mut rt = FakeStepRuntime::default();
    rt.inject_failures(
        "choose/s1/evaluate/s1",
        vec![
            StepError::Retryable("e1".into()),
            StepError::Retryable("e2".into()),
            StepError::Retryable("e3".into()),
        ],
    );
    assert_eq!(
        rt.run_workflow(&module, "choose", input.clone()),
        Err(RuntimeError::StepFailed {
            step_name: "choose/s1/evaluate/s1".to_owned(),
            attempts: 3,
            message: "e3".to_owned(),
            non_retryable: false,
        })
    );

    // NonRetryableError terminates on attempt 1 without backoff.
    let mut rt = FakeStepRuntime::default();
    rt.inject_failures(
        "choose/s1/evaluate/s1",
        vec![StepError::NonRetryable("bad auth".into())],
    );
    assert_eq!(
        rt.run_workflow(&exp_module, "choose", input),
        Err(RuntimeError::StepFailed {
            step_name: "choose/s1/evaluate/s1".to_owned(),
            attempts: 1,
            message: "bad auth".to_owned(),
            non_retryable: true,
        })
    );
    assert!(rt.trace.backoff_delays_ms.is_empty());
}

fn approval_sleep_module() -> WorkflowModule {
    let default_step_config = StepConfig::default();
    WorkflowModule {
        types: vec![WorkflowTypeDecl {
            name: "Order".into(),
            fields: vec![WorkflowField {
                name: "id".into(),
                ty: WorkflowType::Str,
            }],
        }],
        workflows: vec![WorkflowDef {
            name: "approve_order".into(),
            class_name: "Wf_approve_order".into(),
            input: WorkflowType::Ref("Order".into()),
            output: WorkflowType::Bool,
            body: vec![
                WorkflowStmt::StepDo {
                    step: "s1".into(),
                    config: default_step_config.clone(),
                    value: WorkflowExpr::Field {
                        object: Box::new(WorkflowExpr::Var("input".into())),
                        name: "id".into(),
                    },
                    bind: "order_id".into(),
                },
                WorkflowStmt::Sleep {
                    step: "s2".into(),
                    duration_ms: 3_600_000,
                },
                WorkflowStmt::WaitForEvent {
                    step: "s3".into(),
                    event_type: "order-approval".into(),
                    timeout_ms: 86_400_000,
                    bind: "approved".into(),
                },
                WorkflowStmt::Return {
                    step: "s4".into(),
                    config: default_step_config.clone(),
                    value: WorkflowExpr::Var("approved".into()),
                },
            ],
        }],
        default_step_config,
    }
}

#[test]
fn sleep_and_wait_for_event_semantics_and_replay() {
    let module = approval_sleep_module();
    let ts = render_typescript(&module).unwrap();
    assert!(ts.contains("await step.sleep(`${stepPrefix}s2`, \"1 hour\");"));
    assert!(ts.contains("step.waitForEvent("));
    assert!(ts.contains("type: \"order-approval\", timeout: \"1 day\""));

    let input = json!({ "id": "ord-1" });
    let mut rt = FakeStepRuntime::default();

    // First run executes s1, sleeps 1 hour (not counted against step limit), then waits on s3.
    let first = rt
        .run_workflow(&module, "approve_order", input.clone())
        .unwrap();
    assert_eq!(
        first,
        RunOutcome::WaitingForEvent {
            step_name: "approve_order/s3".to_owned(),
            event_type: "order-approval".to_owned(),
            timeout_ms: 86_400_000,
        }
    );
    assert_eq!(rt.now_ms, 3_600_000);
    assert_eq!(rt.durable_step_count(), 1); // sleep does not count

    // Resuming while still waiting replays s1 and s2 without advancing virtual clock again.
    rt.reset_invocation();
    let still_waiting = rt
        .run_workflow(&module, "approve_order", input.clone())
        .unwrap();
    assert!(matches!(still_waiting, RunOutcome::WaitingForEvent { .. }));
    assert_eq!(
        rt.trace.replayed_steps,
        vec!["approve_order/s1", "approve_order/s2"]
    );
    assert!(rt.trace.executed_steps.is_empty());
    assert_eq!(rt.now_ms, 3_600_000);

    // Send matching event and resume -> completes with event payload.
    rt.reset_invocation();
    rt.send_event("order-approval", Value::Bool(true));
    let done = rt
        .run_workflow(&module, "approve_order", input.clone())
        .unwrap();
    assert_eq!(done, RunOutcome::Done(Value::Bool(true)));
    assert_eq!(
        rt.trace.replayed_steps,
        vec!["approve_order/s1", "approve_order/s2"]
    );
    assert_eq!(
        rt.trace
            .executed_steps
            .iter()
            .map(|(n, k, _)| (n.as_str(), *k))
            .collect::<Vec<_>>(),
        vec![
            ("approve_order/s3", StoredStepKind::WaitForEvent),
            ("approve_order/s4", StoredStepKind::Do),
        ]
    );

    // Event buffered before workflow reaches waitForEvent is delivered immediately.
    let mut buffered_rt = FakeStepRuntime::default();
    buffered_rt.send_event("order-approval", Value::Bool(false));
    let buffered_done = buffered_rt
        .run_workflow(&module, "approve_order", input.clone())
        .unwrap();
    assert_eq!(buffered_done, RunOutcome::Done(Value::Bool(false)));

    // Timeout triggers when clock reaches waiting_since + timeout_ms without event.
    let mut timeout_rt = FakeStepRuntime::default();
    assert!(matches!(
        timeout_rt
            .run_workflow(&module, "approve_order", input.clone())
            .unwrap(),
        RunOutcome::WaitingForEvent { .. }
    ));
    timeout_rt.reset_invocation();
    timeout_rt.advance_time(86_400_000);
    assert_eq!(
        timeout_rt.run_workflow(&module, "approve_order", input),
        Err(RuntimeError::EventTimeout {
            step_name: "approve_order/s3".to_owned(),
            event_type: "order-approval".to_owned(),
        })
    );
}

#[test]
fn rejects_unsupported_repo_fixtures_and_cloudflare_constraints() {
    for fixture in [PLAN_FIXTURE, REPORT_FIXTURE, OPERATORS_FIXTURE] {
        let doc = parse(fixture).unwrap();
        assert!(PlanGraph::from_document(&doc).is_err());
    }

    // Refined primitives and optional fields must not be silently erased.
    let refined = graph("@mode plan p\n@input int(min=0)\n@output int\n= return input\n");
    assert!(to_cf_workflow(&refined).is_err());

    let optional = graph(
        "@mode schema\ntype R = { a?: str }\n@mode plan p\n@input R\n@output bool\n= return true\n",
    );
    assert!(to_cf_workflow(&optional).is_err());

    // Step timeout > 30 minutes and retry limit > 10,000 rejected.
    let g = graph(RUST_PLAN);
    assert!(
        to_cf_workflow_with_config(
            &g,
            StepConfig {
                timeout_ms: MAX_STEP_TIMEOUT_MS + 1,
                ..StepConfig::default()
            }
        )
        .is_err()
    );
    assert!(
        to_cf_workflow_with_config(
            &g,
            StepConfig {
                retries: RetryConfig {
                    limit: 10_001,
                    delay_ms: 1_000,
                    backoff: Backoff::Constant,
                },
                timeout_ms: 60_000,
            }
        )
        .is_err()
    );

    // Duplicate step IDs within a workflow rejected.
    let mut dup = to_workflow_ir(&g).unwrap();
    if let WorkflowStmt::If {
        then, otherwise, ..
    } = &mut dup.workflows[0].body[0]
        && let (WorkflowStmt::Return { step: s1, .. }, WorkflowStmt::Return { step: s2, .. }) =
            (&mut then[0], &mut otherwise[0])
    {
        *s2 = s1.clone();
    }
    assert!(validate_module(&dup).is_err());

    // waitForEvent event type with `.` or > 100 chars rejected.
    let mut bad_event = approval_sleep_module();
    if let WorkflowStmt::WaitForEvent { event_type, .. } = &mut bad_event.workflows[0].body[2] {
        *event_type = "order.approved".into();
    }
    assert!(validate_module(&bad_event).is_err());

    if let WorkflowStmt::WaitForEvent { event_type, .. } = &mut bad_event.workflows[0].body[2] {
        *event_type = "a".repeat(101);
    }
    assert!(validate_module(&bad_event).is_err());

    // Step name exceeding Cloudflare's 256-character limit rejected.
    let mut long_step = approval_sleep_module();
    if let WorkflowStmt::StepDo { step, .. } = &mut long_step.workflows[0].body[0] {
        *step = "s".repeat(MAX_STEP_NAME_LEN);
    }
    assert!(validate_module(&long_step).is_err());
}

#[test]
fn journal_kind_mismatch_and_step_result_size_limit() {
    let module = approval_sleep_module();
    let input = json!({ "id": "ord-2" });

    let mut mismatch_rt = FakeStepRuntime::default();
    mismatch_rt.journal.insert(
        "approve_order/s1".to_owned(),
        StoredStep {
            kind: StoredStepKind::Sleep,
            value: Value::Null,
        },
    );
    assert_eq!(
        mismatch_rt.run_workflow(&module, "approve_order", input.clone()),
        Err(RuntimeError::StepMismatch {
            step_name: "approve_order/s1".to_owned(),
            expected: StoredStepKind::Do,
            actual: StoredStepKind::Sleep,
        })
    );

    let mut oversized_rt = FakeStepRuntime::default();
    let oversized_input = json!({ "id": "x".repeat(MAX_STEP_RESULT_BYTES + 1) });
    assert!(matches!(
        oversized_rt.run_workflow(&module, "approve_order", oversized_input),
        Err(RuntimeError::StepResultTooLarge { .. })
    ));
}
