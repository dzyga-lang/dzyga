//! What names mean when macros are known: macros of modules, `use` and names from `quote`.

use std::collections::HashSet;

use super::macros::Macros;
use super::{Expr, ExprKind, Parsed, Parser, fail, is_assign};
use crate::names::{
    ANYWHERE, Found, LANGUAGE, Meaning, Names, Origin, Origins, Place, is_root, several_decorators,
};
use crate::{Keyword, Op, Span, Token, TokenKind, similar};

/// The words of tests that a macro of a module can be called.
pub const WORDS_FOR_MACROS: &[&str] = &[
    "describe",
    "context",
    "it",
    "let",
    "before",
    "after",
    "around",
    "shared_examples",
    "it_behaves_like",
    "should",
    "matcher",
    "factory",
];

/// What one call of a macro declares: the call and the name.
pub(super) type Made = HashSet<((usize, usize), String)>;

/// Finds the names that calls of macros declare in this text.
pub(super) fn made(tokens: &[Token], origins: &Origins) -> Made {
    let mut made = Made::new();
    let mut add = |token: Option<&Token>| {
        let Some(token) = token else { return };
        if let TokenKind::Name(name) | TokenKind::Const(name) = &token.kind
            && let Some(origin) = origins.get(&token.span.start)
        {
            made.insert((origin.call, name.clone()));
        }
    };
    for (at, token) in tokens.iter().enumerate() {
        let next = tokens.get(at + 1);
        let is_line = at == 0 || tokens[at - 1].kind == TokenKind::Newline;
        match &token.kind {
            TokenKind::Keyword(Keyword::Def) => {
                let is_self = tokens.get(at + 2).map(|t| &t.kind) == Some(&TokenKind::Op(Op::Dot));
                let name = if is_self { at + 3 } else { at + 1 };
                add(tokens.get(name));
                params(tokens, name + 1, &mut add);
            }
            TokenKind::Keyword(
                Keyword::Class | Keyword::Struct | Keyword::Enum | Keyword::Module | Keyword::Mixin,
            ) => {
                add(next);
                params(tokens, at + 2, &mut add);
            }
            TokenKind::Name(word) => {
                let word_before = |words: &[&str]| words.contains(&word.as_str());
                let declares = match next.map(|next| &next.kind) {
                    Some(TokenKind::Const(_)) => {
                        word_before(&["error", "actor", "config", "shared"])
                    }
                    Some(TokenKind::Name(_)) => word_before(&["let", "matcher", "decorator"]),
                    _ => false,
                };
                if declares {
                    add(next);
                    params(tokens, at + 2, &mut add);
                }
                // `title : String`
                if next.is_some_and(|t| t.kind == TokenKind::Op(Op::Colon) && t.space_before) {
                    add(Some(token));
                }
            }
            TokenKind::Const(_)
                if is_line
                    && next.is_some_and(|t| {
                        matches!(t.kind, TokenKind::Op(Op::Assign | Op::Colon))
                    }) =>
            {
                add(Some(token));
            }
            _ => {}
        }
    }
    made
}

/// The names in the parentheses that open at this token.
fn params(tokens: &[Token], at: usize, add: &mut dyn FnMut(Option<&Token>)) {
    if tokens.get(at).map(|t| &t.kind) != Some(&TokenKind::Op(Op::LParen)) {
        return;
    }
    let mut open = 0_usize;
    for (i, token) in tokens.iter().enumerate().skip(at) {
        match &token.kind {
            TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
            TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => open -= 1,
            TokenKind::Name(_) | TokenKind::Const(_) if open == 1 => {
                let before = tokens[..i].iter().rev();
                let before = before
                    .map(|t| &t.kind)
                    .find(|kind| **kind != TokenKind::Newline);
                if matches!(
                    before,
                    Some(TokenKind::Op(Op::LParen | Op::Comma | Op::Star | Op::Amp))
                ) {
                    add(Some(token));
                }
            }
            _ => {}
        }
        if open == 0 {
            return;
        }
    }
}

