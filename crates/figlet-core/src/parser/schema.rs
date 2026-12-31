use super::{Parser, is_dashed_char, is_ident_start};
use crate::ast::{Field, Prim, Type, TypeDecl};
use crate::error::{Error, Result};
use serde_json::{Map, Value};

impl Parser {
    pub(super) fn schema_section(&mut self) -> Result<Vec<TypeDecl>> {
        self.block(0, |parser, _, types: &mut Vec<TypeDecl>| {
            let at = parser.here();
            if !parser.eat_word("type") {
                return Err(parser.unexpected("`type Name = ...`"));
            }
            parser.skip_spaces();
            let name_at = parser.here();
            let name = parser.type_name()?;
            if types.iter().any(|other| other.name == name) {
                return Err(Error::new(
                    "duplicate-type",
                    format!("`{name}` is already declared"),
                    name_at,
                ));
            }
            parser.skip_spaces();
            parser.expect('=')?;
            parser.skip_blank();
            let ty = parser.type_expr()?;
            parser.end_of_line()?;
            types.push(TypeDecl { name, ty, at });
            Ok(())
        })
    }

    /// Declared types start with an uppercase letter, which keeps them apart from built-in ones
    fn type_name(&mut self) -> Result<String> {
        if !self.peek().is_some_and(|c| c.is_ascii_uppercase()) {
            return Err(self.unexpected("a type name that starts with an uppercase letter"));
        }
        self.expect_ident()
    }

    pub(super) fn type_expr(&mut self) -> Result<Type> {
        self.enter()?;
        let mut members = vec![self.single_type()?];
        loop {
            let end = self.pos;
            self.skip_blank();
            if !self.eat('|') {
                self.pos = end;
                break;
            }
            self.skip_blank();
            members.push(self.single_type()?);
        }
        self.leave();
        Ok(match members.len() {
            1 => members.remove(0),
            _ => Type::Union { members },
        })
    }

    pub(super) fn single_type(&mut self) -> Result<Type> {
        let at = self.here();
        match self.peek() {
            Some('"') => Ok(Type::Literal {
                value: self.plain_string()?.into(),
            }),
            Some('-' | '0'..='9') => Ok(Type::Literal {
                value: self.number()?,
            }),
            Some('[') => {
                self.pos += 1;
                self.skip_blank();
                let item = Box::new(self.type_expr()?);
                self.skip_blank();
                self.expect(']')?;
                Ok(Type::Array { item })
            }
            Some('{') => {
                self.pos += 1;
                self.object_type()
            }
            Some(c) if c.is_ascii_uppercase() => Ok(Type::Ref {
                name: self.type_name()?,
                at,
            }),
            Some(c) if is_ident_start(c) => {
                let name = self.expect_ident()?;
                match (name.as_str(), Prim::from_name(&name)) {
                    ("true", _) => Ok(Type::Literal { value: true.into() }),
                    ("false", _) => Ok(Type::Literal {
                        value: false.into(),
                    }),
                    (_, Some(name)) => Ok(Type::Prim {
                        name,
                        constraints: self.constraints(name)?,
                    }),
                    _ => Err(Error::new(
                        "unknown-type",
                        format!("`{name}` is not a built-in type"),
                        at,
                    )),
                }
            }
            _ => Err(self.unexpected("a type")),
        }
    }

    fn object_type(&mut self) -> Result<Type> {
        let list = self.until('}', |parser| {
            let at = parser.here();
            let name = match parser.peek() {
                Some('"') => parser.plain_string()?,
                Some(c) if is_ident_start(c) => parser.take_while(is_dashed_char),
                _ => return Err(parser.unexpected("a field name")),
            };
            let optional = parser.eat('?');
            parser.skip_spaces();
            parser.expect(':')?;
            parser.skip_blank();
            let ty = parser.type_expr()?;
            Ok((at, Field { name, optional, ty }))
        })?;
        let mut fields: Vec<Field> = Vec::new();
        for (at, field) in list {
            if fields.iter().any(|other| other.name == field.name) {
                return Err(Error::new(
                    "duplicate-field",
                    format!("`{}` is already declared", field.name),
                    at,
                ));
            }
            fields.push(field);
        }
        Ok(Type::Object { fields })
    }

    /// `(min=0, max=100)` right after the name of a type
    fn constraints(&mut self, prim: Prim) -> Result<Map<String, Value>> {
        let mut constraints = Map::new();
        if !self.eat('(') {
            return Ok(constraints);
        }
        let list = self.until(')', |parser| {
            let at = parser.here();
            let name = parser.expect_ident()?;
            parser.skip_spaces();
            parser.expect('=')?;
            parser.skip_spaces();
            let value = match parser.peek() {
                Some('"') => parser.plain_string()?.into(),
                _ => parser.number()?,
            };
            Ok((at, name, value))
        })?;
        for (at, name, value) in list {
            let is_valid = match (prim, name.as_str()) {
                (Prim::Int | Prim::Num, "min" | "max") => value.is_number(),
                (Prim::Str, "min" | "max") => value.is_u64(),
                (Prim::Str, "pattern") => value.is_string(),
                _ => {
                    return Err(Error::new(
                        "unknown-constraint",
                        format!("`{}` has no `{name}` constraint", prim.name()),
                        at,
                    ));
                }
            };
            if !is_valid || constraints.contains_key(&name) {
                return Err(Error::new(
                    "invalid-constraint",
                    format!("`{name}` is set twice or has the wrong type"),
                    at,
                ));
            }
            constraints.insert(name, value);
        }
        Ok(constraints)
    }
}
