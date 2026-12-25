//! How `dzyga run --watch` gives a new version to the program that is running. The version is the
//! texts themselves: by the time the program takes it, the files can be different.

use std::io::{self, Read, Write};

use crate::project::Project;
use crate::test::messages::{read_project, write_project};

#[cfg(test)]
mod tests;

/// A path that means that there is no link.
pub const NONE: &str = "-";

/// Everything that a program is made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bundle {
    /// The number of the file being run.
    main: usize,
    /// All texts, see `write_project`.
    project: Vec<u8>,
}

impl Bundle {
    /// The project has already been checked: macros have read their files.
    pub fn new(project: &Project, main: usize) -> Self {
        let mut bytes = Vec::new();
        write_project(&mut bytes, project).expect("memory takes any bytes");
        Self {
            main,
            project: bytes,
        }
    }

    /// The same project and the number of the file being run.
    pub fn project(self) -> io::Result<(Project, usize)> {
        Ok((read_project(&mut &self.project[..])?, self.main))
    }

    fn write(&self, number: u64) -> Vec<u8> {
        let mut out = Vec::new();
        for count in [number, self.main as u64, self.project.len() as u64] {
            out.extend(count.to_le_bytes());
        }
        out.extend(&self.project);
        out
    }

    fn read(from: &mut dyn Read) -> io::Result<(u64, Self)> {
        let number = read_number(from)?;
        let main = read_count(from)?;
        let len = read_number(from)?;
        let mut project = Vec::new();
        from.take(len).read_to_end(&mut project)?;
        if project.len() as u64 != len {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok((number, Self { main, project }))
    }
}

fn read_number(from: &mut dyn Read) -> io::Result<u64> {
    let mut bytes = [0; 8];
    from.read_exact(&mut bytes)?;
    Ok(u64::from_le_bytes(bytes))
}

fn read_count(from: &mut dyn Read) -> io::Result<usize> {
    usize::try_from(read_number(from)?).map_err(io::Error::other)
}

/// What the program says about the version with this number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    /// It will take the version before its next command.
    Got(u64),
    Done(u64),
    /// It has to start again.
    Refused(u64),
}

impl Answer {
    fn write(self, to: &mut dyn Write) -> io::Result<()> {
        let (kind, number) = match self {
            Self::Got(number) => (b'g', number),
            Self::Done(number) => (b'd', number),
            Self::Refused(number) => (b'r', number),
        };
        let mut bytes = vec![kind];
        bytes.extend(number.to_le_bytes());
        to.write_all(&bytes)
    }

    fn read(from: &mut dyn Read) -> io::Result<Self> {
        let mut kind = [0];
        from.read_exact(&mut kind)?;
        let number = read_number(from)?;
        match kind {
            [b'g'] => Ok(Self::Got(number)),
            [b'd'] => Ok(Self::Done(number)),
            [b'r'] => Ok(Self::Refused(number)),
            _ => Err(io::ErrorKind::InvalidData.into()),
        }
    }
}

#[cfg(unix)]
mod unix {
    use std::env;
    use std::fs::{self, DirBuilder};
    use std::io::{self, BufReader, Write};
    use std::os::unix::fs::DirBuilderExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::process;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    use super::{Answer, Bundle};

    /// How long the command waits for the process with the program. It answers at once, even if the
    /// program itself is busy, so this is only for a machine that is very slow.
    const WAIT: Duration = Duration::from_secs(10);

    /// The side of the command.
    pub struct Link {
        /// Nobody else can come into this folder. It is deleted when the program has come.
        folder: PathBuf,
        listener: Option<UnixListener>,
        talk: Option<Talk>,
    }

    struct Talk {
        stream: UnixStream,
        answers: Receiver<Answer>,
        reader: JoinHandle<()>,
    }

    impl Link {
        /// The path of a socket has about a hundred bytes, and the usual temporary folder can be
        /// deeper than that.
        pub fn new() -> io::Result<Self> {
            Self::new_in(&env::temp_dir()).or_else(|_| Self::new_in(Path::new("/tmp")))
        }

        pub fn new_in(temp: &Path) -> io::Result<Self> {
            static COUNT: AtomicU64 = AtomicU64::new(0);
            let number = COUNT.fetch_add(1, Ordering::Relaxed);
            let folder = temp.join(format!("dzyga-{}-{number}", process::id()));
            // A folder of another process with the same number could have stayed.
            let _ = fs::remove_dir_all(&folder);
            DirBuilder::new().mode(0o700).create(&folder)?;
            let mut link = Self {
                folder,
                listener: None,
                talk: None,
            };
            let listener = UnixListener::bind(link.path())?;
            listener.set_nonblocking(true)?;
            link.listener = Some(listener);
            Ok(link)
        }

        pub fn path(&self) -> PathBuf {
            self.folder.join("link")
        }

        /// Whether the program has come.
        fn accept(&mut self) -> bool {
            let Some(listener) = &self.listener else {
                return self.talk.is_some();
            };
            let Ok((stream, _)) = listener.accept() else {
                return false;
            };
            self.talk = talk(stream).ok();
            self.listener = None;
            let _ = fs::remove_dir_all(&self.folder);
            self.talk.is_some()
        }

