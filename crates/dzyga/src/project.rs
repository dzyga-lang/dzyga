//! Файл, который дали команде, и проект, в котором он лежит.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use dzyga_syntax::{Error, SourceFile, Sources, Tree, check_together, parse_one, parse_spinfile};

#[cfg(test)]
pub mod tests;

/// Файл в корне проекта.
pub const SPINFILE: &str = "Spinfile";

/// Тексты, с которыми работает команда.
pub struct Project {
    /// `Spinfile`, если он есть, стоит первым, дальше файлы с кодом по порядку.
    pub sources: Sources,
    /// Номер первого файла с кодом. Ноль, если проекта нет: `Spinfile` стоит раньше кода.
    pub code: usize,
}

/// Файл, который дали команде. Его уже прочитали.
struct Given<'a> {
    /// Имя, как его написали.
    name: String,
    /// Настоящий путь.
    real: &'a Path,
    text: String,
}

impl Project {
    /// Читает файл и весь его проект. Второе это номер файла среди файлов с кодом. О проблеме
    /// сообщает сам.
    pub fn read(path: &Path) -> Result<(Self, usize), ()> {
        let name = path.display().to_string();
        let text = read_text(path, &name)?;
        // У канала вроде `/dev/stdin` настоящего пути может и не быть, проекта у него тоже нет.
        let real = fs::canonicalize(path).ok();
        if let Some(real) = &real
            && let Some(root) = real.parent().and_then(find_root)
        {
            let current = current_folder(path);
            let given = Given { name, real, text };
            return Self::read_files(&root, current.as_deref(), Some(given));
        }
        let sources = Sources::one(name, text);
        Ok((Self { sources, code: 0 }, 0))
    }

    /// Читает весь проект с этим корнем. Файлы называет путём от текущей папки. О проблеме
    /// сообщает сам.
    pub fn read_all(root: &Path) -> Result<Self, ()> {
        let current = fs::canonicalize(".").ok();
        let (project, _) = Self::read_files(root, current.as_deref(), None)?;
        Ok(project)
    }

    fn read_files(
        root: &Path,
        current: Option<&Path>,
        mut given: Option<Given>,
    ) -> Result<(Self, usize), ()> {
        let mut sources = Sources::default();
        let shown = |path: &Path| shown_path(path, current);
        read_spinfile(&mut sources, root, shown)?;
        let (files, problems) = find_files(root, given.as_ref().map(|given| given.real));
        for (path, error) in &problems {
            cannot_read(&shown(path), error);
        }
        let mut all_read = problems.is_empty();
        let code = sources.files().len();
        let mut main = 0;
        for path in &files {
            // Второй раз не читаем: файл могли изменить.
            if let Some(given) = given.take_if(|given| given.real == path) {
                main = sources.files().len() - code;
                sources.add(given.name, given.text);
                continue;
            }
            let name = shown(path);
            match read_text(path, &name) {
                Ok(text) => sources.add(name, text),
                Err(()) => all_read = false,
            }
        }
        if !all_read {
            return Err(());
        }
        Ok((Self { sources, code }, main))
    }

    /// Файлы с кодом по порядку.
    pub fn code(&self) -> &[SourceFile] {
        &self.sources.files()[self.code..]
    }

    /// Лежит ли программа в проекте, пусть и из одного файла.
    pub fn is_real(&self) -> bool {
        self.code > 0
    }

    /// Разбирает все файлы с кодом. Ошибки показывает из всех сразу.
    pub fn parse(&self) -> Result<Vec<Tree>, Vec<Error>> {
        let mut trees = Vec::new();
        let mut errors = Vec::new();
        for file in self.code() {
            match parse_one(&file.text, file.start) {
                Ok(tree) => trees.push(tree),
                Err(found) => errors.extend(found),
            }
        }
        if !errors.is_empty() {
            return Err(errors);
        }
        check_together(&trees)?;
        Ok(trees)
    }

    pub fn show(&self, errors: Vec<Error>) {
        show(&self.sources, errors);
    }
}

fn show(sources: &Sources, errors: Vec<Error>) {
    for error in errors {
        eprintln!("{}", error.render(sources));
    }
}

fn read_spinfile(
    sources: &mut Sources,
    root: &Path,
    shown: impl Fn(&Path) -> String,
) -> Result<(), ()> {
    let path = root.join(SPINFILE);
    let name = shown(&path);
    let text = read_text(&path, &name)?;
    let checked = parse_spinfile(&text);
    sources.add(name, text);
    checked.map_err(|errors| show(sources, errors))
}

fn read_text(path: &Path, name: &str) -> Result<String, ()> {
    fs::read_to_string(path).map_err(|error| cannot_read(name, &error))
}

