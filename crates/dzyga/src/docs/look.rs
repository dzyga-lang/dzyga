//! What the name in some place of the code means: for go to definition and for hover.

use std::collections::{BTreeMap, HashMap, HashSet};

use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::docs::{CommentPart, DeclaredKind};
use dzyga_syntax::{Keyword, Op, Sources, Span, StrPart, Token, TokenKind, Tree, lex_at};

use super::show::{flat, text_of};
use super::{Docs, Entry, names_near};
use crate::lsp::locals::{Around, around, variable};

/// Types of the expressions in the files as they are written.
#[derive(Debug, Default)]
pub struct Types {
    /// By the start and the end. `None` if the same code has different types: a mixin is checked
    /// for every type that has it.
    all: BTreeMap<(usize, usize), Option<String>>,
    /// Starts of the expressions that end here.
    ends: HashMap<usize, Vec<usize>>,
}

impl Types {
    pub fn new(sources: &Sources, seen: Vec<(Span, String)>) -> Self {
        let mut types = Self::default();
        for (span, ty) in seen {
            // The code of a macro is not written anywhere.
            let (Span { start, end }, None) = sources.place(span) else {
                continue;
            };
            let known = types.all.entry((start, end)).or_insert_with(|| {
                types.ends.entry(end).or_default().push(start);
                Some(ty.clone())
            });
            if known.as_ref().is_some_and(|known| *known != ty) {
                *known = None;
            }
        }
        types
    }

    fn of(&self, span: Span) -> Option<&str> {
        self.all.get(&(span.start, span.end))?.as_deref()
    }

    /// The shortest expression that starts here and ends not before `end`.
    fn from(&self, start: usize, end: usize) -> Option<&str> {
        let mut all = self.all.range((start, end)..(start + 1, 0));
        all.next()?.1.as_deref()
    }

    /// The longest expression that ends here: where it starts and its type.
    fn before(&self, end: usize) -> Option<(usize, &str)> {
        let start = *self.ends.get(&end)?.iter().min()?;
        Some((start, self.of(Span { start, end })?))
    }
}

/// What is known about a name in the code.
#[derive(Debug, PartialEq)]
pub struct Found {
    /// The name itself.
    pub word: Span,
    /// Where it is declared.
    pub places: Vec<Span>,
    /// Markdown for a person.
    pub text: Option<String>,
}

/// The program after the check.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    pub sources: &'a Sources,
    pub trees: &'a [Tree],
    pub types: &'a Types,
}

/// The name in this place and the tokens around it, without comments and line breaks.
struct Word {
    tokens: Vec<Token>,
    /// The number of the name.
    at: usize,
}

impl Word {
    /// `at` can also be right after the name.
    fn find(tokens: Vec<Token>, at: usize) -> Option<Self> {
        let is_code =
            |token: &Token| !matches!(token.kind, TokenKind::Newline | TokenKind::Comment(_));
        let mut tokens: Vec<Token> = tokens.into_iter().filter(is_code).collect();
        let touches = |token: &Token| (token.span.start..=token.span.end).contains(&at);
        let is_name =
            |token: &Token| matches!(token.kind, TokenKind::Name(_) | TokenKind::Const(_));
        if let Some(at) = tokens
            .iter()
            .position(|token| touches(token) && is_name(token))
        {
            return Some(Self { tokens, at });
        }
        let string = tokens
            .iter()
            .position(|token| touches(token) && matches!(token.kind, TokenKind::Str { .. }))?;
        let TokenKind::Str { parts, .. } = tokens.swap_remove(string).kind else {
            return None;
        };
        parts.into_iter().find_map(|part| match part {
            StrPart::Code(tokens) => Self::find(tokens, at),
            StrPart::Text(_) => None,
        })
    }

    fn token(&self, back: usize) -> Option<&Token> {
        self.tokens.get(self.at.checked_sub(back)?)
    }

    fn is_op(&self, back: usize, op: Op) -> bool {
        self.token(back)
            .is_some_and(|token| token.kind == TokenKind::Op(op))
    }

    fn after(&self) -> Option<&Token> {
        self.tokens.get(self.at + 1)
    }

    fn is_after_dot(&self) -> bool {
        self.is_op(1, Op::Dot) || self.is_op(1, Op::SafeDot)
    }

