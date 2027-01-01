use assert_cmd::Command;

/// Runs the command from the root of the repository
fn figlet(args: &[&str]) -> assert_cmd::assert::Assert {
    Command::cargo_bin("figlet")
        .unwrap()
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(args)
        .assert()
}

#[test]
fn check_accepts_a_valid_document() {
    figlet(&["check", "tests/cases/report.figlet"])
        .success()
        .stdout("tests/cases/report.figlet: ok\n");
}

#[test]
fn check_uses_the_tools() {
    let tools = "crates/figlet-cli/tests/tools.json";
    figlet(&["check", "tests/cases/report.figlet", "--tools", tools])
        .failure()
        .stderr("tests/cases/report.figlet:27:5: the plan is not allowed to call `slack.send` [unknown-tool]\n");
}

#[test]
fn syntax_errors_have_a_position() {
    figlet(&["json", "tests/errors/data-name.figlet"])
        .failure()
        .stderr("tests/errors/data-name.figlet:2:4: data cannot contain expressions [expression-in-data]\n");
}

#[test]
fn usage_is_shown_for_unknown_commands() {
    figlet(&["compile"]).failure();
    figlet(&["--help"]).success();
}

#[test]
fn rust_target_checks_through_cli() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/rust-plan.figlet");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_figlet"))
        .arg("check-rust")
        .arg(path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("rustc accepted"));
}

#[test]
fn cf_workflow_target_emits_through_cli() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/rust-plan.figlet");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_figlet"))
        .arg("cf-workflow")
        .arg(path)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(stdout.contains("extends WorkflowEntrypoint"));
    assert!(stdout.contains("Wf_choose"));
    assert!(stdout.contains("Wf_evaluate"));
}
