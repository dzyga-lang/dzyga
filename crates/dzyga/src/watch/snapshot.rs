//! Что прочитала бы команда `dzyga run` и что в этом изменилось.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::mem;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use crate::project::{SPINFILE, current_folder, find_files, find_root, shown_path};

#[cfg(test)]
mod tests;

/// Состояние файла или причина, по которой его не посмотреть.
type Mark = Result<State, ErrorKind>;

/// По нему видно, что файл сохранили или заменили другим. Сам текст не читаем.
#[derive(Debug, PartialEq)]
struct State {
    /// На некоторых системах времени нет.
    saved: Option<SystemTime>,
    size: u64,
    /// Диск и номер файла на нём.
    #[cfg(unix)]
    id: (u64, u64),
    /// Права и вид: файл, папка, канал.
    #[cfg(unix)]
    mode: u32,
}

fn mark(path: &Path) -> Mark {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;

    let data = fs::metadata(path).map_err(|error| error.kind())?;
    Ok(State {
        saved: data.modified().ok(),
        size: data.len(),
        #[cfg(unix)]
        id: (data.dev(), data.ino()),
        #[cfg(unix)]
        mode: data.mode(),
    })
}

/// Все файлы, которые прочитала бы `dzyga run` в этот момент.
#[derive(Debug, PartialEq)]
pub struct Snapshot {
    /// Файл, который дали команде.
    given: Mark,
    /// Его настоящий путь. `None`, если файла ещё ни разу не было.
    real: Option<PathBuf>,
    root: Option<PathBuf>,
    /// `Spinfile`, файлы проекта и папки, которые не прочитать. Пути настоящие.
    files: BTreeMap<PathBuf, Mark>,
}

/// За чем следит команда.
pub struct Watched {
    /// Файл, как его написали.
    path: PathBuf,
    /// Последний известный настоящий путь: у удалённого файла его не узнать.
    real: Option<PathBuf>,
    current: Option<PathBuf>,
}

impl Watched {
    pub fn new(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
            real: None,
            current: current_folder(path),
        }
    }

    pub fn look(&mut self) -> Snapshot {
        if let Ok(real) = fs::canonicalize(&self.path) {
            self.real = Some(real);
        }
        let real = self.real.clone();
        let root = real.as_deref().and_then(Path::parent).and_then(find_root);
        let mut files: BTreeMap<PathBuf, Mark> = BTreeMap::new();
        if let Some(root) = &root {
            let (code, problems) = find_files(root, real.as_deref());
            // Пути уже по порядку: собрать сразу быстрее, чем вставлять по одному.
            let marks = code.into_iter().map(|path| {
                let mark = mark(&path);
                (path, mark)
            });
            files = marks.collect();
            let spinfile = root.join(SPINFILE);
            let spinfile_mark = mark(&spinfile);
            files.insert(spinfile, spinfile_mark);
            for (path, error) in problems {
                files.insert(path, Err(error.kind()));
            }
        }
        Snapshot {
            given: mark(&self.path),
            real,
            root,
            files,
        }
    }

    /// Имена изменённых файлов по порядку, `Spinfile` первым.
    pub fn names(&self, changed: &Changed) -> Vec<String> {
        let given = self.real.as_ref().unwrap_or(&self.path);
        let mut places: BTreeSet<_> = changed.files.iter().collect();
        let place = (Kind::Code, given.clone());
        if changed.given {
            places.insert(&place);
        }
        let names = places.into_iter().map(|(_, path)| {
            if path == given {
                self.path.display().to_string()
            } else {
                shown_path(path, self.current.as_deref())
            }
        });
        names.collect()
    }
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Spinfile,
    Code,
}

/// Что изменилось.
#[derive(Debug, Default, PartialEq)]
pub struct Changed {
    /// Файл, который дали команде.
    given: bool,
    /// Остальные файлы.
    files: BTreeSet<(Kind, PathBuf)>,
}

impl Changed {
    fn is_empty(&self) -> bool {
        !self.given && self.files.is_empty()
    }

    /// Добавляет разницу между снимками. Если они разные, что-то добавит всегда.
    fn add(&mut self, old: &Snapshot, new: &Snapshot) {
        // Почти всегда снимки одинаковые, а поиск по путям дольше.
        if old == new {
            return;
        }
        self.given |= old.given != new.given || old.real != new.real;
        let same_root = old.root == new.root;
        if !same_root && old.real == new.real {
            // Обе папки над одним файлом. Появился или исчез `Spinfile` в той, что ближе к нему.
            let roots = [&old.root, &new.root].into_iter().flatten();
            let nearest = roots.max_by_key(|root| root.components().count());
            let spinfile = nearest.map(|root| (Kind::Spinfile, root.join(SPINFILE)));
            self.files.extend(spinfile);
        }
        for path in old.files.keys().chain(new.files.keys()) {
            let (before, after) = (old.files.get(path), new.files.get(path));
            // С другим корнем файлы входят и выходят из проекта, хотя их никто не трогал.
            let only_moved = !same_root && (before.is_none() || after.is_none());
            // Об этом файле уже сказано в `given`.
            let is_given = [&old.real, &new.real]
                .into_iter()
                .any(|real| real.as_ref() == Some(path));
            if before == after || only_moved || is_given {
                continue;
            }
            let kind = if path.ends_with(SPINFILE) {
                Kind::Spinfile
            } else {
                Kind::Code
            };
            self.files.insert((kind, path.clone()));
        }
    }
}

/// Решает, когда проверять новую версию.
pub struct Changes {
    /// Снимок, после которого проверяли прошлую.
    checked: Rc<Snapshot>,
    last: Rc<Snapshot>,
    /// Всё, что менялось после проверки, даже если потом вернулось.
    changed: Changed,
}

impl Changes {
    pub fn new(first: Snapshot) -> Self {
        let first = Rc::new(first);
        Self {
            checked: Rc::clone(&first),
            last: first,
            changed: Changed::default(),
        }
    }

    /// Берёт следующий снимок. Ответ есть, если после правок файлы уже не меняются.
    pub fn next(&mut self, new: Snapshot) -> Option<Changed> {
        let is_quiet = *self.last == new;
        self.changed.add(&self.last, &new);
        self.last = Rc::new(new);
        if !is_quiet || self.changed.is_empty() {
            return None;
        }
        // Между снимками `Spinfile` мог на время исчезнуть, и правки остальных файлов по
        // соседним снимкам не видны.
        self.changed.add(&self.checked, &self.last);
        self.checked = Rc::clone(&self.last);
        Some(mem::take(&mut self.changed))
    }
}
