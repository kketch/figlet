//! Checks the types of a document across its modes: plans against the schemas and the tools they
//! call, the UI against its props and the plans it runs.

use crate::ast::*;
use crate::error::Error;
use serde_json::Value;
use std::collections::HashMap;

/// What a tool takes and returns. Types can refer to the ones the document declares.
#[derive(Debug, Clone, PartialEq)]
pub struct Tool {
    pub input: Type,
    pub output: Type,
}

pub type Tools = HashMap<String, Tool>;

/// Returns every problem found, in the order of the source.
///
/// With `tools`, a plan can only call the ones in there. Without, any tool can be called and its
/// result has the type `any`.
pub fn check(document: &Document, tools: Option<&Tools>) -> Vec<Error> {
    let mut checker = Checker {
        types: HashMap::new(),
        plans: HashMap::new(),
        tools,
        scope: Vec::new(),
        errors: Vec::new(),
    };
    checker.document(document);
    checker.errors.sort_by_key(|error| (error.at.0, error.at.1));
    checker.errors
}

struct Checker<'a> {
    types: HashMap<&'a str, &'a Type>,
    plans: HashMap<&'a str, &'a Plan>,
    tools: Option<&'a Tools>,
    scope: Vec<(String, Binding)>,
    errors: Vec<Error>,
}

#[derive(Clone)]
struct Binding {
    ty: Type,
    is_signal: bool,
}

impl<'a> Checker<'a> {
    fn error(&mut self, code: &'static str, message: impl Into<String>, at: Pos) {
        self.errors.push(Error::new(code, message, at));
    }

    fn document(&mut self, document: &'a Document) {
        for decl in document.types() {
            if self.types.insert(&decl.name, &decl.ty).is_some() {
                let message = format!("`{}` is already declared", decl.name);
                self.error("duplicate-type", message, decl.at);
            }
        }
        for decl in document.types() {
            self.declared(&decl.ty);
            if self.is_circular(decl) {
                let message = format!("`{}` is defined as itself", decl.name);
                self.error("circular-type", message, decl.at);
            }
        }
        for plan in document.plans() {
            let name = plan.name.as_deref().unwrap_or("plan");
            // The UI is exported next to the plans, as `ui`
            if self.plans.insert(name, plan).is_some() || name == "ui" {
                let message = format!("the name `{name}` is already taken in this document");
                self.error("duplicate-plan", message, plan.at);
            }
        }
        // A circular type has no shape to check anything against
        if self
            .errors
            .iter()
            .any(|error| error.code == "circular-type")
        {
            return;
        }
        let mut has_ui = false;
        for section in &document.sections {
            match section {
                Section::Plan(plan) => self.plan(plan),
                Section::Ui(ui) => {
                    if std::mem::replace(&mut has_ui, true) {
                        let message = "the document already has a `@mode ui`";
                        self.error("duplicate-ui", message, ui.at);
                    }
                    self.ui(ui);
                }
                Section::Data { .. } | Section::Schema { .. } => {}
            }
        }
    }

    // Types

    /// Reports references to types that do not exist
    fn declared(&mut self, ty: &Type) {
        match ty {
            Type::Ref { name, at } if !self.types.contains_key(name.as_str()) => {
                self.error("unknown-type", format!("`{name}` is not declared"), *at);
            }
            Type::Array { item } => self.declared(item),
            Type::Object { fields } => fields.iter().for_each(|field| self.declared(&field.ty)),
            Type::Union { members } => members.iter().for_each(|member| self.declared(member)),
            _ => {}
        }
    }

    /// `type A = A` or `type A = int | A`. Going through a list or a map is fine.
    fn is_circular(&self, decl: &TypeDecl) -> bool {
        let mut seen: Vec<&str> = Vec::new();
        let mut next = vec![&decl.ty];
        while let Some(ty) = next.pop() {
            match ty {
                Type::Ref { name, .. } if *name == decl.name => return true,
                Type::Ref { name, .. } if !seen.contains(&name.as_str()) => {
                    seen.push(name);
                    next.extend(self.types.get(name.as_str()));
                }
                Type::Union { members } => next.extend(members),
                _ => {}
            }
        }
        false
    }

