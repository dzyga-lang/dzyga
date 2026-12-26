//! `every`, `after` and `on` in an actor. They are ordinary names in all other places.

use std::borrow::Cow;

use super::{Around, Error, Keyword, Op, Parsed, Parser, TokenKind, fail};
use crate::Span;
use crate::ast::{
    Body, Class, ClassKind, Def, Expr, ExprKind, Lambda, Mark, Method, Param, Timer, TimerCode,
    TimerWord, Type, TypeKind,
};

const EVERY: &str = "every";
const AFTER: &str = "after";
const ON: &str = "on";

/// The method that sets the timers from the body. An actor calls it when it has started.
pub const START_TIMERS: &str = "start#timers";

const ON_FORM: &str = "write it like this: `on RateChanged do |event|`";

/// Whether the language has made this method itself. A program cannot write such a name.
pub fn is_hidden(name: &str) -> bool {
    name.contains('#')
}

/// What is between the name of a patched method and its type.
const ORIGINAL: &str = "#original#";

/// The name of the method that a `patch` of this type stands instead of.
pub fn original_name(name: &str, ty: &str) -> String {
    format!("{name}{ORIGINAL}{ty}")
}

/// The name that a method had before the `patch`, other names stay as they are.
pub fn plain_name(name: &str) -> &str {
    name.split_once(ORIGINAL).map_or(name, |(name, _)| name)
}

/// A message with the names that patched methods have in their spins.
pub fn plain_names(message: &str) -> Cow<'_, str> {
    if !message.contains(ORIGINAL) {
        return message.into();
    }
    let mut parts = message.split(ORIGINAL);
    let mut text = parts.next().unwrap_or_default().to_string();
    for part in parts {
        // Here is the type: `Http::Client`.
        let is_name = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        text += part.trim_start_matches(is_name);
    }
    text.into()
}

/// `every`, `after` or `on RateChanged` for a hidden method, other names stay as they are.
pub fn shown_method(name: &str) -> String {
    let name = plain_name(name);
    match name.split_once('#') {
        Some((word, path)) if word.ends_with(ON) => format!("{word} {path}"),
        Some((word, _)) => word.into(),
        None => name.into(),
    }
}

impl TimerWord {
    pub fn text(self) -> &'static str {
        match self {
            Self::Every => EVERY,
            Self::After => AFTER,
        }
    }

    fn form(self) -> &'static str {
        match self {
            Self::Every => "write it like this: `every 1.minutes do`",
            Self::After => "write it like this: `after 5.seconds do`",
        }
    }
}