/// Можно ли читать файл снова и снова. Сам его не читает: чтение канала могло бы не закончиться.
/// О проблеме сообщает сам.
pub fn check_can_reread(path: &Path) -> Result<(), ()> {
    let check = || {
        let data = fs::metadata(path)?;
        if data.is_dir() {
            return Err(ErrorKind::IsADirectory.into());
        }
        // Файл, который дали как ввод, с виду обычный, но второй раз он уже пустой.
        let real = fs::canonicalize(path).unwrap_or_default();
        let is_input = [path, &real]
            .iter()
            .any(|path| path.starts_with("/dev/stdin") || path.starts_with("/dev/fd"));
        if !data.is_file() || is_input {
            return Err(io::Error::other(
                "это не обычный файл, за ним не проследить",
            ));
        }
        fs::File::open(path).map(|_| ())
    };
    check().map_err(|error| cannot_read(&path.display().to_string(), &error))
}

fn cannot_read(name: &str, error: &io::Error) {
    let reason = match error.kind() {
        ErrorKind::NotFound => "такого файла нет".to_string(),
        ErrorKind::PermissionDenied => "нет доступа".to_string(),
        ErrorKind::IsADirectory => "это папка".to_string(),
        ErrorKind::InvalidData => "это не текст в UTF-8".to_string(),
        _ => error.to_string(),
    };
    eprintln!("dzyga: не получилось прочитать `{name}`: {reason}");
}

/// Папка, от которой называем файлы проекта. `None`, если файл дали полным путём.
pub fn current_folder(given: &Path) -> Option<PathBuf> {
    if given.is_absolute() {
        return None;
    }
    fs::canonicalize(".").ok()
}

/// Корень проекта, в котором находится текущая папка.
pub fn current_root() -> Option<PathBuf> {
    find_root(&fs::canonicalize(".").ok()?)
}

/// Ближайшая папка со `Spinfile`: эта или выше. Путь к папке должен быть настоящим.
pub fn find_root(folder: &Path) -> Option<PathBuf> {
    let mut folders = folder.ancestors();
    folders.find(|folder| is_root(folder)).map(PathBuf::from)
}

/// Папка с именем `Spinfile` не считается, как и папка `Gemfile` в Bundler.
fn is_root(folder: &Path) -> bool {
    folder.join(SPINFILE).is_file()
}

/// Файлы проекта по порядку и то, что прочитать не получилось. Корень и `main` это настоящие
/// пути. `main` входит всегда.
pub fn find_files(root: &Path, main: Option<&Path>) -> (Vec<PathBuf>, Vec<(PathBuf, io::Error)>) {
    let mut found = Found::default();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if let Err(error) = found.look(&folder, &mut folders) {
            found.problems.push((folder, error));
        }
    }

    let mut files = found.files;
    if let Some(main) = main
        && !files.iter().any(|file| file == main)
    {
        files.push(main.to_path_buf());
    }
    // Один файл берём один раз: под своим именем, а если его здесь нет, то по первой ссылке.
    // Без ссылок не сравниваем: `--watch` обходит проект несколько раз в секунду.
    if !found.links.is_empty() {
        let mut known: HashSet<PathBuf> = files.iter().cloned().collect();
        found.links.sort();
        for link in found.links {
            // О ссылке в никуда скажет чтение файла.
            let real = fs::canonicalize(&link).unwrap_or_else(|_| link.clone());
            if known.insert(real) {
                files.push(link);
            }
        }
    }
    // Пути сравниваются по частям, а части по байтам.
    files.sort();
    found.problems.sort_by(|(a, _), (b, _)| a.cmp(b));
    (files, found.problems)
}

#[derive(Default)]
struct Found {
    files: Vec<PathBuf>,
    /// Ссылки на файлы.
    links: Vec<PathBuf>,
    problems: Vec<(PathBuf, io::Error)>,
}

impl Found {
    /// Разбирает одну папку. Вложенные, которые тоже входят в проект, добавляет в `folders`.
    fn look(&mut self, folder: &Path, folders: &mut Vec<PathBuf>) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            if entry.file_name().as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type()?;
            let is_code = path.extension() == Some(OsStr::new("dzg"));
            if kind.is_dir() {
                if !is_root(&path) {
                    folders.push(path);
                }
            } else if kind.is_file() && is_code {
                self.files.push(path);
            } else if kind.is_symlink() && is_code {
                // Каналы и прочее, что не файл, не читаем: чтение могло бы не закончиться.
                if fs::metadata(&path).is_ok_and(|target| !target.is_file()) {
                    continue;
                }
                self.links.push(path);
            }
        }
        Ok(())
    }
}

/// Как назвать файл проекта: путём от текущей папки, а без неё полным. Оба пути настоящие.
pub fn shown_path(path: &Path, current: Option<&Path>) -> String {
    let Some(current) = current else {
        return path.display().to_string();
    };
    let same = path.components().zip(current.components());
    let same = same.take_while(|(a, b)| a == b).count();
    // На Windows файл может быть на другом диске.
    if same == 0 {
        return path.display().to_string();
    }
    let up = current
        .components()
        .skip(same)
        .map(|_| Component::ParentDir);
    let shown: PathBuf = up.chain(path.components().skip(same)).collect();
    if shown.as_os_str().is_empty() {
        return ".".to_string();
    }
    shown.display().to_string()
}
