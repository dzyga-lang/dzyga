//! What a program knows about the place it runs in: the environment and `.env` files.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::Chars;

use dzyga_interp::{EnvFile, Settings, System};
use dzyga_ir::Program;
use dzyga_syntax::Error;

use crate::project::{Project, current, shown_path};

/// The variable that chooses the environment.
pub const DZYGA_ENV: &str = "DZYGA_ENV";
pub const DEVELOPMENT: &str = "development";
pub const TEST: &str = "test";

const RIGHT_LINE: &str = "expected `NAME=value`";

/// Why the program cannot start.
pub enum Problem {
    /// Ready lines for the error stream.
    Lines(Vec<String>),
    /// Errors in places of the program.
    Settings(Vec<Error>),
}

/// `usual` is the environment of the command. The variable of the system is stronger.
pub fn system(project: &Project, usual: &str) -> Result<System, Problem> {
    system_for(project, usual, None)
}

/// The same, but `asked` is the environment after `--env`, it is the strongest.
pub fn system_for(project: &Project, usual: &str, asked: Option<&str>) -> Result<System, Problem> {
    let environment = environment(&project.sources.environments, usual, asked)?;
    let files = match &project.folder {
        Some(folder) => read_files(folder, &environment)?,
        None => Vec::new(),
    };
    Ok(System::new(&environment, env::vars_os(), files))
}

/// Everything that the program must have before its first command.
pub fn gather(project: &Project, program: &Program, usual: &str) -> Result<Settings, Problem> {
    Settings::gather(program, system(project, usual)?).map_err(Problem::Settings)
}

impl Project {
    /// The same as `gather`, but reports a problem itself.
    pub fn settings(&self, program: &Program, usual: &str) -> Result<Settings, ()> {
        gather(self, program, usual).map_err(|problem| self.tell(problem))
    }

    pub fn tell(&self, problem: Problem) {
        match problem {
            Problem::Lines(lines) => lines.iter().for_each(|line| eprintln!("{line}")),
            Problem::Settings(errors) => self.show(errors),
        }
    }
}

fn environment(known: &[String], usual: &str, asked: Option<&str>) -> Result<String, Problem> {
    let (asked, from) = match (asked, env::var_os(DZYGA_ENV)) {
        (Some(asked), _) => (asked.into(), "--env"),
        (None, Some(asked)) => (asked.to_string_lossy().into_owned(), DZYGA_ENV),
        (None, None) => return Ok(usual.into()),
    };
    if known.iter().any(|name| *name == asked) {
        return Ok(asked);
    }
    let known: Vec<String> = known.iter().map(|name| format!("`{name}`")).collect();
    let known = known.join(", ");
    Err(Problem::Lines(vec![format!(
        "dzyga: there is no environment `{asked}` from `{from}`, there are {known}"
    )]))
}

/// The environment that `dzyga run` would take, even if there is no such one.
pub fn asked() -> String {
    let asked = env::var_os(DZYGA_ENV);
    asked.map_or(DEVELOPMENT.into(), |name| {
        name.to_string_lossy().into_owned()
    })
}

/// The files that are read in this directory, the strongest one first. They may be absent.
pub fn files_of(folder: &Path, environment: &str) -> Vec<PathBuf> {
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let own = environment.chars().all(is_name) && !environment.is_empty();
    let own = own.then(|| folder.join(format!(".env.{environment}")));
    own.into_iter().chain([folder.join(".env")]).collect()
}

fn read_files(folder: &Path, environment: &str) -> Result<Vec<EnvFile>, Problem> {
    let here = current();
    let mut files = Vec::new();
    let mut problems = Vec::new();
    for path in files_of(folder, environment) {
        // In some projects `.env` is a directory with something else.
        if !path.is_file() {
            continue;
        }
        let name = shown_path(&path, here.as_deref());
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                problems.push(format!("dzyga: could not read `{name}`: {error}"));
                continue;
            }
        };
        match parse(&bytes) {
            Ok(vars) => files.push(EnvFile { name, vars }),
            Err(found) => problems.extend(
                found
                    .into_iter()
                    .map(|(line, message)| format!("dzyga: {name}:{line}: {message}")),
            ),
        }
    }
    if problems.is_empty() {
        Ok(files)
    } else {
        Err(Problem::Lines(problems))
    }
}

/// The name and the value.
type Var = (String, String);

/// Names and values in order, or lines with what is wrong there. The text of a line never gets into
/// a message: there can be a secret in it.
fn parse(bytes: &[u8]) -> Result<Vec<Var>, Vec<(usize, String)>> {
    let mut vars = Vec::new();
    let mut lines: HashMap<String, usize> = HashMap::new();
    let mut problems = Vec::new();
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    for (i, line) in bytes.split(|byte| *byte == b'\n').enumerate() {
        let number = i + 1;
        let parsed = match str::from_utf8(line) {
            Ok(line) => parse_line(line),
            Err(_) => Err("it is not UTF-8 text".into()),
        };
        match parsed {
            Ok(None) => {}
            Ok(Some((name, value))) => match lines.get(&name) {
                Some(first) => {
                    let message = format!("`{name}` already has a value on line {first}");
                    problems.push((number, message));
                }
                None => {
                    lines.insert(name.clone(), number);
                    vars.push((name, value));
                }
            },
            Err(message) => problems.push((number, message)),
        }
    }
    if problems.is_empty() {
        Ok(vars)
    } else {
        Err(problems)
    }
}

