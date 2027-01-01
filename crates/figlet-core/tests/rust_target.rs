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
    assert!(to_rust(&PlanGraph::from_document(&p).unwrap()).is_err());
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

const RESUME: &str = include_str!("../../../examples/resumable-plan.figlet");

fn build_exe(dir: &Temp, code: &str, name: &str) -> PathBuf {
    let source = dir.0.join(format!("{name}.rs"));
    let binary = dir.0.join(name);
    fs::write(&source, code).unwrap();
    let result = Command::new(std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into()))
        .args(["--edition=2024", "-o"])
        .arg(&binary)
        .arg(source)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    binary
}
fn exec_at(bin: &PathBuf, args: &[&str]) -> Output {
    Command::new(bin).args(args).output().unwrap()
}

const DRIVER: &str = r#"
fn save(path:&str, checkpoint:&Checkpoint) {
    use std::io::Write;
    let temporary=format!("{path}.next");
    let mut file=std::fs::File::create(&temporary).unwrap();
    file.write_all(&checkpoint.to_bytes().unwrap()).unwrap();
    file.sync_all().unwrap();
    std::fs::rename(temporary,path).unwrap();
    std::fs::File::open(std::path::Path::new(path).parent().unwrap()).unwrap().sync_all().unwrap();
}
fn main() {
    let args:Vec<String>=std::env::args().collect();
    let path=&args[1];
    let mut c = if args[2]=="start" {
        start_choose("run-A".to_owned(),T_Request{f_label:"Proceed?".into()}).unwrap()
    } else {
        match Checkpoint::from_bytes(&std::fs::read(path).unwrap()) {
            Ok(c)=>c,
            Err(e)=>{eprintln!("{e:?}");std::process::exit(2)}
        }
    };
    if args[2]=="yes" || args[2]=="no" || args[2]=="answer-only" {
        let request=c.pending().unwrap();
        let value=args[2]!="no";
        let mut wrong=request.clone();wrong.run_id="other".into();
        assert_eq!(c.answer(&wrong,value),Err(StateError::WrongApproval));
        wrong=request.clone();wrong.prompt="wrong".into();
        assert_eq!(c.answer(&wrong,value),Err(StateError::WrongApproval));
        c.answer(&request,value).unwrap();
        c.answer(&request,value).unwrap();
        assert_eq!(c.answer(&request,!value),Err(StateError::ConflictingAnswer));
        if args[2]=="answer-only" { save(path,&c); std::process::exit(42); }
    }
    let outcome=advance_choose(&mut c).unwrap();
    if args[2]=="crash-after-advance" { std::process::exit(43); }
    save(path,&c);
    match outcome {
        Run::Waiting(r)=>println!("WAIT {}",r.step),
        Run::Done(d)=>println!("DONE {} {}",d.f_accepted,d.f_label),
    }
}
"#;
#[test]
fn approval_resume_across_processes_and_version_fence() {
    use figlet_core::rust_target::to_resumable_rust;
    let dir = Temp::new();
    let cfg = dir.0.join("checkpoint.bin");
    let file = cfg.to_str().unwrap();
    let graph = graph(RESUME);
    let canonical = graph.to_figlet().unwrap();
    assert_eq!(
        to_resumable_rust(&graph).unwrap(),
        to_resumable_rust(&super_graph(&canonical)).unwrap()
    );
    let code = to_resumable_rust(&graph).unwrap() + DRIVER;
    let binary = build_exe(&dir, &code, "original");
    let start = exec_at(&binary, &[file, "start"]);
    assert!(
        start.status.success(),
        "{}",
        String::from_utf8_lossy(&start.stderr)
    );
    let first = String::from_utf8(start.stdout).unwrap();
    assert!(first.starts_with("WAIT "));
    // A real process exit and restart on the exact same executable.
    let repeat = exec_at(&binary, &[file, "poll"]);
    assert!(repeat.status.success());
    assert_eq!(first, String::from_utf8(repeat.stdout).unwrap());
    let edited = RESUME.replace(
        "= await_approval input.label",
        "= await_approval \"Changed offer\"",
    );
    let changed = build_exe(
        &dir,
        &(to_resumable_rust(&super_graph(&edited)).unwrap() + DRIVER),
        "changed",
    );
    let mismatch = exec_at(&changed, &[file, "poll"]);
    assert_eq!(mismatch.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("WrongVersion"));
    let saved = exec_at(&binary, &[file, "answer-only"]);
    assert_eq!(saved.status.code(), Some(42));
    let before = fs::read(&cfg).unwrap();
    let interrupted = exec_at(&binary, &[file, "crash-after-advance"]);
    assert_eq!(interrupted.status.code(), Some(43));
    assert_eq!(fs::read(&cfg).unwrap(), before);
    let next = exec_at(&binary, &[file, "poll"]);
    assert!(
        next.status.success(),
        "{}",
        String::from_utf8_lossy(&next.stderr)
    );
    let second = String::from_utf8(next.stdout).unwrap();
    assert!(second.starts_with("WAIT "));
    assert_ne!(
        first, second,
        "distinct nested call sites need distinct approval identities"
    );
    let end = exec_at(&binary, &[file, "no"]);
    assert!(
        end.status.success(),
        "{}",
        String::from_utf8_lossy(&end.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&end.stdout).trim(),
        "DONE false Proceed?"
    );
    let after = exec_at(&binary, &[file, "poll"]);
    assert!(after.status.success());
    assert_eq!(end.stdout, after.stdout);
    let raw = fs::read(&cfg).unwrap();
    assert!(raw.starts_with(b"FIGR1"));
    fs::write(&cfg, &raw[..raw.len() - 1]).unwrap();
    let truncated = exec_at(&binary, &[file, "poll"]);
    assert_eq!(truncated.status.code(), Some(2));
}
fn super_graph(s: &str) -> PlanGraph {
    graph(s)
}

