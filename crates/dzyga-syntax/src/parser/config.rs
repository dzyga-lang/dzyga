//! `config App ... end`: settings of the program, and `env("NAME")` in them.

use super::{ClassKind, Keyword, Op, Parsed, Parser, Span, TokenKind, fail, helpers};
use crate::ast::{Config, Expr, ExprKind, Field, FromEnv, On, OnValue, StrPiece};

const IN_CONFIG: &str = "directly in `config` there can only be fields with a value, `secret`, \
                         `include` and `on :name ... end`";
const IN_ON: &str = "directly in `on` there can only be `field = value`";
const ENV: &str = "write it like this: `env(\"NAME\")` or `env(\"NAME\", default: 5)`, the name is a plain string";
const PREFIX: &str =
    "write it like this: `config MainDb, prefix: \"MAIN_DB_\"`, the prefix is a plain string";
const LITERAL: &str = "a setting is known before the program starts, so its value is written right here: a number, \
                       a string without `#{}`, `true`, `false`, `nil` or `:name` of an `enum`";
const ONLY_FROM_ENV: &str =
    "a secret is not written in the code, it only comes from a variable: `= env(\"NAME\")`";

impl Parser<'_> {
    /// Whether `config App` starts here. In other places `config` is an ordinary name.
    pub(super) fn at_config(&self) -> bool {
        let kind = |at: usize| self.tokens.get(self.pos + at).map(|t| &t.kind);
        self.at_name("config")
            && matches!(kind(1), Some(TokenKind::Const(_)))
            && self.tokens[self.pos + 1].space_before
            && !matches!(
                kind(2),
                Some(TokenKind::Op(Op::Dot | Op::SafeDot | Op::LBracket))
            )
    }

    pub(super) fn config(&mut self) -> Parsed<Expr> {
        let word = self.span();
        if self.in_def || self.depth > self.level {
            return self.nested_declaration();
        }
        self.enter()?;
        self.pos += 1;
        let name_span = self.span();
        let Some(TokenKind::Const(name)) = self.peek() else {
            unreachable!("`at_config` has seen the name");
        };
        let name = name.clone();
        self.pos += 1;
        self.no_path("config", &name)?;
        if self.at_op(Op::Less) {
            return fail(self.span(), "`config` has no inheritance");
        }
        let prefix = self.prefix()?;
        self.newline_after_header()?;
        self.skip_newlines();
        let mut config = Config {
            prefix,
            class: helpers::hidden_class(ClassKind::Class, &name, name_span, Vec::new()),
            on: Vec::new(),
        };
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            self.config_line(&mut config)?;
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.depth -= 1;
        Ok(self.expr(word.start, ExprKind::Config(Box::new(config))))
    }

    fn config_line(&mut self, config: &mut Config) -> Parsed<()> {
        let next = self.tokens.get(self.pos + 1).map(|t| &t.kind);
        if self.at_name("on") && matches!(next, Some(TokenKind::Symbol(_))) {
            let on = self.on()?;
            config.on.push(on);
            return Ok(());
        }
        if self.at_keyword(Keyword::Include) {
            let include = self.include()?;
            config.class.includes.push(include);
            return Ok(());
        }
        let secret = self.secret();
        let is_mark = matches!(self.peek(), Some(TokenKind::Name(name)) if name == "private")
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                None | Some(TokenKind::Newline)
            );
        let is_field = !is_mark
            && matches!(self.peek(), Some(TokenKind::Name(_)))
            && matches!(
                self.tokens.get(self.pos + 1).map(|t| &t.kind),
                None | Some(TokenKind::Newline | TokenKind::Op(Op::Colon | Op::Assign))
            );
        if !is_field {
            return fail(self.span(), IN_CONFIG);
        }
        let mut field = self.field(None, false, ClassKind::Class)?;
        field.secret = secret;
        let name = Span {
            start: field.span.start,
            end: field.span.start + field.name.len(),
        };
        if config.class.fields.iter().any(|f| f.name == field.name) {
            let message = format!("field `{}` already exists", field.name);
            return fail(name, message);
        }
        self.setting(&mut field)?;
        if field.env.is_none() {
            match &field.default {
                Some(value) => literal(value)?,
                None => {
                    let message = format!(
                        "a setting needs a value: `{} : {} = env(\"{}\")`",
                        field.name,
                        self.text(field.ty.span),
                        field.name.to_uppercase()
                    );
                    return fail(name, message);
                }
            }
        }
        config.class.fields.push(field);
        Ok(())
    }

    /// `, prefix: "MAIN_DB_"` after the name. Without it the prefix is empty.
    fn prefix(&mut self) -> Parsed<String> {
        if !self.eat_op(Op::Comma) {
            return Ok(String::new());
        }
        self.skip_newlines();
        let start = self.span();
        let is_prefix = self.at_name("prefix") && self.next_is(Op::Colon);
        if !is_prefix {
            return fail(start, PREFIX);
        }
        self.pos += 2;
        self.skip_newlines();
        let value = self.value()?;
        let Some(prefix) = variable_name(&value) else {
            return fail(value.span, PREFIX);
        };
        if self.at_op(Op::Comma) {
            return fail(self.span(), PREFIX);
        }
        Ok(prefix)
    }

    /// The word `secret` before a field.
    pub(super) fn secret(&mut self) -> Option<Span> {
        let next = self.tokens.get(self.pos + 1)?;
        let is_word =
            self.at_name("secret") && next.space_before && matches!(next.kind, TokenKind::Name(_));
        is_word.then(|| self.bump_span())
    }

    /// If the value of the field is `env(...)`, it moves from `default` to `env`.
    pub(super) fn setting(&mut self, field: &mut Field) -> Parsed<()> {
        let from_env = field.default.as_ref().is_some_and(is_env);
        if from_env {
            let value = field.default.take().expect("this is checked");
            field.env = Some(Box::new(from_variable(value)?));
        }
        if field.secret.is_some() {
            let written = match &field.env {
                Some(env) => env.default.as_ref(),
                None => field.default.as_ref(),
            };
            if let Some(value) = written {
                return fail(value.span, ONLY_FROM_ENV);
            }
        }
        Ok(())
    }

    /// `on :development, :test ... end`
    fn on(&mut self) -> Parsed<On> {
        let word = self.bump_span();
        let mut names = Vec::new();
        loop {
            let span = self.span();
            let Some(TokenKind::Symbol(name)) = self.peek() else {
                return self.expected("the name of an environment, for example `:test`");
            };
            names.push((name.clone(), span));
            self.pos += 1;
            if !self.eat_op(Op::Comma) {
                break;
            }
            self.skip_newlines();
        }
        self.newline_after_header()?;
        self.skip_newlines();
        let mut values = Vec::new();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            let name_span = self.span();
            let name = match self.peek() {
                Some(TokenKind::Name(name)) => name.clone(),
                _ => return fail(name_span, IN_ON),
            };
            self.pos += 1;
            if !self.eat_op(Op::Assign) {
                return fail(name_span, IN_ON);
            }
            self.skip_newlines();
            let value = self.value()?;
            literal(&value)?;
            values.push(OnValue {
                name,
                name_span,
                value,
            });
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        Ok(On { names, values })
    }
}