impl Parser<'_> {
    /// `every`, `after` or `on` in the body of an actor. `false` if there is none here.
    pub(super) fn timer_member(
        &mut self,
        mark: Option<(Mark, Span)>,
        class: &mut Class,
    ) -> Parsed<bool> {
        let word = match self.peek() {
            Some(TokenKind::Name(name)) if !self.next_is(Op::Colon) => name.clone(),
            _ => return Ok(false),
        };
        let is_actor = class.kind == ClassKind::Actor;
        let has_value = self.value_follows(self.pos + 1);
        let word = match &*word {
            EVERY if is_actor || has_value => Some(TimerWord::Every),
            AFTER if is_actor || has_value => Some(TimerWord::After),
            ON if is_actor || has_value => None,
            _ => return Ok(false),
        };
        let name = word.map_or(ON, TimerWord::text);
        if !is_actor {
            let message = format!("`{name}` is only allowed in an actor");
            return fail(self.span(), message);
        }
        self.no_mark(mark, &format!("`{name}`"))?;
        match word {
            Some(word) => self.body_timer(word, class)?,
            None => self.on_event(class)?,
        }
        Ok(true)
    }

    /// Reads code that belongs to the actor like a method. It sees no variables.
    pub(super) fn as_method<T>(&mut self, read: impl FnOnce(&mut Self) -> Parsed<T>) -> Parsed<T> {
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        self.in_def = true;
        let result = read(self)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.in_def = false;
        self.macros.params.clear();
        Ok(result)
    }

    fn body_timer(&mut self, word: TimerWord, class: &mut Class) -> Parsed<()> {
        let start = self.span();
        let (time, def, span) = self.as_method(|p| {
            p.pos += 1;
            let time = p.timer_time(word)?;
            let body = p.handler_body(start, "the timer")?;
            Ok((time, body, p.span_from(start.start)))
        })?;
        let known = class.methods.iter();
        let count = known.filter(|one| one.def.name.starts_with(&format!("{}#", word.text())));
        let name = format!("{}#{}", word.text(), count.count() + 1);
        let timer = Timer {
            word,
            word_span: start,
            time,
            code: TimerCode::Method(name.clone()),
        };
        let timer = Expr {
            kind: ExprKind::Timer(Box::new(timer)),
            span: start,
        };
        class
            .methods
            .push(hidden(name, start, Vec::new(), def, span));
        let all = class.methods.iter_mut();
        match all.into_iter().find(|one| one.def.name == START_TIMERS) {
            Some(all) => all.def.body.push(timer),
            None => {
                let name = START_TIMERS.to_string();
                let all = hidden(name, start, Vec::new(), vec![timer], start);
                class.methods.push(all);
            }
        }
        Ok(())
    }

    /// The time and `do` after it.
    fn timer_time(&mut self, word: TimerWord) -> Parsed<Expr> {
        let place = self.tokens[self.pos - 1].span;
        let text = word.text();
        if !self.value_follows(self.pos) {
            let message = format!("`{text}` needs a time, {}", word.form());
            return fail(place, message);
        }
        let time = self.with_do(false, Self::arg_value)?;
        if !self.at_keyword(Keyword::Do) {
            let message = format!("`{text}` needs code in `do ... end`, {}", word.form());
            return fail(place, message);
        }
        self.pos += 1;
        if self.at_op(Op::Pipe) {
            let message = format!("the code of `{text}` has no parameters, {}", word.form());
            return fail(self.span(), message);
        }
        Ok(time)
    }

    /// The code after `do` and `end`.
    pub(super) fn handler_body(&mut self, word: Span, what: &'static str) -> Parsed<Body> {
        let visible = self.locals.len();
        let body = self.with_do(true, Self::statements)?;
        let body = self.guarded(body, visible, what)?;
        self.close(word)?;
        Ok(body)
    }

    /// `on RateChanged do |event|`
    fn on_event(&mut self, class: &mut Class) -> Parsed<()> {
        let word = self.bump_span();
        if !matches!(self.peek(), Some(TokenKind::Const(_))) && !self.at_root(self.pos) {
            return fail(word, format!("`on` needs the type of an event, {ON_FORM}"));
        }
        let ty = self.declared_path("the type of an event", ON_FORM)?;
        if self.at_op(Op::Comma) {
            let message = "one `on` takes one type, write the next one separately";
            return fail(self.span(), message);
        }
        if !self.eat_keyword(Keyword::Do) {
            let message = format!("`on` needs code in `do ... end`, {ON_FORM}");
            return fail(word, message);
        }
        let name = format!("{ON}#{}", ty.path.join("::"));
        if class.methods.iter().any(|one| one.def.name == name) {
            let message = format!("this actor already has `on {}`", ty.path.join("::"));
            return fail(ty.span, message);
        }
        let (param, body, span) = self.as_method(|p| {
            let mut param = "_".to_string();
            let mut span = ty.span;
            if p.eat_op(Op::Pipe) {
                span = p.span();
                param = p.new_param("event")?;
                if !p.eat_op(Op::Pipe) {
                    let message = format!("`on` gives one event, {ON_FORM}");
                    return fail(p.span(), message);
                }
            }
            p.macros.params.clone_from(&p.locals);
            let body = p.handler_body(word, "the code of `on`")?;
            Ok(((param, span), body, p.span_from(word.start)))
        })?;
        let kind = TypeKind::Named {
            path: ty.path,
            args: Vec::new(),
        };
        let param = Param {
            name: param.0,
            block: false,
            rest: false,
            borrow: None,
            borrow_span: param.1,
            ty: Some(Type {
                kind,
                span: ty.span,
                named: None,
            }),
            default: None,
            span: param.1,
        };
        class
            .methods
            .push(hidden(name, ty.span, vec![param], body, span));
        Ok(())
    }

    /// `after 5.seconds do ... end` in a method of an actor. The word is already read.
    pub(super) fn after(&mut self, start: usize) -> Parsed<Option<Expr>> {
        if !self.sets_timers() || !self.at_after() {
            return Ok(None);
        }
        let word = self.tokens[self.pos - 1].span;
        let time = self.timer_time(TimerWord::After)?;
        let open = self.tokens[self.pos - 1].span;
        let visible = self.locals.len();
        let body = self.with_do(true, |p| {
            p.stubbed(false, |p| p.closed_body(open, false, Around::Lambda))
        })?;
        self.forget_locals(visible, "the timer");
        let code = Lambda {
            params: Vec::new(),
            body,
        };
        let code = self.expr(open.start, ExprKind::Lambda(Box::new(code)));
        let timer = Timer {
            word: TimerWord::After,
            word_span: word,
            time,
            code: TimerCode::Lambda(code),
        };
        Ok(Some(self.expr(start, ExprKind::Timer(Box::new(timer)))))
    }

    /// Whether this is code of an actor where `after` is a timer.
    pub(super) fn sets_timers(&self) -> bool {
        self.in_actor && self.in_def && !self.on_class
    }

    fn at_after(&self) -> bool {
        self.at_keyword(Keyword::Do) || self.value_follows(self.pos)
    }

    /// A call of `every`, `after` or `on` in a wrong place, if there is no such function.
    pub(super) fn note_timer_word(&mut self, name: &str, start: usize) {
        let message = match name {
            EVERY | ON => format!("`{name}` is only allowed directly in the body of an actor"),
            AFTER => "`after` is only allowed in an actor: in its body and in its methods without \
                      `self.`"
                .into(),
            _ => return,
        };
        let end = start + name.len();
        let span = Span { start, end };
        self.note_unknown(name, Error { span, message });
    }
}

pub(super) fn hidden(
    name: String,
    name_span: Span,
    params: Vec<Param>,
    body: Body,
    span: Span,
) -> Method {
    Method {
        private: None,
        on_class: false,
        is_abstract: false,
        def: Def {
            name,
            name_span,
            params,
            result: None,
            raises: Vec::new(),
            forall: Vec::new(),
            decorators: Vec::new(),
            contracts: Vec::new(),
            body,
        },
        span,
    }
}
