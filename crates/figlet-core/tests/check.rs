use figlet_core::{Tool, Tools, check, parse, type_from_json_schema};
use serde_json::json;

const SCHEMA: &str = "
@mode schema
type Issue = { id: int, title: str, state: \"open\" | \"closed\", owner?: str, parent?: Issue }
type CardProps = { title: str, level?: 1 | 2 }
";

fn tools() -> Tools {
    let list_issues = Tool {
        input: type_from_json_schema(&json!({
            "type": "object",
            "properties": {
                "repo": { "type": "string" },
                "state": { "type": "string", "enum": ["open", "closed"] },
            },
            "required": ["repo"],
        }))
        .unwrap(),
        output: type_from_json_schema(&json!({
            "type": "array",
            "items": { "$ref": "#/$defs/Issue" },
        }))
        .unwrap(),
    };
    Tools::from([("github.list_issues".into(), list_issues)])
}

/// Codes of the errors in `source`, checked together with the types and the tools above
fn errors(source: &str) -> Vec<&'static str> {
    let document = parse(&format!("{SCHEMA}{source}")).unwrap();
    let errors = check(&document, Some(&tools()));
    errors.iter().map(|error| error.code).collect()
}

fn plan_errors(body: &str) -> Vec<&'static str> {
    errors(&format!(
        "@mode plan\n@input {{ issue: Issue, max?: int, flag: bool }}\n{body}\n"
    ))
}

fn ui_errors(body: &str) -> Vec<&'static str> {
    errors(&format!(
        "@mode ui\n@props {{ issue: Issue }}\nsignal open = false\nsignal picked = null\n{body}\n"
    ))
}

#[test]
fn tool_results_are_typed() {
    let call = "= let (github.list_issues { repo: \"a\" }) as |issues|\n";
    assert_eq!(plan_errors(&format!("{call}= return issues[0]")), [""; 0]);
    assert_eq!(
        plan_errors(&format!("{call}= return issues.title")),
        ["type-mismatch"]
    );
    assert_eq!(
        plan_errors(&format!("{call}= return issues[0].title")),
        ["possibly-null"]
    );
    assert_eq!(
        plan_errors(&format!("{call}= each issues as |i|\n  let a = i.name")),
        ["unknown-field"]
    );
}

#[test]
fn tool_arguments_are_checked() {
    assert_eq!(plan_errors("= github.delete_repo"), ["unknown-tool"]);
    assert_eq!(plan_errors("= github.list_issues"), ["missing-field"]);
    assert_eq!(
        plan_errors("= github.list_issues { repo: 1, state: \"all\", page: 2 }"),
        ["type-mismatch", "type-mismatch", "unknown-field"]
    );
}

#[test]
fn any_tool_can_be_called_without_a_list_of_tools() {
    let document = parse("@mode plan\n= let (a.b { c: 1 }) as |d|\n= return d.e").unwrap();
    assert_eq!(check(&document, None), []);
}

#[test]
fn names_have_to_be_in_scope() {
    assert_eq!(plan_errors("= return missing"), ["unknown-name"]);
    assert_eq!(
        plan_errors("if input.flag\n  let a = 1\n= return a"),
        ["unknown-name"]
    );
}

#[test]
fn optional_fields_can_be_null() {
    assert_eq!(plan_errors("let a = (gt input.max 1)"), ["type-mismatch"]);
    assert_eq!(plan_errors("let a = (gt (or input.max 5) 1)"), [""; 0]);
    assert_eq!(
        plan_errors("let a = input.issue.parent.id"),
        ["possibly-null"]
    );
}

#[test]
fn conditions_are_booleans() {
    assert_eq!(
        plan_errors("if input.issue.title\n  let a = 1"),
        ["type-mismatch"]
    );
}

#[test]
fn matches_are_exhaustive() {
    let matches = |arms: &str| plan_errors(&format!("match input.issue.state\n{arms}"));
    assert_eq!(
        matches("  \"open\"\n    let a = 1"),
        ["non-exhaustive-match"]
    );
    assert_eq!(matches("  \"open\" | \"closed\"\n    let a = 1"), [""; 0]);
    assert_eq!(
        matches("  \"open\"\n    let a = 1\n  else\n    let a = 1"),
        [""; 0]
    );
    assert_eq!(matches("  str\n    let a = 1"), [""; 0]);
    assert_eq!(
        matches("  \"opened\"\n    let a = 1\n  else\n    let a = 1"),
        ["type-mismatch"]
    );
    assert_eq!(
        plan_errors("match input.flag\n  true\n    let a = 1\n  false\n    let a = 1"),
        [""; 0]
    );
}

