//! Give the TextView explicit destinations. gpui-base 0.11 parses reference
//! nodes but drops the definition map before rendering their links.

use std::borrow::Cow;
use std::collections::HashMap;

use markdown::mdast::{Definition, Node, ReferenceKind};

use super::{source, syntax};

fn resolve(source: &str, root: &Node) -> Option<String> {
    let mut links = Links {
        source,
        definitions: HashMap::new(),
        display: String::new(),
        from: 0,
        // Repeated uses of a very long destination can otherwise expand a
        // small message part into many megabytes.
        remaining: source::DISPLAY_BYTES * 2,
    };
    links.definitions_in(root);
    if links.definitions.is_empty() {
        return None;
    }
    links.replace(root);
    (links.from > 0).then(|| {
        links.display.push_str(&source[links.from..]);
        links.display
    })
}

struct Links<'a> {
    source: &'a str,
    definitions: HashMap<&'a str, String>,
    display: String,
    from: usize,
    remaining: usize,
}

impl<'a> Links<'a> {
    fn definitions_in(&mut self, node: &'a Node) {
        if let Node::Definition(definition) = node {
            self.definitions
                .entry(&definition.identifier)
                .or_insert_with(|| destination(definition));
        }
        for child in node.children().into_iter().flatten() {
            self.definitions_in(child);
        }
    }

    fn replace(&mut self, node: &Node) {
        for child in node.children().into_iter().flatten() {
            self.replace(child);
        }
        let Node::LinkReference(link) = node else {
            return;
        };
        let Some(target) = self.definitions.get(link.identifier.as_str()) else {
            return;
        };
        let Some(span) = syntax::span(node) else {
            return;
        };
        let Some(end) = self
            .source
            .get(span.clone())
            .and_then(|raw| label_end(raw, link.reference_kind))
        else {
            return;
        };
        if target.len() > self.remaining || span.start + end < self.from {
            return;
        }
        self.remaining -= target.len();
        self.display
            .push_str(&self.source[self.from..span.start + end]);
        self.display.push_str(target);
        self.from = span.end;
    }
}

fn label_end(source: &str, kind: ReferenceKind) -> Option<usize> {
    match kind {
        ReferenceKind::Shortcut => Some(source.len()),
        ReferenceKind::Collapsed => Some(source.strip_suffix("[]")?.len()),
        ReferenceKind::Full => Some(source.rfind("][")? + 1),
    }
}

fn destination(definition: &Definition) -> String {
    let mut display = String::from("(<");
    escape(&mut display, &definition.url, ['<', '>']);
    display.push('>');
    if let Some(title) = &definition.title {
        display.push_str(" \"");
        escape(&mut display, title, ['"', '"']);
        display.push('"');
    }
    display.push(')');
    display
}

fn escape(display: &mut String, text: &str, delimiters: [char; 2]) {
    for c in text.chars() {
        match c {
            '\n' => display.push_str("&#10;"),
            '\r' => display.push_str("&#13;"),
            c => {
                if matches!(c, '\\' | '&' | '|') || delimiters.contains(&c) {
                    display.push('\\');
                }
                display.push(c);
            }
        }
    }
}

pub(super) fn prepared<'a>(text: Cow<'a, str>, work: usize) -> (Cow<'a, str>, usize) {
    if !source::needs_document(&text) {
        return (text, work);
    }
    let work = work + text.len();
    let Some(resolved) = syntax::parse(&text).and_then(|root| resolve(&text, &root)) else {
        return (text, work);
    };
    (Cow::Owned(resolved), work)
}
