//! `dzyga check --docs`: what has no description and which names in descriptions do not exist.

use std::collections::HashSet;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use dzyga_ir::is_builtin;
use dzyga_syntax::docs::{Comment, CommentPart, DeclaredKind};

use super::{Docs, Entry, names_near};
use crate::project::{Project, read_each};
use crate::{Show, finish, test, wrong_output};

/// Everybody knows what these methods do.
const KNOWN: &[&str] = &["to_s", "==", "hash", "<=>"];

/// Shows remarks about the file and returns the exit code. Its whole project is checked too.
/// Reports a problem itself.
pub fn check(path: &Path) -> Result<u8, ()> {
    let (project, main) = Project::read(path)?;
    check_project(project, Some(main))
}

/// The same for the whole project with this root and for the members of its repository.
pub fn check_all(root: &Path) -> Result<u8, ()> {
    let mut code = 0;
    let read = read_each(root, |_, project| {
        code = code.max(check_project(project?, None)?);
        Ok(())
    });
    read.map(|()| code)
}

/// `only` is the number of the file if only remarks about it are needed.
fn check_project(mut project: Project, only: Option<usize>) -> Result<u8, ()> {
    let opened = project.open(&mut io::stderr());
    let (trees, macros) = opened.map_err(|errors| project.show(errors))?;
    finish(&project, test::lower(&project, &trees), Show::All)?;
    let only = only.and_then(|file| project.code().nth(file));
    let docs = Docs::new(&project.sources, &trees, &macros, None);
    let remarks = docs.remarks(only.map(|file| file.start));
    let out = &mut BufWriter::new(io::stdout().lock());
    let printed = remarks.iter().try_for_each(|line| writeln!(out, "{line}"));
    let printed = printed.and_then(|()| out.flush());
    printed.map_err(wrong_output)?;
    Ok(if remarks.is_empty() { 0 } else { 1 })
}

impl Docs<'_> {
    /// Lines in the order of the files, only about the project itself. `only` is the start of the only file that is needed.
    fn remarks(&self, only: Option<usize>) -> Vec<String> {
        let mut found: Vec<(usize, String)> = Vec::new();
        let mut modules = HashSet::new();
        for entry in &self.entries {
            let file = self.sources.file(entry.place);
            let is_other = only.is_some_and(|only| only != file.start) || file.spin.is_some();
            if entry.is_closed() || entry.from_macro || is_other {
                continue;
            }
            let comment = self.comment(entry);
            if let Some(comment) = &comment {
                self.check_links(entry, comment, &mut found);
            }
            let is_new = !entry.is_module() || modules.insert(&entry.declared.name);
            if is_new && needs_text(entry) && !self.is_described(entry, &mut HashSet::new()) {
                let text = format!("{} has no description", entry.full_name());
                found.push((entry.place, text));
            }
        }
        // `sort` keeps the order of links in one line.
        found.sort_by_key(|(at, _)| *at);
        let lines = found.into_iter().map(|(at, text)| {
            let (line, _) = self.sources.line_col(at);
            format!("{}:{line}: {text}", self.sources.file(at).name)
        });
        lines.collect()
    }

    /// Whether it or what it replaces has a description.
    fn is_described(&self, entry: &Entry, seen: &mut HashSet<String>) -> bool {
        let has_text = |entry: &Entry| {
            self.comment(entry)
                .is_some_and(|one| !one.parts().is_empty())
        };
        let name = entry.full_name();
        if entry.is_module() {
            return self.named(&name).any(has_text);
        }
        if has_text(entry) {
            return true;
        }
        let DeclaredKind::Method(_) = entry.declared.kind else {
            return false;
        };
        if !seen.insert(name.clone()) {
            return false;
        }
        let member = &name[entry.declared.outer.len() + 1..];
        let above = self.above(&entry.declared.outer);
        above.iter().any(|ty| {
            let replaced = self.find(&format!("{ty}.{member}"));
            let mut replaced = replaced
                .iter()
                .filter(|one| one.on_class() == entry.on_class());
            replaced.any(|one| self.is_described(one, seen))
        })
    }

    fn check_links(&self, entry: &Entry, comment: &Comment, found: &mut Vec<(usize, String)>) {
        let own = &entry.declared.name;
        let near = if entry.is_type() {
            own
        } else {
            &entry.declared.outer
        };
        for part in comment.parts() {
            let CommentPart::Text(lines) = part else {
                continue;
            };
            let mut fenced = false;
            for line in lines {
                let is_fence = line.text.trim_start().starts_with("```");
                fenced ^= is_fence;
                if fenced || is_fence {
                    continue;
                }
                for (at, name) in links(&line.text) {
                    let is_open =
                        |name: String| self.find(&name).iter().any(|one| !one.is_closed());
                    let from_top = name.strip_prefix("::").unwrap_or(name);
                    let first = from_top.split(['.', ':']).next().unwrap_or_default();
                    if !names_near(name, near).any(is_open) && !is_builtin(first) {
                        found.push((line.start + at, format!("no {name}")));
                    }
                }
            }
        }
    }
}

