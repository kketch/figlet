use serde::Serialize;
use serde_json::{Map, Value};
use std::fmt;

/// Line and column, both starting at 1. Columns count characters, not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Pos(pub u32, pub u32);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Document {
    /// Version of the language
    pub figlet: &'static str,
    pub sections: Vec<Section>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
pub enum Section {
    Data { value: Value },
    Schema { types: Vec<TypeDecl> },
    Plan(Plan),
    Ui(Ui),
}

impl Document {
    /// Every type declared in the document, whichever schema section it is in
    pub fn types(&self) -> impl Iterator<Item = &TypeDecl> {
        self.sections
            .iter()
            .filter_map(|section| match section {
                Section::Schema { types } => Some(types),
                _ => None,
            })
            .flatten()
    }

    pub fn plans(&self) -> impl Iterator<Item = &Plan> {
        self.sections.iter().filter_map(|section| match section {
            Section::Plan(plan) => Some(plan),
            _ => None,
        })
    }

    pub fn data(&self) -> impl Iterator<Item = &Value> {
        self.sections.iter().filter_map(|section| match section {
            Section::Data { value } => Some(value),
            _ => None,
        })
    }
}

// Types

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TypeDecl {
    pub name: String,
    #[serde(rename = "type")]
    pub ty: Type,
    pub at: Pos,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Prim {
    Str,
    Int,
    Num,
    Bool,
    Any,
    Null,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Type {
    Prim {
        name: Prim,
        /// `min`, `max` and `pattern`
        constraints: Map<String, Value>,
    },
    Literal {
        value: Value,
    },
    Ref {
        name: String,
        at: Pos,
    },
    Array {
        item: Box<Type>,
    },
    Object {
        fields: Vec<Field>,
    },
    Union {
        members: Vec<Type>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Field {
    pub name: String,
    pub optional: bool,
    #[serde(rename = "type")]
    pub ty: Type,
}

impl Prim {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "str" => Prim::Str,
            "int" => Prim::Int,
            "num" => Prim::Num,
            "bool" => Prim::Bool,
            "any" => Prim::Any,
            "null" => Prim::Null,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Prim::Str => "str",
            Prim::Int => "int",
            Prim::Num => "num",
            Prim::Bool => "bool",
            Prim::Any => "any",
            Prim::Null => "null",
        }
    }
}

impl From<Prim> for Type {
    fn from(name: Prim) -> Self {
        Type::Prim {
            name,
            constraints: Map::new(),
        }
    }
}

/// Prints the type the way it is written in Figlet
impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Type::Prim { name, constraints } => {
                f.write_str(name.name())?;
                if !constraints.is_empty() {
                    let list: Vec<_> = constraints
                        .iter()
                        .map(|(key, value)| format!("{key}={value}"))
                        .collect();
                    write!(f, "({})", list.join(", "))?;
                }
                Ok(())
            }
            Type::Literal { value } => write!(f, "{value}"),
            Type::Ref { name, .. } => f.write_str(name),
            Type::Array { item } => write!(f, "[{item}]"),
            Type::Object { fields } if fields.is_empty() => f.write_str("{}"),
            Type::Object { fields } => {
                let list: Vec<_> = fields.iter().map(Field::to_string).collect();
                write!(f, "{{ {} }}", list.join(", "))
            }
            Type::Union { members } => {
                let list: Vec<_> = members.iter().map(Type::to_string).collect();
                f.write_str(&list.join(" | "))
            }
        }
    }
}

impl fmt::Display for Field {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if is_key(&self.name) {
            f.write_str(&self.name)?;
        } else {
            write!(f, "{}", Value::from(self.name.as_str()))?;
        }
        write!(f, "{}: {}", if self.optional { "?" } else { "" }, self.ty)
    }
}

/// Prints the declaration with one field per line
impl fmt::Display for TypeDecl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.ty {
            Type::Object { fields } if !fields.is_empty() => {
                writeln!(f, "type {} = {{", self.name)?;
                for field in fields {
                    writeln!(f, "  {field}")?;
                }
                f.write_str("}")
            }
            ty => write!(f, "type {} = {ty}", self.name),
        }
    }
}

/// Whether a map key can be written without quotes
pub fn is_key(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

// Expressions

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Expr {
    #[serde(flatten)]
    pub kind: ExprKind,
    pub at: Pos,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ExprKind {
    Literal {
        value: Value,
    },
    /// A string with at least one `{expr}` in it
    String {
        parts: Vec<Part>,
    },
    List {
        items: Vec<Expr>,
    },
    Map {
        entries: Vec<Entry>,
    },
    Name {
        name: String,
    },
    Field {
        object: Box<Expr>,
        name: String,
    },
    Index {
        object: Box<Expr>,
        index: Box<Expr>,
    },
    Call {
        op: String,
        args: Vec<Expr>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Part {
    Text(String),
    Expr(Expr),
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub key: String,
    pub value: Expr,
}

// Plans

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub name: Option<String>,
    pub input: Option<Type>,
    pub output: Option<Type>,
    pub body: Vec<Stmt>,
    pub at: Pos,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Stmt {
    #[serde(flatten)]
    pub kind: StmtKind,
    pub at: Pos,
}

/// The statements with an `id` are the durable steps, the lines that start with `=`
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum StmtKind {
    Let {
        name: String,
        value: Expr,
    },
    Call {
        id: String,
        tool: String,
        args: Option<Expr>,
        bind: Option<String>,
    },
    Each {
        id: String,
        parallel: bool,
        items: Expr,
        bind: String,
        body: Vec<Stmt>,
    },
    If {
        test: Expr,
        then: Vec<Stmt>,
        #[serde(rename = "else")]
        otherwise: Vec<Stmt>,
    },
    Match {
        value: Expr,
        arms: Vec<Arm>,
        #[serde(rename = "else")]
        otherwise: Option<Vec<Stmt>>,
    },
    Approval {
        id: String,
        prompt: Expr,
        bind: String,
    },
    Return {
        id: String,
        value: Output,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Arm {
    pub patterns: Vec<Type>,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Output {
    Expr(Expr),
    Ui(Vec<Node>),
}

// UI

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Ui {
    pub props: Option<Type>,
    pub signals: Vec<Signal>,
    pub body: Vec<Node>,
    pub at: Pos,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Signal {
    pub name: String,
    pub value: Expr,
    pub at: Pos,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Node {
    #[serde(flatten)]
    pub kind: NodeKind,
    pub at: Pos,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum NodeKind {
    Element {
        tag: String,
        classes: Vec<String>,
        attrs: Vec<Attr>,
        events: Vec<Event>,
        children: Vec<Node>,
    },
    Component {
        name: String,
        attrs: Vec<Attr>,
        children: Vec<Node>,
    },
    Text {
        parts: Vec<Part>,
    },
    If {
        test: Expr,
        then: Vec<Node>,
        #[serde(rename = "else")]
        otherwise: Vec<Node>,
    },
    Each {
        items: Expr,
        bind: String,
        body: Vec<Node>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attr {
    pub name: String,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Event {
    pub name: String,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Action {
    #[serde(flatten)]
    pub kind: ActionKind,
    pub at: Pos,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ActionKind {
    Set {
        signal: String,
        value: Expr,
    },
    Emit {
        event: String,
        payload: Option<Expr>,
    },
    Run {
        plan: String,
        input: Option<Expr>,
    },
}
