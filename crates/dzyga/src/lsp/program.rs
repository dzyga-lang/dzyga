//! One program in the editor: a project or a single file.

use std::collections::BTreeMap;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use dzyga_ir::lower_seeing;
use dzyga_macro::Expander;
use dzyga_spins::Cache;
use dzyga_syntax::{Error, Sources, Span, TokenKind, Tree, lex_at};

use super::inside;
use super::json::Json;
use super::place::{moved, range};
use crate::docs::Docs;
use crate::docs::look::{Seen, Types};
use crate::project::{Project, SPINFILE, Wrong};

/// How long macros of one program can work.
const LIMIT: Duration = Duration::from_secs(5);

/// An error or a warning in a file.
#[derive(Clone, Debug)]
pub struct Problem {
    /// The real path.
    pub path: PathBuf,
    pub range: Json,
    pub message: String,
    pub is_warning: bool,
}

/// What is known about the name under the cursor. `P` is a path or an address.
pub struct Answer<P = String> {
    /// Files with declarations and the places in them.
    pub places: Vec<(P, Json)>,
    /// The place of the name itself.
    pub word: Json,
    pub text: Option<String>,
}

#[derive(Default)]
pub struct Program {
    pub problems: Vec<Problem>,
    /// The last version without errors in the syntax. If there was none, everything that could be
    /// parsed.
    parsed: Option<Parsed>,
    /// Folders of the spins that the program has.
    spins: Vec<PathBuf>,
}

struct Parsed {
    sources: Sources,
    trees: Vec<Tree>,
    macros: Expander,
    types: Types,
    /// Every file is here.
    is_whole: bool,
}

impl Program {
    /// Whether the program has files of the project with this root.
    pub fn needs(&self, root: &Path) -> bool {
        self.spins.iter().any(|spin| spin == root)
    }

    /// Checks the program again. `open` is the texts from the editor, other programs can have some
    /// of them.
    pub fn check(&mut self, root: Option<&Path>, open: &BTreeMap<PathBuf, String>) {
        let has_old = self.parsed.as_ref().is_some_and(|parsed| parsed.is_whole);
        // The compiler can have a mistake too. The reason goes to the error stream, and the editor
        // keeps what it had.
        let checked = catch_unwind(AssertUnwindSafe(|| check(root, open)));
        let Ok((problems, parsed, spins)) = checked else {
            return;
        };
        // Nobody edits a downloaded spin, and it has no `Spinfile.lock` for its own spins. The
        // project that needs it shows what is wrong.
        let cache = Cache::find().ok();
        let is_downloaded = root.is_some_and(|root| cache.is_some_and(|c| c.owner(root).is_some()));
        self.problems = if is_downloaded { Vec::new() } else { problems };
        self.spins = spins;
        // The compiler was given full paths, and near the code they only take place.
        let folder = root.or_else(|| open.keys().next()?.parent());
        if let Some(folder) = folder.and_then(Path::to_str) {
            for problem in &mut self.problems {
                problem.message = problem.message.replace(&format!("{folder}/"), "");
            }
        }
        if parsed.is_some() {
            self.parsed = parsed;
        } else if !has_old
            && let Ok(parsed) = catch_unwind(AssertUnwindSafe(|| parse_good(root, open)))
        {
            self.parsed = Some(parsed);
        }
    }

    /// What the name in this place of a file means. `current` gives the text of an open file.
    pub fn look<'t>(
        &'t self,
        path: &Path,
        at: usize,
        current: &dyn Fn(&Path) -> Option<&'t str>,
    ) -> Option<Answer<PathBuf>> {
        let found = catch_unwind(AssertUnwindSafe(|| self.find(path, at, current)));
        found.ok().flatten()
    }

    fn find<'t>(
        &'t self,
        path: &Path,
        at: usize,
        current: &dyn Fn(&Path) -> Option<&'t str>,
    ) -> Option<Answer<PathBuf>> {
        let parsed = self.parsed.as_ref()?;
        let sources = &parsed.sources;
        let file = sources
            .files()
            .iter()
            .find(|file| Path::new(&file.name) == path)?;
        let text = current(path)?;
        // The word is looked for in the new text, and its meaning is known in the old one.
        let word = if text == file.text {
            at
        } else {
            let word = word_at(text, at)?;
            moved(text, &file.text, word)?.start
        };
        let docs = Docs::new(sources, &parsed.trees, &parsed.macros, None);
        let seen = Seen {
            sources,
            trees: &parsed.trees,
            types: &parsed.types,
        };
        let found = docs.look(seen, file.start + word)?;
        let shown = |span: Span| {
            let file = sources.file(span.start);
            let path = PathBuf::from(&file.name);
            let new = current(&path).unwrap_or(&file.text);
            let place = moved(&file.text, new, inside(span, file.start))?;
            Some((path, range(new, place.start, place.end)))
        };
        Some(Answer {
            places: found
                .places
                .iter()
                .filter_map(|span| shown(*span))
                .collect(),
            word: shown(found.word)?.1,
            text: found.text,
        })
    }
}