    /// The types that a value can have, with references and nested unions resolved
    fn members(&self, ty: &Type) -> Vec<Type> {
        match ty {
            Type::Ref { name, .. } => match self.types.get(name.as_str()) {
                Some(ty) => self.members(ty),
                None => vec![Prim::Any.into()],
            },
            Type::Union { members } => members.iter().flat_map(|ty| self.members(ty)).collect(),
            _ => vec![ty.clone()],
        }
    }

    fn accepts(&self, to: &Type, from: &Type) -> bool {
        self.accepts_seen(to, from, &mut Vec::new())
    }

    /// `seen` holds the comparisons in progress, for types that contain themselves
    fn accepts_seen(&self, to: &Type, from: &Type, seen: &mut Vec<(Type, Type)>) -> bool {
        let pair = (to.clone(), from.clone());
        if to == from || seen.contains(&pair) {
            return true;
        }
        seen.push(pair);
        let to = self.members(to);
        self.members(from).iter().all(|from| {
            is_any(from)
                || to.iter().any(|to| self.accepts_member(to, from, seen))
                // `true | false` is all of bool
                || (is_prim(from, Prim::Bool)
                    && [true, false].iter().all(|value| {
                        let value = Type::Literal { value: (*value).into() };
                        to.contains(&value)
                    }))
        })
    }

    fn accepts_member(&self, to: &Type, from: &Type, seen: &mut Vec<(Type, Type)>) -> bool {
        match (to, from) {
            (Type::Prim { name, constraints }, Type::Literal { value }) => {
                has_prim(value, *name)
                    && constraints
                        .iter()
                        .all(|(constraint, limit)| satisfies(value, constraint, limit))
            }
            // Constraints depend on the value, they are checked when the plan or the UI runs
            (Type::Prim { name: to, .. }, Type::Prim { name: from, .. }) => {
                *to == Prim::Any || to == from || (*to == Prim::Num && *from == Prim::Int)
            }
            (Type::Prim { name, .. }, _) => *name == Prim::Any,
            (Type::Literal { value: to }, Type::Literal { value: from }) => to == from,
            (Type::Array { item: to }, Type::Array { item: from }) => {
                self.accepts_seen(to, from, seen)
            }
            (Type::Object { fields: to }, Type::Object { fields: from }) => {
                to.iter()
                    .all(|to| match from.iter().find(|from| from.name == to.name) {
                        Some(from) => {
                            (to.optional || !from.optional)
                                && self.accepts_seen(&to.ty, &from.ty, seen)
                        }
                        None => to.optional,
                    })
            }
            _ => false,
        }
    }

    fn expect_type(&mut self, to: &Type, from: &Type, at: Pos) {
        if !self.accepts(to, from) {
            self.error("type-mismatch", format!("expected {to}, found {from}"), at);
        }
    }

    // Expressions

    fn bind(&mut self, name: &str, ty: Type) {
        let is_signal = false;
        self.scope.push((name.into(), Binding { ty, is_signal }));
    }

    fn lookup(&self, name: &str) -> Option<&Binding> {
        let found = self.scope.iter().rev().find(|(other, _)| other == name);
        found.map(|(_, binding)| binding)
    }

    /// Checks `expr` against a type. Maps and lists are checked entry by entry, so that the error
    /// is on the entry.
    fn expect(&mut self, expr: &Expr, expected: &Type) {
        let members = self.members(expected);
        match (&expr.kind, members.as_slice()) {
            (ExprKind::Map { entries }, [Type::Object { fields }]) => {
                for entry in entries {
                    match fields.iter().find(|field| field.name == entry.key) {
                        Some(field) => self.expect(&entry.value, &field.ty),
                        None if fields.is_empty() => {
                            self.infer(&entry.value);
                        }
                        None => {
                            self.infer(&entry.value);
                            let message = format!("{expected} has no field `{}`", entry.key);
                            self.error("unknown-field", message, entry.value.at);
                        }
                    }
                }
                self.missing_fields(fields, entries, expr.at);
            }
            (ExprKind::List { items }, [Type::Array { item }]) => {
                items.iter().for_each(|value| self.expect(value, item));
            }
            _ => {
                let found = self.infer(expr);
                self.expect_type(expected, &found, expr.at);
            }
        }
    }

    fn missing_fields(&mut self, fields: &[Field], entries: &[Entry], at: Pos) {
        for field in fields.iter().filter(|field| !field.optional) {
            if !entries.iter().any(|entry| entry.key == field.name) {
                let message = format!("`{}` is missing", field.name);
                self.error("missing-field", message, at);
            }
        }
    }

