use figlet_core::{
    ast::{ExprKind, Pos},
    parse,
    plan_graph::{GraphNode, PlanGraph},
    rust_target::to_rust,
};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{fs, path::PathBuf};
const FIXTURE: &str = include_str!("../../../examples/rust-plan.figlet");

fn graph(s: &str) -> PlanGraph {
    PlanGraph::from_document(&parse(s).unwrap()).unwrap()
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "figlet-target-{}-{}",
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

fn compile(source: &str, run: bool) -> (Output, Option<Output>) {
    let dir = Temp::new();
    let src = dir.0.join("plan.rs");
    let bin = dir.0.join("plan");
    fs::write(&src, source).unwrap();
    let mut cmd = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()));
    cmd.args(["--edition=2024", "-o"]).arg(&bin).arg(&src);
    if !run {
        cmd.args(["--crate-type=lib", "--emit=metadata"]);
    }
    let output = cmd.output().unwrap();
    let execution = if run && output.status.success() {
        Some(Command::new(bin).output().unwrap())
    } else {
        None
    };
    (output, execution)
}
fn rejects(source: &str, expected: &str) {
    let (result, _) = compile(&to_rust(&graph(source)).unwrap(), false);
    let diagnostics = String::from_utf8_lossy(&result.stderr);
    assert!(
        !result.status.success() && diagnostics.contains(expected),
        "{diagnostics}"
    );
}

#[test]
fn graph_round_trip_and_execution() {
    let g = graph(FIXTURE);
    let text = g.to_figlet().unwrap();
    let reparsed = graph(&text);
    assert_eq!(text, reparsed.to_figlet().unwrap());
    assert_eq!(to_rust(&g).unwrap(), to_rust(&reparsed).unwrap());
    assert_eq!(g.plans[1].nodes.len(), 4);
    let code = to_rust(&g).unwrap()
        + r#"
fn main() {
    for available in [true, false] {
        let v = p_choose(T_Request { f_available: available, f_label: "x".to_owned() });
        assert_eq!(v.f_accepted, available);
        assert_eq!(v.f_label, "x");
    }
}
"#;
    let (result, executed) = compile(&code, true);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(executed.unwrap().status.success());
}
#[test]
fn graph_edit_is_not_source_echo() {
    let mut g = graph(FIXTURE);
    let node = g.plans[0]
        .nodes
        .iter_mut()
        .find(|n| matches!(n, GraphNode::Branch { .. }))
        .unwrap();
    if let GraphNode::Branch { test, .. } = node {
        *test = figlet_core::ast::Expr {
            at: Pos(1, 1),
            kind: ExprKind::Literal {
                value: false.into(),
            },
        };
    }
    let printed = g.to_figlet().unwrap();
    assert!(printed.contains("if false"));
    assert_eq!(to_rust(&g).unwrap(), to_rust(&graph(&printed)).unwrap());
    assert_ne!(to_rust(&g).unwrap(), to_rust(&graph(FIXTURE)).unwrap());
}
#[test]
fn wrong_nested_input_is_rejected_by_rust() {
    rejects(
        &FIXTURE.replace("plan.evaluate input", "plan.evaluate input.label"),
        "mismatched types",
    );
}
#[test]
fn wrong_return_field_is_rejected_by_rust() {
    rejects(
        &FIXTURE.replace("accepted: true", "accepted: 1"),
        "mismatched types",
    );
}
#[test]
fn wrong_condition_is_rejected_by_rust() {
    rejects(
        &FIXTURE.replace("if input.available", "if input.label"),
        "mismatched types",
    );
}
#[test]
fn missing_return_is_rejected_by_rust() {
    rejects(
        "@mode plan p\n@input bool\n@output bool\nif input\n  = return true\n",
        "E0317",
    );
}
#[test]
fn graph_cycle_and_missing_node_rejected() {
    let mut g = graph(FIXTURE);
    let entry = g.plans[1].entry.unwrap();
    if let GraphNode::Call { next, .. } = &mut g.plans[1].nodes[entry] {
        *next = Some(entry);
    }
    assert!(g.validate().is_err());
    if let GraphNode::Call { next, .. } = &mut g.plans[1].nodes[entry] {
        *next = Some(999);
    }
    assert!(g.validate().is_err());
}
#[test]
fn recursive_plans_rejected() {
    let p =
        parse("@mode plan p\n@input bool\n@output bool\n= let (plan.p input) as |v|\n= return v\n")
            .unwrap();
    assert!(PlanGraph::from_document(&p).is_err());
}
#[test]
fn unsupported_effect_rejected() {
    let p = parse("@mode plan p\n@input bool\n@output bool\n= await_approval \"Proceed?\" as |v|\n= return v\n").unwrap();
    assert!(PlanGraph::from_document(&p).is_err());
}
#[test]
fn unsupported_constraints_not_silently_erased() {
    let g = graph("@mode plan p\n@input int(min=0)\n@output int\n= return input\n");
    assert!(to_rust(&g).is_err());
}

#[test]
fn graph_edge_edit_round_trips() {
    let mut g = graph(FIXTURE);
    let node = g.plans[0]
        .nodes
        .iter_mut()
        .find(|n| matches!(n, GraphNode::Branch { .. }))
        .unwrap();
    if let GraphNode::Branch { yes, no, .. } = node {
        std::mem::swap(yes, no);
    }
    let printed = g.to_figlet().unwrap();
    let code = to_rust(&g).unwrap();
    assert_eq!(code, to_rust(&graph(&printed)).unwrap());
    assert_ne!(code, to_rust(&graph(FIXTURE)).unwrap());
    let code = code
        + r#"
fn main() {
    assert!(!p_choose(T_Request { f_available: true, f_label: "x".to_owned() }).f_accepted);
    assert!(p_choose(T_Request { f_available: false, f_label: "x".to_owned() }).f_accepted);
}
"#;
    let (result, executed) = compile(&code, true);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(executed.unwrap().status.success());
}
