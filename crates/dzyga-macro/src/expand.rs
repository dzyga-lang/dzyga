//! Finds calls of macros, runs them and puts the results into the text.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dzyga_interp::{
    Asked, Code, MACRO_STEPS, MacroEnv, STOPPED, Stop, TOO_LONG, TextParts, Value, run_macro,
};
use dzyga_ir::{MacroProgram, lower_macros};
use dzyga_syntax::ast::{self, ExprKind, Macro, Quote, StrPiece};
use dzyga_syntax::{
    Broken, CallPlace, Error, Expanded, Expansion, Known, Layer, MARK, MacroCall, Macros, Part,
    Sources, Span, Tree, macro_names,
};

use crate::Env;
use crate::build::{Builder, Built, Piece, literal};
use crate::declared::Declared;
use crate::shown;

/// How deep the code of one macro can call another one.
const MAX_STEPS: usize = 100;
/// How many calls macros can add to one file. A macro that calls itself twice would give more in a
/// hundred steps than any memory has.
const MAX_CALLS: usize = 10_000;
/// How many bytes they can add.
const MAX_TEXT: usize = 1 << 20;

/// The macros of a program.
#[derive(Clone, Default)]
pub struct Expander {
    declared: Declared,
    known: Known,
    quotes: HashMap<usize, Arc<Quote>>,
    /// The code of the macros. `None` if there are none.
    program: Option<Rc<MacroProgram>>,
    /// Variables of every quote have their own number.
    number: Cell<usize>,
}

/// What is visible at the start of a text: variables of past inputs and the `debugger` it is typed
/// at.
#[derive(Clone, Copy, Default)]
pub struct Around<'a> {
    pub vars: &'a [String],
    pub stop: Option<&'a ast::Stop>,
}

/// What to expand.
struct Place<'a> {
    text: &'a str,
    /// Where it is among the files.
    start: usize,
    is_example: bool,
}

/// The text of a file at one of the steps.
struct Text<'a> {
    text: &'a str,
    /// Where its places start.
    base: usize,
    expansion: &'a Expansion,
}

impl Text<'_> {
    /// The place in the file itself.
    fn place(&self, span: Span) -> Span {
        let span = Span {
            start: span.start - self.base,
            end: span.end.max(span.start) - self.base,
        };
        self.expansion.place(span).0
    }

    fn error(&self, span: Span, message: impl Into<String>) -> Error {
        Error {
            span: self.place(span),
            message: message.into(),
        }
    }
}

impl Expander {
    /// All macros in the order they were declared.
    pub fn macros(&self) -> &[Macro] {
        &self.declared.macros
    }

    /// Adds what these files declare. `vars` are variables that already exist. After an error
    /// nothing is added.
    pub fn declare(&mut self, trees: &[Tree], vars: &[String]) -> Result<(), Vec<Error>> {
        let old = self.declared.clone();
        let first = old.macros.len();
        let added = self.declared.add(trees, vars).and_then(|()| {
            if self.declared.macros.len() > first {
                self.program = Some(Rc::new(lower_macros(&self.declared.macros)?));
            }
            Ok(())
        });
        if let Err(errors) = added {
            self.declared = old;
            let mut errors = errors;
            errors.dedup();
            return Err(errors);
        }
        for declared in &self.declared.macros[first..] {
            let quotes = declared.quotes.iter();
            self.quotes
                .extend(quotes.map(|quote| (quote.start, quote.clone())));
        }
        self.known = self.declared.known();
        let macros = self.declared.macros.iter();
        self.known.declared = macros.map(|m| (m.span.start, m.span.end)).collect();
        Ok(())
    }

    /// Reads an input of the console as it is, macros are only recognized.
    pub fn parse_input(&self, text: &str, start: usize, around: Around) -> Result<Tree, Broken> {
        let mut names = macro_names(text);
        names.extend(self.declared.macros.iter().map(|known| known.name.clone()));
        let mut part = Part::new(text, start);
        part.locals = around.vars;
        part.stop = around.stop;
        if !names.is_empty() {
            part.macros = Macros::Any(&names);
        }
        part.read().map(|read| read.tree)
    }