    fn infer(&mut self, expr: &Expr) -> Type {
        match &expr.kind {
            ExprKind::Literal { value } => type_of(value),
            ExprKind::String { parts } => {
                self.parts(parts);
                Prim::Str.into()
            }
            ExprKind::List { items } => {
                let items = items.iter().map(|item| self.infer(item)).collect();
                Type::Array {
                    item: Box::new(union(items)),
                }
            }
            ExprKind::Map { entries } => Type::Object {
                fields: entries
                    .iter()
                    .map(|entry| Field {
                        name: entry.key.clone(),
                        optional: false,
                        ty: self.infer(&entry.value),
                    })
                    .collect(),
            },
            ExprKind::Name { name } => match self.lookup(name) {
                Some(binding) => binding.ty.clone(),
                None => {
                    self.error("unknown-name", format!("`{name}` is not defined"), expr.at);
                    Prim::Any.into()
                }
            },
            ExprKind::Field { object, name } => {
                let object = self.infer(object);
                self.field(&object, name, expr.at)
            }
            ExprKind::Index { object, index } => {
                let object = self.infer(object);
                self.index(&object, index, expr.at)
            }
            ExprKind::Call { op, args } => self.call(op, args),
        }
    }

    fn parts(&mut self, parts: &[Part]) {
        for part in parts {
            if let Part::Expr(expr) = part {
                self.infer(expr);
            }
        }
    }

    fn field(&mut self, object: &Type, name: &str, at: Pos) -> Type {
        let mut types = Vec::new();
        for member in self.members(object) {
            match &member {
                // `{}` is any map, nothing is known about its fields
                Type::Object { fields } if fields.is_empty() => return Prim::Any.into(),
                Type::Object { fields } => match fields.iter().find(|field| field.name == name) {
                    Some(field) => {
                        types.push(field.ty.clone());
                        if field.optional {
                            types.push(Prim::Null.into());
                        }
                    }
                    None => {
                        self.error(
                            "unknown-field",
                            format!("{object} has no field `{name}`"),
                            at,
                        );
                        return Prim::Any.into();
                    }
                },
                member if is_any(member) => return Prim::Any.into(),
                member => {
                    let code = if is_prim(member, Prim::Null) {
                        "possibly-null"
                    } else {
                        "type-mismatch"
                    };
                    self.error(code, format!("cannot read `{name}` of {member}"), at);
                    return Prim::Any.into();
                }
            }
        }
        union(types)
    }

    fn index(&mut self, object: &Type, index: &Expr, at: Pos) -> Type {
        let mut types = vec![Prim::Null.into()];
        let mut key = Prim::Int;
        for member in self.members(object) {
            match member {
                Type::Array { item } => types.push(*item),
                Type::Object { .. } => {
                    key = Prim::Str;
                    types.push(Prim::Any.into());
                }
                member if is_any(&member) => {
                    self.infer(index);
                    return member;
                }
                member => {
                    let code = if is_prim(&member, Prim::Null) {
                        "possibly-null"
                    } else {
                        "type-mismatch"
                    };
                    self.error(code, format!("cannot read an item of {member}"), at);
                    return Prim::Any.into();
                }
            }
        }
        self.expect(index, &key.into());
        union(types)
    }

