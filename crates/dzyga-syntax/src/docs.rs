//! Comments right above declarations: which one belongs to what and which lines in it are code.

use crate::ast::{Body, Class, Def, Enum, Expr, ExprKind, Macro, Method, Module};
use crate::{Error, Sources, Span, TokenKind, lex_at};

/// Something that can have a description.
pub struct Declared<'a> {
    /// `Http.join`, `Bank::Account` or `join`.
    pub name: String,
    pub kind: DeclaredKind<'a>,
    /// Where the declaration starts, together with `@name` above it.
    pub start: usize,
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
    Decorator,
    Macro(&'a Macro),
    /// The assignment.
    Const(&'a Expr),
}

impl DeclaredKind<'_> {
    pub fn is_private(&self) -> bool {
        matches!(self, Self::Method(method) if method.private.is_some())
    }
}

/// Everything the file declares, in the order of the text. What is declared in groups of tests is
/// not here.
pub fn declarations(body: &[Expr]) -> Vec<Declared<'_>> {
    let mut found = Vec::new();
    for (top, expr) in body.iter().enumerate() {
        add(expr, "", top, &mut found);
    }
    found
}

/// `outer` is the path of the type or the module around.
fn add<'a>(expr: &'a Expr, outer: &str, top: usize, found: &mut Vec<Declared<'a>>) {
    let inside = |name: &str, dot: &str| match outer {
        "" => name.to_string(),
        outer => format!("{outer}{dot}{name}"),
    };
    let mut start = expr.span.start;
    let (name, kind) = match &expr.kind {
        ExprKind::Def(def) => {
            start = start_of(def, start);
            (inside(&def.name, "."), DeclaredKind::Function(def))
        }
        ExprKind::Class(class) => (inside(&class.name, "::"), DeclaredKind::Class(class)),
        ExprKind::Enum(one) => (inside(&one.name, "::"), DeclaredKind::Enum(one)),
        ExprKind::Module(module) => (inside(&module.name, "::"), DeclaredKind::Module(module)),
        // It adds to a type that is declared somewhere else.
        ExprKind::Extend(extend) => {
            let path = extend.ty.path.join("::");
            return add_members(&extend.class, &path, top, found);
        }
        ExprKind::Decorator(one) => (inside(&one.name, "."), DeclaredKind::Decorator),
        ExprKind::Macro(one) => (inside(&one.name, "."), DeclaredKind::Macro(one)),
        ExprKind::Assign { target, .. } => match &target.kind {
            ExprKind::Const(name) => (inside(name, "::"), DeclaredKind::Const(expr)),
            _ => return,
        },
        _ => return,
    };
    let path = name.clone();
    found.push(Declared {
        name,
        kind,
        start,
        top,
    });
    match kind {
        DeclaredKind::Module(module) => add_all(&module.body, &path, top, found),
        DeclaredKind::Class(class) => add_members(class, &path, top, found),
        _ => {}
    }
}

fn add_all<'a>(body: &'a Body, outer: &str, top: usize, found: &mut Vec<Declared<'a>>) {
    for expr in body {
        add(expr, outer, top, found);
    }
}

fn add_members<'a>(class: &'a Class, path: &str, top: usize, found: &mut Vec<Declared<'a>>) {
    let first = found.len();
    found.extend(class.methods.iter().map(|method| Declared {
        name: format!("{path}.{}", method.def.name),
        kind: DeclaredKind::Method(method),
        start: start_of(&method.def, method.span.start),
        top,
    }));
    add_all(&class.items, path, top, found);
    found[first..].sort_by_key(|declared| declared.start);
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
    if text.split("::").all(is_name) {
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
