use crate::ast::{Field, Pos, Prim, Type, TypeDecl, is_key};
use serde_json::{Map, Value, json};
use std::fmt;

const DRAFT: &str = "https://json-schema.org/draft/2020-12/schema";
const DEFS: &str = "#/$defs/";

/// These describe a schema without changing what it accepts, so importing drops them
const ANNOTATIONS: [&str; 9] = [
    "$schema",
    "$id",
    "$comment",
    "$defs",
    "title",
    "description",
    "default",
    "examples",
    "deprecated",
];

/// A JSON Schema that Figlet types cannot express. `path` is a JSON pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportError {
    pub path: String,
    pub message: String,
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let path = if self.path.is_empty() {
            "/"
        } else {
            &self.path
        };
        write!(f, "{path}: {}", self.message)
    }
}

impl std::error::Error for ImportError {}

/// Compiles types to a JSON Schema (draft 2020-12) with one entry in `$defs` for each. With a
/// `root`, the schema validates that type.
pub fn to_json_schema<'a>(
    types: impl IntoIterator<Item = &'a TypeDecl>,
    root: Option<&str>,
) -> Value {
    let mut schema = Map::new();
    schema.insert("$schema".into(), DRAFT.into());
    if let Some(root) = root {
        schema.insert("$ref".into(), format!("{DEFS}{root}").into());
    }
    let defs: Map<_, _> = types
        .into_iter()
        .map(|decl| (decl.name.clone(), export(&decl.ty)))
        .collect();
    schema.insert("$defs".into(), defs.into());
    schema.into()
}

fn export(ty: &Type) -> Value {
    match ty {
        Type::Prim { name, constraints } => {
            let json_type = match name {
                Prim::Any => return json!({}),
                Prim::Str => "string",
                Prim::Int => "integer",
                Prim::Num => "number",
                Prim::Bool => "boolean",
                Prim::Null => "null",
            };
            let mut schema = Map::new();
            schema.insert("type".into(), json_type.into());
            for (key, value) in constraints {
                schema.insert(keyword(*name, key).into(), value.clone());
            }
            schema.into()
        }
        Type::Literal { value } => json!({ "const": value }),
        Type::Ref { name, .. } => json!({ "$ref": format!("{DEFS}{name}") }),
        Type::Array { item } => json!({ "type": "array", "items": export(item) }),
        Type::Object { fields } => {
            let properties: Map<_, _> = fields
                .iter()
                .map(|field| (field.name.clone(), export(&field.ty)))
                .collect();
            let required: Vec<_> = fields
                .iter()
                .filter(|field| !field.optional)
                .map(|field| field.name.as_str())
                .collect();
            let mut schema = json!({ "type": "object", "properties": properties });
            if !required.is_empty() {
                schema["required"] = json!(required);
            }
            schema
        }
        Type::Union { members } => {
            let values: Option<Vec<_>> = members
                .iter()
                .map(|member| match member {
                    Type::Literal { value } => Some(value),
                    _ => None,
                })
                .collect();
            match values {
                Some(values) => json!({ "enum": values }),
                None => json!({ "anyOf": members.iter().map(export).collect::<Vec<_>>() }),
            }
        }
    }
}

fn keyword(prim: Prim, constraint: &str) -> &str {
    match (prim, constraint) {
        (Prim::Str, "min") => "minLength",
        (Prim::Str, "max") => "maxLength",
        (_, "min") => "minimum",
        (_, "max") => "maximum",
        _ => constraint,
    }
}

/// Reads types back from a JSON Schema: one for each entry in `$defs`, and one for the schema
/// itself when it is more than a reference to one of them. That one is named after its `title`,
/// or `Root`.
///
/// Fails on anything that Figlet types cannot express, rather than accept more values than the
/// schema does.
pub fn from_json_schema(schema: &Value) -> Result<Vec<TypeDecl>, ImportError> {
    let mut types = Vec::new();
    let mut add = |name: &str, ty: Type, path: &str| {
        let is_free = types.iter().all(|other: &TypeDecl| other.name != name);
        let is_valid = name.starts_with(|c: char| c.is_ascii_uppercase())
            && is_key(name)
            && !name.contains('-');
        if !is_free || !is_valid {
            let message = format!("`{name}` cannot be used as the name of a type, or is taken");
            return Err(error(path, message));
        }
        types.push(TypeDecl {
            name: name.into(),
            ty,
            at: Pos(1, 1),
        });
        Ok(())
    };

    if let Some(defs) = schema.get("$defs") {
        let defs = defs
            .as_object()
            .ok_or_else(|| error("/$defs", "expected an object"))?;
        for (name, def) in defs {
            let path = pointer("/$defs", name);
            add(name, import(def, &path)?, &path)?;
        }
    }
    let has_root = schema.as_object().is_none_or(|map| {
        map.keys()
            .any(|key| key != "$ref" && !ANNOTATIONS.contains(&key.as_str()))
    });
    if has_root {
        let name = schema.get("title").and_then(Value::as_str);
        add(name.unwrap_or("Root"), import(schema, "")?, "")?;
    }
    Ok(types)
}

/// Reads one type from a JSON Schema
pub fn type_from_json_schema(schema: &Value) -> Result<Type, ImportError> {
    import(schema, "")
}

fn error(path: &str, message: impl Into<String>) -> ImportError {
    ImportError {
        path: path.into(),
        message: message.into(),
    }
}

