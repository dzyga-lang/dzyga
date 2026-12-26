//! `struct OrderId(Int)`: a struct of one value. It can have no body, and then it has no `end`.
//! Words cannot tell this: a `def` below can be a method or a function of the file. So the body is
//! what is indented deeper than the line with `struct`.

use super::{BUILTIN_TYPES, Keyword, Op, Parsed, Parser, Span, Token, TokenKind, fail};
use crate::ast::{Class, Field, Type, TypeKind, TypeParam};

/// The name of the only field.
pub const VALUE: &str = "value";

/// Whether the `struct` with this number is on one line, without a body and `end`. `indent` gives
/// how many spaces are at the start of the line with this place.
pub fn is_one_line(tokens: &[Token], at: usize, indent: impl Fn(usize) -> usize) -> bool {
    let kind = |at: usize| tokens.get(at).map(|token| &token.kind);
    let is_op = |at: usize, op: Op| kind(at) == Some(&TokenKind::Op(op));
    // `struct $name(Int)` and `struct $("Order#{id}")(Int)` in a quote.
    let open = match kind(at + 1) {
        Some(TokenKind::Op(Op::Dollar)) if is_op(at + 2, Op::LParen) => closing(tokens, at + 2) + 1,
        Some(TokenKind::Op(Op::Dollar)) => at + 3,
        _ => at + 2,
    };
    if !is_op(open, Op::LParen) {
        return false;
    }
    let close = closing(tokens, open);
    let is_end = close < tokens.len()
        && matches!(
            kind(close + 1),
            None | Some(TokenKind::Newline | TokenKind::Comment(_))
        );
    if !is_end {
        return false;
    }
    let is_code =
        |at: &usize| !matches!(kind(*at), Some(TokenKind::Newline | TokenKind::Comment(_)));
    let next = (close + 1..tokens.len()).find(is_code);
    let Some(next) = next else {
        return true;
    };
    // A generic struct can have a body without an indent.
    let is_field = matches!(kind(next), Some(TokenKind::Name(_))) && is_op(next + 1, Op::Colon);
    let mut inside = tokens[open + 1..close].iter();
    let is_ready = inside.any(
        |token| matches!(&token.kind, TokenKind::Const(name) if BUILTIN_TYPES.contains(&&**name)),
    );
    let is_deeper = indent(tokens[next].span.start) > indent(tokens[at].span.start);
    !(is_deeper || is_field && !is_ready)
}