#[test]
fn approval_input_is_checked_by_rust() {
    use figlet_core::rust_target::to_resumable_rust;
    let g = graph(&RESUME.replace("= await_approval input.label", "= await_approval true"));
    let (result, _) = compile(&to_resumable_rust(&g).unwrap(), false);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("mismatched types"));
}
#[test]
fn aliasing_approval_steps_is_rejected() {
    let mut g = graph(RESUME);
    let approval = g.plans[0]
        .nodes
        .iter()
        .find_map(|n| match n {
            GraphNode::Approval { step, .. } => Some(step.clone()),
            _ => None,
        })
        .unwrap();
    let ret = g.plans[0]
        .nodes
        .iter_mut()
        .find(|n| matches!(n, GraphNode::Return { .. }))
        .unwrap();
    if let GraphNode::Return { step, .. } = ret {
        *step = approval;
    }
    assert!(g.validate().is_err());
}

#[test]
fn edited_graph_binding_names_cannot_change_meaning_on_round_trip() {
    use figlet_core::ast::Expr;
    let source =
        "@mode plan p\n@input bool\n@output bool\nlet a = false\nlet b = true\n= return b\n";
    for name in ["a", "true", "false", "null", "1", "a-b", ""] {
        let mut g = graph(source);
        let n = g.plans[0]
            .nodes
            .iter_mut()
            .find(|n| matches!(n, GraphNode::Let { name, .. } if name == "b"))
            .unwrap();
        if let GraphNode::Let { name: bind, .. } = n {
            *bind = name.to_owned();
        }
        assert!(g.validate().is_err(), "allowed binding {name:?}");
        assert!(g.to_figlet().is_err());
        assert!(to_rust(&g).is_err());
    }
    let mut g = graph(source);
    let n = g.plans[0]
        .nodes
        .iter_mut()
        .find(|n| matches!(n, GraphNode::Return { .. }))
        .unwrap();
    if let GraphNode::Return { value, .. } = n {
        *value = Expr {
            at: Pos(1, 1),
            kind: ExprKind::Name {
                name: "true".to_owned(),
            },
        };
    }
    assert!(g.to_figlet().is_err());
    assert!(to_rust(&g).is_err());
}

