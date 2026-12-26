//! Comments right above declarations: which one belongs to what and which lines in it are code.

use crate::ast::{
    Body, Class, Decorator, Def, Enum, Expr, ExprKind, Field, Macro, Mark, Method, Module,
    TypeName, Variant,
};
use crate::{Error, Sources, Span, TokenKind, Tree, is_hidden, lex_at};

/// Something that can have a description.
pub struct Declared<'a> {
    /// `Http.join`, `Bank::Account` or `join`.
    pub name: String,
    pub kind: DeclaredKind<'a>,
    /// Where the declaration starts, together with `@name` above it.
    pub start: usize,
    /// Where the declaration itself starts: `def`, `class` or a name.
    pub at: usize,
    /// The type or the module around, empty directly in a file.
    pub outer: String,
    /// Whether `internal` stands before it or before something around it.
    pub is_internal: bool,
    /// The number of the expression in the file that has it.
    pub top: usize,
}

#[derive(Clone, Copy)]
pub enum DeclaredKind<'a> {
    Function(&'a Def),
    Method(&'a Method),
    Class(&'a Class),
    Enum(&'a Enum),
    Module(&'a Module),
    Decorator(&'a Decorator),
    Field(&'a Field),
    Variant(&'a Variant),
    Macro(&'a Macro),
    TypeName(&'a TypeName),
    /// The assignment.
    Const(&'a Expr),
}

impl DeclaredKind<'_> {
    pub fn is_private(&self) -> bool {
        match self {
            Self::Method(method) => method.private.is_some(),
            Self::Field(field) => matches!(field.mark, Some((Mark::Private, _))),
            _ => false,
        }
    }
}

/// Everything the file declares, in the order of the text. What is declared in groups of tests is
/// not here.
pub fn declarations(tree: &Tree) -> Vec<Declared<'_>> {
    let mut finder = Finder {
        internals: &tree.internals,
        top: 0,
        found: Vec::new(),
    };
    for (top, expr) in tree.body.iter().enumerate() {
        finder.top = top;
        finder.expr(expr, "", false);
    }
    finder.found
}

struct Finder<'a> {
    internals: &'a [usize],
    top: usize,
    found: Vec<Declared<'a>>,
}

impl<'a> Finder<'a> {
    /// `outer` is the path of the type or the module around, `hidden` is whether it is `internal`.
    fn expr(&mut self, expr: &'a Expr, outer: &str, hidden: bool) {
        let at = expr.span.start;
        let (name, kind) = match &expr.kind {
            ExprKind::Def(def) => {
                let start = start_of(def, at);
                return self.add(
                    (outer, ".", &def.name),
                    DeclaredKind::Function(def),
                    (start, at),
                    hidden,
                );
            }
            ExprKind::Class(class) => (&class.name, DeclaredKind::Class(class)),
            ExprKind::Enum(one) => (&one.name, DeclaredKind::Enum(one)),
            ExprKind::Module(module) => (&module.name, DeclaredKind::Module(module)),
            // It adds to a type that is declared somewhere else.
            ExprKind::Extend(extend) => {
                let path = extend.ty.path.join("::");
                return self.members(&extend.class, &path, hidden);
            }
            ExprKind::Decorator(one) => {
                let kind = DeclaredKind::Decorator(one);
                return self.add((outer, ".", &one.name), kind, (at, at), hidden);
            }
            ExprKind::Macro(one) => {
                return self.add(
                    (outer, ".", &one.name),
                    DeclaredKind::Macro(one),
                    (at, at),
                    hidden,
                );
            }
            ExprKind::Assign { target, .. } => match &target.kind {
                ExprKind::Const(name) => (name, DeclaredKind::Const(expr)),
                _ => return,
            },
            ExprKind::Table(table) => (&table.name, DeclaredKind::Const(expr)),
            ExprKind::TypeName(one) => (&one.name, DeclaredKind::TypeName(one)),
            _ => return,
        };
        self.add((outer, "::", name), kind, (at, at), hidden);
        let last = self.found.last().expect("it was just added");
        let (path, hidden) = (last.name.clone(), last.is_internal);
        match kind {
            DeclaredKind::Module(module) => self.body(&module.body, &path, hidden),
            DeclaredKind::Class(class) => self.members(class, &path, hidden),
            DeclaredKind::Enum(one) => {
                for variant in &one.variants {
                    let at = variant.span.start;
                    let kind = DeclaredKind::Variant(variant);
                    self.add((&path, ".", &variant.name), kind, (at, at), hidden);
                }
            }
            _ => {}
        }
    }

    fn body(&mut self, body: &'a Body, outer: &str, hidden: bool) {
        for expr in body {
            self.expr(expr, outer, hidden);
        }
    }

    fn members(&mut self, class: &'a Class, path: &str, hidden: bool) {
        let first = self.found.len();
        for field in &class.fields {
            let at = field.span.start;
            let kind = DeclaredKind::Field(field);
            self.add((path, ".", &field.name), kind, (at, at), hidden);
        }
        for method in class.methods.iter().filter(|one| !is_hidden(&one.def.name)) {
            let at = method.span.start;
            let start = start_of(&method.def, at);
            let kind = DeclaredKind::Method(method);
            self.add((path, ".", &method.def.name), kind, (start, at), hidden);
        }
        self.body(&class.items, path, hidden);
        self.found[first..].sort_by_key(|declared| declared.start);
    }

    /// `at` is the declaration itself, `start` is it with everything above.
    fn add(
        &mut self,
        (outer, dot, name): (&str, &str, &str),
        kind: DeclaredKind<'a>,
        (start, at): (usize, usize),
        hidden: bool,
    ) {
        let name = match outer {
            "" => name.to_string(),
            outer => format!("{outer}{dot}{name}"),
        };
        self.found.push(Declared {
            name,
            kind,
            start,
            at,
            outer: outer.to_string(),
            is_internal: hidden || self.internals.contains(&at),
            top: self.top,
        });
    }
}

/// `start` is where the `def` itself starts.
fn start_of(def: &Def, start: usize) -> usize {
    let first = def.decorators.first();
    first.map_or(start, |first| first.span.start.min(start))
}

/// The lines with `#` right above a declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub lines: Vec<CommentLine>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentLine {
    /// Without `#` and one space after it.
    pub text: String,
    /// Where this text starts on the ruler of `Sources`.
    pub start: usize,
}

/// A part of a comment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommentPart {
    /// These lines are for a person.
    Text(Vec<CommentLine>),
    /// These lines are one example.
    Code(Vec<CommentLine>),
}

impl Comment {
    /// The comment above the line with this place. `None` if there is none.
    pub fn above(sources: &Sources, place: usize) -> Option<Self> {
        let file = sources.file(place);
        let text = &file.text;
        let mut end = text[..place - file.start].rfind('\n')?;
        let mut lines = Vec::new();
        loop {
            let start = text[..end].rfind('\n').map_or(0, |at| at + 1);
            let line = text[start..end].trim_end();
            let code = line.trim_start();
            // The first lines of a file can be for the compiler and the system.
            let is_dynamic = file
                .dynamic
                .is_some_and(|span| span.start == file.start + start);
            let is_service = is_dynamic || start == 0 && line.starts_with("#!");
            let Some(comment) = code.strip_prefix('#').filter(|_| !is_service) else {
                break;
            };
            let comment = comment.strip_prefix(' ').unwrap_or(comment);
            lines.push(CommentLine {
                text: comment.to_string(),
                start: file.start + start + line.len() - comment.len(),
            });
            if start == 0 {
                break;
            }
            end = start - 1;
        }
        lines.reverse();
        (!lines.is_empty()).then_some(Self { lines })
    }

    /// Splits the comment into text and examples. Empty lines around examples are dropped.
    pub fn parts(&self) -> Vec<CommentPart> {
        let mut parts = Vec::new();
        let mut fenced = false;
        // Whether an example can start here.
        let mut after_empty = true;
        for line in &self.lines {
            let text = line.text.trim_start();
            let is_empty = text.is_empty();
            let is_fence = text.starts_with("```");
            let is_code = !fenced && !is_fence && !is_empty && line.text.starts_with("  ");
            let in_code = matches!(parts.last(), Some(CommentPart::Code(_)));
            if in_code && (is_code || is_empty) || is_code && after_empty {
                match parts.last_mut() {
                    Some(CommentPart::Code(lines)) => lines.push(line.clone()),
                    _ => parts.push(CommentPart::Code(vec![line.clone()])),
                }
            } else {
                match parts.last_mut() {
                    Some(CommentPart::Text(lines)) => lines.push(line.clone()),
                    _ => parts.push(CommentPart::Text(vec![line.clone()])),
                }
            }
            fenced ^= is_fence;
            after_empty = is_empty;
        }
        for part in &mut parts {
            let (CommentPart::Text(lines) | CommentPart::Code(lines)) = part;
            while lines.last().is_some_and(|line| line.text.is_empty()) {
                lines.pop();
            }
            let empty = lines.iter().take_while(|line| line.text.is_empty()).count();
            lines.drain(..empty);
        }
        parts.retain(|part| {
            let (CommentPart::Text(lines) | CommentPart::Code(lines)) = part;
            !lines.is_empty()
        });
        parts
    }
}

/// The code of an example the way the compiler reads it: spaces stand instead of `#`, so all places
/// in it are the places in the file. The second value is where it starts.
pub fn example_code(sources: &Sources, lines: &[CommentLine]) -> (String, usize) {
    let (first, last) = (&lines[0], &lines[lines.len() - 1]);
    let indent = first.text.len() - first.text.trim_start().len();
    let start = first.start + indent;
    let end = last.start + last.text.len();
    let mut code = sources.text(Span { start, end }).to_string();
    for line in &lines[1..] {
        // Everything between the start of the line and its text.
        let text = line.start - start;
        let line_start = code[..text].rfind('\n').map_or(0, |at| at + 1);
        let hash = code[line_start..text].find('#');
        let hash = line_start + hash.expect("each line of a comment has it");
        code.replace_range(hash..=hash, " ");
    }
    (code, start)
}

/// `# => 20` at the end of a line of an example.
pub(crate) struct Written {
    /// From `#` to the end of the line.
    pub span: Span,
    /// What stands after the arrow and where it starts.
    pub text: String,
    pub start: usize,
}

/// All `# =>` in the text.
pub(crate) fn written(source: &str, base: usize) -> Vec<Written> {
    let tokens = lex_at(source, base).tokens;
    let comments = tokens.iter().filter_map(|token| {
        let TokenKind::Comment(comment) = &token.kind else {
            return None;
        };
        let text = comment[1..].trim_start().strip_prefix("=>")?.trim();
        // `text` is a part of `comment`.
        let start = comment.trim_end().len() - text.len();
        Some(Written {
            span: token.span,
            text: text.to_string(),
            start: token.span.start + start,
        })
    });
    comments.collect()
}

/// `NotFound` or `Http::NotFound` after `raises`. `start` is its place.
pub(crate) fn error_path(text: &str, start: usize) -> Result<Vec<String>, Error> {
    let is_name = |name: &str| {
        name.starts_with(|c: char| c.is_ascii_uppercase())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let from_top = text.strip_prefix("::").unwrap_or(text);
    if from_top.split("::").all(is_name) {
        return Ok(text.split("::").map(String::from).collect());
    }
    Err(Error {
        span: Span {
            start,
            end: start + text.len(),
        },
        message: "one name of an error is needed after `raises`: `# => raises NotFound`".into(),
    })
}
