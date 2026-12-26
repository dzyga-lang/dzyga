//! `Spinfile.lock`: the exact versions of the spins from git and the code of patched methods.

use std::fmt::Write;

use dzyga_syntax::{LockedPatch, Version, wrong_address, wrong_name};

/// The number of the format without patches. Older versions of Dzyga read it too.
const FORMAT: u32 = 1;
/// The one with patches.
const WITH_PATCHES: u32 = 2;

const HEAD: &str = "# Written by `dzyga install`. Keep it in git and do not edit it.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lock {
    /// In the order of names.
    pub spins: Vec<Locked>,
    /// The code of methods that have a `patch`, in the order of names.
    pub patches: Vec<LockedPatch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Locked {
    pub name: String,
    pub version: Version,
    pub address: String,
    /// The full hash.
    pub commit: String,
    pub dynamic: Dynamic,
}

/// Whether a spin has code that is not checked before the start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Dynamic {
    #[default]
    No,
    Yes,
    /// Only these spins that it needs have such code, itself or through others.
    Through(Vec<String>),
}

impl Lock {
    pub fn get(&self, name: &str) -> Option<&Locked> {
        self.spins.iter().find(|spin| spin.name == name)
    }

    /// The error has the number of the line. Everything is checked: other people can edit the file,
    /// and what is in it gets into paths and into arguments of `git`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text
            .lines()
            .enumerate()
            .map(|(i, line)| (i + 1, line.trim()))
            .filter(|(_, line)| !line.is_empty() && !line.starts_with('#'));
        let (number, first) = lines
            .next()
            .ok_or("line 1: there is no `format`".to_string())?;
        let format = first.strip_prefix("format ").and_then(|n| n.parse().ok());
        match format {
            Some(FORMAT | WITH_PATCHES) => {}
            Some(1..) => {
                return Err(format!(
                    "line {number}: it was written by a newer version of Dzyga"
                ));
            }
            _ => return Err(format!("line {number}: `format {FORMAT}` must be here")),
        }
        let mut drafts: Vec<Draft> = Vec::new();
        // The number is the line of the name.
        let mut patches: Vec<(usize, LockedPatch)> = Vec::new();
        for (number, line) in lines {
            let (key, value) = line.split_once(' ').unwrap_or((line, ""));
            let fail = |what: &str| Err(format!("line {number}: {what}"));
            if key == "patch" && format == Some(WITH_PATCHES) {
                if !value.contains(['#', '.']) {
                    return fail("`patch Http::Client#read_body` must be here");
                }
                if patches.iter().any(|(_, patch)| patch.name == value) {
                    return fail("this patch is here twice");
                }
                let patch = LockedPatch {
                    name: value.to_string(),
                    code: String::new(),
                };
                patches.push((number, patch));
                continue;
            }
            if let Some((_, patch)) = patches.last_mut() {
                let Some(code) = line.strip_prefix('|') else {
                    return fail("this cannot be here");
                };
                if !patch.code.is_empty() {
                    patch.code.push('\n');
                }
                patch.code.push_str(code.strip_prefix(' ').unwrap_or(code));
                continue;
            }
            if key == "spin" {
                if wrong_name(value).is_some() {
                    return fail("this is not a name of a spin");
                }
                if drafts.iter().any(|draft| draft.name == value) {
                    return fail("this spin is here twice");
                }
                drafts.push(Draft {
                    name: value.to_string(),
                    line: number,
                    ..Draft::default()
                });
                continue;
            }
            let Some(draft) = drafts.last_mut() else {
                return fail("`spin` must be here");
            };
            let is_new = match key {
                "version" => {
                    let Some(version) = Version::parse(value) else {
                        return fail("this is not a version");
                    };
                    draft.version.replace(version).is_none()
                }
                "git" => {
                    if wrong_address(value).is_some() {
                        return fail("this is not an address of a spin");
                    }
                    draft.address.replace(value.to_string()).is_none()
                }
                "commit" => {
                    if !is_hash(value) {
                        return fail("this is not a full hash of a commit");
                    }
                    draft.commit.replace(value.to_string()).is_none()
                }
                "dynamic" => {
                    let through = value
                        .strip_prefix("through ")
                        .map(|names| names.split(", "));
                    let dynamic = match through {
                        None if value == "yes" => Dynamic::Yes,
                        Some(names) if names.clone().all(|name| wrong_name(name).is_none()) => {
                            Dynamic::Through(names.map(String::from).collect())
                        }
                        _ => return fail("`dynamic yes` or `dynamic through NAMES` must be here"),
                    };
                    draft.dynamic.replace(dynamic).is_none()
                }
                _ => return fail("this cannot be here"),
            };
            if !is_new {
                return fail(&format!("`{key}` is here twice"));
            }
        }
        let mut spins = Vec::new();
        for draft in drafts {
            let Draft { name, line, .. } = draft;
            let missing = |what| format!("line {line}: spin `{name}` has no `{what}`");
            spins.push(Locked {
                version: draft.version.ok_or_else(|| missing("version"))?,
                address: draft.address.ok_or_else(|| missing("git"))?,
                commit: draft.commit.ok_or_else(|| missing("commit"))?,
                dynamic: draft.dynamic.unwrap_or_default(),
                name,
            });
        }
        spins.sort_by(|a, b| a.name.cmp(&b.name));
        if let Some((line, patch)) = patches.iter().find(|(_, patch)| patch.code.is_empty()) {
            return Err(format!("line {line}: patch `{}` has no code", patch.name));
        }
        let mut patches: Vec<LockedPatch> = patches.into_iter().map(|(_, patch)| patch).collect();
        patches.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self { spins, patches })
    }

    /// Whether there is nothing to write.
    pub fn is_empty(&self) -> bool {
        self.spins.is_empty() && self.patches.is_empty()
    }

    pub fn text(&self) -> String {
        let format = if self.patches.is_empty() {
            FORMAT
        } else {
            WITH_PATCHES
        };
        let mut text = format!("{HEAD}\nformat {format}\n");
        for spin in &self.spins {
            let Locked {
                name,
                version,
                address,
                commit,
                dynamic,
            } = spin;
            write!(
                text,
                "\nspin {name}\n  version {version}\n  git {address}\n  commit {commit}\n"
            )
            .expect("a string takes everything");
            match dynamic {
                Dynamic::No => {}
                Dynamic::Yes => text.push_str("  dynamic yes\n"),
                Dynamic::Through(names) => {
                    text += &format!("  dynamic through {}\n", names.join(", "));
                }
            }
        }
        for patch in &self.patches {
            text += &format!("\npatch {}\n", patch.name);
            for line in patch.code.lines() {
                text += format!("  | {line}").trim_end();
                text.push('\n');
            }
        }
        text
    }
}