fn needs_text(entry: &Entry) -> bool {
    match entry.declared.kind {
        DeclaredKind::Field(_) | DeclaredKind::Variant(_) | DeclaredKind::Const(_) => false,
        DeclaredKind::Method(method) => method.on_class || !KNOWN.contains(&&*method.def.name),
        _ => true,
    }
}

/// Names in square brackets and where the brackets start.
fn links(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(next) = text[at..].find(['`', '[']) {
        let start = at + next;
        let rest = &text[start..];
        if rest.starts_with('`') {
            // Code is between two marks of the same length.
            let ticks = rest.len() - rest.trim_start_matches('`').len();
            let after = start + ticks;
            let end = text[after..].find(&rest[..ticks]);
            at = end.map_or(after, |end| after + end + ticks);
            continue;
        }
        at = start + 1;
        let Some(end) = rest.find(']') else {
            break;
        };
        let name = &rest[1..end];
        if is_name(name) && !rest[end + 1..].starts_with('(') {
            found.push((start, name));
            at = start + end + 1;
        }
    }
    found
}

/// `Account`, `Shop::Cart.total`, `::Http.get`, `User.self.find`, `Money.+`
pub(super) fn is_name(text: &str) -> bool {
    let text = text.strip_prefix("::").unwrap_or(text);
    let is_word = |word: &str| word.chars().all(|c| c.is_alphanumeric() || c == '_');
    let (path, member) = match text.split_once('.') {
        Some((path, member)) => (path, Some(member)),
        None => (text, None),
    };
    let is_type = |part: &str| part.starts_with(char::is_uppercase) && is_word(part);
    let is_member = |member: &str| {
        let member = member.strip_prefix("self.").unwrap_or(member);
        let word = member.trim_end_matches(['?', '!', '=']);
        let is_operator = !member.contains(|c: char| c.is_alphanumeric() || c.is_whitespace());
        !member.is_empty() && (is_operator || is_word(word) && !word.is_empty())
    };
    path.split("::").all(is_type) && member.is_none_or(is_member)
}

#[cfg(test)]
mod tests {
    use super::links;

    #[test]
    fn links_in_text() {
        let check = |text: &str, names: &[&str]| {
            let found: Vec<&str> = links(text).into_iter().map(|(_, name)| name).collect();
            assert_eq!(found, names, "{text}");
        };
        check("See [Account.depozit].", &["Account.depozit"]);
        check(
            "[A], [Shop::Cart.total] and [LIMIT]",
            &["A", "Shop::Cart.total", "LIMIT"],
        );
        check(
            "[User.self.find] [Money.+] [User.ok?]",
            &["User.self.find", "Money.+", "User.ok?"],
        );
        check(
            "[Ruby](https://www.ruby-lang.org) [x] [] [A b] [A.] [A",
            &[],
        );
        check("`items[LAST]` ``a ` [B]`` [C]", &["C"]);
        check("`open [B]", &["B"]);
        check("[[A]]", &["A"]);
        check(
            "[::Http.get] [::Http] [::] [:Http]",
            &["::Http.get", "::Http"],
        );
    }
}
