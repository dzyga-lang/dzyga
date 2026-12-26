//! What the command and the test process say to each other. The command sends all files and the
//! numbers of tests, `Message`s come back.

use std::collections::BTreeMap;
use std::env;
use std::io::{self, Read, Write};

use dzyga_interp::{EnvFile, RustCrate, System};
use dzyga_macro::Files;
use dzyga_syntax::{LockedPatch, Patches, Sources, Span, Spin, Version};

use crate::project::Project;

/// Each one is preceded by its first letter and length.
#[derive(Debug, PartialEq)]
pub enum Message {
    /// The file is parsed, a test can be given.
    Ready,
    Output(Vec<u8>),
    /// The rest of the output of this test is not shown.
    Cut,
    /// Ready text of a failure.
    Failed(String),
    /// Why the contracts of a function were not checked.
    Skipped(String),
    /// The test has ended.
    Done,
}

impl Message {
    pub fn write(&self, to: &mut dyn Write) -> io::Result<()> {
        let (letter, data) = match self {
            Self::Ready => (b'r', &[][..]),
            Self::Output(bytes) => (b'o', &bytes[..]),
            Self::Cut => (b'c', &[][..]),
            Self::Failed(text) => (b'f', text.as_bytes()),
            Self::Skipped(reason) => (b's', reason.as_bytes()),
            Self::Done => (b'd', &[][..]),
        };
        to.write_all(&[letter])?;
        write_bytes(to, data)?;
        to.flush()
    }

    /// An error if there will be no more messages.
    pub fn read(from: &mut dyn Read) -> io::Result<Self> {
        let mut letter = [0];
        from.read_exact(&mut letter)?;
        let data = read_bytes(from)?;
        Ok(match letter[0] {
            b'r' => Self::Ready,
            b'o' => Self::Output(data),
            b'c' => Self::Cut,
            b'f' => Self::Failed(String::from_utf8_lossy(&data).into_owned()),
            b's' => Self::Skipped(String::from_utf8_lossy(&data).into_owned()),
            b'd' => Self::Done,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        })
    }
}

fn write_bytes(to: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    write_number(to, bytes.len())?;
    to.write_all(bytes)
}

fn read_bytes(from: &mut dyn Read) -> io::Result<Vec<u8>> {
    let size = read_number(from)?;
    let mut bytes = Vec::new();
    // Take only as much memory as has really arrived.
    from.take(size as u64).read_to_end(&mut bytes)?;
    if bytes.len() < size {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(bytes)
}

pub fn write_number(to: &mut dyn Write, number: usize) -> io::Result<()> {
    to.write_all(&(number as u64).to_le_bytes())
}

pub fn read_number(from: &mut dyn Read) -> io::Result<usize> {
    let mut bytes = [0; 8];
    from.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes) as usize)
}

fn write_text(to: &mut dyn Write, text: &str) -> io::Result<()> {
    write_bytes(to, text.as_bytes())
}