    fn call(&mut self, op: &str, args: &[Expr]) -> Type {
        match op {
            "gt" | "gte" | "lt" | "lte" => {
                args.iter()
                    .for_each(|arg| self.expect(arg, &Prim::Num.into()));
                Prim::Bool.into()
            }
            "add" | "sub" | "mul" | "div" => {
                let mut is_int = op != "div";
                for arg in args {
                    let found = self.infer(arg);
                    self.expect_type(&Prim::Num.into(), &found, arg.at);
                    is_int &= self.accepts(&Prim::Int.into(), &found);
                }
                if is_int { Prim::Int } else { Prim::Num }.into()
            }
            "len" => {
                let found = self.infer(&args[0]);
                let has_length = self.members(&found).iter().all(|member| {
                    let value = matches!(member, Type::Array { .. } | Type::Object { .. });
                    value || self.accepts(&Prim::Str.into(), member)
                });
                if !has_length {
                    let message = format!("expected a string, a list or a map, found {found}");
                    self.error("type-mismatch", message, args[0].at);
                }
                Prim::Int.into()
            }
            "or" | "and" => {
                // `or` goes past null and false, `and` stops there
                let last = args.len() - 1;
                let mut types = Vec::new();
                for (i, arg) in args.iter().enumerate() {
                    let found = self.infer(arg);
                    types.extend(self.members(&found).into_iter().filter(|member| {
                        let is_falsy = is_prim(member, Prim::Null) || is_false(member);
                        let is_bool = is_prim(member, Prim::Bool);
                        i == last
                            || is_any(member)
                            || if op == "or" {
                                !is_falsy
                            } else {
                                is_falsy || is_bool
                            }
                    }));
                }
                union(types)
            }
            _ => {
                args.iter().for_each(|arg| {
                    self.infer(arg);
                });
                Prim::Bool.into()
            }
        }
    }

    fn test(&mut self, expr: &Expr) {
        let condition = Type::Union {
            members: vec![Prim::Bool.into(), Prim::Null.into()],
        };
        self.expect(expr, &condition);
    }

    fn item_type(&mut self, items: &Expr) -> Type {
        let found = self.infer(items);
        let mut types = Vec::new();
        for member in self.members(&found) {
            match member {
                Type::Array { item } => types.push(*item),
                member if is_any(&member) => return member,
                _ => {
                    let message = format!("expected a list, found {found}");
                    self.error("type-mismatch", message, items.at);
                    return Prim::Any.into();
                }
            }
        }
        union(types)
    }

    // Plans

    fn plan(&mut self, plan: &Plan) {
        for ty in plan.input.iter().chain(&plan.output) {
            self.declared(ty);
        }
        self.scope.clear();
        self.bind("input", plan.input.clone().unwrap_or(Prim::Any.into()));
        self.stmts(&plan.body, plan.output.as_ref());
        if plan.output.is_some() && !returns(&plan.body) {
            let message = "the plan has an `@output` but can end without a `= return`";
            self.error("missing-return", message, plan.at);
        }
    }

    fn stmts(&mut self, stmts: &[Stmt], output: Option<&Type>) {
        let outer = self.scope.len();
        for stmt in stmts {
            self.stmt(stmt, output);
        }
        self.scope.truncate(outer);
    }

