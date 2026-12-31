use super::plan::duplicate_header;
use super::{Parser, is_dashed_char, is_ident_start};
use crate::ast::{Action, ActionKind, Attr, Event, Expr, Node, NodeKind, Part, Pos, Signal, Ui};
use crate::error::{Error, Result};

/// Elements that can hold content but cannot run code, load a document or change the page
const TAGS: &str = "a abbr address article aside audio b bdi bdo blockquote br button caption \
    cite code col colgroup data datalist dd del details dfn dialog div dl dt em fieldset \
    figcaption figure footer form h1 h2 h3 h4 h5 h6 header hgroup hr i img input ins kbd label \
    legend li main mark menu meter nav ol optgroup option output p picture pre progress q rp rt \
    ruby s samp search section select small source span strong sub summary sup table tbody td \
    textarea tfoot th thead time tr track u ul var video wbr";

const VOID_TAGS: &str = "br col hr img input source track wbr";

const EVENTS: [&str; 3] = ["click", "submit", "change"];

/// These would let a document run code or restyle the page
fn is_forbidden(attr: &str) -> bool {
    let attr = attr.to_ascii_lowercase();
    attr.starts_with("on") || attr == "style" || attr == "srcdoc"
}

fn includes(list: &str, tag: &str) -> bool {
    list.split_whitespace().any(|other| other == tag)
}

impl Parser {
    pub(super) fn ui_section(&mut self, at: Pos) -> Result<Ui> {
        let mut props = None;
        let mut signals: Vec<Signal> = Vec::new();
        while self.line()? == Some(0) && !self.at_mode() {
            let at = self.here();
            if self.eat_word("@props") {
                if props.is_some() {
                    return Err(duplicate_header(at));
                }
                self.skip_spaces();
                props = Some(self.type_expr()?);
            } else if self.eat_word("signal") {
                self.skip_spaces();
                let name = self.expect_ident()?;
                if signals.iter().any(|other| other.name == name) {
                    return Err(Error::new(
                        "duplicate-signal",
                        format!("`{name}` is already declared"),
                        at,
                    ));
                }
                self.skip_spaces();
                self.expect('=')?;
                self.skip_spaces();
                let value = self.expr()?;
                signals.push(Signal { name, value, at });
            } else {
                break;
            }
            self.end_of_line()?;
        }
        let body = self.block(0, Self::node)?;
        Ok(Ui {
            props,
            signals,
            body,
            at,
        })
    }

    /// What follows `= return @ui`, either one node on the same line or a block of them
    pub(super) fn embedded_ui(&mut self, indent: usize) -> Result<Vec<Node>> {
        self.skip_spaces();
        if self.at_end_of_line() {
            return self.body(indent, Self::node);
        }
        let mut nodes = Vec::new();
        self.node(indent, &mut nodes)?;
        Ok(nodes)
    }

    fn node(&mut self, indent: usize, nodes: &mut Vec<Node>) -> Result<()> {
        let at = self.here();
        let kind = match self.peek() {
            Some('"') => {
                let parts = self.string(true)?;
                self.end_of_line()?;
                NodeKind::Text { parts }
            }
            _ if self.eat_word("if") => self.if_node(indent)?,
            _ if self.eat_word("each") => {
                self.skip_spaces();
                let items = self.expr()?;
                let bind = self.binding()?;
                let body = self.body(indent, Self::node)?;
                NodeKind::Each { items, bind, body }
            }
            _ if self.at_word("else") => {
                return Err(self.error("unexpected-else", "this `else` has no `if`"));
            }
            _ if self.at_word("signal") => {
                return Err(self.error(
                    "misplaced-signal",
                    "signals are declared before the first element",
                ));
            }
            Some(c) if c.is_ascii_uppercase() => self.component(indent)?,
            Some(c) if c.is_ascii_lowercase() => self.element(indent)?,
            _ => return Err(self.unexpected("an element, a component or a string")),
        };
        nodes.push(Node { kind, at });
        Ok(())
    }

    fn if_node(&mut self, indent: usize) -> Result<NodeKind> {
        self.enter()?;
        self.skip_spaces();
        let test = self.expr()?;
        self.skip_spaces();
        let mut otherwise = Vec::new();
        let then = if self.at_end_of_line() {
            let then = self.body(indent, Self::node)?;
            if self.line()? == Some(indent) && self.eat_word("else") {
                self.skip_spaces();
                let at = self.here();
                otherwise = if self.eat_word("if") {
                    let kind = self.if_node(indent)?;
                    vec![Node { kind, at }]
                } else {
                    self.body(indent, Self::node)?
                };
            }
            then
        } else {
            // On one line: if expanded "Hide" else "Show"
            let then = self.string_node()?;
            self.skip_spaces();
            if self.eat_word("else") {
                self.skip_spaces();
                otherwise = self.string_node()?;
            }
            self.end_of_line()?;
            then
        };
        self.leave();
        Ok(NodeKind::If {
            test,
            then,
            otherwise,
        })
    }

    fn string_node(&mut self) -> Result<Vec<Node>> {
        let at = self.here();
        let parts = self.string(true)?;
        Ok(vec![Node {
            kind: NodeKind::Text { parts },
            at,
        }])
    }