#[test]
fn executable_paths_not_join_metadata_determine_reachability() {
    let source = "@mode plan p\n@input bool\n@output bool\nif input\n  = return true\nelse\n  = return false\n= return false\n";
    let parsed = parse(source).unwrap();
    assert!(PlanGraph::from_document(&parsed).is_err());
    let valid = "@mode plan p\n@input bool\n@output bool\nif input\n  = return true\nelse\n  = return false\n";
    let mut g = graph(valid);
    let branch = g.plans[0].entry.unwrap();
    if let GraphNode::Branch { join, .. } = &mut g.plans[0].nodes[branch] {
        *join = Some(999);
    }
    assert!(
        g.validate()
            .unwrap_err()
            .message
            .contains("missing branch join")
    );
    let mut g = graph(valid);
    let branch = g.plans[0].entry.unwrap();
    if let GraphNode::Branch { yes, .. } = &mut g.plans[0].nodes[branch] {
        *yes = Some(branch);
    }
    assert!(g.validate().unwrap_err().message.contains("cycle"));
    // This graph's join is metadata on a branch whose arms both return;
    // overstatement of its reachability must not pass even if the join exists.
    let mut g = graph(valid);
    let branch = g.plans[0].entry.unwrap();
    let node = g.plans[0].nodes[0].clone();
    let join_id = g.plans[0].nodes.len();
    g.plans[0].nodes.push(node);
    if let GraphNode::Branch { join, .. } = &mut g.plans[0].nodes[branch] {
        *join = Some(join_id);
    }
    assert!(
        g.validate()
            .unwrap_err()
            .message
            .contains("unreachable graph node")
    );
}

#[test]
fn structural_join_shape_accepts_early_returns_and_rejects_nonstructured_edges() {
    // A terminal nested branch may have the enclosing stop as metadata, provided
    // another real path can reach that stop.
    let source = "@mode plan p\n@input bool\n@output bool\nif input\n  if input\n    = return true\n  else\n    = return false\n= return false\n";
    let g = graph(source);
    let rebuilt = graph(&g.to_figlet().unwrap());
    assert_eq!(to_rust(&g).unwrap(), to_rust(&rebuilt).unwrap());
    let (result, executed) = compile(
        &(to_rust(&g).unwrap() + "\nfn main(){ assert!(p_p(true)); assert!(!p_p(false)); }"),
        true,
    );
    assert!(result.status.success());
    assert!(executed.unwrap().status.success());
    // Same-block and branch-sharing contracts are stricter than arbitrary DAGs.
    // A one-arm branch swap cannot be faithfully represented in this subset.
    let mut g = graph(FIXTURE);
    let entry = g.plans[1].entry.unwrap();
    let b = match g.plans[1].nodes[entry] {
        GraphNode::Call {
            next: Some(next), ..
        } => next,
        _ => panic!("expected call"),
    };
    if let GraphNode::Branch { yes, no, .. } = &mut g.plans[1].nodes[b] {
        std::mem::swap(yes, no);
    }
    assert!(
        g.to_figlet()
            .unwrap_err()
            .message
            .contains("empty true branch")
    );
    assert!(to_rust(&g).is_err());
}