fn pointer(path: &str, key: &str) -> String {
    format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"))
}

fn import(schema: &Value, path: &str) -> Result<Type, ImportError> {
    let map = match schema {
        Value::Bool(true) => return Ok(Prim::Any.into()),
        Value::Object(map) => map,
        _ => return Err(error(path, "expected a schema")),
    };
    // Every keyword has to be understood, the ones left at the end are not
    let mut rest: Vec<&str> = map
        .keys()
        .map(String::as_str)
        .filter(|key| !ANNOTATIONS.contains(key))
        .collect();
    let mut take = |key: &str| {
        let index = rest.iter().position(|other| *other == key)?;
        rest.remove(index);
        map.get(key)
    };

    let ty = if let Some(target) = take("$ref") {
        let name = target
            .as_str()
            .and_then(|target| target.strip_prefix(DEFS))
            .ok_or_else(|| error(path, "only references to `$defs` are supported"))?;
        Type::Ref {
            name: name.into(),
            at: Pos(1, 1),
        }
    } else if let Some(value) = take("const") {
        literal(value, path)?
    } else if let Some(values) = take("enum") {
        // The type next to an enum adds nothing when every value has it
        let is_redundant = |ty: &Value| list(values).iter().all(|value| has_type(value, ty));
        if map.get("type").is_some_and(is_redundant) {
            take("type");
        }
        let members = list(values).iter().map(|value| literal(value, path));
        union(members.collect::<Result<_, _>>()?, path)?
    } else if let Some(members) = take("anyOf") {
        let path = format!("{path}/anyOf");
        let members = list(members).iter().enumerate();
        let members = members.map(|(i, member)| import(member, &pointer(&path, &i.to_string())));
        union(members.collect::<Result<_, _>>()?, &path)?
    } else if let Some(json_type) = take("type") {
        match json_type {
            Value::Array(names) => {
                let members = names.iter().map(|name| typed(name, path, &mut take));
                union(members.collect::<Result<_, _>>()?, path)?
            }
            name => typed(name, path, &mut take)?,
        }
    } else {
        Prim::Any.into()
    };

    match rest.first() {
        Some(key) => Err(error(path, format!("`{key}` is not supported here"))),
        None => Ok(ty),
    }
}

fn typed<'a>(
    name: &Value,
    path: &str,
    take: &mut impl FnMut(&str) -> Option<&'a Value>,
) -> Result<Type, ImportError> {
    let prim = match name.as_str() {
        Some("string") => Prim::Str,
        Some("integer") => Prim::Int,
        Some("number") => Prim::Num,
        Some("boolean") => Prim::Bool,
        Some("null") => Prim::Null,
        Some("array") => {
            let item = match take("items") {
                Some(items) => import(items, &format!("{path}/items"))?,
                None => Prim::Any.into(),
            };
            return Ok(Type::Array {
                item: Box::new(item),
            });
        }
        Some("object") => return object(path, take),
        _ => return Err(error(path, format!("{name} is not a type"))),
    };
    let mut constraints = Map::new();
    let names: &[&str] = match prim {
        Prim::Str => &["min", "max", "pattern"],
        Prim::Int | Prim::Num => &["min", "max"],
        _ => &[],
    };
    for name in names {
        if let Some(value) = take(keyword(prim, name)) {
            constraints.insert((*name).into(), value.clone());
        }
    }
    Ok(Type::Prim {
        name: prim,
        constraints,
    })
}

fn object<'a>(
    path: &str,
    take: &mut impl FnMut(&str) -> Option<&'a Value>,
) -> Result<Type, ImportError> {
    if take("additionalProperties").is_some_and(|value| *value != Value::Bool(true)) {
        let message = "objects always accept other fields, `additionalProperties` has to be true";
        return Err(error(path, message));
    }
    let required = take("required").map(list).unwrap_or_default();
    let empty = Map::new();
    let properties = take("properties").and_then(Value::as_object);
    let properties = properties.unwrap_or(&empty);
    for name in required {
        if !name
            .as_str()
            .is_some_and(|name| properties.contains_key(name))
        {
            let message = format!("{name} is required but is not in `properties`");
            return Err(error(path, message));
        }
    }
    let path = format!("{path}/properties");
    let fields = properties.iter().map(|(name, schema)| {
        Ok(Field {
            name: name.clone(),
            optional: !required.iter().any(|other| other == name),
            ty: import(schema, &pointer(&path, name))?,
        })
    });
    Ok(Type::Object {
        fields: fields.collect::<Result<_, _>>()?,
    })
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn literal(value: &Value, path: &str) -> Result<Type, ImportError> {
    match value {
        Value::Null => Ok(Prim::Null.into()),
        Value::Array(_) | Value::Object(_) => {
            Err(error(path, "lists and maps cannot be literal types"))
        }
        _ => Ok(Type::Literal {
            value: value.clone(),
        }),
    }
}

fn union(mut members: Vec<Type>, path: &str) -> Result<Type, ImportError> {
    match members.len() {
        0 => Err(error(path, "expected at least one type")),
        1 => Ok(members.remove(0)),
        _ => Ok(Type::Union { members }),
    }
}

fn has_type(value: &Value, json_type: &Value) -> bool {
    match json_type.as_str() {
        Some("string") => value.is_string(),
        Some("integer") => value.is_i64(),
        Some("number") => value.is_number(),
        Some("boolean") => value.is_boolean(),
        _ => false,
    }
}