/// A spin that is not read to the end yet.
#[derive(Default)]
struct Draft {
    name: String,
    line: usize,
    version: Option<Version>,
    address: Option<String>,
    commit: Option<String>,
    dynamic: Option<Dynamic>,
}

/// SHA-1 or SHA-256 the way `git` writes them.
pub fn is_hash(text: &str) -> bool {
    let is_digit = |b: u8| b.is_ascii_digit() || (b'a'..=b'f').contains(&b);
    matches!(text.len(), 40 | 64) && text.bytes().all(is_digit)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "format 1\n\nspin http\n  version 1.2.0\n  git https://example.com/http\n  \
                        commit 0123456789abcdef0123456789abcdef01234567\n";

    #[test]
    fn reads_what_it_writes() {
        let lock = Lock::parse(GOOD).unwrap();
        assert_eq!(lock.text(), format!("{HEAD}\n{GOOD}"));
        assert_eq!(Lock::parse(&lock.text()), Ok(lock));
        let windows = GOOD.replace('\n', "\r\n");
        assert_eq!(Lock::parse(&windows), Lock::parse(GOOD));
        for line in ["  dynamic yes\n", "  dynamic through http_client, web\n"] {
            let text = format!("{HEAD}\n{GOOD}{line}");
            assert_eq!(Lock::parse(&text).unwrap().text(), text);
        }
        assert_eq!(Lock::parse(&Lock::default().text()), Ok(Lock::default()));
    }

    #[test]
    fn wrong_files() {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        for (old, new, expected) in [
            ("format 1", "", "line 3: `format 1`"),
            ("format 1", "format 3", "line 1: it was written by a newer"),
            ("spin http", "<<<<<<< HEAD\nspin http", "line 3: `spin`"),
            ("  version 1.2.0\n", "=======\n", "line 4: this cannot"),
            (
                "  version 1.2.0\n",
                "",
                "line 3: spin `http` has no `version`",
            ),
            (
                "version 1.2.0",
                "version ../1",
                "line 4: this is not a version",
            ),
            ("spin http", "spin ../http", "line 3: this is not a name"),
            (commit, "../../x", "line 6: this is not a full hash"),
            (commit, "0123456", "line 6: this is not a full hash"),
            (
                "  version",
                "  dynamic no\n  version",
                "line 4: `dynamic yes`",
            ),
            (
                "  version",
                "  dynamic through ../x\n  version",
                "line 4: `dynamic",
            ),
            (commit, "--output=x", "line 6: this is not a full hash"),
            (
                "https://example.com/http",
                "ext::sh",
                "line 5: this is not an address",
            ),
            (
                "https://example.com/http",
                "--upload-pack=x",
                "line 5: this is not",
            ),
            (
                "spin http",
                "spin http\nspin http",
                "line 4: this spin is here twice",
            ),
            (
                "  version",
                "  version 1.0.0\n  version",
                "line 5: `version` is here",
            ),
        ] {
            let error = Lock::parse(&GOOD.replace(old, new)).expect_err(new);
            assert!(error.starts_with(expected), "{error}");
        }
        assert!(Lock::parse("").is_err());
    }

    const PATCH: &str =
        "\npatch Http::Client#read\n  | # Why\n  | def read\n  |\n  |   1\n  | end\n";

    #[test]
    fn patches() {
        let text = format!("{HEAD}\n{}{PATCH}", GOOD.replace("format 1", "format 2"));
        let lock = Lock::parse(&text).unwrap();
        assert_eq!(lock.patches[0].name, "Http::Client#read");
        assert_eq!(lock.patches[0].code, "# Why\ndef read\n\n  1\nend");
        assert_eq!(lock.text(), text);
        assert_eq!(Lock::parse(&text.replace('\n', "\r\n")), Ok(lock));
        assert!(Lock::parse(&format!("format 2\n{PATCH}")).is_ok());
    }

    #[test]
    fn wrong_patches() {
        for (text, expected) in [
            (format!("format 1\n{PATCH}"), "line 3: "),
            ("format 2\npatch\n  | a".into(), "line 2: `patch Http"),
            (
                "format 2\npatch A#b\n".into(),
                "line 2: patch `A#b` has no code",
            ),
            (
                format!("format 2{PATCH}{PATCH}"),
                "line 9: this patch is here twice",
            ),
            (
                format!("format 2{PATCH}=======\n"),
                "line 8: this cannot be here",
            ),
            (
                format!("format 2{PATCH}  version 1.0.0\n"),
                "line 8: this cannot",
            ),
        ] {
            let error = Lock::parse(&text).expect_err(&text);
            assert!(error.starts_with(expected), "{text}: {error}");
        }
    }
}
