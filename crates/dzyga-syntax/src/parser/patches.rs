//! `patch Http::Client, until: "1.4.0"`: new code for methods of a spin.

use std::collections::HashMap;

use super::macros::Macros;
use super::{Parsed, Parser, fail};
use crate::ast::{Class, ClassKind, Expr, ExprKind, Include, Mark, Method, Patch, Until};
use crate::{Keyword, Op, StrPart, TokenKind};

const PATCH: &str = "patch";
pub(super) const ORIGINAL: &str = "original";
const MEMBERS: &str =
    "a patch only replaces methods: inside there can only be `def`, `def self.` and comments";
const UNTIL: &str = "write the version of the spin where the patch is not needed any more: \
                     `patch Http::Client, until: \"1.4.0\"`";

/// What the parser has to know about the type or the module that a patch fixes. Names mean the same
/// in the patch as in its text.
#[derive(Clone, Debug)]
pub struct Patched {
    /// `None` for a module.
    pub kind: Option<ClassKind>,
    /// How many names at the start of the path are modules.
    pub modules: usize,
    pub fields: Vec<String>,
    pub methods: Vec<String>,
    pub includes: Vec<Include>,
    pub parent: Option<String>,
}

/// By the full name.
pub type Targets = HashMap<String, Patched>;

/// Whether the text can have patches: a line in it starts with the word and a big letter.
pub fn has_patch(text: &str) -> bool {
    let mut lines = text.lines();
    lines.any(|line| {
        let name = line.trim_start().strip_prefix(PATCH);
        let name = name.filter(|name| name.starts_with([' ', '\t']));
        name.is_some_and(|name| {
            name.trim_start()
                .starts_with(|c: char| c.is_uppercase() || c == ':')
        })
    })
}

impl Parser<'_> {
    /// Whether `patch Http::Client` starts here. In other places it is an ordinary name.
    pub(super) fn at_patch(&self, word: &str) -> bool {
        let next = self.tokens.get(self.pos + 1);
        word == PATCH
            && next.is_some_and(|t| {
                t.space_before
                    && (matches!(t.kind, TokenKind::Const(_)) || self.at_root(self.pos + 1))
            })
            && !self.in_def
            && !self.in_module
            && !self.in_stop
            && self.class_fields.is_none()
            && self.depth <= self.level
    }

    pub(super) fn patch(&mut self) -> Parsed<Expr> {
        let word = self.bump_span();
        let small = "the name of a type or a module starts with a capital letter: \
                     `patch Http::Client`";
        let ty = self
            .declared_path("name of a type or a module", small)?
            .in_file();
        if self.at_op(Op::LParen) && !self.space_before() {
            let message = "write only the name of the type, without parentheses";
            return fail(self.span(), message);
        }
        let until = self.until()?;
        self.newline_after_header()?;
        self.skip_newlines();

        let name = ty.path.join("::");
        let known = match self.macros.known {
            Macros::Known(known) => known.targets.get(&name),
            _ => None,
        };
        // The first look at the file: nothing is known about the type yet.
        let kind = known.map_or(Some(ClassKind::Actor), |known| known.kind);
        let is_module = kind.is_none();
        let parent = known.and_then(|known| known.parent.clone());
        let outer_parent = std::mem::replace(&mut self.parent, parent);
        let fields = known.map_or(Vec::new(), |known| known.fields.clone());
        let outer_fields = self.class_fields.replace(fields);
        if is_module {
            self.class_fields = None;
        }
        let outer_actor = std::mem::replace(&mut self.in_actor, kind == Some(ClassKind::Actor));
        let outer_module = std::mem::replace(&mut self.in_module, is_module);
        let outer_level = std::mem::replace(&mut self.level, self.depth + 1);
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let outer_reads = self.gone_reads.len();
        let count = known.map_or(ty.path.len() - 1, |known| known.modules);
        let (modules, types) = ty.path.split_at(count);
        self.modules = modules.to_vec();
        self.macros.types = types.to_vec();
        self.in_patch = true;

        let mut methods = Vec::new();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            methods.push(self.patched_method()?);
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.in_patch = false;
        self.macros.types.clear();
        self.modules.clear();
        self.locals = outer;
        self.gone = outer_gone;
        self.in_actor = outer_actor;
        self.in_module = outer_module;
        self.class_fields = outer_fields;
        self.parent = outer_parent;
        self.level = outer_level;
        match known {
            Some(known) => {
                let names: Vec<&str> = known.methods.iter().map(String::as_str).collect();
                self.settle_reads(outer_reads, &names, &known.includes);
            }
            None => self.gone_reads.truncate(outer_reads),
        }
        if methods.is_empty() {
            return fail(word, "there is no method in this patch, write `def`");
        }
        let class = Class {
            kind: kind.unwrap_or(ClassKind::Class),
            single: None,
            key: None,
            idle_stop: None,
            name,
            name_span: ty.span,
            is_wrapper: false,
            params: Vec::new(),
            parent: None,
            parent_args: Vec::new(),
            includes: Vec::new(),
            lets: Vec::new(),
            invariants: Vec::new(),
            fields: Vec::new(),
            methods,
            items: Vec::new(),
            privates: Vec::new(),
        };
        let patch = Patch {
            ty,
            until,
            is_module,
            class,
        };
        Ok(self.expr(word.start, ExprKind::Patch(Box::new(patch))))
    }

    /// `, until: "1.4.0"`
    fn until(&mut self) -> Parsed<Option<Until>> {
        if !self.eat_op(Op::Comma) {
            return Ok(None);
        }
        self.skip_newlines();
        let start = self.span();
        if !matches!(self.peek(), Some(TokenKind::Name(word)) if word == "until") {
            return fail(start, format!("only `until` can be here, {UNTIL}"));
        }
        self.pos += 1;
        if !self.eat_op(Op::Colon) {
            return fail(start, UNTIL);
        }
        let span = self.span();
        let version = match self.peek() {
            Some(TokenKind::Str { tag: None, parts }) => match &parts[..] {
                [StrPart::Text(text)] => text.clone(),
                _ => return fail(span, UNTIL),
            },
            _ => return fail(span, UNTIL),
        };
        self.pos += 1;
        Ok(Some(Until { version, span }))
    }

    fn patched_method(&mut self) -> Parsed<Method> {
        self.decorated()?;
        self.no_public()?;
        self.no_rust()?;
        self.internal(false)?;
        let start = self.span();
        let private = match self.mark() {
            Some((Mark::Private, span)) => Some(span),
            Some((Mark::Writable, _)) => return fail(start, MEMBERS),
            None => None,
        };
        if !self.at_keyword(Keyword::Def) {
            return fail(start, MEMBERS);
        }
        let (on_class, def, span) = self.method(false)?;
        Ok(Method {
            private,
            on_class,
            is_abstract: false,
            def,
            span,
        })
    }
}