    fn element(&mut self, indent: usize) -> Result<NodeKind> {
        let at = self.here();
        let tag = self.take_while(is_dashed_char);
        // Names with a dash are custom elements
        if !tag.contains('-') && !includes(TAGS, &tag) {
            return Err(Error::new(
                "unknown-element",
                format!("`{tag}` is not a supported element, text needs quotes here"),
                at,
            ));
        }
        let mut classes = Vec::new();
        while self.eat('.') {
            let class = self.take_while(is_dashed_char);
            if class.is_empty() {
                return Err(self.unexpected("a class name"));
            }
            classes.push(class);
        }
        let (attrs, events) = self.attrs()?;
        let children = self.node_children(indent)?;
        if includes(VOID_TAGS, &tag) && !children.is_empty() {
            return Err(Error::new(
                "content-in-void-element",
                format!("`{tag}` cannot have content"),
                at,
            ));
        }
        Ok(NodeKind::Element {
            tag,
            classes,
            attrs,
            events,
            children,
        })
    }

    fn component(&mut self, indent: usize) -> Result<NodeKind> {
        let at = self.here();
        let name = self.expect_ident()?;
        let (attrs, events) = self.attrs()?;
        if !events.is_empty() {
            return Err(Error::new(
                "event-on-component",
                "events go on elements, not on components",
                at,
            ));
        }
        let children = self.node_children(indent)?;
        Ok(NodeKind::Component {
            name,
            attrs,
            children,
        })
    }

    /// Text on the same line, then the block below
    fn node_children(&mut self, indent: usize) -> Result<Vec<Node>> {
        self.skip_spaces();
        let at = self.here();
        let parts = self.line_text()?;
        self.end_of_line()?;
        let mut children = Vec::new();
        if !parts.is_empty() {
            children.push(Node {
                kind: NodeKind::Text { parts },
                at,
            });
        }
        children.extend(self.block(indent + 2, Self::node)?);
        Ok(children)
    }

    /// The text can be in quotes, as long as they are around all of it
    fn line_text(&mut self) -> Result<Vec<Part>> {
        if self.peek() == Some('"') {
            let (start, depth) = (self.pos, self.depth);
            if let Ok(parts) = self.string(true) {
                self.skip_spaces();
                if self.at_end_of_line() {
                    return Ok(parts);
                }
            }
            (self.pos, self.depth) = (start, depth);
        }
        self.inline_text()
    }

    fn attrs(&mut self) -> Result<(Vec<Attr>, Vec<Event>)> {
        let mut attrs: Vec<Attr> = Vec::new();
        let mut events: Vec<Event> = Vec::new();
        loop {
            let end = self.pos;
            self.skip_spaces();
            let at = self.here();
            let is_event = self.eat('@');
            let name = self.take_while(is_dashed_char);
            if !name.starts_with(is_ident_start) || !self.eat('=') {
                self.pos = end;
                break;
            }
            let is_duplicate = if is_event {
                events.iter().any(|other| other.name == name)
            } else {
                attrs.iter().any(|other| other.name == name)
            };
            if is_duplicate {
                return Err(Error::new(
                    "duplicate-attribute",
                    format!("`{name}` is already set"),
                    at,
                ));
            }
            if is_event {
                if !EVENTS.contains(&name.as_str()) {
                    return Err(Error::new(
                        "unknown-event",
                        format!("the events are {}", EVENTS.join(", ")),
                        at,
                    ));
                }
                let action = self.action()?;
                events.push(Event { name, action });
            } else {
                if is_forbidden(&name) {
                    return Err(Error::new(
                        "forbidden-attribute",
                        format!("`{name}` is not allowed"),
                        at,
                    ));
                }
                let value = self.attr_value()?;
                attrs.push(Attr { name, value });
            }
            if !matches!(self.peek(), None | Some(' ' | '\t' | '\n')) {
                return Err(self.unexpected("a space"));
            }
        }
        Ok((attrs, events))
    }

    fn attr_value(&mut self) -> Result<Expr> {
        if self.peek() == Some('"') {
            return self.expr();
        }
        if !self.eat('{') {
            return Err(self.unexpected("`\"` or `{`"));
        }
        self.skip_blank();
        let value = self.expr()?;
        self.skip_blank();
        self.expect('}')?;
        Ok(value)
    }

    fn action(&mut self) -> Result<Action> {
        let at = self.here();
        self.expect('(')?;
        self.skip_blank();
        let name_at = self.here();
        let kind = match self.expect_ident()?.as_str() {
            "set" => {
                self.skip_blank();
                let signal = self.expect_ident()?;
                self.skip_blank();
                let value = self.expr()?;
                ActionKind::Set { signal, value }
            }
            "emit" => {
                self.skip_blank();
                let event = self.plain_string()?;
                let payload = self.action_input()?;
                ActionKind::Emit { event, payload }
            }
            "run" => {
                self.skip_blank();
                let plan = self.expect_ident()?;
                let input = self.action_input()?;
                ActionKind::Run { plan, input }
            }
            _ => {
                return Err(Error::new(
                    "unknown-action",
                    "the actions are set, emit and run",
                    name_at,
                ));
            }
        };
        self.skip_blank();
        self.expect(')')?;
        Ok(Action { kind, at })
    }

    fn action_input(&mut self) -> Result<Option<Expr>> {
        self.skip_blank();
        if self.peek() == Some(')') {
            return Ok(None);
        }
        self.expr().map(Some)
    }
}