fn read_text(from: &mut dyn Read) -> io::Result<String> {
    String::from_utf8(read_bytes(from)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn write_texts(to: &mut dyn Write, texts: &[String]) -> io::Result<()> {
    write_number(to, texts.len())?;
    texts.iter().try_for_each(|text| write_text(to, text))
}

fn read_texts(from: &mut dyn Read) -> io::Result<Vec<String>> {
    (0..read_number(from)?).map(|_| read_text(from)).collect()
}

fn write_numbers(to: &mut dyn Write, numbers: &[usize]) -> io::Result<()> {
    write_number(to, numbers.len())?;
    let mut numbers = numbers.iter();
    numbers.try_for_each(|number| write_number(to, *number))
}

/// Numbers of spins, there are `count` of them.
fn read_uses(from: &mut dyn Read, count: usize) -> io::Result<Vec<usize>> {
    let len = read_number(from)?;
    let read = |_| read_number(from).and_then(|number| check_spin(number, count));
    (0..len).map(read).collect()
}

fn check_spin(number: usize, count: usize) -> io::Result<usize> {
    let wrong = || io::ErrorKind::InvalidData.into();
    (number < count).then_some(number).ok_or_else(wrong)
}

/// Zero is the project itself.
fn write_spin(to: &mut dyn Write, spin: Option<usize>) -> io::Result<()> {
    write_number(to, spin.map_or(0, |spin| spin + 1))
}

fn read_spin(from: &mut dyn Read, count: usize) -> io::Result<Option<usize>> {
    let number = read_number(from)?.checked_sub(1);
    number.map(|number| check_spin(number, count)).transpose()
}

fn write_patches(to: &mut dyn Write, patches: &Patches) -> io::Result<()> {
    write_number(to, patches.locked.len())?;
    for patch in &patches.locked {
        write_text(to, &patch.name)?;
        write_text(to, &patch.code)?;
    }
    write_number(to, usize::from(patches.is_shared))?;
    let top: Vec<String> = patches.top.iter().cloned().collect();
    write_texts(to, &top)
}

fn read_patches(from: &mut dyn Read) -> io::Result<Patches> {
    let mut locked = Vec::new();
    for _ in 0..read_number(from)? {
        locked.push(LockedPatch {
            name: read_text(from)?,
            code: read_text(from)?,
        });
    }
    Ok(Patches {
        locked,
        is_shared: read_number(from)? == 1,
        top: read_texts(from)?.pop(),
    })
}

/// Names and texts of files, before them their count, the number of the first one with code and what
/// `Spinfile`s say. After them the files that macros have read: their code runs in the other process
/// again.
pub fn write_project(to: &mut dyn Write, project: &Project) -> io::Result<()> {
    let files = project.written();
    let sources = &project.sources;
    write_number(to, files.len())?;
    write_number(to, project.code)?;
    write_texts(to, &sources.environments)?;
    write_number(to, sources.spins.len())?;
    for spin in &sources.spins {
        write_text(to, &spin.name)?;
        write_text(to, &spin.module)?;
        write_number(to, spin.place.start)?;
        write_number(to, spin.place.end)?;
        write_texts(to, &spin.environments)?;
        write_numbers(to, &spin.uses)?;
        write_text(
            to,
            &spin
                .version
                .as_ref()
                .map_or(String::new(), |own| own.to_string()),
        )?;
    }
    write_patches(to, &sources.patches)?;
    write_numbers(to, &sources.uses)?;
    for file in files {
        write_spin(to, file.spin)?;
        write_number(to, usize::from(file.is_common))?;
        write_text(to, &file.name)?;
        write_text(to, &file.text)?;
    }
    let read = project.files.texts();
    write_number(to, read.len())?;
    for ((spin, path), text) in read {
        write_spin(to, spin)?;
        write_text(to, &path)?;
        write_number(to, usize::from(text.is_ok()))?;
        write_text(to, &text.unwrap_or_else(|reason| reason))?;
    }
    Ok(())
}

pub fn read_project(from: &mut dyn Read) -> io::Result<Project> {
    let count = read_number(from)?;
    let code = read_number(from)?;
    if code > count {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut sources = Sources::default();
    sources.environments = read_texts(from)?;
    let spins = read_number(from)?;
    for number in 0..spins {
        sources.spins.push(Spin {
            name: read_text(from)?,
            module: read_text(from)?,
            place: Span {
                start: read_number(from)?,
                end: read_number(from)?,
            },
            environments: read_texts(from)?,
            uses: read_uses(from, number)?,
            version: Version::parse(&read_text(from)?),
        });
    }
    sources.patches = read_patches(from)?;
    sources.uses = read_uses(from, spins)?;
    for _ in 0..count {
        let spin = read_spin(from, spins)?;
        let is_common = read_number(from)? == 1;
        let name = read_text(from)?;
        sources.add_of(spin, name, read_text(from)?);
        if is_common {
            sources.set_common();
        }
    }
    let mut read = BTreeMap::new();
    for _ in 0..read_number(from)? {
        let asked = (read_spin(from, spins)?, read_text(from)?);
        let is_ok = read_number(from)? == 1;
        let text = read_text(from)?;
        read.insert(asked, if is_ok { Ok(text) } else { Err(text) });
    }
    Ok(Project {
        sources,
        code,
        files: Files::ready(read),
        folder: None,
        spins: Vec::new(),
        crates: Vec::new(),
        unknown: Vec::new(),
    })
}

/// The environment and `.env` files. The process has the variables of the system anyway.
pub fn write_system(to: &mut dyn Write, system: &System) -> io::Result<()> {
    write_text(to, &system.environment)?;
    write_number(to, system.files.len())?;
    for file in &system.files {
        write_text(to, &file.name)?;
        write_number(to, file.vars.len())?;
        for (name, value) in &file.vars {
            write_text(to, name)?;
            write_text(to, value)?;
        }
    }
    Ok(())
}

pub fn read_system(from: &mut dyn Read) -> io::Result<System> {
    let environment = read_text(from)?;
    let mut files = Vec::new();
    for _ in 0..read_number(from)? {
        let mut file = EnvFile {
            name: read_text(from)?,
            vars: Vec::new(),
        };
        for _ in 0..read_number(from)? {
            file.vars.push((read_text(from)?, read_text(from)?));
        }
        files.push(file);
    }
    Ok(System::new(&environment, env::vars_os(), files))
}

/// The Rust crates that the command has built.
pub fn write_crates(to: &mut dyn Write, crates: &[RustCrate]) -> io::Result<()> {
    write_number(to, crates.len())?;
    for one in crates {
        write_spin(to, one.spin)?;
        // `cargo` gives the path as text too.
        write_text(to, &one.program.to_string_lossy())?;
        write_texts(to, &one.functions)?;
    }
    Ok(())
}

pub fn read_crates(from: &mut dyn Read) -> io::Result<Vec<RustCrate>> {
    let mut crates = Vec::new();
    for _ in 0..read_number(from)? {
        let spin = read_number(from)?.checked_sub(1);
        let program = read_text(from)?.into();
        crates.push(RustCrate {
            spin,
            program,
            functions: read_texts(from)?,
        });
    }
    Ok(crates)
}

/// The number after `--seed`.
pub fn write_seed(to: &mut dyn Write, seed: Option<u64>) -> io::Result<()> {
    write_number(to, usize::from(seed.is_some()))?;
    to.write_all(&seed.unwrap_or_default().to_le_bytes())
}

pub fn read_seed(from: &mut dyn Read) -> io::Result<Option<u64>> {
    let is_given = read_number(from)? == 1;
    let mut bytes = [0; 8];
    from.read_exact(&mut bytes)?;
    Ok(is_given.then_some(u64::from_le_bytes(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_arrives_unchanged() {
        for sent in [None, Some(0), Some(u64::MAX)] {
            let mut bytes = Vec::new();
            write_seed(&mut bytes, sent).unwrap();
            assert_eq!(read_seed(&mut &bytes[..]).unwrap(), sent);
        }
    }

    #[test]
    fn crates_arrive_unchanged() {
        let one = |spin, functions: &[&str]| RustCrate {
            spin,
            program: "/a b/é".into(),
            functions: functions.iter().map(ToString::to_string).collect(),
        };
        let sent = [one(None, &["add(i64) -> i64"]), one(Some(0), &[])];
        let mut bytes = Vec::new();
        write_crates(&mut bytes, &sent).unwrap();
        assert_eq!(read_crates(&mut &bytes[..]).unwrap(), sent);
        for end in 0..bytes.len() {
            assert!(read_crates(&mut &bytes[..end]).is_err(), "{end}");
        }
    }

    #[test]
    fn env_files_arrive_unchanged() {
        let file = EnvFile {
            name: ".env".into(),
            vars: vec![("A".into(), "é\n".into()), ("B".into(), String::new())],
        };
        let sent = System::new("staging", [], vec![file]);
        let mut bytes = Vec::new();
        write_system(&mut bytes, &sent).unwrap();
        let got = read_system(&mut &bytes[..]).unwrap();
        assert_eq!(got.environment, sent.environment);
        assert_eq!(got.files, sent.files);
        for end in 0..bytes.len() {
            assert!(read_system(&mut &bytes[..end]).is_err(), "{end}");
        }
    }

    #[test]
    fn files_arrive_unchanged() {
        let mut sources = Sources::default();
        sources.add("Spinfile", "");
        let spin = |name: &str, uses: Vec<usize>| Spin {
            name: name.into(),
            module: name.to_uppercase(),
            place: Span { start: 3, end: 5 },
            environments: vec!["test".into()],
            uses,
            version: None,
        };
        sources.spins = vec![spin("a", vec![]), spin("b", vec![0])];
        sources.uses = vec![1];
        sources.add_of(Some(0), "../a/a.dzg", "module A\nend\n");
        sources.environments.push("staging".into());
        sources.add("lib/éé.dzg", "puts \"éé\"\r\n");
        sources.add("main.dzg", "x = 1\n");
        sources.set_common();
        sources.spins[1].version = Version::parse("1.2.0-beta");
        sources.patches = Patches {
            locked: vec![LockedPatch {
                name: "A#b".into(),
                code: "def b\nend".into(),
            }],
            is_shared: true,
            top: Some("../..".into()),
        };
        let read = [
            ((None, "list.txt".to_string()), Ok("a\nb".to_string())),
            ((Some(0), "no".to_string()), Err("no such file".to_string())),
        ];
        let sent = Project {
            sources,
            code: 1,
            files: Files::ready(read.into()),
            folder: None,
            spins: Vec::new(),
            crates: Vec::new(),
            unknown: Vec::new(),
        };
        let mut bytes = Vec::new();
        write_project(&mut bytes, &sent).unwrap();
        let got = read_project(&mut &bytes[..]).unwrap();
        assert_eq!(got.sources, sent.sources);
        assert_eq!(got.code, sent.code);
        assert_eq!(got.files.texts(), sent.files.texts());
        // The command stopped halfway.
        for end in 0..bytes.len() {
            assert!(read_project(&mut &bytes[..end]).is_err(), "{end}");
        }
    }
}
