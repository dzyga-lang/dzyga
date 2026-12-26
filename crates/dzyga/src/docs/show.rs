//! The text of a description.

use dzyga_syntax::ast::{Class, ClassKind, ExprKind, Single, TypeParam};
use dzyga_syntax::docs::{Comment, CommentLine, CommentPart, DeclaredKind};
use dzyga_syntax::{Op, Span, Token, TokenKind, lex_at, without_marks};

use super::{Docs, Entry};

/// How wide `Errors:` and the others are.
const LABEL: usize = 10;

impl<'a> Docs<'a> {
    /// A function, a method, a field and everything else that is not a type.
    pub(super) fn member_text(&self, entry: &Entry<'a>) -> String {
        let comment = self.comment(entry);
        let mut parts = vec![self.signature(entry, &entry.full_name())];
        parts.extend(comment.as_ref().and_then(text_of));
        let mut labels = String::new();
        let raises = self.raises(entry);
        if !raises.is_empty() {
            add_label(&mut labels, "Errors:", &raises.join(", "));
        }
        add_examples(&mut labels, comment.as_ref());
        self.add_file(&mut labels, entry);
        finish(parts, labels)
    }

    /// Errors that are written after `raises`.
    pub(super) fn raises(&self, entry: &Entry) -> Vec<String> {
        let def = match entry.declared.kind {
            DeclaredKind::Function(def) => def,
            DeclaredKind::Method(method) => &method.def,
            _ => return Vec::new(),
        };
        def.raises.iter().map(|ty| self.code(ty.span)).collect()
    }