    fn stmt(&mut self, stmt: &Stmt, output: Option<&Type>) {
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                let ty = self.infer(value);
                self.bind(name, ty);
            }
            StmtKind::Call {
                tool, args, bind, ..
            } => {
                let result = self.tool(tool, args.as_ref(), stmt.at);
                if let Some(bind) = bind {
                    self.bind(bind, result);
                }
            }
            StmtKind::Each {
                items, bind, body, ..
            } => {
                let item = self.item_type(items);
                let outer = self.scope.len();
                self.bind(bind, item);
                self.stmts(body, output);
                self.scope.truncate(outer);
            }
            StmtKind::If {
                test,
                then,
                otherwise,
            } => {
                self.test(test);
                self.stmts(then, output);
                self.stmts(otherwise, output);
            }
            StmtKind::Match {
                value,
                arms,
                otherwise,
            } => {
                let found = self.infer(value);
                for pattern in arms.iter().flat_map(|arm| &arm.patterns) {
                    if !self.accepts(&found, pattern) && !self.accepts(pattern, &found) {
                        let message = format!("{found} can never be {pattern}");
                        self.error("type-mismatch", message, stmt.at);
                    }
                }
                if otherwise.is_none() {
                    self.exhaustive(&found, arms, stmt.at);
                }
                arms.iter().for_each(|arm| self.stmts(&arm.body, output));
                self.stmts(otherwise.as_deref().unwrap_or_default(), output);
            }
            StmtKind::Approval { prompt, bind, .. } => {
                self.expect(prompt, &Prim::Str.into());
                self.bind(bind, Prim::Bool.into());
            }
            StmtKind::Return { value, .. } => match (value, output) {
                (Output::Expr(value), Some(output)) => self.expect(value, output),
                (Output::Expr(value), None) => {
                    self.infer(value);
                }
                (Output::Ui(nodes), _) => self.nodes(nodes),
            },
        }
    }

    fn exhaustive(&mut self, found: &Type, arms: &[Arm], at: Pos) {
        let patterns = Type::Union {
            members: arms.iter().flat_map(|arm| arm.patterns.clone()).collect(),
        };
        let members = self.members(found);
        // `any` is accepted everywhere, but no list of patterns covers it
        let missing: Vec<_> = members
            .iter()
            .filter(|member| is_any(member) || !self.accepts(&patterns, member))
            .map(Type::to_string)
            .collect();
        if !missing.is_empty() {
            let message = format!("no arm for {}, and no `else`", missing.join(", "));
            self.error("non-exhaustive-match", message, at);
        }
    }

    fn tool(&mut self, name: &str, args: Option<&Expr>, at: Pos) -> Type {
        let Some(tools) = self.tools else {
            args.map(|args| self.infer(args));
            return Prim::Any.into();
        };
        let Some(tool) = tools.get(name) else {
            args.map(|args| self.infer(args));
            let message = format!("the plan is not allowed to call `{name}`");
            self.error("unknown-tool", message, at);
            return Prim::Any.into();
        };
        self.input(args, &tool.input, at);
        tool.output.clone()
    }

    /// Leaving out the argument is the same as an empty map
    fn input(&mut self, args: Option<&Expr>, expected: &Type, at: Pos) {
        match args {
            Some(args) => self.expect(args, expected),
            None => {
                let kind = ExprKind::Map {
                    entries: Vec::new(),
                };
                self.expect(&Expr { kind, at }, expected);
            }
        }
    }

    // UI

    fn ui(&mut self, ui: &Ui) {
        if let Some(props) = &ui.props {
            self.declared(props);
        }
        self.scope.clear();
        self.bind("props", ui.props.clone().unwrap_or(Prim::Any.into()));
        for signal in &ui.signals {
            let ty = widen(self.infer(&signal.value));
            let is_signal = true;
            let binding = Binding { ty, is_signal };
            self.scope.push((signal.name.clone(), binding));
        }
        self.nodes(&ui.body);
    }

    fn nodes(&mut self, nodes: &[Node]) {
        nodes.iter().for_each(|node| self.node(node));
    }

    fn node(&mut self, node: &Node) {
        match &node.kind {
            NodeKind::Element {
                attrs,
                events,
                children,
                ..
            } => {
                let scalar = Type::Union {
                    members: [Prim::Str, Prim::Num, Prim::Bool, Prim::Null]
                        .map(Type::from)
                        .into(),
                };
                attrs
                    .iter()
                    .for_each(|attr| self.expect(&attr.value, &scalar));
                events.iter().for_each(|event| self.action(&event.action));
                self.nodes(children);
            }
            NodeKind::Component {
                name,
                attrs,
                children,
            } => {
                self.component(name, attrs, node.at);
                self.nodes(children);
            }
            NodeKind::Text { parts } => self.parts(parts),
            NodeKind::If {
                test,
                then,
                otherwise,
            } => {
                self.test(test);
                self.nodes(then);
                self.nodes(otherwise);
            }
            NodeKind::Each { items, bind, body } => {
                let item = self.item_type(items);
                self.bind(bind, item);
                self.nodes(body);
                self.scope.pop();
            }
        }
    }

    /// The props of `Card` are the type `CardProps`, when the document declares it
    fn component(&mut self, name: &str, attrs: &[Attr], at: Pos) {
        let props = self.types.get(format!("{name}Props").as_str()).copied();
        let Some(props) = props else {
            attrs.iter().for_each(|attr| {
                self.infer(&attr.value);
            });
            return;
        };
        let entries = attrs.iter().map(|attr| Entry {
            key: attr.name.clone(),
            value: attr.value.clone(),
        });
        let kind = ExprKind::Map {
            entries: entries.collect(),
        };
        self.expect(&Expr { kind, at }, props);
    }

    fn action(&mut self, action: &Action) {
        // The element that the event comes from, for inputs
        let fields = [("value", Prim::Str), ("checked", Prim::Bool)];
        let fields = fields.map(|(name, prim)| Field {
            name: name.into(),
            optional: false,
            ty: prim.into(),
        });
        let fields = fields.into();
        self.bind("event", Type::Object { fields });
        match &action.kind {
            ActionKind::Set { signal, value } => match self.lookup(signal).cloned() {
                Some(binding) if binding.is_signal => self.expect(value, &binding.ty),
                _ => {
                    self.infer(value);
                    self.error(
                        "unknown-signal",
                        format!("`{signal}` is not a signal"),
                        action.at,
                    );
                }
            },
            ActionKind::Emit { payload, .. } => {
                payload.iter().for_each(|payload| {
                    self.infer(payload);
                });
            }
            ActionKind::Run { plan, input } => match self.plans.get(plan.as_str()).copied() {
                Some(plan) => {
                    let expected = plan.input.clone().unwrap_or(Prim::Any.into());
                    self.input(input.as_ref(), &expected, action.at);
                }
                // The host can have plans from other documents
                None => input.iter().for_each(|input| {
                    self.infer(input);
                }),
            },
        }
        self.scope.pop();
    }
}

