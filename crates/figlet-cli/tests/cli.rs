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
fn rust_resumable_target_checks_through_cli() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/resumable-plan.figlet");
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_figlet"))
        .arg("check-rust")
        .arg(path)
        .arg("--resumable")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(String::from_utf8_lossy(&result.stdout).contains("rustc accepted the resumable plan"));
}

#[test]
fn plan_cli_output_reparses_and_preserves_step_ids() {
    use std::{fs, path::PathBuf, process::Command};
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let dir =
        Temp(std::env::temp_dir().join(format!("figlet-cli-round-trip-{}", std::process::id())));
    fs::create_dir(&dir.0).unwrap();
    let path = dir.0.join("source.figlet");
    let printed = dir.0.join("printed.figlet");
    fs::write(&path, "@mode plan p\n@input bool\n@output bool\n= @step(review) await_approval \"Review \\{this\\}?\" as |answer|\n= return answer\n").unwrap();
    let run = |operation: &str, file: &PathBuf, resumable: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_figlet"));
        cmd.arg(operation).arg(file);
        if resumable {
            cmd.arg("--resumable");
        }
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let canonical = run("plan", &path, false);
    let text = String::from_utf8(canonical.clone()).unwrap();
    assert!(text.contains("@step(review) await_approval"));
    assert!(text.contains("@step(s2) return"));
    assert!(text.contains("\\{this\\}"));
    fs::write(&printed, &canonical).unwrap();
    assert_eq!(canonical, run("plan", &printed, false));
    assert_eq!(run("rust", &path, true), run("rust", &printed, true));
    assert!(
        String::from_utf8_lossy(&run("check-rust", &printed, true))
            .contains("accepted the resumable plan")
    );
}

#[test]
fn typed_continuation_checks_through_cli() {
    figlet(&[
        "check-rust",
        "examples/continuation-plan.figlet",
        "--continuation",
    ])
    .success()
    .stdout("examples/continuation-plan.figlet: rustc accepted the typed continuation plan\n");
}
