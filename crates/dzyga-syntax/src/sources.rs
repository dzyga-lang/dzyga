use std::borrow::Cow;
use std::collections::HashSet;

use crate::names::Origin;
use crate::parser::timers::plain_names;
use crate::{Error, MARK, Span, Spinfile, Version};

/// The texts of all files of the program. They stand on one ruler one after another, and `Span`
/// is a place on it, not in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    files: Vec<SourceFile>,
    /// Environments the program can start in, from `Spinfile`.
    pub environments: Vec<String>,
    /// All spins of the program. The ones that a spin needs stand before it.
    pub spins: Vec<Spin>,
    /// Numbers of the spins from the `Spinfile` of the project itself.
    pub uses: Vec<usize>,
    /// Numbers of the spins that cannot have dynamic code: `allow_dynamic false`.
    pub no_dynamic: Vec<usize>,
    /// The macros of modules: `use` and errors need them after they are gone from the program.
    pub macros: Vec<ModuleMacro>,
    pub patches: Patches,
}

/// What is known about patches outside of the code.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Patches {
    /// From `Spinfile.lock`.
    pub locked: Vec<LockedPatch>,
    /// There are other programs in the repository: a patch for a spin that is not here can be for
    /// them.
    pub is_shared: bool,
    /// The folder with the patches if the project is a member of a repository.
    pub top: Option<String>,
}

/// The code of a method that has a patch, as it was when the patch was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LockedPatch {
    /// `Http::Client#read_body`
    pub name: String,
    pub code: String,
}

/// A macro declared directly in a module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleMacro {
    /// The modules around: `Spec::Matchers` is two names.
    pub module: Vec<String>,
    pub name: String,
    /// Its place among the files.
    pub name_span: Span,
    pub is_internal: bool,
    pub spin: Option<usize>,
}

/// A package that the program takes from another folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spin {
    /// `http_client`
    pub name: String,
    /// `HttpClient`, all its code is there.
    pub module: String,
    /// The name in the first `Spinfile` that needs it.
    pub place: Span,
    /// Environments from its own `Spinfile`.
    pub environments: Vec<String>,
    /// Numbers of the spins from its own `Spinfile`.
    pub uses: Vec<usize>,
    /// Known only if the program has patches.
    pub version: Option<Version>,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            environments: Spinfile::default().environments,
            spins: Vec::new(),
            uses: Vec::new(),
            no_dynamic: Vec::new(),
            macros: Vec::new(),
            patches: Patches::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFile {
    /// The name that we show to a person.
    pub name: String,
    pub text: String,
    /// Where the file starts on the ruler.
    pub start: usize,
    /// The `# dynamic` line, if the file has it: types in such a file are not checked.
    pub dynamic: Option<Span>,
    /// Set for the text of a file after its macros were expanded. It is shown as the file itself.
    pub expansion: Option<Expansion>,
    /// The number of the spin that the file is from. `None` for a file of the project itself.
    pub spin: Option<usize>,
    /// The number of the spin whose methods this file of the project fixes: names in it mean the
    /// same as in the spin.
    pub fixes: Option<usize>,
    /// The file is from the root of the repository, and the project is its member.
    pub is_common: bool,
}

impl SourceFile {
    /// The spin whose names the code sees.
    pub fn home(&self) -> Option<usize> {
        self.spin.or(self.fixes)
    }
}

/// How the text of a file was made from the file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Expansion {
    /// Where the file itself starts.
    pub origin: usize,
    /// From the first step to the last one.
    pub layers: Vec<Layer>,
}

/// One step: every call of a macro in the old text was replaced with its result. All places are
/// counted from the start of the text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layer {
    /// Parts of the old text that are in the new one, in the order of the new text.
    pub copies: Vec<Copied>,
    /// In the order of the text.
    pub calls: Vec<Expanded>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Copied {
    /// The place in the new text.
    pub start: usize,
    pub len: usize,
    /// The place in the old text.
    pub from: usize,
}

/// The result of one call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expanded {
    pub name: String,
    /// The number of the macro.
    pub id: usize,
    /// Names from `$(...)` in the result: they belong to the code of the call.
    pub names: Vec<Span>,
    /// The place of the result in the new text.
    pub place: Span,
    /// The name and the arguments of the call in the old text.
    pub head: Span,
    /// Where the call ends together with its block.
    pub end: usize,
}

impl Layer {
    /// The place in the old text and the macro that made this code, if one did.
    pub fn old(&self, span: Span) -> (Span, Option<&str>) {
        let last = span.end.saturating_sub(1).max(span.start);
        let (first_call, last_call) = (self.call(span.start), self.call(last));
        if let (Some(a), Some(b)) = (first_call, last_call)
            && std::ptr::eq(a, b)
        {
            // The part of the call that `$` has put here.
            let part = self.copy(span.start);
            if let Some(part) = part.filter(|part| last < part.start + part.len) {
                return (part.old(span), None);
            }
            return (a.head, Some(&a.name));
        }
        let start = match first_call {
            Some(call) => call.head.start,
            None => self.old_place(span.start),
        };
        let end = match last_call {
            Some(call) => call.end,
            None if span.end == span.start => start,
            None => self.old_place(last) + (span.end - last),
        };
        let end = end.max(start);
        (Span { start, end }, None)
    }

