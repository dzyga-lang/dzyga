//! The `dzyga check` command: finds errors without running anything and lists calls with `!`.

use std::io::{self, BufWriter, Write};
use std::path::Path;

use dzyga_ir::{Lowered, lower_project_check};
use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{Keyword, Op, Span, StrPart, Token, TokenKind, Tree, lex_at};

use crate::project::Project;
use crate::{Show, compile, test, wrong_output};

/// Checks the file together with its project and returns the exit code. Reports a problem itself.
pub fn check(path: &Path) -> Result<u8, ()> {
    let (project, file) = Project::read(path)?;
    check_project(project, |project, trees| {
        if project.is_real() {
            lower_project_check(trees, file, &project.sources)
        } else {
            test::lower(project, trees)
        }
    })
}

/// The same for the whole project with this root.
pub fn check_all(root: &Path) -> Result<u8, ()> {
    check_project(Project::read_all(root)?, test::lower)
}

fn check_project(
    mut project: Project,
    lower: impl Fn(&Project, &[Tree]) -> Lowered,
) -> Result<u8, ()> {
    let (trees, _) = compile(&mut project, lower, Show::All)?;
    let out = &mut BufWriter::new(io::stdout().lock());
    let printed = show_bangs(&project, &trees, out).and_then(|()| out.flush());
    printed.map(|()| 0).map_err(wrong_output)
}

/// Every call with `!` outside tests and spins, in the order of the files.
fn show_bangs(project: &Project, trees: &[Tree], out: &mut dyn Write) -> io::Result<()> {
    for (file, tree) in project.code().zip(trees) {
        if file.spin.is_some() {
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

fn find_bangs<'a>(tokens: &'a [Token], found: &mut Vec<(&'a str, Span)>) {
    for (i, token) in tokens.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| &tokens[i].kind);
        match &token.kind {
            TokenKind::Name(name)
                if name.ends_with('!') && before != Some(&TokenKind::Keyword(Keyword::Def)) =>
            {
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