    /// `parts` are the parts of one module or the only declaration of a type.
    pub(super) fn type_text(&self, parts: &[&Entry<'a>]) -> String {
        let mut texts = vec![self.title(parts[0])];
        let comments: Vec<Option<Comment>> = parts.iter().map(|one| self.comment(one)).collect();
        texts.extend(comments.iter().flatten().filter_map(text_of));
        let name = &parts[0].declared.name;
        let members = self.entries.iter().filter(|entry| {
            entry.declared.outer == *name && !entry.is_closed() && self.is_inside(entry, parts)
        });
        let mut data = Vec::new();
        let mut code = Vec::new();
        for entry in members {
            let is_data = matches!(
                entry.declared.kind,
                DeclaredKind::Field(_) | DeclaredKind::Variant(_)
            );
            let text = self.short_text(entry);
            if is_data { &mut data } else { &mut code }.push(text);
        }
        texts.extend(
            [data, code]
                .into_iter()
                .filter(|lines| !lines.is_empty())
                .map(|lines| lines.join("\n")),
        );
        let mut labels = String::new();
        for comment in &comments {
            add_examples(&mut labels, comment.as_ref());
        }
        for part in parts {
            self.add_file(&mut labels, part);
        }
        finish(texts, labels)
    }

    /// Not from an extension: it belongs to another place.
    fn is_inside(&self, entry: &Entry, parts: &[&Entry]) -> bool {
        // A macro is not in the text after macros, but the module is.
        let file_of = |at: usize| {
            let place = self.sources.place(Span { start: at, end: at });
            self.sources.file(place.0.start).start
        };
        let inside = |part: &&Entry| {
            let span = match part.declared.kind {
                DeclaredKind::Class(class) => class.name_span,
                DeclaredKind::Enum(one) => one.name_span,
                DeclaredKind::Module(module) => module.name_span,
                _ => return false,
            };
            let same_file = file_of(span.start) == file_of(entry.declared.at);
            same_file && part.declared.top == entry.declared.top
        };
        parts.iter().any(inside)
    }

    /// The line in the list of a type and the first line of the description under it.
    fn short_text(&self, entry: &Entry<'a>) -> String {
        let mut text = if entry.is_type() {
            self.title(entry)
        } else if matches!(entry.declared.kind, DeclaredKind::Const(_)) {
            entry.declared.name.clone()
        } else {
            let own = entry.own_name();
            let name = if entry.on_class() {
                format!("self.{own}")
            } else {
                own.to_string()
            };
            self.signature(entry, &name)
        };
        let description = self.comment(entry).as_ref().and_then(text_of);
        if let Some(line) = description.as_ref().and_then(|text| text.lines().next()) {
            text += &format!("\n  {line}");
        }
        text
    }

    /// `class Shop::Cart(T) < Basket`
    pub(super) fn title(&self, entry: &Entry) -> String {
        let (word, params): (_, &[TypeParam]) = match entry.declared.kind {
            DeclaredKind::Class(class) => (word_of(class), &class.params),
            DeclaredKind::Enum(one) => ("enum", &one.params),
            _ => ("module", &[]),
        };
        let mut title = format!("{word} {}", entry.declared.name);
        if !params.is_empty() {
            let params: Vec<&str> = params.iter().map(|param| &*param.name).collect();
            title += &format!("({})", params.join(", "));
        }
        if let DeclaredKind::Class(class) = entry.declared.kind
            && class.is_wrapper
        {
            title += &format!("({})", self.code(class.fields[0].ty.span));
        }
        if let DeclaredKind::Class(Class {
            parent: Some(parent),
            ..
        }) = entry.declared.kind
        {
            // Together with its types in parentheses.
            title += &format!(" < {}", self.code(parent.span));
        }
        title
    }

    /// `name` with the parameters and the type of the result.
    pub(super) fn signature(&self, entry: &Entry, name: &str) -> String {
        let after = |span: Span| self.header(span.end);
        if let DeclaredKind::TypeName(one) = entry.declared.kind {
            let params: Vec<&str> = one.params.iter().map(|param| &*param.name).collect();
            let params = match params.as_slice() {
                [] => String::new(),
                _ => format!("({})", params.join(", ")),
            };
            return format!("type {name}{params} = {}", self.code(one.ty.span));
        }
        let rest = match entry.declared.kind {
            DeclaredKind::Function(def) => after(def.name_span),
            DeclaredKind::Method(method) => after(method.def.name_span),
            DeclaredKind::Macro(one) => after(one.name_span),
            DeclaredKind::Decorator(one) => after(one.name_span),
            DeclaredKind::Field(field) => format!(" : {}", self.code(field.ty.span)),
            DeclaredKind::Variant(variant) => {
                let text = self.code(variant.span);
                text.find('(').map_or("", |at| &text[at..]).to_string()
            }
            DeclaredKind::Const(expr) => match &expr.kind {
                ExprKind::Assign { ty: Some(ty), .. } => format!(" : {}", self.code(ty.span)),
                ExprKind::Table(table) => format!(" : {}", self.code(table.ty)),
                _ => String::new(),
            },
            _ => String::new(),
        };
        format!("{name}{rest}")
    }

    /// The header of a function after its name, up to `raises` or the end of the line.
    fn header(&self, start: usize) -> String {
        let file = self.sources.file(start);
        let text = &file.text[start - file.start..];
        // The rest of the file does not matter, and one header is short.
        let mut depth = 0usize;
        let mut end = 0;
        for line in text.split_inclusive('\n') {
            end += line.len();
            for token in lex_at(line, 0).tokens {
                match token.kind {
                    TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => depth += 1,
                    TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => {
                        depth = depth.saturating_sub(1);
                    }
                    _ => {}
                }
            }
            if depth == 0 {
                break;
            }
        }
        let tokens = lex_at(&text[..end], 0).tokens;
        let mut depth = 0usize;
        let is_end = |token: &&Token| {
            match &token.kind {
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => depth += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => {
                    depth = depth.saturating_sub(1);
                }
                TokenKind::Newline => return depth == 0,
                TokenKind::Name(word) => {
                    return depth == 0 && matches!(&**word, "raises" | "forall");
                }
                _ => {}
            }
            false
        };
        let end = tokens.iter().find_map({
            let mut is_end = is_end;
            move |token| is_end(&token).then_some(token.span.start)
        });
        one_line(&text[..end.unwrap_or(end_of(&tokens))])
    }

    /// The code in one line.
    pub(super) fn code(&self, span: Span) -> String {
        one_line(self.sources.text(span))
    }

    fn add_file(&self, labels: &mut String, entry: &Entry) {
        let file = self.sources.file(entry.place);
        // An input of the console is not a file.
        if self.inputs.is_some_and(|inputs| file.start >= inputs.start) {
            return;
        }
        let (line, _) = self.sources.line_col(entry.place);
        add_label(labels, "File:", &format!("{}:{line}", file.name));
    }
}

pub(super) fn word_of(class: &Class) -> &'static str {
    match class.kind {
        ClassKind::Actor if class.single == Some(Single::Single) => "single actor",
        ClassKind::Actor if class.single == Some(Single::Main) => "main actor",
        ClassKind::Class => "class",
        ClassKind::Struct => "struct",
        ClassKind::Error => "error",
        ClassKind::Mixin => "mixin",
        ClassKind::Actor => "actor",
    }
}