    /// Where something outside calls is in the new text.
    pub fn new_place(&self, at: usize) -> Option<usize> {
        let is_there = |part: &&Copied| (part.from..part.from + part.len).contains(&at);
        let mut parts = self.copies.iter().filter(is_there);
        let part = parts.find(|part| self.call(part.start).is_none())?;
        Some(part.start + (at - part.from))
    }

    fn call(&self, at: usize) -> Option<&Expanded> {
        self.call_number(at).map(|number| &self.calls[number])
    }

    fn call_number(&self, at: usize) -> Option<usize> {
        let after = self.calls.partition_point(|call| call.place.start <= at);
        let number = after.checked_sub(1)?;
        (at < self.calls[number].place.end).then_some(number)
    }

    fn copy(&self, at: usize) -> Option<&Copied> {
        let after = self.copies.partition_point(|part| part.start <= at);
        let part = &self.copies[after.checked_sub(1)?];
        (at < part.start + part.len).then_some(part)
    }

    /// The old place of something outside calls. The end of a part is here too.
    fn old_place(&self, at: usize) -> usize {
        let after = self.copies.partition_point(|part| part.start <= at);
        let Some(part) = after.checked_sub(1).map(|i| &self.copies[i]) else {
            return self.copies.first().map_or(0, |part| part.from);
        };
        part.from + (at - part.start).min(part.len)
    }
}

impl Copied {
    fn old(&self, span: Span) -> Span {
        Span {
            start: self.from + (span.start - self.start),
            end: self.from + (span.end - self.start),
        }
    }
}

impl Expansion {
    /// The place in the file itself and the macro that made this code. `span` is counted from the
    /// start of the text, the answer from the start of the ruler.
    pub fn place(&self, mut span: Span) -> (Span, Option<&str>) {
        let mut name = None;
        for layer in self.layers.iter().rev() {
            let (old, macro_name) = layer.old(span);
            span = old;
            name = name.or(macro_name);
        }
        let span = Span {
            start: self.origin + span.start,
            end: self.origin + span.end,
        };
        (span, name)
    }

    /// Which macro wrote the code at this place, if one did. A part that `$` has put there belongs
    /// to the code of the call. `at` is counted from the start of the text.
    pub fn origin(&self, mut at: usize) -> Option<Origin> {
        for (step, layer) in self.layers.iter().enumerate().rev() {
            let Some(number) = layer.call_number(at) else {
                at = layer.old_place(at);
                continue;
            };
            let call = &layer.calls[number];
            if let Some(part) = layer.copy(at) {
                at = part.from + (at - part.start);
            } else if call
                .names
                .iter()
                .any(|name| (name.start..name.end).contains(&at))
            {
                at = call.head.start;
            } else {
                return Some(Origin {
                    id: call.id,
                    call: (step, number),
                });
            }
        }
        None
    }
}

/// The text without what makes names of variables from macros special.
pub fn without_marks(text: &str) -> Cow<'_, str> {
    if !text.contains(MARK) {
        return Cow::Borrowed(text);
    }
    let mut clean = String::with_capacity(text.len());
    let mut parts = text.split(MARK);
    clean.push_str(parts.next().unwrap_or_default());
    for part in parts {
        clean.push_str(part.trim_start_matches(|c: char| c.is_ascii_digit()));
    }
    Cow::Owned(clean)
}

/// The line that makes a file dynamic.
const DYNAMIC: &str = "# dynamic";

/// Where `# dynamic` is: only in the first line, or in the second if the first one starts with
/// `#!`.
fn dynamic_line(text: &str) -> Option<Span> {
    let first = text.split('\n').next().unwrap_or_default();
    let start = if first.starts_with("#!") {
        first.len() + 1
    } else {
        0
    };
    let line = text.get(start..)?.split('\n').next()?;
    (line.trim_end() == DYNAMIC).then_some(Span {
        start,
        end: start + DYNAMIC.len(),
    })
}

impl Sources {
    /// One file, it starts at zero.
    pub fn one(name: impl Into<String>, text: impl Into<String>) -> Self {
        let mut sources = Self::default();
        sources.add(name, text);
        sources
    }

    /// Puts a file after the others.
    pub fn add(&mut self, name: impl Into<String>, text: impl Into<String>) {
        self.add_of(None, name, text);
    }

    /// Puts a file of this spin after the others.
    pub fn add_of(
        &mut self,
        spin: Option<usize>,
        name: impl Into<String>,
        text: impl Into<String>,
    ) {
        let start = self.next_start();
        let text = text.into();
        let dynamic = dynamic_line(&text).map(|line| Span {
            start: start + line.start,
            end: start + line.end,
        });
        self.files.push(SourceFile {
            name: name.into(),
            text,
            start,
            dynamic,
            expansion: None,
            spin,
            fixes: None,
            is_common: false,
        });
    }