/// The number of the bracket that closes this one.
fn closing(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0_usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match token.kind {
            TokenKind::Op(Op::LParen) => depth += 1,
            TokenKind::Op(Op::RParen) => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// How many spaces are at the start of the line with this place.
pub fn indent(text: &str, at: usize) -> usize {
    let start = text[..at].rfind('\n').map_or(0, |end| end + 1);
    let line = &text[start..];
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

/// What is in parentheses after the name of a struct.
pub enum Inside {
    Params(Vec<TypeParam>),
    /// `struct OrderId(Int)`
    Value(Type),
    /// One name: it is a parameter if the body uses it like one.
    Unsure(TypeParam),
}

impl Parser<'_> {
    /// Whether the `struct` at this place has no body.
    pub(super) fn is_one_line(&self, at: usize) -> bool {
        is_one_line(&self.tokens, at, |place| {
            indent(self.source, place - self.base)
        })
    }

    /// The advice about an extra `end`: maybe it closes a body without an indent.
    pub(super) fn lost_body(&self) -> Option<String> {
        let is_struct = |at: &usize| {
            self.tokens[*at].kind == TokenKind::Keyword(Keyword::Struct) && self.is_one_line(*at)
        };
        let last = (0..self.pos).rev().find(is_struct);
        let last = last.filter(|_| self.at_keyword(Keyword::End))?;
        let close = closing(&self.tokens, last + 2);
        let header = self.text(Span {
            start: self.tokens[last].span.start,
            end: self.tokens[close].span.end,
        });
        Some(format!(
            ". If it closes `{header}`, the body must have a deeper indent than the line with \
             `struct`"
        ))
    }

    pub(super) fn struct_params(&mut self, name: &str, has_body: bool) -> Parsed<Inside> {
        let is_name = |at: usize| {
            matches!(&self.tokens.get(at).map(|token| &token.kind),
                Some(TokenKind::Const(name)) if !BUILTIN_TYPES.contains(&&**name))
        };
        let after = |at: usize| self.tokens.get(at).map(|token| &token.kind);
        let is_list = |at: usize| {
            matches!(
                after(at),
                None | Some(TokenKind::Op(Op::RParen | Op::Comma) | TokenKind::Newline)
            )
        };
        let first = (self.pos + 1..self.tokens.len())
            .find(|at| self.tokens[*at].kind != TokenKind::Newline)
            .unwrap_or(self.pos);
        let is_params = !self.at_op(Op::LParen)
            || matches!(after(first), Some(TokenKind::Name(word)) if word != "borrow")
            || is_name(first) && is_list(first + 1);
        if is_params {
            let mut params = self.type_params(name)?;
            return Ok(match &params[..] {
                [only] if !has_body => Inside::Value(named(only)),
                [first, second, ..] if !has_body => {
                    let is_code = |token: &Token| token.kind != TokenKind::Newline;
                    if !self.tokens[self.pos..].iter().any(is_code) {
                        // The console has only the first line for now.
                        self.ran_out.set(true);
                    }
                    return fail(second.span, only_one(name, &first.name));
                }
                [_] => Inside::Unsure(params.remove(0)),
                _ => Inside::Params(params),
            });
        }
        self.pos += 1;
        self.skip_newlines();
        let ty = self.ty()?;
        self.comma_or(Op::RParen)?;
        if !self.at_op(Op::RParen) {
            return fail(self.span(), only_one(name, self.text(ty.span)));
        }
        self.pos += 1;
        Ok(Inside::Value(ty))
    }

    /// The only field of `struct OrderId(Int)`.
    pub(super) fn wrap(&self, class: &mut Class, ty: Type) {
        class.is_wrapper = true;
        class.fields.push(Field {
            name: VALUE.into(),
            mark: None,
            lazy: false,
            span: ty.span,
            ty,
            default: None,
            env: None,
            secret: None,
        });
    }

    /// Another field in the body of `struct OrderId(Int)`.
    pub(super) fn no_more_fields<T>(&self, class: &Class) -> Parsed<T> {
        let message = format!(
            "`struct {}(...)` has only one value, `{VALUE}`. For more fields write `struct {0}` \
             and all of them inside",
            class.name
        );
        fail(self.span(), message)
    }

    /// Whether a body with this one name in parentheses belongs to a generic struct.
    pub(super) fn is_generic(class: &Class, param: &TypeParam) -> bool {
        let mut args = class.includes.iter().flat_map(|include| &include.args);
        !class.fields.is_empty() || args.any(|ty| mentions(ty, &param.name))
    }
}

fn only_one(name: &str, ty: &str) -> String {
    format!(
        "`struct {name}({ty})` has one value. For several values write fields inside, each on its \
         own line"
    )
}

pub(super) fn named(param: &TypeParam) -> Type {
    Type {
        kind: TypeKind::Named {
            path: vec![param.name.clone()],
            args: Vec::new(),
        },
        span: param.span,
        named: None,
    }
}

fn mentions(ty: &Type, name: &str) -> bool {
    match &ty.kind {
        TypeKind::Nil => false,
        TypeKind::Named { path, args } => {
            path.len() == 1 && path[0] == name || args.iter().any(|ty| mentions(ty, name))
        }
        TypeKind::Optional(inner) => mentions(inner, name),
        TypeKind::Tuple(parts) => parts.iter().any(|ty| mentions(ty, name)),
        TypeKind::Function { params, result, .. } => {
            params.iter().any(|ty| mentions(ty, name)) || mentions(result, name)
        }
    }
}
