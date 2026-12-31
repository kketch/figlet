//! Runs the documents in `tests/` at the root of the repository, figlite runs the same ones

use figlet_core::ast::Pos;
use figlet_core::{check, parse};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

fn documents(folder: &str) -> Vec<PathBuf> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests")
        .join(folder);
    let mut paths: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "figlet")
        })
        .collect();
    paths.sort();
    assert!(!paths.is_empty());
    paths
}

/// Set `UPDATE=1` to write the expected files again
#[test]
fn documents_parse_to_the_expected_tree() {
    for path in documents("cases") {
        let document = parse(&fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|error| panic!("{}:{error}", path.display()));
        let tree = serde_json::to_value(&document).unwrap();

        let expected = path.with_extension("json");
        if std::env::var_os("UPDATE").is_some() {
            fs::write(&expected, format!("{tree:#}\n")).unwrap();
        }
        let expected: Value =
            serde_json::from_str(&fs::read_to_string(&expected).unwrap()).unwrap();
        assert_eq!(tree, expected, "{}", path.display());
        assert_eq!(check(&document, None), [], "{}", path.display());
    }
}

#[test]
fn errors_have_the_expected_code_and_position() {
    for path in documents("errors") {
        let error = parse(&fs::read_to_string(&path).unwrap())
            .expect_err(&format!("{} should not parse", path.display()));
        let expected = fs::read_to_string(path.with_extension("error")).unwrap();
        let Pos(line, column) = error.at;
        assert_eq!(
            format!("{} {line}:{column}", error.code),
            expected.trim(),
            "{}: {error}",
            path.display()
        );
    }
}