fn is_prim(ty: &Type, prim: Prim) -> bool {
    matches!(ty, Type::Prim { name, .. } if *name == prim)
}

fn is_any(ty: &Type) -> bool {
    is_prim(ty, Prim::Any)
}

fn is_false(ty: &Type) -> bool {
    matches!(ty, Type::Literal { value } if *value == Value::Bool(false))
}

fn has_prim(value: &Value, prim: Prim) -> bool {
    match prim {
        Prim::Any => true,
        Prim::Str => value.is_string(),
        Prim::Int => value.as_f64().is_some_and(|value| value.fract() == 0.0),
        Prim::Num => value.is_number(),
        Prim::Bool => value.is_boolean(),
        Prim::Null => value.is_null(),
    }
}

/// Patterns need a regex engine, they are left to the runtime
fn satisfies(value: &Value, constraint: &str, limit: &Value) -> bool {
    let size = match value {
        Value::String(text) => Some(text.chars().count() as f64),
        _ => value.as_f64(),
    };
    let (Some(size), Some(limit)) = (size, limit.as_f64()) else {
        return true;
    };
    match constraint {
        "min" => size >= limit,
        "max" => size <= limit,
        _ => true,
    }
}

fn type_of(value: &Value) -> Type {
    match value {
        Value::Null => Prim::Null.into(),
        Value::Array(items) => Type::Array {
            item: Box::new(union(items.iter().map(type_of).collect())),
        },
        Value::Object(map) => Type::Object {
            fields: map
                .iter()
                .map(|(name, value)| Field {
                    name: name.clone(),
                    optional: false,
                    ty: type_of(value),
                })
                .collect(),
        },
        _ => Type::Literal {
            value: value.clone(),
        },
    }
}

/// The type of a signal is the one of its first value, but it can change to any value of it
fn widen(ty: Type) -> Type {
    match ty {
        Type::Literal { value } => match value {
            Value::String(_) => Prim::Str,
            Value::Bool(_) => Prim::Bool,
            _ if has_prim(&value, Prim::Int) => Prim::Int,
            _ => Prim::Num,
        }
        .into(),
        Type::Array { item } => Type::Array {
            item: Box::new(widen(*item)),
        },
        Type::Object { fields } => Type::Object {
            fields: fields
                .into_iter()
                .map(|field| Field {
                    ty: widen(field.ty),
                    ..field
                })
                .collect(),
        },
        Type::Union { members } => union(members.into_iter().map(widen).collect()),
        // `signal selected = null` says nothing about what comes later
        ty if is_prim(&ty, Prim::Null) => Prim::Any.into(),
        ty => ty,
    }
}

fn union(types: Vec<Type>) -> Type {
    let mut members: Vec<Type> = Vec::new();
    for ty in types {
        if is_any(&ty) {
            return ty;
        }
        if !members.contains(&ty) {
            members.push(ty);
        }
    }
    match members.len() {
        0 => Prim::Any.into(),
        1 => members.remove(0),
        _ => Type::Union { members },
    }
}

/// Whether the block always ends with a `= return`
fn returns(stmts: &[Stmt]) -> bool {
    stmts.iter().any(|stmt| match &stmt.kind {
        StmtKind::Return { .. } => true,
        StmtKind::If {
            then, otherwise, ..
        } => returns(then) && returns(otherwise),
        StmtKind::Match {
            arms, otherwise, ..
        } => arms.iter().all(|arm| returns(&arm.body)) && otherwise.as_deref().is_none_or(returns),
        _ => false,
    })
}