    /// The module before the name of a decorator: `Web` in `@Web.get`, an empty one in `@get`.
    /// `None` if it is not a decorator.
    fn decorator_module(&self) -> Option<String> {
        if self.is_op(1, Op::At) {
            return Some(String::new());
        }
        if !self.is_op(1, Op::Dot) {
            return None;
        }
        let (path, start) = self.path(2)?;
        let is_at = |token: &Token| token.kind == TokenKind::Op(Op::At) && token.span.end == start;
        self.tokens.iter().any(is_at).then_some(path)
    }

    /// `Shop::Cart` up to the token that is `back` tokens before the name, and where it starts.
    fn path(&self, back: usize) -> Option<(String, usize)> {
        let last = self.at.checked_sub(back)?;
        let mut names = Vec::new();
        let mut at = last;
        loop {
            let token = &self.tokens[at];
            let TokenKind::Const(name) = &token.kind else {
                return None;
            };
            names.push(name.as_str());
            let scope = at.checked_sub(1).map(|at| &self.tokens[at]);
            let scope = scope.filter(|scope| scope.kind == TokenKind::Op(Op::ColonColon));
            let Some(scope) = scope else {
                names.reverse();
                return Some((names.join("::"), token.span.start));
            };
            let outer = at.checked_sub(2).map(|at| &self.tokens[at]);
            let is_outer = |outer: &&Token| {
                matches!(outer.kind, TokenKind::Const(_)) && outer.span.end == scope.span.start
            };
            if outer.filter(is_outer).is_none() {
                // `::Http`
                names.push("");
                names.reverse();
                return Some((names.join("::"), scope.span.start));
            }
            at -= 2;
        }
    }
}

/// Where a name after a dot is looked up.
struct Owner {
    ty: String,
    /// It is the type itself: `User.new`.
    on_class: bool,
    /// Where the code before the dot starts.
    start: usize,
}

/// `Shop::Cart` from `Shop::Cart(Int)?`. `None` for a tuple and a lambda.
fn base(ty: &str) -> Option<&str> {
    let end = ty.find(['(', '?']).unwrap_or(ty.len());
    let is_function = ty.contains(" -> ") && !ty.starts_with(|c: char| c.is_uppercase());
    (end > 0 && !is_function).then_some(&ty[..end])
}

impl<'a> Docs<'a> {
    /// The name in this place of a file. `None` if there is no name, or nothing is known about it.
    pub fn look(&self, seen: Seen, at: usize) -> Option<Found> {
        let file = seen.sources.file(at);
        let word = Word::find(lex_at(&file.text, file.start).tokens, at)?;
        let token = word.token(0)?;
        let (name, span) = match &token.kind {
            TokenKind::Name(name) | TokenKind::Const(name) => (name.as_str(), token.span),
            _ => return None,
        };
        let found = |entries: Vec<&Entry>, ty: Option<&str>| {
            let first = *entries.first()?;
            Some(Found {
                word: span,
                places: entries.iter().map(|entry| self.name_place(entry)).collect(),
                text: Some(self.hover(first, ty)),
            })
        };
        let only_type = |ty: Option<&str>| {
            Some(Found {
                word: span,
                places: Vec::new(),
                text: Some(code(&format!("{name} : {}", ty?))),
            })
        };

        // In `struct OrderId(Int)` the place of the field has the name of its type.
        let is_named = |entry: &&Entry| !matches!(entry.declared.kind, DeclaredKind::Field(field) if field.is_unnamed());
        let declared = self.entries.iter().filter(|entry| !entry.from_macro);
        let declared = declared.filter(is_named);
        let mut declared = declared.filter(|entry| self.name_place(entry).start == span.start);
        if let Some(entry) = declared.next() {
            let entries = if entry.is_module() {
                self.parts(&entry.declared.name)
            } else {
                vec![entry]
            };
            return found(entries, seen.types.of(span));
        }

        let place = in_tree(seen, span.start);
        let around = place.map_or_else(Around::default, |(tree, at)| around(tree, at));
        if matches!(token.kind, TokenKind::Const(_)) {
            let (path, start) = word.path(0)?;
            let whole = Span { start, ..span };
            return found(self.constant(&path, &around.path), seen.types.of(whole));
        }
        if let Some(module) = word.decorator_module() {
            return found(
                self.decorators(&module, name, &around.path, file.start),
                None,
            );
        }
        if word.is_after_dot() {
            let owner = self.owner(&word, seen, &around)?;
            let ty = result(seen, owner.start, span.end);
            let entries = self.after_dot(&owner, &word, name);
            return found(entries, ty).or_else(|| only_type(ty));
        }
        if let Some((tree, at)) = place
            && let Some(variable) = variable(tree, at)
        {
            let (place, None) = seen.sources.place(variable.span) else {
                return None;
            };
            let ty = seen.types.of(span).or_else(|| seen.types.of(place));
            let written = variable.ty.map(|ty| self.code(ty.span));
            let ty = ty.map(String::from).or(written);
            return Some(Found {
                word: span,
                places: vec![place],
                text: ty.map(|ty| code(&format!("{name} : {ty}"))),
            });
        }
        // `name:` before an argument.
        let is_label = word
            .after()
            .is_some_and(|next| next.kind == TokenKind::Op(Op::Colon) && !next.space_before);
        if is_label {
            return None;
        }
        let ty = seen.types.from(span.start, span.end);
        let mut entries = self.bare(name, &around);
        if entries.is_empty() {
            entries = self.used_macros(name, file.start);
        }
        found(entries, ty)
            // `puts` gives nothing useful.
            .or_else(|| only_type(ty.filter(|ty| *ty != "Nil")))
    }

