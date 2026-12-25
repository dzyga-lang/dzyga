//! Examples from comments above declarations: each one becomes a test. A wrong example fails alone
//! and does not get in the way of other tests.

use std::collections::HashMap;
use std::io::{self, Write};

use dzyga_ir::{Lowered, Program};
use dzyga_macro::{Env, Expander};
use dzyga_syntax::ast::{Example, Expr, ExprKind, Test, TestOptions};
use dzyga_syntax::docs::{Comment, CommentPart, DeclaredKind, declarations, example_code};
use dzyga_syntax::{Error, Span, Tree, check_last};

use super::lower;
use crate::project::Project;
use crate::{Show, finish};

/// Parses and checks all files together with the examples in them.
pub fn compile(project: &mut Project, show: Show) -> Result<Program, ()> {
    let log: &mut dyn Write = match show {
        Show::Nothing => &mut io::sink(),
        Show::All | Show::IfBroken => &mut io::stderr(),
    };
    let (mut trees, macros) = project.open(log).map_err(|errors| {
        if show != Show::Nothing {
            project.show(errors);
        }
    })?;
    add(project, &mut trees, &macros, log);
    let lowered = lower_examples(project, &mut trees);
    finish(project, lowered, show)
}

/// An example that is not parsed yet.
struct Found {
    /// The full name of the declaration.
    name: String,
    code: String,
    /// Where the code is.
    start: usize,
    /// The number of the expression in the file that the test will stand before.
    top: usize,
}

/// Puts the examples of each file before the declarations they belong to.
fn add(project: &mut Project, trees: &mut Vec<Tree>, macros: &Expander, log: &mut dyn Write) {
    // Files of spins stand before the files of the project.
    let own = project.code().position(|file| file.spin.is_none());
    for file in own.unwrap_or(trees.len())..trees.len() {
        let mut names: HashMap<String, usize> = HashMap::new();
        let mut tests = Vec::new();
        for found in find(project, &trees[file], file, macros) {
            let number = names.entry(found.name.clone()).or_default();
            *number += 1;
            let name = match number {
                1 => format!("doc {}", found.name),
                number => format!("doc {} {number}", found.name),
            };
            tests.push((found.top, parse(project, trees, &found, name, macros, log)));
        }
        let mut tests = tests.into_iter().peekable();
        let old = std::mem::take(&mut trees[file].body);
        let count = old.len();
        for (top, expr) in old.into_iter().enumerate() {
            while let Some((_, test)) = tests.next_if(|(at, _)| *at == top) {
                trees[file].body.push(test);
            }
            trees[file].body.push(expr);
        }
        debug_assert!(tests.peek().is_none_or(|(at, _)| *at == count));
        trees[file].body.extend(tests.map(|(_, test)| test));
    }
}

/// The examples of the file with this number, in the order of the text.
fn find(project: &Project, tree: &Tree, file: usize, macros: &Expander) -> Vec<Found> {
    let sources = &project.sources;
    // What a macro has made has no comment of its own.
    let written = |place: usize| {
        let place = Span {
            start: place,
            end: place + 1,
        };
        let (place, made) = sources.place(place);
        made.is_none().then_some(place.start)
    };
    // The full name, where the declaration is in the file itself and what the test stands before.
    let mut all: Vec<(String, usize, usize)> = declarations(tree)
        .into_iter()
        .filter(|declared| {
            let kind = &declared.kind;
            let is_part = matches!(kind, DeclaredKind::Field(_) | DeclaredKind::Variant(_));
            !is_part && !kind.is_private()
        })
        .filter_map(|declared| Some((declared.name, written(declared.start)?, declared.top)))
        .collect();
    // Macros themselves are not in the text any more.
    let start = project.code().nth(file).expect("each tree is a file").start;
    let own = macros.macros().iter();
    let own = own.filter(|one| sources.file(one.span.start).start == start);
    for one in own.filter(|_| tree.start != start) {
        let at = one.span.start;
        let is_after = |expr: &Expr| written(expr.span.start).is_some_and(|start| start > at);
        let top = tree.body.iter().position(is_after);
        all.push((one.name.clone(), at, top.unwrap_or(tree.body.len())));
    }
    all.sort_by_key(|(_, start, top)| (*top, *start));
    let mut found = Vec::new();
    for (name, start, top) in all {
        let parts = Comment::above(sources, start).map(|comment| comment.parts());
        for part in parts.unwrap_or_default() {
            if let CommentPart::Code(lines) = part {
                let (code, start) = example_code(sources, &lines);
                found.push(Found {
                    name: name.clone(),
                    code,
                    start,
                    top,
                });
            }
        }
    }
    found
}