impl Parser<'_> {
    pub(super) fn names(&self) -> Option<&Names> {
        match self.macros.known {
            Macros::Known(known) => Some(&known.names),
            _ => None,
        }
    }

    /// The modules and types around.
    pub(super) fn body_path(&self) -> Vec<String> {
        let path = self.modules.iter().chain(&self.macros.types);
        path.cloned().collect()
    }

    /// Which macro wrote the name that starts here. `None` for what the macro declares itself: it
    /// is where the call is.
    pub(super) fn origin(&self, at: usize, name: &str) -> Option<Origin> {
        let origin = *self.macros.origins.as_ref()?.get(&at)?;
        let name = name.strip_suffix('!').unwrap_or(name);
        let is_made = self.macros.made.contains(&(origin.call, name.to_string()));
        (!is_made).then_some(origin)
    }

    /// The meaning of a name with a small letter from the place where its `quote` is written.
    pub(super) fn meaning_at_home(&self, name: &str, at: usize) -> Option<Meaning> {
        let Macros::Known(known) = self.macros.known else {
            return None;
        };
        let origin = self.origin(at, name)?;
        let home = known.names.homes.get(origin.id)?;
        known
            .names
            .at_home(origin.id, name, known.types.get(&home.path))
    }

    /// The meaning of a name with a small letter: only macros are here, everything else is `None`.
    /// `at` is where the name starts.
    pub(super) fn macro_named(&self, name: &str, at: usize) -> Option<Meaning> {
        let is_macro = |found: &Meaning| matches!(found, Meaning::Macro(_) | Meaning::Several(_));
        if let Some(found) = self.meaning_at_home(name, at) {
            return Some(found).filter(is_macro);
        }
        if let Some(id) = self.visible_macro(name) {
            return Some(Meaning::Macro(id));
        }
        self.used_macro(name, at).filter(is_macro)
    }

    /// The macro from `use` if nothing else here is called so.
    fn used_macro(&self, name: &str, at: usize) -> Option<Meaning> {
        let names = self.names()?;
        let found = names.from_use(self.macros.file, name)?;
        // `context = 5` makes a variable.
        let next = self.tokens.partition_point(|token| token.span.start <= at);
        let next = self.tokens.get(next).map(|token| &token.kind);
        if matches!(next, Some(TokenKind::Op(op)) if is_assign(*op)) {
            return None;
        }
        if self.locals.iter().any(|known| known == name) || self.is_field(name) || self.is_let(name)
        {
            return None;
        }
        let path = self.body_path();
        let place = self.here(&path);
        if self.class_fields.is_some() && names.has_member(place, name, true) == Some(true) {
            return None;
        }
        // A method of an `extend` or of a group.
        if self.class_fields.is_some() && self.own_words.contains(&name) {
            return None;
        }
        match names.around(place, name, true) {
            Some(_) => None,
            None => Some(found),
        }
    }

    /// Whether this word of tests is a macro here, or can be one if it is not known yet.
    pub(super) fn is_macro_word(&self, word: &str) -> bool {
        // `let x = 1` cannot be a call.
        if !WORDS_FOR_MACROS.contains(&word) || word == "let" && self.at_let() {
            return false;
        }
        match self.macros.known {
            Macros::None => false,
            Macros::Any(names) => names.contains(word),
            Macros::Known(_) => self.macro_named(word, self.start()).is_some(),
        }
    }

    /// The error about a word of tests that is not in its place: a macro can have this name.
    pub(super) fn with_macros(&self, message: String, name: &str) -> String {
        let found = self
            .names()
            .and_then(|names| names.advice(self.macros.spin, name));
        message + &found.unwrap_or_default()
    }

    // Full names

    /// The function that a name from a `quote` means, as the full name of a call. The name is
    /// already read.
    pub(super) fn full_function(&mut self, name: &str, span: Span) -> Option<Expr> {
        if matches!(self.peek(), Some(TokenKind::Op(op)) if is_assign(*op)) {
            return None;
        }
        let path = match self.meaning_at_home(name, span.start)? {
            Meaning::Function(path) => {
                if self.sees_function(name, &path) {
                    return None;
                }
                if !path.is_empty() {
                    let text = format!("::{}.{name}", path.join("::"));
                    self.macros.full.push((span, text));
                }
                [vec![ANYWHERE.to_string()], path].concat()
            }
            Meaning::Kernel => {
                if !self.hides(name) {
                    return None;
                }
                self.macros.full.push((span, format!("Kernel.{name}")));
                vec!["Kernel".to_string()]
            }
            _ => return None,
        };
        let mut path = path.into_iter();
        let mut scope = Expr {
            kind: ExprKind::Const(path.next()?),
            span,
        };
        for name in path {
            let kind = ExprKind::Path {
                scope: Box::new(scope),
                name,
            };
            scope = Expr { kind, span };
        }
        Some(scope)
    }

    pub(super) fn here<'a>(&self, path: &'a [String]) -> Place<'a> {
        Place {
            path,
            spin: self.macros.spin,
            file: self.macros.file,
        }
    }

    /// Whether the bare name means the same function here.
    fn sees_function(&self, written: &str, path: &[String]) -> bool {
        let name = written.strip_suffix('!').unwrap_or(written);
        let Some(names) = self.names() else {
            return true;
        };
        let own = self.body_path();
        if self.may_be_own(name, names, &own) {
            return false;
        }
        let found = names.around(self.here(&own), name, false);
        found == Some(Meaning::Function(path.to_vec()))
    }

    /// Whether something here is called like a built-in function.
    fn hides(&self, written: &str) -> bool {
        let name = written.strip_suffix('!').unwrap_or(written);
        let Some(names) = self.names() else {
            return false;
        };
        let own = self.body_path();
        self.may_be_own(name, names, &own) || names.around(self.here(&own), name, false).is_some()
    }

    /// Whether the name can be a variable or a member of the type around.
    fn may_be_own(&self, name: &str, names: &Names, path: &[String]) -> bool {
        self.locals.iter().any(|known| known == name)
            || self.is_let(name)
            || self.class_fields.is_some()
                && (self.is_field(name)
                    || self.macros.types.is_empty()
                    || names.has_member(self.here(path), name, false) != Some(false))
    }

    /// The path with a root if its first name comes from a `quote` and means something else here.
    /// `start` is where it starts.
    pub(super) fn rooted(&mut self, start: usize, path: Vec<String>) -> Vec<String> {
        let is_from_top = path[0].is_empty();
        let Some(first) = path.get(usize::from(is_from_top)) else {
            return path;
        };
        // The names of the path stand after `::`.
        let at = if is_from_top {
            let next = self.tokens.iter().find(|token| {
                token.span.start > start && matches!(token.kind, TokenKind::Const(_))
            });
            next.map_or(start, |token| token.span.start)
        } else {
            start
        };
        let Some(origin) = self.origin(at, first) else {
            return path;
        };
        let Some(names) = self.names() else {
            return path;
        };
        let home = names.home(origin.id);
        let own = self.body_path();
        let look = |place: Place| {
            if is_from_top {
                names.path(place, &path[..2])
            } else {
                names.constant(place, first)
            }
        };
        let found = look(home);
        if found == look(self.here(&own)) {
            return path;
        }
        let rest = &path[usize::from(is_from_top) + 1..];
        let span = Span {
            start: at,
            end: at + first.len(),
        };
        let (root, found) = match found {
            Found::Here(found) => (ANYWHERE, found),
            Found::Language => (LANGUAGE, vec![first.clone()]),
            _ => return path,
        };
        if !is_from_top {
            self.macros
                .full
                .push((span, format!("::{}", found.join("::"))));
        }
        [&[root.to_string()], &found[..], rest].concat()
    }

    /// The expression for a name with a capital letter that `rooted` has changed.
    pub(super) fn rooted_const(&mut self, start: usize, name: String) -> ExprKind {
        let path = self.rooted(start, vec![name]);
        path_expr(path, self.span()).kind
    }

    /// `::Http` from a `quote`, the name is the current token.
    pub(super) fn rooted_top(&mut self, start: usize, name: String) -> Option<Expr> {
        self.note_outside(&name, self.span());
        let path = self.rooted(start, vec![String::new(), name]);
        if path[0].is_empty() {
            return None;
        }
        let span = Span {
            start,
            end: self.span().end,
        };
        self.pos += 1;
        Some(path_expr(path, span))
    }

    /// Where to look for the decorator `path.name`, and whether a `quote` of its own package wrote
    /// it. A name from a `quote` is looked up next to the `quote` first. `start` is where the path
    /// starts.
    pub(super) fn decorator_path(
        &mut self,
        start: usize,
        path: Vec<String>,
        name: &str,
        span: Span,
    ) -> Parsed<(Vec<String>, bool)> {
        let is_bare = path.is_empty();
        let (at, first) = match path.iter().position(|name| !name.is_empty()) {
            // `::` stands before the name.
            Some(skipped) => (start + 2 * skipped, &path[skipped]),
            None => (span.start, &name.to_string()),
        };
        let Some(origin) = self.origin(at, first) else {
            return Ok((path, false));
        };
        let Some(names) = self.names() else {
            return Ok((path, false));
        };
        let home = names.home(origin.id);
        let module = if is_bare {
            let mut found = names.decorator(home, name);
            if found.len() > 1 {
                return fail(span, several_decorators(name, &found));
            }
            found.pop()
        } else {
            match names.path(home, &path) {
                Found::Here(module) => Some(module),
                _ => None,
            }
        };
        let Some(module) = module else {
            let path = if is_bare {
                path
            } else {
                self.rooted(start, path)
            };
            return Ok((path, false));
        };
        let spin = module.first().and_then(|first| names.spins.get(first));
        let is_own = spin.copied() == home.spin;
        if is_bare {
            let own = self.body_path();
            let is_same = names.decorator(self.here(&own), name) == [module.clone()];
            if !is_same && !module.is_empty() {
                let text = format!("::{}.{name}", module.join("::"));
                self.macros.full.push((span, text));
            }
        } else {
            // The full name for a person.
            self.rooted(start, path);
        }
        Ok(([vec![ANYWHERE.to_string()], module].concat(), is_own))
    }

    // Calls by the full name

    /// The macro that `receiver.name` calls. We are at the name.
    pub(super) fn macro_of(
        &self,
        receiver: &Expr,
        name: &str,
        span: Span,
    ) -> Parsed<Option<usize>> {
        let (Some(names), Some(path)) = (self.names(), path_of(receiver)) else {
            return Ok(None);
        };
        let own = self.body_path();
        let module = match names.path(self.here(&own), &path) {
            Found::Here(module) => module,
            Found::Hidden(spin) => {
                let module = path.iter().find(|name| !is_root(name)).cloned();
                let module: Vec<String> =
                    module.into_iter().chain(path_after_first(&path)).collect();
                let has = names.bodies.get(&module);
                if !has.is_some_and(|body| body.macros.contains_key(name)) {
                    return Ok(None);
                }
                return fail(receiver.span, self.no_spin(names, spin, &module[0]));
            }
            _ => return Ok(None),
        };
        let Some(body) = names.bodies.get(&module).filter(|_| !module.is_empty()) else {
            return Ok(None);
        };
        if let Some(id) = body.macros.get(name) {
            let writer = match self.origin(span.start, name) {
                Some(origin) => names.homes[origin.id].spin,
                None => self.macros.spin,
            };
            if names.is_closed(*id, self.macros.spin) && names.is_closed(*id, writer) {
                let only = names.package_of(*id).map_or_else(
                    || "only the code of the project can use it".to_string(),
                    |spin| format!("only the code of spin `{spin}` can use it"),
                );
                let message = format!("macro `{}.{name}` is `internal`, {only}", module.join("::"));
                return fail(span, message);
            }
            return Ok(Some(*id));
        }
        let plain = name.strip_suffix('!').unwrap_or(name);
        if !body.functions.contains_key(plain)
            && let Macros::Known(known) = self.macros.known
        {
            let mut mixins = known.types.iter();
            let mixin = mixins.find(|(path, macros)| {
                path.starts_with(&module) && macros.contains_key(name) && !path.is_empty()
            });
            if let Some((path, _)) = mixin {
                let mixin = path.join("::");
                let message = format!(
                    "macro `{name}` is from a mixin, it has no full name: a type with \
                     `include {mixin}` calls it `{name}`"
                );
                return fail(span, message);
            }
        }
        // The code of the block may be written for the macro, its errors would only confuse.
        let has_block = self.has_do_block();
        if body.is_module
            && has_block
            && !body.macros.is_empty()
            && !body.has_calls
            && !body.functions.contains_key(plain)
        {
            let known = body.macros.iter();
            let known = known.filter(|(_, id)| !names.is_closed(**id, self.macros.spin));
            let known = known.map(|(name, _)| name.clone());
            let known = known.chain(body.functions.keys().cloned());
            let full = module.join("::");
            let advice = similar(name, known)
                .map(|known| format!(", maybe you meant `{full}.{known}`"))
                .unwrap_or_default();
            let message = format!("module `{full}` has no macro and no function `{name}`{advice}");
            return fail(span, message);
        }
        Ok(None)
    }

    /// Whether the statement from here on has `do`.
    fn has_do_block(&self) -> bool {
        let mut is_after_comma = false;
        for token in &self.tokens[self.pos..] {
            match token.kind {
                TokenKind::Keyword(Keyword::Do) => return true,
                TokenKind::Newline if !is_after_comma => return false,
                _ => is_after_comma = token.kind == TokenKind::Op(Op::Comma),
            }
        }
        false
    }

    /// The error about a module of a spin that is not in the `Spinfile` of this code.
    fn no_spin(&self, names: &Names, spin: usize, module: &str) -> String {
        let name = &names.spin_names[spin];
        let place = self.macros.spin.map_or("`Spinfile`".to_string(), |own| {
            format!("the `Spinfile` of `{}`", names.spin_names[own])
        });
        format!(
            "there is no `{module}` here: to use the spin `{name}`, add `spin \"{name}\"` to {place}"
        )
    }

    /// Whether a line starts here that calls a macro by its full name: `Web.route "/hi"`.
    pub(super) fn at_full_macro_line(&self) -> bool {
        let kind = |at: usize| self.tokens.get(at).map(|t| &t.kind);
        let mut path = Vec::new();
        let mut at = self.pos;
        if kind(at) == Some(&TokenKind::Op(Op::ColonColon)) {
            path.push(String::new());
            at += 1;
        }
        loop {
            let Some(TokenKind::Const(name)) = kind(at) else {
                return false;
            };
            path.push(name.clone());
            at += 1;
            if kind(at) != Some(&TokenKind::Op(Op::ColonColon)) {
                break;
            }
            at += 1;
        }
        if kind(at) != Some(&TokenKind::Op(Op::Dot)) {
            return false;
        }
        let (name, is_tag) = match kind(at + 1) {
            Some(TokenKind::Name(name)) => (name, false),
            Some(TokenKind::Str { tag: Some(tag), .. }) => (tag, true),
            _ => return false,
        };
        if !is_tag && !self.is_call_shaped(at + 1) {
            return false;
        }
        match self.macros.known {
            Macros::None => false,
            Macros::Any(names) => {
                names.contains(name) || WORDS_FOR_MACROS.contains(&&**name) || self.is_loose()
            }
            Macros::Known(_) => {
                self.is_loose() || {
                    let receiver = path_expr(self.home_path(path), self.span());
                    let span = self.tokens[at + 1].span;
                    // The error will come from the call itself.
                    !matches!(self.macro_of(&receiver, name, span), Ok(None))
                }
            }
        }
    }

    /// `rooted` for a look ahead.
    fn home_path(&self, path: Vec<String>) -> Vec<String> {
        let Some(origin) = self.origin(self.start(), &path[0]) else {
            return path;
        };
        let Some(names) = self.names().filter(|_| !path[0].is_empty()) else {
            return path;
        };
        match names.path(names.home(origin.id), &path) {
            Found::Here(found) => [vec![ANYWHERE.to_string()], found].concat(),
            _ => path,
        }
    }
}

fn path_after_first(path: &[String]) -> Vec<String> {
    let names = path.iter().filter(|name| !is_root(name)).skip(1);
    names.cloned().collect()
}

/// The names of `Shop::Item`. `None` for another expression.
pub(super) fn path_of(expr: &Expr) -> Option<Vec<String>> {
    match &expr.kind {
        ExprKind::Const(name) => Some(vec![name.clone()]),
        ExprKind::Path { scope, name } => {
            let mut path = path_of(scope)?;
            path.push(name.clone());
            Some(path)
        }
        _ => None,
    }
}

/// `Shop::Item`
fn path_expr(path: Vec<String>, span: Span) -> Expr {
    let mut names = path.into_iter();
    let first = names.next().expect("a path has at least one name");
    let first = Expr {
        kind: ExprKind::Const(first),
        span,
    };
    names.fold(first, |scope, name| Expr {
        kind: ExprKind::Path {
            scope: Box::new(scope),
            name,
        },
        span,
    })
}
