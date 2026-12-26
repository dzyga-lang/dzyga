//! The `dzyga check` command: finds errors without running anything and lists calls with `!`.

use std::collections::HashSet;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use dzyga_ir::{Lowered, lower_project_check};
use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{Keyword, Op, Span, StrPart, Token, TokenKind, Tree, lex_at};

use crate::project::{Project, read_each};
use crate::{Show, compile, install, test, wrong_output};

/// Checks the file together with its project and returns the exit code. Reports a problem itself.
pub fn check(path: &Path) -> Result<u8, ()> {
    let (project, file) = Project::read(path)?;
    let lower = |project: &Project, trees: &[Tree]| {
        if project.is_real() {
            lower_project_check(trees, file, &project.sources)
        } else {
            test::lower(project, trees)
        }
    };
    check_project(project, lower, &mut HashSet::new())
}

/// The same for the whole project with this root and for the members of its repository.
pub fn check_all(root: &Path) -> Result<u8, ()> {
    let mut code = 0;
    let mut seen = HashSet::new();
    let read = read_each(root, |folder, project| {
        let described = install::check_descriptions(folder);
        code = code.max(check_project(project?, test::lower, &mut seen)?);
        described
    });
    read.map(|()| code)
}

/// `seen` are the patches that are already shown: the projects of a repository have the same ones.
fn check_project(
    mut project: Project,
    lower: impl Fn(&Project, &[Tree]) -> Lowered,
    seen: &mut HashSet<String>,
) -> Result<u8, ()> {
    let (trees, _) = compile(&mut project, lower, Show::All)?;
    let out = &mut BufWriter::new(io::stdout().lock());
    let printed = show_bangs(&project, &trees, out)
        .and_then(|()| show_patches(&project, &trees, seen, out))
        .and_then(|()| out.flush());
    printed.map(|()| 0).map_err(wrong_output)
}

/// Every call with `!` outside tests and spins, in the order of the files.
fn show_bangs(project: &Project, trees: &[Tree], out: &mut dyn Write) -> io::Result<()> {
    for (file, tree) in project.code().zip(trees) {
        if file.spin.is_some() || file.is_common {
            continue;
        }
        let is_test = |kind: &ExprKind| {
            matches!(
                kind,
                ExprKind::Test(_)
                    | ExprKind::TestSetup(_)
                    | ExprKind::Group(_)
                    | ExprKind::Shared(_)
                    | ExprKind::Matcher(_)
                    | ExprKind::Factory(_)
            )
        };
        let tests = tree.body.iter().filter(|expr| is_test(&expr.kind));
        let tests: Vec<Span> = tests
            .map(|expr| project.sources.place(expr.span).0)
            .collect();
        let mut found = Vec::new();
        let tokens = lex_at(&file.text, file.start).tokens;
        find_bangs(&tokens, &mut found);
        for (name, span) in found {
            if tests
                .iter()
                .any(|test| (test.start..test.end).contains(&span.start))
            {
                continue;
            }
            let (line, column) = project.sources.line_col(span.start);
            writeln!(out, "{}:{line}:{column}: {name}", file.name)?;
        }
    }
    Ok(())
}

/// Every patched method, in the order of the files.
fn show_patches(
    project: &Project,
    trees: &[Tree],
    seen: &mut HashSet<String>,
    out: &mut dyn Write,
) -> io::Result<()> {
    let sources = &project.sources;
    for (span, name) in dzyga_macro::list_patches(trees) {
        let (line, column) = sources.line_col(span.start);
        let line = format!(
            "{}:{line}:{column}: patch {name}",
            sources.file(span.start).name
        );
        if seen.insert(line.clone()) {
            writeln!(out, "{line}")?;
        }
    }
    Ok(())
}

fn find_bangs<'a>(tokens: &'a [Token], found: &mut Vec<(&'a str, Span)>) {
    for (i, token) in tokens.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| &tokens[i].kind);
        match &token.kind {
            TokenKind::Name(name) if name.ends_with('!') && !is_declared(&tokens[..i]) => {
                found.push((name, token.span));
            }
            // `&:to_i!`
            TokenKind::Symbol(name)
                if name.ends_with('!')
                    && !token.space_before
                    && before == Some(&TokenKind::Op(Op::Amp)) =>
            {
                found.push((name, token.span));
            }
            TokenKind::Str { parts, .. } => {
                for part in parts {
                    if let StrPart::Code(tokens) = part {
                        find_bangs(tokens, found);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether the name after these tokens is the one from `def name!` or `def self.name!`.
fn is_declared(before: &[Token]) -> bool {
    let mut kinds = before.iter().rev().map(|token| &token.kind);
    let last = kinds.next();
    let last = if last == Some(&TokenKind::Op(Op::Dot)) {
        kinds.nth(1)
    } else {
        last
    };
    last == Some(&TokenKind::Keyword(Keyword::Def))
}
