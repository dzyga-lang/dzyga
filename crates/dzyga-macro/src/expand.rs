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
use dzyga_syntax::names::{self, Found, Origins, name_places};
use dzyga_syntax::{
    Broken, CallPlace, Error, Expanded, Expansion, Known, Layer, MARK, MacroCall, Macros,
    ModuleMacro, Part, Sources, Span, Targets, Tree, macro_names, read_unsure,
};

use crate::Env;
use crate::build::{Builder, Built, Piece, literal};
use crate::declared::{Declared, INPUTS, TestsBefore};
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
    targets: Rc<Targets>,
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
#[derive(Clone, Copy)]
struct Place<'a> {
    text: &'a str,
    /// Where it is among the files.
    start: usize,
    is_example: bool,
    /// Whether it is an input of the console.
    is_input: bool,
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
    pub fn declare(
        &mut self,
        sources: &Sources,
        trees: &[Tree],
        vars: &[String],
    ) -> Result<(), Vec<Error>> {
        self.declare_from(sources, trees, vars, false)
    }

    fn declare_from(
        &mut self,
        sources: &Sources,
        trees: &[Tree],
        vars: &[String],
        is_input: bool,
    ) -> Result<(), Vec<Error>> {
        let old = self.declared.clone();
        let first = old.macros.len();
        self.declared.know_spins(sources);
        let added = self.declared.add(sources, trees, vars, is_input);
        let added = added.and_then(|()| {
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
        self.renew();
        Ok(())
    }

    fn renew(&mut self) {
        self.known = self.declared.known();
        self.known.targets = Rc::clone(&self.targets);
        let macros = self.declared.macros.iter();
        self.known.declared = macros.map(|m| (m.span.start, m.span.end)).collect();
    }

    /// Remembers what the patches of the program fix.
    pub fn set_targets(&mut self, targets: Targets) {
        self.targets = Rc::new(targets);
        self.renew();
    }

    /// Adds functions, types and constants that macros have made in these files.
    pub fn add_made(&mut self, trees: &[Tree]) {
        self.declared.add_made(trees);
        self.renew();
    }

    /// How many tests are known now.
    pub fn tests_before(&self) -> TestsBefore {
        self.declared.tests_before()
    }

    /// Some words of tests can be macros. When it is known where, reads the files of the last
    /// `declare` again: their groups and tests can be other ones. A file with an error stays as it
    /// was, expanding it will tell about the error.
    pub fn redo_tests(
        &mut self,
        before: TestsBefore,
        sources: &Sources,
        files: &[usize],
        trees: &[Tree],
    ) {
        if !self.declared.has_words() {
            return;
        }
        let read = files.iter().zip(trees).map(|(file, tree)| {
            let file = &sources.files()[*file];
            let mut part = Part::new(&file.text, file.start);
            part.macros = Macros::Known(&self.known);
            part.spin = file.home();
            part.read().map_or_else(|_| tree.clone(), |read| read.tree)
        });
        let trees: Vec<Tree> = read.collect();
        self.declared.redo_tests(before, &trees);
        self.renew();
    }

    /// Errors in `use` of modules in these files.
    pub fn wrong_uses(&self, sources: &Sources, trees: &[Tree]) -> Vec<Error> {
        self.declared.wrong_uses(trees, sources, false)
    }

    /// The modules around the macro with this number and whether only its package sees it. A macro of
    /// a mixin or of a file has none.
    pub fn module_of(&self, id: usize) -> Option<(String, bool)> {
        let home = &self.known.names.homes[id];
        let is_there = !home.in_mixin && !home.path.is_empty();
        is_there.then(|| (home.path.join("::"), home.is_internal))
    }

    /// The macros that can be called after `Shop.` in the console or at a `debugger`.
    pub fn names_after(&self, path: &[&str], stop: Option<&ast::Stop>) -> Vec<String> {
        let names = &self.known.names;
        let spin = stop.and_then(|stop| stop.spin);
        let place = names::Place {
            path: stop.map_or(&[], |stop| &stop.modules),
            spin,
            file: INPUTS,
        };
        let path: Vec<String> = path.iter().map(ToString::to_string).collect();
        let Found::Here(module) = names.path(place, &path) else {
            return Vec::new();
        };
        let body = names.bodies.get(&module).filter(|_| !module.is_empty());
        let macros = body.into_iter().flat_map(|body| &body.macros);
        let open = macros.filter(|(_, id)| !names.is_closed(**id, spin));
        open.map(|(name, _)| name.clone()).collect()
    }

    /// The macros that can be called by the bare name there. The ones of mixins are here too.
    pub fn bare_names(&self, stop: Option<&ast::Stop>) -> Vec<String> {
        let names = &self.known.names;
        let file = stop.map_or(INPUTS, |stop| stop.file);
        let modules = stop.map_or(&[][..], |stop| &stop.modules);
        let used = names.used.get(&file).into_iter().flatten();
        let own = self.macros().iter().zip(&names.homes).filter(|(_, home)| {
            home.in_mixin || home.path.is_empty() || modules.starts_with(&home.path)
        });
        let own = own.map(|(own, _)| own.name.clone());
        own.chain(used.map(|(name, _)| name.clone())).collect()
    }

    /// The macros of modules with their full names.
    pub fn of_modules(&self) -> Vec<ModuleMacro> {
        self.declared.of_modules()
    }

    /// Reads an input of the console as it is, macros are only recognized.
    pub fn parse_input(&self, text: &str, start: usize, around: Around) -> Result<Tree, Broken> {
        let mut names = macro_names(text);
        names.extend(self.declared.macros.iter().map(|known| known.name.clone()));
        let part = || {
            let mut part = Part::new(text, start);
            part.locals = around.vars;
            part.stop = around.stop;
            part.file = INPUTS;
            part
        };
        let is_used = self.known.names.used.contains_key(&INPUTS) || around.stop.is_some();
        let tree = read_unsure(&names, is_used, part)?.tree;
        match tree.body.last().and_then(fields_to_come) {
            Some(error) => Err(Broken {
                errors: vec![error],
                unfinished: true,
            }),
            None => Ok(tree),
        }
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
        let before = self.clone();
        let is_patch = |expr: &&ast::Expr| matches!(expr.kind, ExprKind::Patch(_));
        if let Some(patch) = trees[0].body.iter().find(is_patch) {
            return Err(vec![Error {
                span: patch.span,
                message: "`patch` is only allowed in a file of the project".into(),
            }]);
        }
        self.declare_from(sources, &trees, around.vars, true)?;
        let wrong = self.declared.wrong_uses(&trees, sources, true);
        if !wrong.is_empty() {
            *self = before;
            return Err(wrong);
        }
        if self.declared.macros.is_empty() {
            let [tree] = trees;
            return Ok(tree);
        }
        sources.macros = self.of_modules();
        let file = sources.files().len() - 1;
        let start = sources.files()[file].start;
        let place = Place {
            text: &sources.files()[file].text,
            start,
            is_example: false,
            is_input: true,
        };
        let (text, expansion, tree) = self.text_of(sources, place, around, env)?;
        self.add_made(std::slice::from_ref(&tree));
        if expansion.layers.is_empty() {
            return Ok(tree);
        }
        sources.add_expanded(text, expansion);
        self.finish(sources, sources.files().len() - 1, around, true)
    }

    /// Expands macros in the file with this number and parses the result. If there is nothing to
    /// expand, this is the tree of the file itself. Otherwise the new text is the last one of
    /// `sources`, and `finish` gives its tree when everything that macros have made is known.
    pub fn expand(
        &self,
        sources: &mut Sources,
        file: usize,
        around: Around,
        env: &mut Env,
    ) -> Result<Tree, Vec<Error>> {
        let file = &sources.files()[file];
        let place = Place {
            text: &file.text,
            start: file.start,
            is_example: false,
            is_input: false,
        };
        let (text, expansion, tree) = self.text_of(sources, place, around, env)?;
        if !expansion.layers.is_empty() {
            sources.add_expanded(text, expansion);
        }
        Ok(tree)
    }

    /// Expands an input typed at a `debugger`, it is the last text of `sources`.
    pub fn expand_input(
        &self,
        sources: &mut Sources,
        around: Around,
        env: &mut Env,
    ) -> Result<Tree, Vec<Error>> {
        let input = sources.files().len() - 1;
        let tree = self.expand(sources, input, around, env)?;
        let last = sources.files().len() - 1;
        if last == input {
            return Ok(tree);
        }
        self.finish(sources, last, around, false)
    }

    /// The tree of an expanded text where names from `quote` have the meaning that they have next
    /// to the macro. `file` is the number of the text.
    pub fn finish(
        &self,
        sources: &Sources,
        file: usize,
        around: Around,
        is_input: bool,
    ) -> Result<Tree, Vec<Error>> {
        let file = &sources.files()[file];
        let expansion = file.expansion.as_ref().expect("the text is expanded");
        let mut part = Part::new(&file.text, file.start);
        part.locals = around.vars;
        part.stop = around.stop;
        part.macros = Macros::Known(&self.known);
        part.is_expanded = true;
        part.origins = origins(&file.text, file.start, expansion);
        part.file = file_of(is_input, expansion.origin);
        part.spin = file.home();
        let read = part.read();
        read.map(|read| read.tree)
            .map_err(|broken| sources.explain_all(broken.errors))
    }

    /// The text of the file with this number after macros, for a person.
    pub fn shown(
        &self,
        sources: &Sources,
        file: usize,
        env: &mut Env,
    ) -> Result<String, Vec<Error>> {
        let file = &sources.files()[file];
        let place = Place {
            text: &file.text,
            start: file.start,
            is_example: false,
            is_input: false,
        };
        let mut shown = Some(Shown {
            text: file.text.clone(),
            expansion: Expansion {
                origin: file.start,
                layers: Vec::new(),
            },
        });
        let around = Around::default();
        let (text, expansion, _) = self.steps(sources, place, around, env, &mut shown)?;
        let shown = shown.expect("it is only changed");
        if expansion.layers.is_empty() {
            return Ok(shown.text);
        }
        let base = sources.next_start();
        let plain = origins(&text, base, &expansion);
        let mut part = Part::new(&shown.text, base);
        part.macros = Macros::Known(&self.known);
        part.is_expanded = true;
        part.origins = plain.map(|plain| moved(&plain, &text, &shown.text, base));
        part.file = file.start;
        part.spin = file.home();
        let read = part.read().map_err(|broken| broken.errors)?;
        let mut full = read.full;
        full.sort_by_key(|(span, _)| span.start);
        full.dedup_by_key(|(span, _)| span.start);
        let mut result = String::with_capacity(shown.text.len());
        let mut done = 0;
        for (span, name) in full {
            result.push_str(&shown.text[done..span.start - base]);
            result.push_str(&name);
            done = span.end - base;
        }
        result.push_str(&shown.text[done..]);
        Ok(result)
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
            is_input: false,
        };
        let (text, expansion, tree) = self.text_of(sources, place, Around::default(), env)?;
        if expansion.layers.is_empty() {
            return Ok(tree);
        }
        sources.add_expanded(text, expansion);
        // An example declares nothing, so everything is known already.
        let file = &sources.files()[sources.files().len() - 1];
        let expansion = file.expansion.as_ref().expect("the text is expanded");
        let mut part = Part::new(&file.text, file.start);
        part.macros = Macros::Known(&self.known);
        part.is_expanded = true;
        part.is_example = true;
        part.origins = origins(&file.text, file.start, expansion);
        part.file = sources.file(start).start;
        part.spin = file.home();
        let read = part.read();
        read.map(|read| read.tree)
            .map_err(|broken| sources.explain_all(broken.errors))
    }

    fn text_of(
        &self,
        sources: &Sources,
        written: Place,
        around: Around,
        env: &mut Env,
    ) -> Result<(String, Expansion, Tree), Vec<Error>> {
        self.steps(sources, written, around, env, &mut None)
    }

    /// Expands macros while there are calls. `shown` goes through the same steps.
    fn steps(
        &self,
        sources: &Sources,
        written: Place,
        around: Around,
        env: &mut Env,
        shown: &mut Option<Shown>,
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
        let file = sources.file(start).start;
        let frame = Frame {
            written,
            around,
            file: file_of(written.is_input, file),
            spin: sources.home(start),
        };
        loop {
            let step = expansion.layers.len();
            let now = Text {
                text: &text,
                base,
                expansion: &expansion,
            };
            let known = self.known_after(&expansion.layers, start, written.text.len(), base);
            let mut own = frame.part(&text, base, &known, step);
            let plain = origins(&text, base, &expansion);
            own.origins.clone_from(&plain);
            let read = own.read().map_err(|broken| {
                let errors = broken.errors.into_iter();
                errors
                    .map(|error| explained(&now, error))
                    .collect::<Vec<_>>()
            })?;
            let declared = self.declarations(step, start, &text);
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
            let (new, layer) = self.step(&now, &read.calls, &declared, (sources, false), env)?;
            if let Some(shown) = shown {
                let layers = &shown.expansion.layers;
                let known = self.known_after(layers, start, written.text.len(), base);
                let mut own = frame.part(&shown.text, base, &known, step);
                own.origins = plain.map(|plain| moved(&plain, &text, &shown.text, base));
                let read = own.read().map_err(|broken| broken.errors)?;
                let now = Text {
                    text: &shown.text,
                    base,
                    expansion: &shown.expansion,
                };
                // The macros have already said everything.
                let env = &mut Env {
                    log: &mut std::io::sink(),
                    files: env.files,
                };
                let (new, layer) = self.step(&now, &read.calls, &declared, (sources, true), env)?;
                shown.text = new;
                shown.expansion.layers.push(layer);
            }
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
    fn declarations(&self, step: usize, start: usize, text: &str) -> Vec<Span> {
        if step > 0 {
            return Vec::new();
        }
        let all = self.known.declared.iter();
        let own = all.filter(|(at, _)| (start..=start + text.len()).contains(*at));
        let mut own: Vec<Span> = own
            .map(|(at, end)| {
                // `internal` before it goes away too.
                let before = &text[..at - start];
                let word = before
                    .trim_end_matches([' ', '\t'])
                    .strip_suffix("internal");
                let is_internal = word.is_some_and(|before| {
                    self.declared.is_internal(*at) && !before.ends_with(char::is_alphanumeric)
                });
                Span {
                    start: word
                        .filter(|_| is_internal)
                        .map_or(*at, |before| start + before.len()),
                    end: *end,
                }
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
                        id: call.id,
                        names: std::mem::take(&mut built.names),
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
        let spin = sources.home(now.expansion.origin);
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
            return self
                .shown_call(now, call, &builder, &quotes)
                .map_err(failed);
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
    fn shown_call(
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
            ..Built::default()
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

/// What is the same at all steps.
struct Frame<'a> {
    written: Place<'a>,
    around: Around<'a>,
    file: usize,
    spin: Option<usize>,
}

impl<'a> Frame<'a> {
    fn part<'t>(&self, text: &'t str, base: usize, known: &'t Known, step: usize) -> Part<'t>
    where
        'a: 't,
    {
        let mut part = Part::new(text, base);
        part.locals = self.around.vars;
        part.stop = self.around.stop;
        part.macros = Macros::Known(known);
        part.is_expanded = step > 0;
        part.is_example = self.written.is_example;
        part.file = self.file;
        part.spin = self.spin;
        part
    }
}

/// The text for a person at one of the steps.
struct Shown {
    text: String,
    expansion: Expansion,
}

/// The file whose `use` the code sees.
fn file_of(is_input: bool, file: usize) -> usize {
    if is_input { INPUTS } else { file }
}

/// Which macro wrote every name of the text. `None` if there are no such names.
fn origins(text: &str, base: usize, expansion: &Expansion) -> Option<Origins> {
    if expansion.layers.iter().all(|layer| layer.calls.is_empty()) {
        return None;
    }
    let places = name_places(text, base).into_iter();
    let found = places.filter_map(|at| Some((at, expansion.origin(at - base)?)));
    Some(Rc::new(found.collect()))
}

/// The same for the text for a person: it has the same names in the same order.
fn moved(origins: &Origins, text: &str, shown: &str, base: usize) -> Origins {
    let places = name_places(text, base).into_iter();
    let places = places.zip(name_places(shown, base));
    let found = places.filter_map(|(at, new)| Some((new, *origins.get(&at)?)));
    Rc::new(found.collect())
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
        Stop::Exit { .. } | Stop::Shown | Stop::Output(_) => {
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

/// `struct Box(T)` typed as the last line: one capital letter is a parameter, and fields come next.
/// In a file they are already there.
fn fields_to_come(last: &ast::Expr) -> Option<Error> {
    let ExprKind::Class(class) = &last.kind else {
        return None;
    };
    let inside = class.fields.first().filter(|_| class.is_wrapper)?;
    let ast::TypeKind::Named { path, args } = &inside.ty.kind else {
        return None;
    };
    let is_letter = path.len() == 1 && path[0].len() == 1 && args.is_empty();
    // The body is empty, so nothing stands after the parenthesis.
    let is_short = last.span.end <= inside.span.end + 1;
    (is_letter && is_short).then(|| Error {
        span: last.span,
        message: format!("`struct {}({})` needs fields", class.name, path[0]),
    })
}