#[test]
fn plans_return_their_output() {
    let plan = |body: &str| errors(&format!("@mode plan\n@output {{ n: int }}\n{body}\n"));
    assert_eq!(plan("= return { n: 1 }"), [""; 0]);
    assert_eq!(plan("= return { n: \"1\" }"), ["type-mismatch"]);
    assert_eq!(plan("= return { n: (div 1 2) }"), ["type-mismatch"]);
    assert_eq!(plan("if input.a\n  = return { n: 1 }"), ["missing-return"]);
    assert_eq!(
        plan("if input.a\n  = return { n: 1 }\nelse\n  = return { n: 2 }"),
        [""; 0]
    );
}

#[test]
fn a_type_without_fields_is_any_map() {
    let plan = |body: &str| errors(&format!("@mode plan\n@output {{}}\n{body}\n"));
    assert_eq!(plan("= return { anything: 1 }"), [""; 0]);
    assert_eq!(plan("= return 1"), ["type-mismatch"]);
}

#[test]
fn literals_respect_constraints() {
    let plan = |value: &str| {
        errors(&format!(
            "@mode plan\n@output int(min=0, max=10)\n= return {value}\n"
        ))
    };
    assert_eq!(plan("10"), [""; 0]);
    assert_eq!(plan("11"), ["type-mismatch"]);
}

#[test]
fn types_are_declared_and_not_circular() {
    let schema = |source: &str| errors(&format!("@mode schema\n{source}\n"));
    assert_eq!(schema("type A = [B]"), ["unknown-type"]);
    assert_eq!(schema("type A = int | B\ntype B = A"), ["circular-type"; 2]);
    assert_eq!(schema("type A = { next: A | null }"), [""; 0]);
    assert_eq!(schema("type Issue = int"), ["duplicate-type"]);
}

#[test]
fn types_that_contain_themselves_can_be_compared() {
    let source = "@mode schema\ntype A = { next?: A }\ntype B = { next?: B }\n\
                  @mode plan\n@input A\n@output B\n= return input\n";
    assert_eq!(errors(source), [""; 0]);
}

#[test]
fn signals_keep_their_type() {
    let set = |action: &str| ui_errors(&format!("button @click=({action}) Go"));
    assert_eq!(set("set open (not open)"), [""; 0]);
    assert_eq!(set("set open 1"), ["type-mismatch"]);
    assert_eq!(set("set picked props.issue"), [""; 0]);
    assert_eq!(set("set props 1"), ["unknown-signal"]);
}

#[test]
fn component_props_use_the_declared_type() {
    assert_eq!(ui_errors("Card title=\"a\" level={2}"), [""; 0]);
    assert_eq!(
        ui_errors("Card level={3}"),
        ["missing-field", "type-mismatch"]
    );
    assert_eq!(ui_errors("Other anything={open}"), [""; 0]);
}

#[test]
fn actions_run_plans_with_their_input() {
    let run = |action: &str| {
        errors(&format!(
            "@mode plan close\n@input {{ id: int }}\n= return input.id\n\
             @mode ui\n@props {{ issue: Issue }}\nbutton @click=({action}) Go\n"
        ))
    };
    assert_eq!(run("run close { id: props.issue.id }"), [""; 0]);
    assert_eq!(
        run("run close { id: props.issue.title }"),
        ["type-mismatch"]
    );
    assert_eq!(run("run close"), ["missing-field"]);
    assert_eq!(run("run from_the_host { a: 1 }"), [""; 0]);
}

#[test]
fn a_ui_returned_by_a_plan_sees_its_bindings() {
    assert_eq!(
        plan_errors("let a = 1\n= return @ui Card title={a}"),
        ["type-mismatch"]
    );
    assert_eq!(
        plan_errors("let a = \"x\"\n= return @ui Card title={a}"),
        [""; 0]
    );
}

#[test]
fn names_of_plans_are_unique() {
    assert_eq!(
        errors("@mode plan a\n= log\n@mode plan a\n= log\n").last(),
        Some(&"unknown-tool")
    );
    assert!(errors("@mode plan a\n= log\n@mode plan a\n= log\n").contains(&"duplicate-plan"));
    assert_eq!(errors("@mode ui\np a\n@mode ui\np b\n"), ["duplicate-ui"]);
}