fn is_env(value: &Expr) -> bool {
    match &value.kind {
        ExprKind::Call {
            receiver: None,
            name,
            ..
        }
        | ExprKind::Name(name) => name == "env",
        _ => false,
    }
}

fn from_variable(value: Expr) -> Parsed<FromEnv> {
    let whole = value.span;
    let ExprKind::Call {
        mut args,
        block: None,
        ..
    } = value.kind
    else {
        return fail(whole, ENV);
    };
    if args.is_empty() || args[0].name.is_some() {
        return fail(whole, ENV);
    }
    let first = args.remove(0).value;
    let Some(name) = variable_name(&first) else {
        return fail(first.span, ENV);
    };
    let mut default = None;
    for arg in args {
        let is_default = arg.name.is_some_and(|label| *label.name == *"default");
        if !is_default || default.is_some() {
            return fail(arg.value.span, ENV);
        }
        literal(&arg.value)?;
        default = Some(arg.value);
    }
    Ok(FromEnv {
        name,
        span: whole,
        default,
    })
}

/// A string that can be a name of a variable or a part of it.
fn variable_name(value: &Expr) -> Option<String> {
    plain_text(value).filter(|name| !name.is_empty() && !name.contains(['=', '\0']))
}

fn plain_text(value: &Expr) -> Option<String> {
    let ExprKind::Str(pieces) = &value.kind else {
        return None;
    };
    let pieces = pieces.iter().map(|piece| match piece {
        StrPiece::Text(text) => Some(text.as_str()),
        StrPiece::Value(_) => None,
    });
    pieces.collect()
}

/// The value must be ready without running anything.
fn literal(value: &Expr) -> Parsed<()> {
    match not_literal(value) {
        None => Ok(()),
        Some(message) => fail(value.span, message),
    }
}

/// What is wrong with this value of a setting. A mixin without `env` is an ordinary one for the
/// parser, so its values are checked when it gets into a `config`.
pub fn not_literal(value: &Expr) -> Option<&'static str> {
    let is_ready = match &value.kind {
        ExprKind::Nil
        | ExprKind::Bool(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Symbol(_) => true,
        ExprKind::Str(_) => plain_text(value).is_some(),
        ExprKind::Unary {
            op: Op::Minus,
            value,
        } => {
            matches!(value.kind, ExprKind::Int(_) | ExprKind::Float(_))
        }
        _ => false,
    };
    (!is_ready).then_some(LITERAL)
}
