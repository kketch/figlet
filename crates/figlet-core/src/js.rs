use crate::ast::{Document, Section};
use serde_json::{Value, json};
use std::fmt::Write;

/// Compiles the plans and the UI of a document to a JavaScript module. The module carries the
/// syntax tree, figlite runs it.
///
/// A plan is exported under its name, or as `plan`. The UI is exported as `ui`.
pub fn to_js(document: &Document) -> String {
    let types: Vec<_> = document.types().collect();
    let mut js = String::from("import { render, runPlan } from 'figlite';\n\n");
    let _ = writeln!(js, "const types = {};", embed(&json!(types)));
    for (i, section) in document.sections.iter().enumerate() {
        // Any name can be exported with `as`, even the ones reserved in JavaScript
        match section {
            Section::Plan(plan) => {
                let name = plan.name.as_deref().unwrap_or("plan");
                let _ = write!(
                    js,
                    "\nconst plan{i} = {};\n\
                     const run{i} = options => runPlan(plan{i}, {{ types, ...options }});\n\
                     export {{ run{i} as {name} }};\n",
                    embed(&json!(section)),
                );
            }
            Section::Ui(_) => {
                let _ = write!(
                    js,
                    "\nconst ui{i} = {};\n\
                     const render{i} = (document, options) => render(ui{i}, document, {{ types, ...options }});\n\
                     export {{ render{i} as ui }};\n",
                    embed(&json!(section)),
                );
            }
            Section::Data { .. } | Section::Schema { .. } => {}
        }
    }
    js
}

/// Through a string, because a `__proto__` key in an object literal would not be a normal key
fn embed(value: &Value) -> String {
    format!("JSON.parse({})", Value::String(value.to_string()))
}