    /// Where the name is written in the declaration. For the code of a macro it is the call.
    fn name_place(&self, entry: &Entry) -> Span {
        let declared = &entry.declared;
        let own = entry.own_name();
        let at_start = |span: Span| {
            let text = self.sources.text(span);
            // `lazy total : Int`
            let shift = if text.starts_with(own) {
                0
            } else {
                text.find(own).unwrap_or(0)
            };
            let start = span.start + shift;
            Span {
                start,
                end: (start + own.len()).min(span.end),
            }
        };
        let span = match declared.kind {
            DeclaredKind::Function(def) => def.name_span,
            DeclaredKind::Method(method) => method.def.name_span,
            DeclaredKind::Class(class) => class.name_span,
            DeclaredKind::Enum(one) => one.name_span,
            DeclaredKind::Module(module) => module.name_span,
            DeclaredKind::Decorator(one) => one.name_span,
            DeclaredKind::Macro(one) => one.name_span,
            DeclaredKind::Field(field) if field.is_unnamed() => field.span,
            DeclaredKind::Field(field) => at_start(field.span),
            DeclaredKind::Variant(variant) => at_start(variant.span),
            DeclaredKind::TypeName(one) => one.name_span,
            DeclaredKind::Const(expr) => match &expr.kind {
                ExprKind::Assign { target, .. } => target.span,
                ExprKind::Table(table) => table.name_span,
                _ => expr.span,
            },
        };
        self.sources.place(span).0
    }