        /// Gives the version to the program. `false` if it did not get it. `is_alive` tells whether
        /// there is still somebody to wait for. Answers about other versions go to `other`.
        pub fn send(
            &mut self,
            number: u64,
            bundle: &Bundle,
            is_alive: &mut dyn FnMut() -> bool,
            other: &mut dyn FnMut(Answer),
        ) -> bool {
            let start = Instant::now();
            // The process could have started just now.
            while !self.accept() {
                if self.listener.is_none() || start.elapsed() > WAIT || !is_alive() {
                    return false;
                }
                thread::sleep(Duration::from_millis(5));
            }
            let Some(talk) = &mut self.talk else {
                return false;
            };
            if talk.stream.write_all(&bundle.write(number)).is_err() {
                return false;
            }
            loop {
                match talk.answers.recv_timeout(WAIT) {
                    Ok(Answer::Got(got)) if got == number => return true,
                    Ok(answer) => other(answer),
                    Err(_) => return false,
                }
            }
        }

        /// What the program has said since the last time.
        pub fn answers(&mut self) -> Vec<Answer> {
            self.accept();
            let talk = self.talk.iter();
            talk.flat_map(|talk| talk.answers.try_iter()).collect()
        }

        /// The same when the program has already ended.
        pub fn last_answers(mut self) -> Vec<Answer> {
            let Some(talk) = self.talk.take() else {
                return Vec::new();
            };
            let _ = talk.reader.join();
            talk.answers.try_iter().collect()
        }
    }

    impl Drop for Link {
        fn drop(&mut self) {
            // If the program has come, the folder is already gone.
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    fn talk(stream: UnixStream) -> io::Result<Talk> {
        // On some systems it takes this from the listener.
        stream.set_nonblocking(false)?;
        stream.set_write_timeout(Some(WAIT))?;
        let mut from = BufReader::new(stream.try_clone()?);
        let (sender, answers) = mpsc::channel();
        let read = move || {
            while let Ok(answer) = Answer::read(&mut from) {
                if sender.send(answer).is_err() {
                    return;
                }
            }
        };
        Ok(Talk {
            stream,
            answers,
            reader: thread::Builder::new().spawn(read)?,
        })
    }

    /// The side of the program.
    pub struct Desk {
        /// The last version that the program has not taken yet, and its number.
        last: Arc<Mutex<Option<(u64, Bundle)>>>,
        pub flag: Arc<AtomicBool>,
        stream: Mutex<UnixStream>,
    }

    impl Desk {
        pub fn open(path: &Path) -> io::Result<Self> {
            let stream = UnixStream::connect(path)?;
            let mut from = BufReader::new(stream.try_clone()?);
            let mut to = stream.try_clone()?;
            let (last, flag) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
            let desk = Self {
                last: last.clone(),
                flag: flag.clone(),
                stream: Mutex::new(stream),
            };
            let read = move || {
                while let Ok((number, bundle)) = Bundle::read(&mut from) {
                    let mut place = last.lock().unwrap_or_else(PoisonError::into_inner);
                    *place = Some((number, bundle));
                    drop(place);
                    flag.store(true, Ordering::Relaxed);
                    if Answer::Got(number).write(&mut to).is_err() {
                        return;
                    }
                }
            };
            thread::Builder::new().spawn(read)?;
            Ok(desk)
        }

        pub fn take(&self) -> Option<(u64, Bundle)> {
            let mut last = self.last.lock().unwrap_or_else(PoisonError::into_inner);
            last.take()
        }

        pub fn answer(&self, answer: Answer) {
            let mut stream = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
            // Without the command this process ends too.
            let _ = answer.write(&mut *stream);
        }
    }
}

/// There is no such link here yet, so the program always starts again.
#[cfg(not(unix))]
mod other {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use super::{Answer, Bundle};

    pub struct Link;

    impl Link {
        pub fn new() -> io::Result<Self> {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub fn path(&self) -> PathBuf {
            PathBuf::new()
        }

        pub fn send(
            &mut self,
            _: u64,
            _: &Bundle,
            _: &mut dyn FnMut() -> bool,
            _: &mut dyn FnMut(Answer),
        ) -> bool {
            false
        }

        pub fn answers(&mut self) -> Vec<Answer> {
            Vec::new()
        }

        pub fn last_answers(self) -> Vec<Answer> {
            Vec::new()
        }
    }

    pub struct Desk {
        pub flag: Arc<AtomicBool>,
    }

    impl Desk {
        pub fn open(_: &Path) -> io::Result<Self> {
            Err(io::ErrorKind::Unsupported.into())
        }

        pub fn take(&self) -> Option<(u64, Bundle)> {
            None
        }

        pub fn answer(&self, _: Answer) {}
    }
}

#[cfg(not(unix))]
pub use other::{Desk, Link};
#[cfg(unix)]
pub use unix::{Desk, Link};
