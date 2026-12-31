//! Figlet is one small language with four modes: `data`, `schema`, `plan` and `ui`.
//!
//! This crate parses all four into one syntax tree, checks the types across them, and compiles
//! them to JSON, JSON Schema and JavaScript.

pub mod ast;
mod error;
mod parser;

pub use error::{Error, Result};
pub use parser::parse;