    /// All parts of a module.
    fn parts(&self, name: &str) -> Vec<&Entry<'a>> {
        self.named(name).filter(|entry| entry.is_module()).collect()
    }

    /// A type, a module or a constant with this name as the code inside `near` sees it.
    fn constant(&self, name: &str, near: &str) -> Vec<&Entry<'a>> {
        let is_constant = |entry: &&Entry| {
            entry.is_type()
                || matches!(
                    entry.declared.kind,
                    DeclaredKind::Const(_) | DeclaredKind::TypeName(_)
                )
        };
        for full in names_near(name, near) {
            let own: Vec<&Entry> = self.named(&full).filter(is_constant).collect();
            if !own.is_empty() {
                return own;
            }
            // Constants of the parent.
            let Some(outer) = full.strip_suffix(name).and_then(|at| at.strip_suffix("::")) else {
                continue;
            };
            let mut seen = HashSet::new();
            let mut above = self.above(outer);
            while let Some(ty) = above.pop() {
                if !seen.insert(ty.clone()) {
                    continue;
                }
                let full = format!("{ty}::{name}");
                let own: Vec<&Entry> = self.named(&full).filter(is_constant).collect();
                if !own.is_empty() {
                    return own;
                }
                above.extend(self.above(&ty));
            }
        }
        Vec::new()
    }

    /// What stands before the dot.
    fn owner(&self, word: &Word, seen: Seen, around: &Around) -> Option<Owner> {
        let before = word.token(2)?;
        let end = before.span.end;
        if before.kind == TokenKind::Keyword(Keyword::SelfKw) && around.in_class {
            return Some(Owner {
                ty: around.path.clone(),
                on_class: around.on_class,
                start: before.span.start,
            });
        }
        let of_value = |end: usize| {
            let (start, ty) = seen.types.before(end)?;
            let ty = base(ty)?.to_string();
            let on_class = false;
            Some(Owner {
                ty,
                on_class,
                start,
            })
        };
        if let Some(owner) = of_value(end) {
            return Some(owner);
        }
        // `Stack(Int).new`, and in `(a + b).abs` the value ends before the parenthesis.
        let mut back = 2;
        if before.kind == TokenKind::Op(Op::RParen) {
            if let Some(inner) = word.token(3)
                && let Some(owner) = of_value(inner.span.end)
            {
                return Some(owner);
            }
            let mut depth = 0usize;
            loop {
                if word.is_op(back, Op::RParen) {
                    depth += 1;
                } else if word.is_op(back, Op::LParen) {
                    depth -= 1;
                }
                back += 1;
                if depth == 0 {
                    break;
                }
                word.token(back)?;
            }
        }
        let (path, start) = word.path(back)?;
        let types = self.constant(&path, &around.path);
        let mut names = types.into_iter().map(|entry| &entry.declared.name);
        Some(Owner {
            ty: names.find_map(|name| self.real_type(name))?,
            on_class: true,
            start,
        })
    }

    fn after_dot(&self, owner: &Owner, word: &Word, name: &str) -> Vec<&Entry<'a>> {
        let is_write = word
            .after()
            .is_some_and(|next| next.kind == TokenKind::Op(Op::Assign));
        if is_write {
            let setter = self.members(&owner.ty, &format!("{name}="), owner.on_class);
            if !setter.is_empty() {
                return setter;
            }
        }
        let found = self.members(&owner.ty, name, owner.on_class);
        if found.is_empty() && owner.on_class && matches!(name, "new" | "spawn" | "at") {
            return self.named(&owner.ty).collect();
        }
        // Outside the class a method with the name of a field hides it.
        let methods = found.iter().copied().filter(|entry| !is_field(entry));
        let methods: Vec<&Entry> = methods.collect();
        if methods.is_empty() { found } else { methods }
    }

    /// Members of the type, or of the closest parent or mixin that has them.
    fn members(&self, ty: &str, name: &str, on_class: bool) -> Vec<&Entry<'a>> {
        self.own_members(ty, name, on_class, false, &mut HashSet::new())
    }

    fn own_members(
        &self,
        ty: &str,
        name: &str,
        on_class: bool,
        is_inherited: bool,
        seen: &mut HashSet<String>,
    ) -> Vec<&Entry<'a>> {
        if !seen.insert(ty.to_string()) {
            return Vec::new();
        }
        let full = format!("{ty}.{name}");
        let own = self.named(&full).filter(|entry| {
            let is_class_side = match entry.declared.kind {
                DeclaredKind::Method(method) => method.on_class,
                DeclaredKind::Field(_) => false,
                _ => true,
            };
            // `private` belongs to the parent itself.
            is_class_side == on_class && !(is_inherited && entry.declared.kind.is_private())
        });
        let own: Vec<&Entry> = own.collect();
        if !own.is_empty() {
            return own;
        }
        let above = self.above(ty).into_iter();
        let mut found = above.map(|ty| self.own_members(&ty, name, on_class, true, seen));
        found.find(|found| !found.is_empty()).unwrap_or_default()
    }

    /// A name without a dot that is not a variable.
    fn bare(&self, name: &str, around: &Around) -> Vec<&Entry<'a>> {
        if around.in_class {
            let found = self.members(&around.path, name, around.on_class);
            // Inside the class it is the field itself.
            let fields = found.iter().copied().filter(|entry| is_field(entry));
            let fields: Vec<&Entry> = fields.collect();
            if !fields.is_empty() {
                return fields;
            }
            if !found.is_empty() {
                return found;
            }
            if name == "new" && around.on_class {
                return self.named(&around.path).collect();
            }
        }
        let is_callable = |entry: &&Entry| {
            matches!(
                entry.declared.kind,
                DeclaredKind::Function(_) | DeclaredKind::Macro(_)
            )
        };
        self.in_modules(name, &around.path, is_callable)
    }

    /// The decorator from this module or, if there is none, the one that a bare name means.
    fn decorators(&self, module: &str, name: &str, near: &str, file: usize) -> Vec<&Entry<'a>> {
        if !module.is_empty() {
            let modules = self.constant(module, near).into_iter();
            let mut modules = modules.filter(|entry| entry.is_module());
            let Some(module) = modules.next() else {
                return Vec::new();
            };
            let full = format!("{}.{name}", module.declared.name);
            return self.named(&full).filter(is_decorator).collect();
        }
        let own = self.in_modules(name, near, is_decorator);
        if own.is_empty() {
            self.used(name, file).filter(is_decorator).collect()
        } else {
            own
        }
    }

    /// The macros with this name from `use` in this file.
    fn used_macros(&self, name: &str, file: usize) -> Vec<&Entry<'a>> {
        self.used(name, file)
            .filter(|entry| matches!(entry.declared.kind, DeclaredKind::Macro(_)))
            .collect()
    }

    /// Everything with this name in the modules from `use` in this file.
    fn used(&self, name: &str, file: usize) -> impl Iterator<Item = &Entry<'a>> {
        let uses = self.uses.get(&file).into_iter().flatten();
        uses.flat_map(move |module| {
            let full = format!("{}.{name}", module.trim_start_matches("::"));
            let numbers = self.index.get(&full).into_iter().flatten();
            numbers.map(|number| &self.entries[*number])
        })
    }

    /// What `is_right` takes in the closest module around or in a file.
    fn in_modules(
        &self,
        name: &str,
        near: &str,
        is_right: impl Fn(&&Entry<'a>) -> bool,
    ) -> Vec<&Entry<'a>> {
        let own = |name: &str| {
            let mut names = names_near(name, near).map(|full| match full.rsplit_once("::") {
                Some((outer, name)) => format!("{outer}.{name}"),
                None => full,
            });
            names.find_map(|full| {
                let found: Vec<&Entry> = self.named(&full).filter(&is_right).collect();
                (!found.is_empty()).then_some(found)
            })
        };
        own(name).unwrap_or_default()
    }

    /// `ty` is the type of the value in the code.
    fn hover(&self, entry: &Entry<'a>, ty: Option<&str>) -> String {
        let mut title = if entry.is_type() {
            self.title(entry)
        } else {
            self.signature(entry, &entry.full_name())
        };
        if let DeclaredKind::Const(expr) = entry.declared.kind
            && matches!(expr.kind, ExprKind::Assign { ty: None, .. })
            && let Some(ty) = ty
        {
            title += &format!(" : {ty}");
        }
        let mut parts = vec![code(&title)];
        let raises = self.raises(entry);
        if !raises.is_empty() {
            let names: Vec<String> = raises.iter().map(|name| format!("`{name}`")).collect();
            parts.push(format!("Errors: {}", names.join(", ")));
        }
        if let Some(comment) = self.comment(entry) {
            parts.extend(text_of(&comment));
            for part in comment.parts() {
                if let CommentPart::Code(lines) = part {
                    parts.push(code(&flat(&lines)));
                }
            }
        }
        parts.join("\n\n")
    }
}