/// The name in this place, also in a string.
fn word_at(text: &str, at: usize) -> Option<std::ops::Range<usize>> {
    let is_part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '?' | '!');
    let start = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_part(*c))
        .last()
        .map_or(at, |(start, _)| start);
    let end = text[at..]
        .find(|c| !is_part(c))
        .map_or(text.len(), |len| at + len);
    let tokens = lex_at(&text[start..end], 0).tokens;
    let is_name = matches!(
        tokens.first()?.kind,
        TokenKind::Name(_) | TokenKind::Const(_)
    );
    is_name.then_some(start..end)
}

/// Everything that `dzyga check` would show, and the program if its syntax is correct.
fn check(
    root: Option<&Path>,
    open: &BTreeMap<PathBuf, String>,
) -> (Vec<Problem>, Option<Parsed>, Vec<PathBuf>) {
    let (mut project, wrong) = Project::read_open(root, open);
    let spins = mem::take(&mut project.spins);
    if !wrong.is_empty() {
        let problems = wrong.into_iter().flat_map(|wrong| match wrong {
            Wrong::File(path, reason) => vec![Problem {
                path,
                range: range("", 0, 0),
                message: format!("could not read the file: {reason}"),
                is_warning: false,
            }],
            Wrong::Spinfile(errors) => problems(&project.sources, errors, false),
        });
        return (problems.collect(), None, spins);
    }
    // `Spinfile` alone in the editor is not a program.
    let is_spinfile = |path: &PathBuf| path.file_name().is_some_and(|name| name == SPINFILE);
    if root.is_none() && open.keys().all(is_spinfile) {
        let errors = dzyga_syntax::parse_spinfile(&project.sources.files()[0].text);
        let errors = errors.err().unwrap_or_default();
        return (problems(&project.sources, errors, false), None, spins);
    }
    let opened = with_limit(&mut project, |project| project.open(&mut std::io::sink()));
    let (trees, macros) = match opened {
        Ok(opened) => opened,
        Err(errors) => return (problems(&project.sources, errors, false), None, spins),
    };
    let mut lowered = lower_seeing(&trees, project.is_real(), &project.sources);
    let sources = project.sources;
    let types = Types::new(&sources, mem::take(&mut lowered.seen));
    let mut found = problems(&sources, mem::take(&mut lowered.warnings), true);
    if let Err(errors) = lowered.checked() {
        found.extend(problems(&sources, errors, false));
    }
    let parsed = Parsed {
        sources,
        trees,
        macros,
        types,
        is_whole: true,
    };
    (found, Some(parsed), spins)
}

/// Only the files without errors in the syntax.
fn parse_good(root: Option<&Path>, open: &BTreeMap<PathBuf, String>) -> Parsed {
    let (mut project, _) = Project::read_open(root, open);
    let (trees, macros, _) = with_limit(&mut project, |project| {
        project.open_good(&mut std::io::sink())
    });
    let lowered = lower_seeing(&trees, project.is_real(), &project.sources);
    Parsed {
        types: Types::new(&project.sources, lowered.seen),
        sources: project.sources,
        trees,
        macros,
        is_whole: false,
    }
}

/// Runs code that expands macros and stops a macro that takes too long.
fn with_limit<T>(project: &mut Project, code: impl FnOnce(&mut Project) -> T) -> T {
    let stop = Arc::new(AtomicBool::new(false));
    project.files.stop_with(stop.clone());
    let (done, wait) = channel::<()>();
    thread::scope(|scope| {
        scope.spawn(move || {
            let mut left = LIMIT;
            while wait.recv_timeout(left) == Err(RecvTimeoutError::Timeout) {
                stop.store(true, Ordering::Relaxed);
                // The macro that has stopped clears the flag, and there can be others.
                left = Duration::from_millis(50);
            }
        });
        let result = code(project);
        drop(done);
        result
    })
}

fn problems(sources: &Sources, errors: Vec<Error>, is_warning: bool) -> Vec<Problem> {
    let errors = sources.explain_all(errors).into_iter().map(|error| {
        let Error { span, message } = error;
        let file = sources.file(span.start);
        let text = &file.text;
        let start = (span.start - file.start).min(text.len());
        // Like in the terminal, only the first line is underlined, and at least one letter.
        let line = text[start..].split(['\n', '\r']).next().unwrap_or("");
        let one = line.chars().next().map_or(0, char::len_utf8);
        let end = (span.end.max(span.start) - file.start).min(start + line.len());
        Problem {
            path: PathBuf::from(&file.name),
            range: range(text, start, end.max(start + one)),
            message,
            is_warning,
        }
    });
    errors.collect()
}
