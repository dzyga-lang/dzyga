//! What the command and the test process say to each other. The command sends all files and the
//! numbers of tests, `Message`s come back.

use std::collections::BTreeMap;
use std::env;
use std::io::{self, Read, Write};

use dzyga_interp::{EnvFile, System};
use dzyga_macro::Files;
use dzyga_syntax::Sources;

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

/// Names and texts of files, before them their count and the number of the first one with code.
/// After them the files that macros have read: their code runs in the test process again.
pub fn write_project(to: &mut dyn Write, project: &Project) -> io::Result<()> {
    let files = project.written();
    write_number(to, files.len())?;
    write_number(to, project.code)?;
    write_number(to, project.sources.environments.len())?;
    for environment in &project.sources.environments {
        write_text(to, environment)?;
    }
    for file in files {
        write_text(to, &file.name)?;
        write_text(to, &file.text)?;
    }
    let read = project.files.texts();
    write_number(to, read.len())?;
    for (path, text) in read {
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
    sources.environments.clear();
    for _ in 0..read_number(from)? {
        sources.environments.push(read_text(from)?);
    }
    for _ in 0..count {
        let name = read_text(from)?;
        sources.add(name, read_text(from)?);
    }
    let mut read = BTreeMap::new();
    for _ in 0..read_number(from)? {
        let path = read_text(from)?;
        let is_ok = read_number(from)? == 1;
        let text = read_text(from)?;
        read.insert(path, if is_ok { Ok(text) } else { Err(text) });
    }
    let files = Files::ready(read);
    Ok(Project {
        sources,
        code,
        files,
        folder: None,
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
        sources.environments.push("staging".into());
        sources.add("lib/éé.dzg", "puts \"éé\"\r\n");
        sources.add("main.dzg", "x = 1\n");
        let read = [
            ("list.txt".to_string(), Ok("a\nb".to_string())),
            ("no".to_string(), Err("no such file".to_string())),
        ];
        let sent = Project {
            sources,
            code: 1,
            files: Files::ready(read.into()),
            folder: None,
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