    /// Puts the text of a file with expanded macros after everything else. The name and the
    /// `# dynamic` line are the ones of the file.
    pub fn add_expanded(&mut self, text: String, expansion: Expansion) {
        let start = self.next_start();
        let file = self.file(expansion.origin);
        self.files.push(SourceFile {
            name: file.name.clone(),
            text,
            start,
            dynamic: file.dynamic,
            expansion: Some(expansion),
            spin: file.spin,
            fixes: file.fixes,
            is_common: file.is_common,
        });
    }

    /// The place that a person sees, and the macro if its code is there.
    pub fn place(&self, span: Span) -> (Span, Option<&str>) {
        if self.files.is_empty() {
            return (span, None);
        }
        let file = self.file(span.start);
        match &file.expansion {
            None => (span, None),
            Some(expansion) => expansion.place(Span {
                start: span.start - file.start,
                end: span.end.max(span.start) - file.start,
            }),
        }
    }

    /// The error found before the start of the program as a person sees it: the code of a macro is
    /// shown at its call, and the macro is named.
    pub fn explain(&self, mut error: Error) -> Error {
        let (span, name) = self.place(error.span);
        error.span = span;
        if let Some(name) = name {
            error.message = format!("{} (in the code of macro `{name}`)", error.message);
        }
        let message = without_marks(&error.message);
        error.message = plain_names(&message).into_owned();
        error
    }

    /// The same for several errors. A macro can put one piece of code into several places, and an
    /// error in it is still one.
    pub fn explain_all(&self, errors: Vec<Error>) -> Vec<Error> {
        let mut seen = HashSet::new();
        let errors = errors.into_iter().map(|error| self.explain(error));
        errors
            .filter(|error| seen.insert((error.span.start, error.span.end, error.message.clone())))
            .collect()
    }

    /// Tells that the file with this number is from this spin.
    pub fn set_spin(&mut self, file: usize, spin: usize) {
        self.files[file].spin = Some(spin);
    }

    /// The spin whose code is at this place.
    pub fn spin(&self, at: usize) -> Option<usize> {
        self.file(at).spin
    }

    /// Tells that patches in the file with this number are for this spin.
    pub fn set_fixes(&mut self, file: usize, spin: usize) {
        self.files[file].fixes = Some(spin);
    }

    /// Tells that the last file is from the root of the repository.
    pub fn set_common(&mut self) {
        if let Some(file) = self.files.last_mut() {
            file.is_common = true;
        }
    }

    /// The spin whose names the code at this place sees.
    pub fn home(&self, at: usize) -> Option<usize> {
        self.file(at).home()
    }

    /// Where the next file will start.
    pub fn next_start(&self) -> usize {
        // An extra byte separates the end of one file from the start of the next.
        let last = self.files.last();
        last.map_or(0, |last| last.start + last.text.len() + 1)
    }

    /// Adds the files of another version of the program. A file that has not changed is not added
    /// again. The answer is where each file of the other version starts here.
    pub fn adopt(&mut self, other: &Self) -> Vec<usize> {
        let mut starts: Vec<usize> = Vec::new();
        for file in &other.files {
            let mut new = file.clone();
            if let Some(expansion) = &mut new.expansion {
                // Expanded files go after the ones that they are made from.
                let origin = other
                    .files
                    .partition_point(|file| file.start <= expansion.origin)
                    - 1;
                expansion.origin = starts[origin] + (expansion.origin - other.files[origin].start);
            }
            let same = self.files.iter().rev().find(|known| {
                known.name == new.name && known.text == new.text && known.expansion == new.expansion
            });
            if let Some(same) = same {
                starts.push(same.start);
                continue;
            }
            new.start = self.next_start();
            new.dynamic = new.dynamic.map(|line| Span {
                start: new.start + (line.start - file.start),
                end: new.start + (line.end - file.start),
            });
            // The `# dynamic` line of an expanded file is in the file itself.
            if new.expansion.is_some() {
                new.dynamic = file.dynamic;
            }
            starts.push(new.start);
            self.files.push(new);
        }
        starts
    }

    pub fn files(&self) -> &[SourceFile] {
        &self.files
    }

    /// The file that contains this place.
    pub fn file(&self, at: usize) -> &SourceFile {
        let after = self.files.partition_point(|file| file.start <= at);
        &self.files[after - 1]
    }

    /// The line and column of this place in its file, from one. The column is counted in
    /// characters.
    pub fn line_col(&self, at: usize) -> (usize, usize) {
        let (Span { start: at, .. }, _) = self.place(Span { start: at, end: at });
        let file = self.file(at);
        let before = &file.text[..at - file.start];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = before.matches('\n').count() + 1;
        (line, before[line_start..].chars().count() + 1)
    }

    /// The code that stands at this place.
    pub fn text(&self, span: Span) -> &str {
        let file = self.file(span.start);
        &file.text[span.start - file.start..span.end - file.start]
    }
}