fn parse(
    project: &mut Project,
    trees: &mut Vec<Tree>,
    found: &Found,
    name: String,
    macros: &Expander,
    log: &mut dyn Write,
) -> Expr {
    let env = &mut Env {
        log,
        files: &project.files,
    };
    let sources = &mut project.sources;
    let parsed = macros.example(sources, &found.code, found.start, env);
    let parsed = parsed.and_then(|tree| {
        // A name from this example can be a function in any file.
        trees.push(tree);
        let checked = check_last(trees);
        let tree = trees.pop().expect("it was just added");
        checked.map(|()| tree)
    });
    let span = Span {
        start: found.start,
        end: found.start + found.code.len(),
    };
    let first = found.code.lines().next().unwrap_or_default().trim_end();
    let name_span = Span {
        start: found.start,
        end: found.start + first.len(),
    };
    let (stubs, body, errors) = match parsed.map(|mut tree| tree.body.pop()) {
        Ok(Some(Expr {
            kind: ExprKind::Test(test),
            ..
        })) => (test.stubs, test.body, Vec::new()),
        Ok(_) => unreachable!("an example is one test"),
        Err(errors) => {
            let errors = errors.into_iter();
            let errors = errors.map(|error| project.sources.explain(error)).collect();
            (Vec::new(), Vec::new(), errors)
        }
    };
    let test = Test {
        name,
        name_span,
        options: TestOptions::default(),
        stubs,
        body,
        example: Some(Example { errors }),
    };
    Expr {
        kind: ExprKind::Test(Box::new(test)),
        span,
    }
}

/// The program where examples with errors have only these errors.
fn lower_examples(project: &Project, trees: &mut [Tree]) -> Lowered {
    loop {
        let lowered = lower(project, trees);
        let errors = errors_of(&lowered);
        if errors.is_empty() || !examples(trees).any(|(_, test)| is_working(test)) {
            return lowered;
        }
        let mut is_found = false;
        for (span, test) in examples(trees).filter(|(_, test)| is_working(test)) {
            let is_here = |error: &&Error| {
                let (place, _) = project.sources.place(error.span);
                (span.start..=span.end).contains(&place.start)
            };
            let own: Vec<Error> = errors.iter().filter(is_here).cloned().collect();
            if !own.is_empty() {
                is_found = true;
                fail(project, test, own);
            }
        }
        if is_found {
            continue;
        }
        // The program itself is wrong.
        for (_, test) in examples(trees).filter(|(_, test)| is_working(test)) {
            test.stubs.clear();
            test.body.clear();
        }
        let alone = lower(project, trees);
        if errors_of(&alone).is_empty() {
            // Or some example breaks something outside, and we do not know which one.
            for (_, test) in examples(trees).filter(|(_, test)| is_working(test)) {
                fail(project, test, errors.clone());
            }
            return lower(project, trees);
        }
        return alone;
    }
}

/// Hard errors hide errors in types.
fn errors_of(lowered: &Lowered) -> Vec<Error> {
    match &lowered.program {
        Ok(_) => lowered.type_errors.clone(),
        Err(errors) => errors.clone(),
    }
}

fn examples(trees: &mut [Tree]) -> impl Iterator<Item = (Span, &mut Test)> {
    let all = trees.iter_mut().flat_map(|tree| &mut tree.body);
    all.filter_map(|expr| match &mut expr.kind {
        ExprKind::Test(test) if test.example.is_some() => Some((expr.span, &mut **test)),
        _ => None,
    })
}

fn is_working(test: &Test) -> bool {
    let example = test.example.as_ref();
    example.is_some_and(|example| example.errors.is_empty())
}

fn fail(project: &Project, test: &mut Test, errors: Vec<Error>) {
    let errors = errors.into_iter();
    let errors = errors.map(|error| project.sources.explain(error)).collect();
    test.stubs.clear();
    test.body.clear();
    test.example = Some(Example { errors });
}
