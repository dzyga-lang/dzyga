//! `rust def`: the first line of a function whose code is in the Rust crate of the project.

use super::macros::is_hole;
use super::{Keyword, Parsed, Parser, TokenKind, fail};
use crate::ast::{Expr, ExprKind, Param};

/// The word before `def`.
const RUST: &str = "rust";
const ONLY_IN_FILE: &str = "`rust def` is only allowed directly in a file or a module";
const NO_CONTRACTS: &str = "a `rust def` is one line without contracts. Write them in an ordinary \
                            `def` that calls it";

/// Words that a function in Rust cannot be called, also the ones that Rust keeps for later.
const KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "static", "struct", "super", "trait", "true", "try", "type", "typeof",
    "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

/// Whether `def` after this word is only one line.
pub fn is_without_body(word: &str) -> bool {
    matches!(word, "abstract" | RUST)
}

impl Parser<'_> {
    /// Whether `rust def` is at this token. In other places `rust` is an ordinary name.
    pub(super) fn at_rust(&self, at: usize) -> bool {
        let next = self.tokens.get(at + 1);
        matches!(self.tokens.get(at).map(|t| &t.kind), Some(TokenKind::Name(word)) if word == RUST)
            && next.is_some_and(|t| t.kind == TokenKind::Keyword(Keyword::Def))
    }

    /// An error if a method of a type starts with `rust def`, also after `private`.
    pub(super) fn no_rust(&self) -> Parsed<()> {
        let is_private = matches!(self.peek(), Some(TokenKind::Name(word)) if word == "private" || word == "internal");
        let at = self.pos + usize::from(is_private);
        if !self.at_rust(at) {
            return Ok(());
        }
        fail(self.tokens[at].span, ONLY_IN_FILE)
    }

    /// `rust def add(a : Int, b : Int) : Int`
    pub(super) fn rust_def(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level {
            return fail(word, ONLY_IN_FILE);
        }
        self.pos += 1;
        let (_, mut def, span) = self.method(true)?;
        self.macros.params.clear();
        let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        // A macro gives the name later.
        let is_wrong = !def.name.chars().all(is_plain) || def.name.chars().all(|c| c == '_');
        if is_wrong && !is_hole(&def.name) {
            let message = format!(
                "`{}` cannot be the name of a function in Rust, it has only small letters, digits \
                 and `_`",
                def.name
            );
            return fail(def.name_span, message);
        }
        if KEYWORDS.contains(&&*def.name) {
            let message = format!(
                "`{}` is a keyword in Rust, give the function another name",
                def.name
            );
            return fail(def.name_span, message);
        }
        for param in &def.params {
            Self::rust_param(param)?;
        }
        if let Some(param) = def.forall.first() {
            let message = "a `rust def` cannot have `forall`, all its types are known";
            return fail(param.span, message);
        }
        let after = self.pos;
        self.skip_newlines();
        if self.at_contract("requires") || self.at_contract("ensures") {
            return fail(self.span(), NO_CONTRACTS);
        }
        self.pos = after;
        def.body.push(Expr {
            kind: ExprKind::RustCode,
            span: word,
        });
        let kind = ExprKind::Def(Box::new(def));
        Ok(Expr {
            kind,
            span: crate::Span {
                start: word.start,
                end: span.end,
            },
        })
    }

    fn rust_param(param: &Param) -> Parsed<()> {
        let what = if param.block {
            "`&block`"
        } else if param.rest {
            "`*rest`"
        } else if param.borrow.is_some() {
            "`borrow`"
        } else if param.ty.is_none() {
            let name = &param.name;
            let message = format!("a parameter of a `rust def` needs a type: `{name} : Int`");
            return fail(param.span, message);
        } else {
            return Ok(());
        };
        fail(param.span, format!("a `rust def` cannot have {what}"))
    }
}
