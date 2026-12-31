use figlet_core::{from_json_schema, parse, to_json_schema};
use serde_json::{Value, json};
use std::fs;

fn import(schema: Value) -> String {
    match from_json_schema(&schema) {
        Ok(types) => {
            let types: Vec<_> = types.iter().map(|decl| decl.to_string()).collect();
            types.join("\n")
        }
        Err(error) => error.to_string(),
    }
}

#[test]
fn types_compile_to_json_schema() {
    let source = "@mode schema\ntype A = { a: int(min=0), b?: str(min=1, pattern=\"^a\"), c: \"x\" | \"y\", d: [B] | null }\ntype B = any\n";
    let schema = to_json_schema(parse(source).unwrap().types(), Some("A"));
    assert_eq!(
        schema,
        json!({
            "$schema": "https://json-schema.org/draft/2020-12/schema",
            "$ref": "#/$defs/A",
            "$defs": {
                "A": {
                    "type": "object",
                    "properties": {
                        "a": { "type": "integer", "minimum": 0 },
                        "b": { "type": "string", "minLength": 1, "pattern": "^a" },
                        "c": { "enum": ["x", "y"] },
                        "d": { "anyOf": [
                            { "type": "array", "items": { "$ref": "#/$defs/B" } },
                            { "type": "null" },
                        ] },
                    },
                    "required": ["a", "c", "d"],
                },
                "B": {},
            },
        })
    );
}

#[test]
fn compiling_and_importing_again_changes_nothing() {
    for case in ["types", "report", "plan"] {
        let path = format!(
            "{}/../../tests/cases/{case}.figlet",
            env!("CARGO_MANIFEST_DIR")
        );
        let document = parse(&fs::read_to_string(path).unwrap()).unwrap();
        let schema = to_json_schema(document.types(), None);
        let types = from_json_schema(&schema).unwrap();
        assert_eq!(to_json_schema(&types, None), schema);

        // The printed types are valid Figlet
        let source: String = types.iter().map(|decl| format!("{decl}\n")).collect();
        let printed = parse(&format!("@mode schema\n{source}")).unwrap();
        assert_eq!(to_json_schema(printed.types(), None), schema);
    }
}

#[test]
fn common_ways_to_write_a_schema_are_understood() {
    let schema = json!({
        "title": "Params",
        "type": "object",
        "description": "dropped",
        "properties": {
            "state": { "type": "string", "enum": ["open", "closed"] },
            "limit": { "type": ["integer", "null"], "minimum": 1 },
            "only": { "enum": ["one"] },
            "extra": true,
        },
        "required": ["state"],
        "additionalProperties": true,
    });
    assert_eq!(
        import(schema),
        "type Params = {\n  state: \"open\" | \"closed\"\n  limit?: int(min=1) | null\n  only?: \"one\"\n  extra?: any\n}"
    );
}

#[test]
fn schemas_that_would_lose_meaning_are_refused() {
    let object = json!({ "type": "object", "additionalProperties": false });
    assert!(import(object).starts_with("/: objects always accept other fields"));

    let nested = json!({ "$defs": { "A": { "type": "object", "properties": {
        "a/b": { "type": "string", "format": "email" },
    } } } });
    assert_eq!(
        import(nested),
        "/$defs/A/properties/a~1b: `format` is not supported here"
    );

    let name = json!({ "$defs": { "lower": { "type": "string" } } });
    assert!(import(name).starts_with("/$defs/lower: `lower` cannot be used"));

    let other = json!({ "type": "string", "enum": [1, 2] });
    assert_eq!(import(other), "/: `type` is not supported here");
}