    /// Remembers the macros of this input and expands calls in it. It is the last text of
    /// `sources`.
    pub fn add_input(
        &mut self,
        sources: &mut Sources,
        tree: Tree,
        around: Around,
        env: &mut Env,
    ) -> Result<Tree, Vec<Error>> {
        let trees = [tree];
        self.declare(&trees, around.vars)?;
        if self.declared.macros.is_empty() {
            let [tree] = trees;
            return Ok(tree);
        }
        self.expand(sources, sources.files().len() - 1, around, env)
    }

    /// Expands macros in the file with this number and parses the result. If there is nothing to
    /// expand, this is the tree of the file itself.
    pub fn expand(
        &self,
        sources: &mut Sources,
        file: usize,
        around: Around,
        env: &mut Env,
    ) -> Result<Tree, Vec<Error>> {
        let (text, expansion, tree) = self.text(sources, file, around, env, false)?;
        if !expansion.layers.is_empty() {
            sources.add_expanded(text, expansion);
        }
        Ok(tree)
    }

    /// The text of the file after macros, the way it was made and the tree. `is_shown`: the text
    /// is for a person, its layers mean nothing.
    pub fn text(
        &self,
        sources: &Sources,
        file: usize,
        around: Around,
        env: &mut Env,
        is_shown: bool,
    ) -> Result<(String, Expansion, Tree), Vec<Error>> {
        let file = &sources.files()[file];
        let place = Place {
            text: &file.text,
            start: file.start,
            is_example: false,
        };
        self.text_of(sources, place, around, env, is_shown)
    }

    /// Expands macros in the example from a comment that `example_code` gave and parses it: the
    /// tree is one test.
    pub fn example(
        &self,
        sources: &mut Sources,
        text: &str,
        start: usize,
        env: &mut Env,
    ) -> Result<Tree, Vec<Error>> {
        let place = Place {
            text,
            start,
            is_example: true,
        };
        let (text, expansion, tree) =
            self.text_of(sources, place, Around::default(), env, false)?;
        if !expansion.layers.is_empty() {
            sources.add_expanded(text, expansion);
        }
        Ok(tree)
    }

    fn text_of(
        &self,
        sources: &Sources,
        written: Place,
        around: Around,
        env: &mut Env,
        is_shown: bool,
    ) -> Result<(String, Expansion, Tree), Vec<Error>> {
        let start = written.start;
        let mut expansion = Expansion {
            origin: start,
            layers: Vec::new(),
        };
        let mut text = written.text.to_string();
        let mut base = start;
        let mut total = 0;
        let max_text = text.len() + MAX_TEXT;
        let new_base = sources.next_start();
        loop {
            let step = expansion.layers.len();
            let now = Text {
                text: &text,
                base,
                expansion: &expansion,
            };
            let mut part = Part::new(&text, base);
            part.locals = around.vars;
            part.stop = around.stop;
            let known = self.known_after(&expansion.layers, start, written.text.len(), base);
            part.macros = Macros::Known(&known);
            part.is_expanded = step > 0;
            part.is_example = written.is_example;
            let read = part.read().map_err(|broken| {
                let errors = broken.errors.into_iter();
                errors
                    .map(|error| explained(&now, error))
                    .collect::<Vec<_>>()
            })?;
            let declared = self.declarations(step, start, text.len());
            if read.calls.is_empty() && declared.is_empty() {
                return Ok((text, expansion, read.tree));
            }
            if step > 0 {
                total += read.calls.len();
            }
            if let Some(first) = read.calls.first()
                && (step > MAX_STEPS || total > MAX_CALLS || text.len() > max_text)
            {
                let message = format!(
                    "macro `{}` does not end: its code calls macros again and again, more than \
                     {MAX_STEPS} steps",
                    first.name
                );
                return Err(vec![now.error(first.head, message)]);
            }
            let (new, layer) = self.step(&now, &read.calls, &declared, (sources, is_shown), env)?;
            text = new;
            expansion.layers.push(layer);
            base = new_base;
        }
    }

