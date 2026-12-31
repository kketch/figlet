use figlet_core::{Tool, Tools, ast::Document};
use serde_json::Value;
use std::process::ExitCode;
use std::{env, fs};

const USAGE: &str = "\
Usage: figlet <command> <file>

Commands:
  check <file> [--tools <tools.json>]  report syntax and type errors
  json <file>                          compile @mode data to JSON
  schema <file> [--type <Name>]        compile @mode schema to JSON Schema
  js <file>                            compile @mode plan and @mode ui to a JavaScript module
  ast <file>                           print the syntax tree as JSON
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
