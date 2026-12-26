//! The `dzyga patch` command: writes a patch with the code of a method as it is now, or says that
//! the patch fits the new code.

use std::ffi::OsString;
use std::fs;
use std::path::Path;

use dzyga_spins::Lock;
use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{LockedPatch, parse_at, wrong_name};

use crate::install::{read_lock, replace, wait_for_others};
use crate::project::members::{all_projects, find_top};
use crate::project::patches::read_code;
use crate::project::{LOCK, find_good_spins, show_once, shown_path};

const FOLDER: &str = "patches";

pub struct Task {
    spin: String,
    /// `Http::Client#read_body`
    name: String,
}

pub fn task(args: &[OsString]) -> Result<Task, String> {
    let words = crate::install::texts(args)?;
    if let Some(option) = words.iter().find(|word| word.starts_with('-')) {
        return Err(format!("unknown option `{option}`"));
    }
    let example = "write it like this: `dzyga patch http Http::Client#read_body`";
    let (spin, name) = match &words[..] {
        [spin, name] => (spin, name),
        [_, _, extra, ..] => {
            return Err(format!(
                "`dzyga patch` takes a spin and a method, `{extra}` is extra"
            ));
        }
        _ => return Err(format!("no method given, {example}")),
    };
    if let Some(problem) = wrong_name(spin) {
        return Err(problem);
    }
    if dzyga_macro::split_name(name).is_none() {
        return Err(format!("`{name}` is not a method of a spin, {example}"));
    }
    Ok(Task {
        spin: spin.clone(),
        name: name.clone(),
    })
}

/// Works in the project with this root, and the patch goes to the root of its repository. Returns the
/// exit code. Reports a problem itself.
pub fn run(root: &Path, task: &Task) -> Result<u8, ()> {
    let current = crate::project::current();
    let shown = |path: &Path| shown_path(path, current.as_deref());
    let fail = |problem: String| eprintln!("dzyga: {problem}");
    let top = find_top(root, None, &mut |path| fs::read_to_string(path));
    let top = top.as_deref().unwrap_or(root);
    let _alone = wait_for_others(top);
    let lock_place = top.join(LOCK);
    let mut lock = read_lock(&lock_place, &shown)?.unwrap_or_default();

    show_once();
    let Task { spin, name } = task;
    let mut found = None;
    for folder in all_projects(top) {
        let spins = find_good_spins(&folder, &shown, &mut |path| fs::read_to_string(path))?;
        let mut names = spins.sources.spins.iter();
        if let Some(number) = names.position(|one| one.name == *spin) {
            found = Some((spins, number));
            break;
        }
    }
    let Some((found, number)) = found else {
        fail(format!("the project has no spin `{spin}`"));
        return Err(());
    };
    let (sources, first) = read_code(&found, top, &shown)?;
    let draft = dzyga_macro::draft_patch(&sources, first, number, name).map_err(fail)?;
    let patches = dzyga_macro::current_patches(&sources, first);
    if patches.is_broken {
        fail("a file with patches has an error, `dzyga check` shows it".into());
        return Err(());
    }
    let is_patched = patches.methods.iter().any(|one| one.name == *name);
    let message = if is_patched {
        format!(
            "the patch of `{name}` stays as it is, `{}` has the new code of the method",
            shown(&lock_place)
        )
    } else {
        let place = top
            .join(FOLDER)
            .join(format!("{}.dzg", file_name(&draft.ty)));
        let old = fs::read_to_string(&place).ok();
        let head = if draft.is_dynamic {
            "# dynamic\n\n"
        } else {
            ""
        };
        let old = old.unwrap_or_else(|| head.to_string());
        let text = with_method(&old, &draft.ty, &draft.text).ok_or_else(|| {
            fail(format!(
                "`{}` already has other code, write the patch in another file",
                shown(&place)
            ));
        })?;
        let written = fs::create_dir_all(top.join(FOLDER)).and_then(|()| replace(&place, &text));
        written.map_err(|error| fail(format!("could not write `{}`: {error}", shown(&place))))?;
        shown(&place)
    };
    remember(&mut lock, draft.code);
    replace(&lock_place, &lock.text())
        .map_err(|error| fail(format!("could not write `{}`: {error}", shown(&lock_place))))?;
    println!("{message}");
    Ok(0)
}

fn remember(lock: &mut Lock, patch: LockedPatch) {
    lock.patches.retain(|one| one.name != patch.name);
    lock.patches.push(patch);
    lock.patches.sort_by(|a, b| a.name.cmp(&b.name));
}

/// `Http::Client` lies in `http_client`.
fn file_name(ty: &str) -> String {
    let mut name = String::new();
    let letters: Vec<char> = ty.replace("::", "_").chars().collect();
    for (at, letter) in letters.iter().enumerate() {
        let before = at.checked_sub(1).map(|at| letters[at]);
        let next = letters.get(at + 1);
        // `URLParser` is `url_parser`.
        let is_start = letter.is_uppercase()
            && before.is_some_and(|before| {
                before.is_lowercase()
                    || before.is_ascii_digit()
                    || before.is_uppercase() && next.is_some_and(|next| next.is_lowercase())
            });
        if is_start {
            name.push('_');
        }
        name.extend(letter.to_lowercase());
    }
    name
}

/// Adds the method to the patch of its type, or a new patch after everything. `None` if the text has
/// something else.
fn with_method(text: &str, ty: &str, method: &str) -> Option<String> {
    let lines = method.lines().map(|line| match line {
        "" => "\n".to_string(),
        line => format!("  {line}\n"),
    });
    let method: String = lines.collect();
    let tree = parse_at(text, 0).ok()?;
    let mut place = None;
    for expr in &tree {
        let ExprKind::Patch(patch) = &expr.kind else {
            return None;
        };
        if patch.class.name == ty {
            place = Some(expr.span.end - "end".len());
        }
    }
    Some(match place {
        Some(end) => format!("{}\n{method}{}", &text[..end], &text[end..]),
        None => {
            let space = if text.is_empty() || text.ends_with("\n\n") {
                ""
            } else if text.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            format!("{text}{space}patch {ty}\n{method}end\n")
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_files() {
        for (ty, expected) in [
            ("Http", "http"),
            ("Http::Client", "http_client"),
            ("HttpClient::URLParser", "http_client_url_parser"),
            ("Csv2::Row", "csv2_row"),
        ] {
            assert_eq!(file_name(ty), expected);
        }
    }
}