    /// Who sees which macro in the text after these steps. Groups and tests that macros have made
    /// see the same as the code around them.
    fn known_after(
        &self,
        layers: &[Layer],
        start: usize,
        len: usize,
        base: usize,
    ) -> Cow<'_, Known> {
        let all = &self.known.places;
        if layers.is_empty() || all.is_empty() {
            return Cow::Borrowed(&self.known);
        }
        let own = all
            .iter()
            .filter(|(at, _)| (start..=start + len).contains(*at));
        let own = own.filter_map(|(at, seen)| {
            let at = layers
                .iter()
                .try_fold(at - start, |at, layer| layer.new_place(at));
            Some((base + at?, Rc::clone(seen)))
        });
        let places = own.collect();
        Cow::Owned(Known {
            places,
            ..self.known.clone()
        })
    }

    /// Where macros are declared in the file. They are not needed after the first step.
    fn declarations(&self, step: usize, start: usize, len: usize) -> Vec<Span> {
        if step > 0 {
            return Vec::new();
        }
        let all = self.known.declared.iter();
        let own = all.filter(|(at, _)| (start..=start + len).contains(*at));
        let mut own: Vec<Span> = own
            .map(|(start, end)| Span {
                start: *start,
                end: *end,
            })
            .collect();
        own.sort_by_key(|span| span.start);
        own
    }

    /// The text where every call is replaced with its result.
    fn step(
        &self,
        now: &Text,
        calls: &[MacroCall],
        declared: &[Span],
        (sources, is_shown): (&Sources, bool),
        env: &mut Env,
    ) -> Result<(String, Layer), Vec<Error>> {
        let mut built = Built::default();
        let mut expanded = Vec::new();
        let mut errors = Vec::new();
        let mut done = 0;
        let mut declared = declared.iter().peekable();
        let calls = calls.iter().map(Some).chain([None]);
        for call in calls {
            let until = call.map_or(usize::MAX, |call| call.whole.start);
            while let Some(span) = declared.next_if(|span| span.start < until) {
                let start = span.start - now.base;
                built.copy(&now.text[done..start], done);
                done = span.end - now.base;
                if is_shown {
                    done += shown::drop_declaration(&mut built.text, &now.text[done..]);
                }
            }
            let Some(call) = call else {
                break;
            };
            let start = call.whole.start - now.base;
            let end = call.whole.end - now.base;
            built.copy(&now.text[done..start], done);
            done = end;
            match self.call(now, call, (sources, is_shown), env) {
                Ok(result) if is_shown => {
                    if result.text.is_empty() {
                        done += shown::drop_line(&mut built.text, &now.text[done..]);
                    } else {
                        shown::insert(&mut built.text, &result.text);
                    }
                    // Only the number of steps matters.
                }
                Ok(result) => {
                    let start = built.text.len();
                    built.append(result);
                    expanded.push(Expanded {
                        name: call.name.clone(),
                        place: Span {
                            start,
                            end: built.text.len(),
                        },
                        head: Span {
                            start: call.head.start - now.base,
                            end: call.head.end - now.base,
                        },
                        end,
                    });
                }
                Err(error) => errors.push(error),
            }
            // The next step will tell about it.
            if built.text.len() > now.text.len() + MAX_TEXT {
                break;
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        built.copy(&now.text[done..], done);
        let layer = Layer {
            copies: built.copies,
            calls: expanded,
        };
        Ok((built.text, layer))
    }

    /// Runs one macro and puts its result together.
    fn call(
        &self,
        now: &Text,
        call: &MacroCall,
        (sources, is_shown): (&Sources, bool),
        env: &mut Env,
    ) -> Result<Built, Error> {
        let (args, pieces) = self.args(now, call)?;
        let program = self.program.as_ref().expect("there is a macro");
        let files = env.files;
        let spin = sources.spin(now.expansion.origin);
        let env = MacroEnv {
            sources,
            errors: env.log,
            files: &|path| files.read(spin, path),
            stop: files.stop.clone(),
        };
        let result = run_macro(
            &program.program,
            program.functions[call.id],
            args.clone(),
            env,
        );
        let result = result.map_err(|stop| stopped(now, call, (&args, &pieces), sources, stop))?;
        let name = &call.name;
        let quotes = quotes_of(&result).ok_or_else(|| {
            let found = result.type_name();
            let found = if found.starts_with("a ") {
                found.to_string()
            } else {
                format!("`{found}`")
            };
            let message = format!(
                "macro `{name}` must give `quote`, an array of them or `nil`, but it gave {found}"
            );
            now.error(call.head, message)
        })?;
        let builder = Builder {
            quotes: &self.quotes,
            pieces: &pieces,
            block: call.block,
            text: now.text,
            base: now.base,
            number: &self.number,
            is_shown,
        };
        let failed = |reason: String| now.error(call.head, format!("{reason} (macro `{name}`)"));
        let mut built = Built::default();
        if is_shown {
            return self.shown(now, call, &builder, &quotes).map_err(failed);
        }
        if call.place == CallPlace::Line {
            for (id, values) in &quotes {
                let part = builder.quote(*id, values, call.in_type).map_err(failed)?;
                built.append(part);
                // The last line can end with a comment.
                built.text.push('\n');
            }
            return Ok(built);
        }
        let is_empty = |(id, _): &(usize, Vec<Value>)| builder.quote_text(*id).is_empty;
        match &quotes[..] {
            [quote @ (id, values)] if !is_empty(quote) => {
                let part = builder.quote(*id, values, false).map_err(failed)?;
                builder.value(&mut built, *id, part);
                Ok(built)
            }
            // `m(1) if x`
            _ if call.place == CallPlace::Guarded => {
                built.text.push_str("(begin\nnil\n");
                for (id, values) in &quotes {
                    built.append(builder.quote(*id, values, false).map_err(failed)?);
                    built.text.push('\n');
                }
                built.text.push_str("end)");
                Ok(built)
            }
            [] | [_] => {
                let message = format!("a value is needed here, and macro `{name}` gave nothing");
                Err(now.error(call.head, message))
            }
            several => {
                let message = format!(
                    "a value is needed here, and macro `{name}` gave {} pieces of code",
                    several.len()
                );
                Err(now.error(call.head, message))
            }
        }
    }

    /// The result of the call for a person, without its indentation.
    fn shown(
        &self,
        now: &Text,
        call: &MacroCall,
        builder: &Builder,
        quotes: &[(usize, Vec<Value>)],
    ) -> Result<Built, String> {
        let is_line = call.place == CallPlace::Line;
        let mut parts = Vec::new();
        for (id, values) in quotes {
            let in_type = is_line && call.in_type;
            let part = builder.quote(*id, values, in_type)?;
            parts.push(shown::flat(&part.text));
        }
        parts.retain(|part| !part.is_empty());
        let text = match (is_line, quotes) {
            (true, _) => parts.join("\n"),
            (false, [(id, _)]) if builder.quote_text(*id).is_value => {
                let (start, end) = (call.whole.start - now.base, call.whole.end - now.base);
                let is_alone = shown::is_alone(&now.text[..start], &now.text[end..]);
                shown::value(&parts.concat(), is_alone)
            }
            _ => shown::block(&parts.join("\n")),
        };
        Ok(Built {
            text,
            copies: Vec::new(),
        })
    }

    /// The arguments of the call in the order of the parameters, the block comes last. And all
    /// pieces of code that the macro can insert.
    fn args(&self, now: &Text, call: &MacroCall) -> Result<(Vec<Value>, Vec<Piece>), Error> {
        let declared = &self.declared.macros[call.id];
        let (name, params) = (&call.name, &declared.params);
        let mut found: Vec<Option<usize>> = vec![None; params.len()];
        for (id, arg) in call.args.iter().enumerate() {
            let place = match &arg.name {
                None if id < params.len() => id,
                None => {
                    let count = params.len();
                    let word = if count == 1 { "argument" } else { "arguments" };
                    let given = call.args.len();
                    let message = format!("macro `{name}` takes {count} {word}, {given} given");
                    return Err(now.error(arg.span, message));
                }
                Some((label, span)) => {
                    let place = params.iter().position(|param| param.name == *label);
                    place.ok_or_else(|| {
                        let message = format!("macro `{name}` has no parameter `{label}`");
                        now.error(*span, message)
                    })?
                }
            };
            if found[place].replace(id).is_some() {
                let message = format!("argument `{}` is given twice", params[place].name);
                return Err(now.error(arg.span, message));
            }
        }
        let given = call.args.iter();
        let given = given.map(|arg| (arg.value.clone(), arg.span));
        let mut pieces: Vec<Piece> = given.collect();
        let mut values = Vec::new();
        for (param, id) in params.iter().zip(found) {
            let Some(id) = id else {
                let message = format!("macro `{name}` needs argument `{}`", param.name);
                return Err(now.error(call.head, message));
            };
            values.push(piece(id, &mut pieces));
        }
        match (&declared.block, call.block) {
            (Some(_), Some(_)) => values.push(Value::Code(Rc::new(Code::Block))),
            (None, None) => {}
            (Some(_), None) => {
                let message = format!("macro `{name}` needs a block: `{name} do ... end`");
                return Err(now.error(call.head, message));
            }
            (None, Some(_)) => {
                let message = format!("macro `{name}` takes no block");
                return Err(now.error(call.head, message));
            }
        }
        Ok((values, pieces))
    }
}

/// The value for the macro. The code in `#{}` of a string becomes new pieces.
fn piece(id: usize, pieces: &mut Vec<Piece>) -> Value {
    let expr = &pieces[id].0;
    let value = literal(expr);
    let text = match &expr.kind {
        ExprKind::Str(found) => {
            let mut parts = vec![String::new()];
            let mut values = Vec::new();
            for piece in found.clone() {
                match piece {
                    StrPiece::Text(text) => {
                        let last = parts.last_mut().expect("there is always one part");
                        last.push_str(&text);
                    }
                    StrPiece::Value(value) => {
                        let span = value.span;
                        pieces.push((value, span));
                        values.push(self::piece(pieces.len() - 1, pieces));
                        parts.push(String::new());
                    }
                }
            }
            let parts = parts.into_iter().map(|part| Value::Str(part.into()));
            Some(TextParts {
                parts: parts.collect(),
                values,
            })
        }
        _ => None,
    };
    Value::Code(Rc::new(Code::Arg {
        id,
        value,
        text,
        asked: Cell::default(),
    }))
}

/// The argument that the macro could not use and what it needed.
fn asked(args: &[Value]) -> Option<(usize, Asked)> {
    args.iter().find_map(|arg| {
        let Value::Code(code) = arg else {
            return None;
        };
        let Code::Arg {
            id, asked, text, ..
        } = &**code
        else {
            return None;
        };
        if asked.get() != Asked::Nothing {
            return Some((*id, asked.get()));
        }
        self::asked(&text.as_ref()?.values)
    })
}

/// An error of the parser in the new text.
fn explained(now: &Text, mut error: Error) -> Error {
    let span = Span {
        start: error.span.start - now.base,
        end: error.span.end.max(error.span.start) - now.base,
    };
    let (span, name) = now.expansion.place(span);
    if let Some(name) = name {
        error.message = format!("{} (in the code of macro `{name}`)", error.message);
    }
    error.span = span;
    error.message = dzyga_syntax::without_marks(&error.message).into_owned();
    error
}

/// The quotes that a macro gave. `None` if it is something else.
fn quotes_of(result: &Value) -> Option<Vec<(usize, Vec<Value>)>> {
    match result.inner() {
        Value::Nil => Some(Vec::new()),
        Value::Code(code) => match &**code {
            Code::Quote { id, values } => Some(vec![(*id, values.clone())]),
            _ => None,
        },
        Value::Array(_) => {
            let items = result.items().unwrap_or_default();
            let items: Option<Vec<_>> = items.iter().map(quotes_of).collect();
            Some(items?.concat())
        }
        _ => None,
    }
}

/// Why the code of the macro stopped.
fn stopped(
    now: &Text,
    call: &MacroCall,
    (args, pieces): (&[Value], &[Piece]),
    sources: &Sources,
    stop: Stop,
) -> Error {
    let name = &call.name;
    let error = match stop {
        Stop::Panic(error) | Stop::Raised(error) => error,
        Stop::Exit { .. } | Stop::Output(_) => {
            return now.error(call.head, format!("macro `{name}` has stopped"));
        }
    };
    if let Some(text) = error.message.strip_prefix(MARK) {
        return now.error(call.head, text);
    }
    // See `Files::stop_with`.
    if error.message == STOPPED {
        let text = format!("macro `{name}` was stopped: it works for too long");
        return now.error(call.head, text);
    }
    if error.message == TOO_LONG {
        let text = format!("macro `{name}` was stopped: it did not end in {MACRO_STEPS} steps");
        return now.error(call.head, text);
    }
    if let Some((id, needs)) = asked(args) {
        let needs = match needs {
            Asked::Text => "a string here",
            _ => {
                "a literal here: a number, a string without `#{}`, a symbol, `true`, `false`, \
                 `nil` or an array of them"
            }
        };
        return now.error(pieces[id].1, format!("macro `{name}` needs {needs}"));
    }
    let at = now.place(call.head).start;
    let (line, _) = sources.line_col(at);
    let file = &sources.file(at).name;
    Error {
        message: format!(
            "{} (macro `{name}` is called at {file}:{line})",
            error.message
        ),
        ..error
    }
}
