//! Types of the standard library that are written in Dzyga itself. Their names are looked up last,
//! so a program can have its own ones. A text is taken only if the program names it.

use std::rc::Rc;
use std::sync::OnceLock;

use dzyga_syntax::ast::Expr;
use dzyga_syntax::{Span, parse_one};

use super::scopes::{Named, Scope, ScopeId};
use super::{Context, Item};
use crate::{ClassId, FuncId, Library, Ty};

/// The places of the library are after any file.
const START: usize = 1 << 40;
/// The room for one text.
const STEP: usize = 1 << 20;

struct Text {
    name: &'static str,
    /// Set for a mixin that the compiler knows.
    kind: Option<Library>,
    code: &'static str,
    body: OnceLock<Vec<Expr>>,
}

static TEXTS: [Text; 5] = [
    Text {
        name: "Comparable",
        kind: Some(Library::Comparable),
        code: include_str!("../std/comparable.dzg"),
        body: OnceLock::new(),
    },
    Text {
        name: "Enumerable",
        kind: Some(Library::Enumerable),
        code: include_str!("../std/enumerable.dzg"),
        body: OnceLock::new(),
    },
    Text {
        name: "Json",
        kind: Some(Library::Json),
        code: include_str!("../std/json.dzg"),
        body: OnceLock::new(),
    },
    Text {
        name: "JsonError",
        kind: None,
        code: include_str!("../std/json_error.dzg"),
        body: OnceLock::new(),
    },
    Text {
        name: "ActorDown",
        kind: None,
        code: include_str!("../std/actor_down.dzg"),
        body: OnceLock::new(),
    },
];

/// The number of a text.
pub type TextId = usize;

pub fn is_library(span: Span) -> bool {
    span.start >= START
}

/// The text where this name is.
pub fn find(name: &str) -> Option<TextId> {
    TEXTS.iter().position(|text| text.name == name)
}

pub fn names() -> impl Iterator<Item = &'static str> {
    TEXTS.iter().map(|text| text.name)
}

fn body(id: TextId) -> &'static [Expr] {
    let text = &TEXTS[id];
    text.body.get_or_init(|| {
        let tree = parse_one(text.code, START + id * STEP);
        tree.expect("the library is written without errors").body
    })
}

impl Context {
    /// Declares everything from these texts in a body around the file.
    pub fn collect_library<'a>(
        &mut self,
        texts: &[TextId],
        items: &mut Vec<Item<'a>>,
        next_id: &mut FuncId,
    ) {
        for id in texts {
            let scope = self.library_scope();
            let first = self.classes.len();
            self.collect_body(scope, body(*id), items, next_id);
            let kind = TEXTS[*id].kind;
            let class = self.class_mut(first);
            class.library = kind;
            // Any collection fits, so nothing is known about its elements.
            class.items = (kind == Some(Library::Enumerable)).then_some(Ty::Dynamic);
            self.library.push(*id);
        }
    }

    fn library_scope(&mut self) -> ScopeId {
        if let Some(scope) = self.scopes[Scope::FILE].outer {
            return scope;
        }
        let scope = self.scopes.len();
        self.scopes.push(Rc::new(Scope::new(None, None, "".into())));
        self.scope_mut(Scope::FILE).outer = Some(scope);
        scope
    }

    /// The error of the language with this name, even if the program has its own.
    pub fn library_error(&self, name: &str) -> Option<ClassId> {
        let library = self.scopes[Scope::FILE].outer;
        match library.and_then(|scope| self.scopes[scope].own(name)) {
            Some(Named::Class(id)) => Some(id),
            _ => {
                self.want_from_library(name);
                None
            }
        }
    }

    /// Nothing in the program has this name. If the library has it, the program is lowered once more
    /// together with it.
    pub fn want_from_library(&self, name: &str) {
        if let Some(id) = find(name).filter(|id| !self.library.contains(id)) {
            let mut wanted = self.wanted.borrow_mut();
            if !wanted.contains(&id) {
                wanted.push(id);
            }
        }
    }
}
