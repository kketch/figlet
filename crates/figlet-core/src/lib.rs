//! Figlet is one small language with four modes: `data`, `schema`, `plan` and `ui`.
//!
//! This crate parses all four into one syntax tree, checks the types across them, and compiles
//! them to JSON, JSON Schema and JavaScript.

pub mod ast;
pub mod cf_workflows_target;
mod check;
mod error;
mod js;
mod json_schema;
mod parser;
pub mod plan_graph;
pub mod rust_target;

pub use check::{Tool, Tools, check};
pub use error::{Error, Result};
pub use js::to_js;
pub use json_schema::{ImportError, from_json_schema, to_json_schema, type_from_json_schema};
pub use parser::parse;
