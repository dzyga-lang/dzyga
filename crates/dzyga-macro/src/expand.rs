//! Finds calls of macros, runs them and puts the results into the text.

use std::cell::Cell;
use std::collections::HashMap;
use std::io::Write;
use std::rc::Rc;
use std::sync::Arc;

use dzyga_interp::{Code, MacroEnv, Stop, Value, run_macro};
use dzyga_ir::{MacroProgram, lower_macros};
use dzyga_syntax::ast::Quote;
use dzyga_syntax::{
    Broken, CallPlace, Error, Expanded, Expansion, Known, Layer, MARK, MacroCall, Macros, Part,
    Sources, Span, Tree, macro_names,
};

use crate::build::{Builder, Built, literal};
use crate::declared::Declared;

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

    /// Reads an input of the console as it is, macros are only recognized. `vars` are variables of
    /// past inputs.
    pub fn parse_input(&self, text: &str, start: usize, vars: &[String]) -> Result<Tree, Broken> {
        let mut names = macro_names(text);
        names.extend(self.declared.macros.iter().map(|known| known.name.clone()));
        let mut part = Part::new(text, start);
        part.locals = vars;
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
        vars: &[String],
        log: &mut dyn Write,
    ) -> Result<Tree, Vec<Error>> {
        let trees = [tree];
        self.declare(&trees, vars)?;
        if self.declared.macros.is_empty() {
            let [tree] = trees;
            return Ok(tree);
        }
        self.expand(sources, sources.files().len() - 1, vars, log)
    }

    /// Expands macros in the file with this number and parses the result. If there is nothing to
    /// expand, this is the tree of the file itself. `locals` are variables that already exist.
    pub fn expand(
        &self,
        sources: &mut Sources,
        file: usize,
        locals: &[String],
        log: &mut dyn Write,
    ) -> Result<Tree, Vec<Error>> {
        let file = &sources.files()[file];
        let start = file.start;
        let mut expansion = Expansion {
            origin: start,
            layers: Vec::new(),
        };
        let mut text = file.text.clone();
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
            part.locals = locals;
            part.macros = Macros::Known(&self.known);
            part.is_expanded = step > 0;
            let read = part.read().map_err(|broken| {
                let errors = broken.errors.into_iter();
                errors
                    .map(|error| explained(&now, error))
                    .collect::<Vec<_>>()
            })?;
            let declared = self.declarations(step, start, text.len());
            if read.calls.is_empty() && declared.is_empty() {
                if step > 0 {
                    sources.add_expanded(text, expansion);
                }
                return Ok(read.tree);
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
            let (new, layer) = self.step(&now, &read.calls, &declared, sources, log)?;
            text = new;
            expansion.layers.push(layer);
            base = new_base;
        }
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
        sources: &Sources,
        log: &mut dyn Write,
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
            }
            let Some(call) = call else {
                break;
            };
            let start = call.whole.start - now.base;
            let end = call.whole.end - now.base;
            built.copy(&now.text[done..start], done);
            done = end;
            match self.call(now, call, sources, log) {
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
        sources: &Sources,
        log: &mut dyn Write,
    ) -> Result<Built, Error> {
        let args = self.args(now, call)?;
        let program = self.program.as_ref().expect("there is a macro");
        let env = MacroEnv {
            sources,
            errors: log,
        };
        let result = run_macro(
            &program.program,
            program.functions[call.id],
            args.clone(),
            env,
        );
        let result = result.map_err(|stop| stopped(now, call, &args, sources, stop))?;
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
            call,
            text: now.text,
            base: now.base,
            number: &self.number,
        };
        let failed = |reason: String| now.error(call.head, format!("{reason} (macro `{name}`)"));
        let mut built = Built::default();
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

    /// The arguments of the call in the order of the parameters, the block comes last.
    fn args(&self, now: &Text, call: &MacroCall) -> Result<Vec<Value>, Error> {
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
        let mut values = Vec::new();
        for (param, id) in params.iter().zip(found) {
            let Some(id) = id else {
                let message = format!("macro `{name}` needs argument `{}`", param.name);
                return Err(now.error(call.head, message));
            };
            values.push(Value::Code(Rc::new(Code::Arg {
                id,
                value: literal(&call.args[id].value),
                is_asked: Cell::new(false),
            })));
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
        Ok(values)
    }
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
fn stopped(now: &Text, call: &MacroCall, args: &[Value], sources: &Sources, stop: Stop) -> Error {
    let name = &call.name;
    let error = match stop {
        Stop::Panic(error) | Stop::Raised(error) => error,
        Stop::Exit { .. } | Stop::Output(_) => {
            return now.error(call.head, format!("macro `{name}` has stopped"));
        }
    };
    if let Some(text) = error.message.strip_prefix("panic: ")
        && let Some(text) = text.strip_prefix(MARK)
    {
        return now.error(call.head, text);
    }
    let asked = args.iter().find_map(|arg| match arg {
        Value::Code(code) => match &**code {
            Code::Arg { id, is_asked, .. } if is_asked.get() => Some(*id),
            _ => None,
        },
        _ => None,
    });
    if let Some(id) = asked {
        let message = format!(
            "macro `{name}` needs a literal here: a number, a string without `#{{}}`, a symbol, \
             `true`, `false`, `nil` or an array of them"
        );
        return now.error(call.args[id].span, message);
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