fn is_decorator(entry: &&Entry) -> bool {
    matches!(entry.declared.kind, DeclaredKind::Decorator(_))
}

fn is_field(entry: &Entry) -> bool {
    matches!(entry.declared.kind, DeclaredKind::Field(_))
}

/// The type of `a.b(c)`: `start` is where `a` starts, `end` is where `b` ends.
fn result<'t>(seen: Seen<'t>, mut start: usize, end: usize) -> Option<&'t str> {
    let file = seen.sources.file(start);
    loop {
        if let Some(ty) = seen.types.from(start, end) {
            return Some(ty);
        }
        // `(a + b).abs` starts with the parenthesis.
        let before = file.text[..start - file.start].trim_end();
        start = file.start + before.strip_suffix('(')?.len();
    }
}

/// The tree of the file with this place, and the place in the text of the tree. `None` if the file
/// was not parsed, and for arguments of a macro.
fn in_tree<'t>(seen: Seen<'t>, at: usize) -> Option<(&'t Tree, usize)> {
    let start = seen.sources.file(at).start;
    seen.trees.iter().find_map(|tree| {
        let file = seen.sources.file(tree.start);
        let Some(expansion) = &file.expansion else {
            return (file.start == start).then_some((tree, at));
        };
        if expansion.origin != start {
            return None;
        }
        let mut layers = expansion.layers.iter();
        let at = layers.try_fold(at - start, |at, layer| layer.new_place(at))?;
        Some((tree, file.start + at))
    })
}

fn code(text: &str) -> String {
    format!("```dzyga\n{text}\n```")
}
