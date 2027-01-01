use figlet_core::{Tool, Tools, ast::Document};
use serde_json::Value;
use std::process::{Command, ExitCode};
use std::{env, fs};

const USAGE: &str = "\
Usage: figlet <command> <file>

Commands:
  check <file> [--tools <tools.json>]  report syntax and type errors
  json <file>                          compile @mode data to JSON
  schema <file> [--type <Name>]        compile @mode schema to JSON Schema
  js <file>                            compile @mode plan and @mode ui to a JavaScript module
  rust <file> [--resumable|--continuation]  emit experimental typed Rust plan source\n  check-rust <file> [--resumable|--continuation]  type-check generated Rust with rustc\n  plan <file>                          regenerate Figlet from the native plan graph\n  ast <file>                           print the syntax tree as JSON
  import <schema.json>                 turn a JSON Schema into @mode schema";

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match run(&args) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[&str]) -> Result<String, String> {
    match args {
        ["check", path] => check(path, None),
        ["check", path, "--tools", tools] => check(path, Some(&read_tools(tools)?)),
        ["json", path] => {
            let document = parse(path)?;
            let mut data = document.data();
            match (data.next(), data.next()) {
                (Some(value), None) => Ok(pretty(value)),
                _ => Err(format!("{path}: expected exactly one `@mode data`")),
            }
        }
        ["schema", path] => schema(path, None),
        ["schema", path, "--type", name] => schema(path, Some(name)),
        ["js", path] => {
            check(path, None)?;
            Ok(figlet_core::to_js(&parse(path)?).trim_end().into())
        }
        ["rust", path] => {
            let graph = figlet_core::plan_graph::PlanGraph::from_document(&parse(path)?)
                .map_err(|e| e.to_string())?;
            figlet_core::rust_target::to_rust(&graph).map_err(|e| e.to_string())
        }
        ["check-rust", path] => {
            let graph = figlet_core::plan_graph::PlanGraph::from_document(&parse(path)?)
                .map_err(|e| e.to_string())?;
            let source = figlet_core::rust_target::to_rust(&graph).map_err(|e| e.to_string())?;
            check_rust(&source)?;
            Ok(format!("{path}: rustc accepted the plan"))
        }
        ["rust", path, "--resumable"] | ["check-rust", path, "--resumable"] => {
            let graph = figlet_core::plan_graph::PlanGraph::from_document(&parse(path)?)
                .map_err(|e| e.to_string())?;
            let source =
                figlet_core::rust_target::to_resumable_rust(&graph).map_err(|e| e.to_string())?;
            if args[0] == "check-rust" {
                check_rust(&source)?;
                Ok(format!("{path}: rustc accepted the resumable plan"))
            } else {
                Ok(source)
            }
        }
        ["rust", path, "--continuation"] | ["check-rust", path, "--continuation"] => {
            let graph = figlet_core::plan_graph::PlanGraph::from_document(&parse(path)?)
                .map_err(|e| e.to_string())?;
            let source = figlet_core::continuation_target::to_continuation_rust(&graph)
                .map_err(|e| e.to_string())?;
            if args[0] == "check-rust" {
                check_rust(&source)?;
                Ok(format!(
                    "{path}: rustc accepted the typed continuation plan"
                ))
            } else {
                Ok(source)
            }
        }
        ["plan", path] => {
            let graph = figlet_core::plan_graph::PlanGraph::from_document(&parse(path)?)
                .map_err(|e| e.to_string())?;
            graph.to_figlet().map_err(|e| e.to_string())
        }
        ["ast", path] => {
            let document = parse(path)?;
            serde_json::to_string_pretty(&document).map_err(|error| error.to_string())
        }
        ["import", path] => {
            let types = figlet_core::from_json_schema(&read_json(path)?)
                .map_err(|error| format!("{path}: {error}"))?;
            let types: Vec<_> = types.iter().map(|decl| decl.to_string()).collect();
            Ok(format!("@mode schema\n\n{}", types.join("\n\n")))
        }
        ["help" | "--help" | "-h"] => Ok(USAGE.into()),
        _ => Err(USAGE.into()),
    }
}

fn check(path: &str, tools: Option<&Tools>) -> Result<String, String> {
    let errors = figlet_core::check(&parse(path)?, tools);
    if errors.is_empty() {
        return Ok(format!("{path}: ok"));
    }
    let errors: Vec<_> = errors
        .iter()
        .map(|error| format!("{path}:{error}"))
        .collect();
    Err(errors.join("\n"))
}

fn schema(path: &str, root: Option<&str>) -> Result<String, String> {
    check(path, None)?;
    let document = parse(path)?;
    if let Some(root) = root
        && !document.types().any(|decl| decl.name == root)
    {
        return Err(format!("{path}: there is no type named `{root}`"));
    }
    Ok(pretty(&figlet_core::to_json_schema(document.types(), root)))
}

fn read(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))
}

fn read_json(path: &str) -> Result<Value, String> {
    serde_json::from_str(&read(path)?).map_err(|error| format!("{path}: {error}"))
}

fn parse(path: &str) -> Result<Document, String> {
    figlet_core::parse(&read(path)?).map_err(|error| format!("{path}:{error}"))
}

/// The list that an MCP server returns for `tools/list`, or just the array in it
fn read_tools(path: &str) -> Result<Tools, String> {
    let json = read_json(path)?;
    let list = json.get("tools").unwrap_or(&json);
    let list = list
        .as_array()
        .ok_or_else(|| format!("{path}: expected a list of tools"))?;
    list.iter()
        .map(|tool| {
            let name = tool["name"]
                .as_str()
                .ok_or_else(|| format!("{path}: a tool has no name"))?;
            let read_type = |key: &str| {
                // A tool without a schema takes or returns anything
                let schema = tool.get(key).unwrap_or(&Value::Bool(true));
                figlet_core::type_from_json_schema(schema)
                    .map_err(|error| format!("{path}: {name} {key} {error}"))
            };
            let input = read_type("inputSchema")?;
            let output = read_type("outputSchema")?;
            Ok((name.into(), Tool { input, output }))
        })
        .collect()
}

fn pretty(value: &Value) -> String {
    format!("{value:#}")
}

fn check_rust(source: &str) -> Result<(), String> {
    let dir = env::temp_dir().join(format!(
        "figlet-check-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos()
    ));
    fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let result = (|| {
        let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let src = dir.join("plan.rs");
        fs::write(&src, source).map_err(|e| e.to_string())?;
        let output = Command::new(rustc)
            .args([
                "--edition=2024",
                "--crate-name=figlet_checked",
                "--crate-type=lib",
                "--emit=metadata",
                "-o",
            ])
            .arg(dir.join("plan.rmeta"))
            .arg(src)
            .output()
            .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).into_owned());
        }
        Ok(())
    })();
    let _ = fs::remove_dir_all(&dir);
    result
}