fn end_of(tokens: &[Token]) -> usize {
    tokens.last().map_or(0, |last| last.span.end)
}

/// Without comments and new lines.
fn one_line(text: &str) -> String {
    let tokens = lex_at(text, 0).tokens;
    let mut line = String::new();
    let mut done = 0;
    let mut is_broken = false;
    for token in &tokens {
        if matches!(token.kind, TokenKind::Newline | TokenKind::Comment(_)) {
            is_broken = true;
            done = token.span.end;
            continue;
        }
        let Span { start, end } = token.span;
        if is_broken {
            let closes = matches!(token.kind, TokenKind::Op(Op::RParen | Op::RBracket));
            if closes {
                // `sum : Int,` before the parenthesis.
                let end = line.trim_end_matches([',', ' ']).len();
                line.truncate(end);
            } else if !line.ends_with(['(', '[', ' ']) {
                line.push(' ');
            }
            is_broken = false;
        } else {
            line.push_str(&text[done..start]);
        }
        line.push_str(&text[start..end]);
        done = end;
    }
    without_marks(line.trim_end()).into_owned()
}

fn finish(mut parts: Vec<String>, labels: String) -> String {
    if !labels.is_empty() {
        parts.push(labels.trim_end().to_string());
    }
    parts.join("\n\n") + "\n"
}

fn add_label(labels: &mut String, label: &str, text: &str) {
    for (i, line) in text.lines().enumerate() {
        let label = if i == 0 { label } else { "" };
        let line = format!("{label:LABEL$}{line}");
        labels.push_str(line.trim_end());
        labels.push('\n');
    }
}

fn add_examples(labels: &mut String, comment: Option<&Comment>) {
    for example in comment.map(examples_of).unwrap_or_default() {
        add_label(labels, "Example:", &example);
    }
}

/// The code of each example.
pub(super) fn examples_of(comment: &Comment) -> Vec<String> {
    let examples = comment.parts().into_iter().filter_map(|part| match part {
        CommentPart::Code(lines) => Some(flat(&lines)),
        CommentPart::Text(_) => None,
    });
    examples.collect()
}

/// The lines without their common indentation.
pub(super) fn flat(lines: &[CommentLine]) -> String {
    let indent = |text: &str| text.len() - text.trim_start().len();
    let full = lines.iter().filter(|line| !line.text.is_empty());
    let common = full.map(|line| indent(&line.text)).min().unwrap_or(0);
    let lines = lines
        .iter()
        .map(|line| line.text.get(common..).unwrap_or(""));
    lines.collect::<Vec<_>>().join("\n")
}

/// The description without examples.
pub(super) fn text_of(comment: &Comment) -> Option<String> {
    let parts = comment.parts().into_iter().filter_map(|part| match part {
        CommentPart::Text(lines) => {
            let lines: Vec<&str> = lines.iter().map(|line| &*line.text).collect();
            Some(lines.join("\n"))
        }
        CommentPart::Code(_) => None,
    });
    let text = parts.collect::<Vec<_>>().join("\n\n");
    (!text.is_empty()).then_some(text)
}
