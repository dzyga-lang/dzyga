//! Что говорят друг другу команда и процесс с тестами. Команда передаёт все файлы и номера
//! тестов, обратно идут `Message`.

use std::io::{self, Read, Write};

use dzyga_syntax::Sources;

use crate::project::Project;

/// Перед каждым стоят его первая буква и длина.
#[derive(Debug, PartialEq)]
pub enum Message {
    /// Файл разобран, можно давать тест.
    Ready,
    Output(Vec<u8>),
    /// Дальше вывод этого теста не показываем.
    Cut,
    /// Готовый текст поломки.
    Failed(String),
    /// Тест закончился.
    Done,
}

impl Message {
    pub fn write(&self, to: &mut dyn Write) -> io::Result<()> {
        let (letter, data) = match self {
            Self::Ready => (b'r', &[][..]),
            Self::Output(bytes) => (b'o', &bytes[..]),
            Self::Cut => (b'c', &[][..]),
            Self::Failed(text) => (b'f', text.as_bytes()),
            Self::Done => (b'd', &[][..]),
        };
        to.write_all(&[letter])?;
        write_bytes(to, data)?;
        to.flush()
    }

    /// Ошибка, если сообщений больше не будет.
    pub fn read(from: &mut dyn Read) -> io::Result<Self> {
        let mut letter = [0];
        from.read_exact(&mut letter)?;
        let data = read_bytes(from)?;
        Ok(match letter[0] {
            b'r' => Self::Ready,
            b'o' => Self::Output(data),
            b'c' => Self::Cut,
            b'f' => Self::Failed(String::from_utf8_lossy(&data).into_owned()),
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
    // Места берём столько, сколько пришло на самом деле.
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

/// Имена и тексты файлов, перед ними их число, номер первого с кодом и того, который дали команде.
pub fn write_project(to: &mut dyn Write, project: &Project) -> io::Result<()> {
    let files = project.sources.files();
    write_number(to, files.len())?;
    write_number(to, project.code)?;
    write_number(to, project.main)?;
    for file in files {
        write_text(to, &file.name)?;
        write_text(to, &file.text)?;
    }
    Ok(())
}

pub fn read_project(from: &mut dyn Read) -> io::Result<Project> {
    let count = read_number(from)?;
    let code = read_number(from)?;
    let main = read_number(from)?;
    if main >= count || code > main {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut sources = Sources::default();
    for _ in 0..count {
        let name = read_text(from)?;
        sources.add(name, read_text(from)?);
    }
    Ok(Project {
        sources,
        code,
        main,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_arrive_unchanged() {
        let mut sources = Sources::default();
        sources.add("Spinfile", "");
        sources.add("lib/ёж.dzg", "puts \"ёж\"\r\n");
        sources.add("main.dzg", "x = 1\n");
        let sent = Project {
            sources,
            code: 1,
            main: 2,
        };
        let mut bytes = Vec::new();
        write_project(&mut bytes, &sent).unwrap();
        let got = read_project(&mut &bytes[..]).unwrap();
        assert_eq!(got.sources, sent.sources);
        assert_eq!((got.code, got.main), (sent.code, sent.main));
        // Команда остановилась посередине.
        for end in 0..bytes.len() {
            assert!(read_project(&mut &bytes[..end]).is_err(), "{end}");
        }
    }
}