/// `None` if there is only a comment or nothing.
fn parse_line(line: &str) -> Result<Option<Var>, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return Ok(None);
    }
    let (name, value) = line.split_once('=').ok_or(RIGHT_LINE)?;
    let name = name.trim_end();
    let name = match name.strip_prefix("export") {
        Some(rest) if rest.starts_with(char::is_whitespace) => rest.trim_start(),
        _ => name,
    };
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    if name.is_empty()
        || name.starts_with(|c: char| c.is_ascii_digit())
        || !name.chars().all(is_name)
    {
        let message = format!("{RIGHT_LINE}, a name has only letters, digits and `_`");
        return Err(message);
    }
    let start = value.trim_start();
    let value = if let Some(text) = start.strip_prefix('\'') {
        let (text, rest) = text.split_once('\'').ok_or("there is no closing `'`")?;
        check_end(rest)?;
        text.to_string()
    } else if let Some(text) = start.strip_prefix('"') {
        let mut chars = text.chars();
        let text = unquote(&mut chars)?;
        check_end(chars.as_str())?;
        text
    } else {
        without_comment(value).trim().to_string()
    };
    Ok(Some((name.into(), value)))
}

/// The text up to the closing `"`.
fn unquote(chars: &mut Chars) -> Result<String, String> {
    let mut text = String::new();
    loop {
        match chars.next() {
            None => return Err("there is no closing `\"`".into()),
            Some('"') => return Ok(text),
            Some('\\') => text.push(match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some(c @ ('"' | '\\')) => c,
                _ => {
                    let message = "after `\\` there can be only `n`, `t`, `\"` and `\\`. In `'...'` \
                                   the text is taken as it is";
                    return Err(message.into());
                }
            }),
            Some(c) => text.push(c),
        }
    }
}

/// What stands after the closing quote.
fn check_end(rest: &str) -> Result<(), String> {
    if without_comment(rest).trim().is_empty() {
        Ok(())
    } else {
        Err("only a comment can follow the closing quote".into())
    }
}

/// A comment starts with `#` after a space.
fn without_comment(text: &str) -> &str {
    let mut after_space = false;
    for (i, c) in text.char_indices() {
        if c == '#' && after_space {
            return &text[..i];
        }
        after_space = c.is_whitespace();
    }
    text
}

#[cfg(test)]
mod tests {
    use super::parse;

    fn vars(text: &str) -> Vec<(String, String)> {
        parse(text.as_bytes()).expect(text)
    }

    #[test]
    fn values() {
        for (line, value) in [
            ("A=1 # one", "1"),
            ("export A = two words", "two words"),
            ("export\tA=1", "1"),
            ("A=\"x\\ny # z\"", "x\ny # z"),
            ("A=\"\\t\\\"\\\\\" # c", "\t\"\\"),
            ("A='$A\\n'", "$A\\n"),
            ("A='x' # c", "x"),
            ("A=", ""),
            ("A= # c", ""),
            ("A=#1", "#1"),
            ("A=a#b", "a#b"),
            ("A=$HOME/x", "$HOME/x"),
            ("A=b=c", "b=c"),
            ("  A  =  it's  \r", "it's"),
            ("\u{feff}A=é", "é"),
        ] {
            assert_eq!(vars(line), [("A".to_string(), value.to_string())], "{line}");
        }
        assert_eq!(vars("# a\n\n  \t\n  # b\r\n"), []);
        assert_eq!(vars("export=1")[0].0, "export");
    }

    #[test]
    fn wrong_lines() {
        for line in [
            "API_KEY abc",
            "=abc",
            "A=\"abc",
            "A='abc",
            "A=\"abc\" d",
            "A=\"abc\"#d",
            "A=\"abc\\q\"",
            "A=\"abc\\",
            "1A=abc",
            "a b=abc",
            "abc-d=1",
        ] {
            let problems = parse(format!("B=1\n{line}\nC=2").as_bytes()).expect_err(line);
            assert_eq!(problems.len(), 1, "{line}");
            assert_eq!(problems[0].0, 2, "{line}");
            assert!(!problems[0].1.contains("abc"), "{line}: {}", problems[0].1);
        }
    }

    #[test]
    fn all_problems_at_once() {
        let problems = parse(b"A=1\nB=\xFF\nA=2\nc").unwrap_err();
        let lines: Vec<usize> = problems.iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [2, 3, 4]);
        assert!(problems[0].1.contains("UTF-8"));
        assert!(problems[1].1.contains("`A`") && problems[1].1.contains("line 1"));
    }
}