#[test]
fn string_literals_escape_braces_quotes_slashes_controls_and_unicode() {
    let wanted = "{left} \\\\{right} \"quote\"\n\t\u{0001} café 🦀";
    let mut g = graph("@mode plan p\n@input bool\n@output str\n= return \"old\"\n");
    if let GraphNode::Return { value, .. } = &mut g.plans[0].nodes[0] {
        value.kind = ExprKind::Literal {
            value: wanted.into(),
        };
    }
    let printed = g.to_figlet().unwrap();
    assert!(printed.contains("\\{left\\}"));
    let rebuilt = graph(&printed);
    assert_eq!(to_rust(&g).unwrap(), to_rust(&rebuilt).unwrap());
    assert_eq!(rebuilt.to_figlet().unwrap(), printed);
    let (result, executed) = compile(
        &(to_rust(&rebuilt).unwrap()
            + &format!("\nfn main() {{ assert_eq!(p_p(true), {wanted:?}); }}")),
        true,
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(executed.unwrap().status.success());
}

#[test]
fn explicit_step_ids_preserve_edited_branch_identity_and_resumable_rust() {
    use figlet_core::rust_target::to_resumable_rust;
    let mut g = graph(FIXTURE);
    let first_branch = g.plans[0].entry.unwrap();
    if let GraphNode::Branch { yes, no, .. } = &mut g.plans[0].nodes[first_branch] {
        std::mem::swap(yes, no);
    }
    let text = g.to_figlet().unwrap();
    assert!(text.contains("@step(s2) return { accepted: false"));
    assert!(text.contains("@step(s1) return { accepted: true"));
    assert!(text.find("@step(s2)").unwrap() < text.find("@step(s1)").unwrap());
    let rebuilt = graph(&text);
    let branch = |g: &PlanGraph| {
        let p = &g.plans[0];
        if let GraphNode::Branch {
            yes: Some(a),
            no: Some(b),
            ..
        } = p.nodes[p.entry.unwrap()]
        {
            let get_step = |i| match &p.nodes[i] {
                GraphNode::Return { step, .. } => step.clone(),
                _ => panic!("not a return"),
            };
            (get_step(a), get_step(b))
        } else {
            panic!("not a branch");
        }
    };
    assert_eq!(branch(&g), ("s2".into(), "s1".into()));
    assert_eq!(branch(&g), branch(&rebuilt));
    assert_eq!(
        to_resumable_rust(&g).unwrap(),
        to_resumable_rust(&rebuilt).unwrap()
    );
    assert_eq!(text, rebuilt.to_figlet().unwrap());
}

#[test]
fn explicit_implicit_steps_are_unique_per_plan_without_renumbering_legacy_source() {
    let mixed = "@mode plan p\n@input bool\n@output bool\n= @step(review) await_approval \"Review?\" as |yes|\n= return yes\n";
    let g = graph(mixed);
    let text = g.to_figlet().unwrap();
    assert!(text.contains("@step(review) await_approval"));
    assert!(text.contains("@step(s2) return"));
    assert_eq!(text, graph(&text).to_figlet().unwrap());
    for source in [
        mixed.replace("@step(review)", "@step(s2)"),
        mixed.replace("= return yes", "= @step(review) return yes"),
        mixed.replace("@step(review)", "@step(1)"),
    ] {
        assert!(parse(&source).is_err());
    }
    let other = mixed.replace("@mode plan p", "@mode plan q");
    assert!(parse(&format!("{mixed}\n{other}")).is_ok());
    let legacy = mixed.replace("@step(review) ", "");
    let printed = graph(&legacy).to_figlet().unwrap();
    assert!(printed.contains("@step(s1) await_approval"));
    assert!(printed.contains("@step(s2) return"));
}

#[test]
fn edited_identifiers_numbers_and_open_maps_fail_closed() {
    let mut g = graph("@mode plan p\n@input int\n@output int\n= return input\n");
    if let GraphNode::Return { value, .. } = &mut g.plans[0].nodes[0] {
        value.kind = ExprKind::Literal {
            value: 9_007_199_254_740_992_i64.into(),
        };
    }
    assert!(to_rust(&g).is_err());
    let mut g = graph(FIXTURE);
    g.plans[0].name = "1invalid".to_owned();
    assert!(g.validate().is_err());
    let mut g = graph(FIXTURE);
    g.types[0].name = "request".to_owned();
    assert!(g.validate().is_err());
    let g = graph(
        "@mode schema\ntype AnyMap = {}\n@mode plan p\n@input AnyMap\n@output AnyMap\n= return input\n",
    );
    assert!(to_rust(&g).unwrap_err().message.contains("open map"));
}

const CONTINUATION: &str = include_str!("../../../examples/continuation-plan.figlet");

const CONTINUATION_DRIVER: &str = r#"
fn save(path:&str, checkpoint:&Checkpoint) {
    use std::io::Write;
    let temporary=format!("{path}.next");
    let mut file=std::fs::File::create(&temporary).unwrap();
    file.write_all(&checkpoint.to_bytes().unwrap()).unwrap();
    file.sync_all().unwrap();
    std::fs::rename(temporary,path).unwrap();
    std::fs::File::open(std::path::Path::new(path).parent().unwrap()).unwrap().sync_all().unwrap();
}
fn main() {
    let args:Vec<String>=std::env::args().collect();
    let path=&args[1];
    let action=&args[2];
    let mut c=if action=="start" {
        start_choose("run-A".into(),T_Request{f_allowed:true,f_label:"Proceed?".into()}).unwrap()
    } else {
        match Checkpoint::from_bytes(&std::fs::read(path).unwrap()) {
            Ok(v)=>v,Err(e)=>{ eprintln!("{e:?}");std::process::exit(2) }
        }
    };
    if action=="answer-only" || action=="yes" || action=="no" {
        let req=c.pending().unwrap();
        let before=c.to_bytes().unwrap();
        let count=c.executed_nodes();
        let mut wrong=req.clone(); wrong.run_id="other".into();
        assert_eq!(c.answer(&wrong,true),Err(StateError::WrongApproval));
        wrong=req.clone(); wrong.step="choose/ghost".into();
        assert_eq!(c.answer(&wrong,true),Err(StateError::WrongApproval));
        wrong=req.clone(); wrong.prompt="other".into();
        assert_eq!(c.answer(&wrong,true),Err(StateError::WrongApproval));
        wrong=req.clone(); wrong.plan="other".into();
        assert_eq!(c.answer(&wrong,true),Err(StateError::WrongApproval));
        if req.step=="choose/second" {
            // The prior receipt survived a process restart. It is accepted as
            // a no-op while the second receipt is pending, not reexecuted.
            let mut old=req.clone(); old.step="choose/first".into();
            c.answer(&old,true).unwrap();
            assert_eq!(c.answer(&old,false),Err(StateError::ConflictingAnswer));
            assert_eq!(c.to_bytes().unwrap(),before);
        }
        wrong=req.clone(); wrong.version="other artifact".into();
        assert_eq!(c.answer(&wrong,true),Err(StateError::WrongApproval));
        assert_eq!(c.to_bytes().unwrap(),before);
        let accepted=action!="no";
        c.answer(&req,accepted).unwrap();
        assert_eq!(c.executed_nodes(),count);
        let answered=c.to_bytes().unwrap();
        c.answer(&req,accepted).unwrap();
        assert_eq!(c.to_bytes().unwrap(),answered);
        assert_eq!(c.answer(&req,!accepted),Err(StateError::ConflictingAnswer));
        assert_eq!(c.to_bytes().unwrap(),answered);
        if action=="answer-only" {save(path,&c); std::process::exit(42)}
    }
    let outcome=advance_choose(&mut c).unwrap();
    if action=="crash-after-advance" {std::process::exit(43)}
    save(path,&c);
    match outcome {
        Run::Waiting(req)=>println!("WAIT {} {}",req.step,c.executed_nodes()),
        Run::Done(d)=>println!("DONE {} {} {}",d.f_accepted,d.f_label,c.executed_nodes()),
    }
}
"#;

#[test]
fn typed_continuation_resume_skips_preceding_nodes_and_fences_receipts_and_versions() {
    use figlet_core::continuation_target::to_continuation_rust;
    let dir = Temp::new();
    let path = dir.0.join("continuation.bin");
    let file = path.to_str().unwrap();
    let g = graph(CONTINUATION);
    let emitted = to_continuation_rust(&g).unwrap();
    assert!(emitted.contains("enum State"));
    assert!(emitted.contains("State::Wait"));
    assert!(!emitted.contains("struct Replay"));
    assert_eq!(
        emitted,
        to_continuation_rust(&graph(&g.to_figlet().unwrap())).unwrap()
    );
    let bin = build_exe(&dir, &(emitted + CONTINUATION_DRIVER), "continuation");
    let expect = |action: &str, line: &str| {
        let ran = exec_at(&bin, &[file, action]);
        assert!(
            ran.status.success(),
            "{}",
            String::from_utf8_lossy(&ran.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), line);
    };
    // First suspend visits two lets and one approval. Repeated polling must not
    // execute any of those again, even across operating-system processes.
    expect("start", "WAIT choose/first 3");
    expect("poll", "WAIT choose/first 3");
    let old = to_continuation_rust(&graph(
        &CONTINUATION.replace("let gate = input.allowed", "let gate = false"),
    ))
    .unwrap();
    let changed = build_exe(&dir, &(old + CONTINUATION_DRIVER), "changed-continuation");
    let mismatch = exec_at(&changed, &[file, "poll"]);
    assert_eq!(mismatch.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("WrongVersion"));
    let answer = exec_at(&bin, &[file, "answer-only"]);
    assert_eq!(
        answer.status.code(),
        Some(42),
        "{}",
        String::from_utf8_lossy(&answer.stderr)
    );
    let saved = fs::read(&path).unwrap();
    let crash = exec_at(&bin, &[file, "crash-after-advance"]);
    assert_eq!(crash.status.code(), Some(43));
    assert_eq!(fs::read(&path).unwrap(), saved);
    // Only the branch node, local let and second approval execute now. The
    // accepted first receipt is not looked up to recompute the initial prefix.
    expect("poll", "WAIT choose/second 6");
    expect("poll", "WAIT choose/second 6");
    expect("no", "DONE false Proceed? 7");
    expect("poll", "DONE false Proceed? 7");
    let raw = fs::read(&path).unwrap();
    assert!(raw.starts_with(b"FIGC1"));
    fs::write(&path, &raw[..raw.len() - 1]).unwrap();
    assert_eq!(exec_at(&bin, &[file, "poll"]).status.code(), Some(2));
}

#[test]
fn continuation_and_replay_have_equivalent_outcomes_on_every_fixture_branch() {
    use figlet_core::continuation_target::to_continuation_rust;
    use figlet_core::rust_target::to_resumable_rust;
    let g = graph(CONTINUATION);
    let code = format!(
        "mod replay {{\n{}\n}}\nmod direct {{\n{}\n}}\n",
        to_resumable_rust(&g).unwrap(),
        to_continuation_rust(&g).unwrap()
    ) + r#"
fn main(){
    for allowed in [false,true] {
        for first in [false,true] {
            for second in [false,true] {
                let mut a=replay::start_choose("run".into(),replay::T_Request{f_allowed:allowed,f_label:"foo".into()}).unwrap();
                let mut b=direct::start_choose("run".into(),direct::T_Request{f_allowed:allowed,f_label:"foo".into()}).unwrap();
                for answer in [first,second] {
                    match (replay::advance_choose(&mut a).unwrap(),direct::advance_choose(&mut b).unwrap()) {
                        (replay::Run::Waiting(x),direct::Run::Waiting(y))=>{
                            assert_eq!((x.step.as_str(),x.prompt.as_str()),(y.step.as_str(),y.prompt.as_str()));
                            a.answer(&x,answer).unwrap(); b.answer(&y,answer).unwrap();
                            b=direct::Checkpoint::from_bytes(&b.to_bytes().unwrap()).unwrap();
                        },
                        (replay::Run::Done(_),direct::Run::Done(_))=>break,
                        other=>panic!("different outcomes {other:?}"),
                    }
                }
                match (replay::advance_choose(&mut a).unwrap(),direct::advance_choose(&mut b).unwrap()) {
                    (replay::Run::Done(x),direct::Run::Done(y))=>{
                        assert_eq!((x.f_accepted,x.f_label),(y.f_accepted,y.f_label));
                        assert_eq!(y.f_accepted,allowed&&first&&second);
                        assert_eq!(b.executed_nodes(),if allowed&&first{7}else{5});
                    },
                    other=>panic!("expected same completion {other:?}"),
                }
            }
        }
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
fn continuation_refuses_unsupported_graphs_and_rust_rejects_wrong_types() {
    use figlet_core::continuation_target::to_continuation_rust;
    assert!(to_continuation_rust(&graph(RESUME)).is_err());
    let incomplete = "@mode plan p\n@input bool\n@output bool\nif input\n  = return true\n";
    assert!(
        to_continuation_rust(&graph(incomplete))
            .unwrap_err()
            .message
            .contains("every continuation path")
    );
    let shadow = "@mode plan p\n@input bool\n@output bool\nlet x = input\nif input\n  let x = false\n  = return x\n= return x\n";
    assert!(
        to_continuation_rust(&graph(shadow))
            .unwrap_err()
            .message
            .contains("unique binding names")
    );
    for source in [
        CONTINUATION.replace("await_approval label", "await_approval gate"),
        CONTINUATION.replace("if (and gate a)", "if label"),
        CONTINUATION.replace("accepted: b, label:", "accepted: label, label:"),
    ] {
        let code = to_continuation_rust(&graph(&source)).unwrap();
        let (result, _) = compile(&code, false);
        assert!(
            !result.status.success(),
            "Rust accepted wrong type in {source}"
        );
        assert!(String::from_utf8_lossy(&result.stderr).contains("mismatched types"));
    }
}

#[test]
fn continuation_join_drops_branch_local_bindings_and_skips_unselected_wait() {
    use figlet_core::continuation_target::to_continuation_rust;
    let source = "@mode plan p\n@input bool\n@output bool\nlet gate = input\nif gate\n  let local = \"Approve?\"\n  = @step(wait) await_approval local as |answer|\n= @step(done) return gate\n";
    let g = graph(source);
    let code = to_continuation_rust(&g).unwrap()
        + r#"
fn main() {
    let mut c=start_p("A".into(),false).unwrap();
    assert_eq!(advance_p(&mut c).unwrap(),Run::Done(false));
    assert_eq!(c.executed_nodes(),3);
    let mut c=start_p("B".into(),true).unwrap();
    let Run::Waiting(req)=advance_p(&mut c).unwrap() else { panic!("expected approval") };
    assert_eq!(req.step,"p/wait");
    assert_eq!(c.executed_nodes(),4);
    c.answer(&req,false).unwrap();
    let mut c=Checkpoint::from_bytes(&c.to_bytes().unwrap()).unwrap();
    // Branch-local bindings are absent from the outer join's typed variant.
    assert_eq!(advance_p(&mut c).unwrap(),Run::Done(true));
    assert_eq!(c.executed_nodes(),5);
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
