//! Typing in the terminal: moves in the text, history, Tab, indents and colors.
//!
//! The editor lives in its own thread. While a person types, it asks questions about the code, and
//! the thread with the console answers them: only that one has the program.

pub mod typing;

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::env;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, IsTerminal, Write};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use dzyga_interp::{Input, Lines, NOT_TEXT, NoLine};
use rustyline::completion::Completer;
use rustyline::config::Behavior;
use rustyline::error::ReadlineError;
use rustyline::highlight::{CmdKind, Highlighter};
use rustyline::hint::Hinter;
use rustyline::history::{FileHistory, History};
use rustyline::validate::Validator;
use rustyline::{
    Cmd, CompletionType, ConditionalEventHandler, Config, Context, Event, EventContext,
    EventHandler, Helper, KeyCode, KeyEvent, Modifiers, RepeatCount,
};

/// How many inputs are remembered.
const HISTORY: usize = 1000;
const FILE: &str = ".dzyga_history";
/// Longer lists are shown only after a question.
const MAX_SHOWN: usize = 200;

const SIGINT: i32 = signal_hook::consts::SIGINT;

/// What the editor asks while a person types.
pub enum Question<'a> {
    /// Whether this input needs more lines.
    IsUnfinished(&'a str),
    /// What can be at the end of this text instead of the last word.
    Complete(&'a str),
}

pub enum Answer {
    IsUnfinished(bool),
    /// Where the word starts and what it can become.
    Complete(usize, Vec<String>),
}

/// What a person has typed.
pub enum Edited {
    Text(String),
    /// Ctrl+C.
    Cancelled,
    /// Ctrl+D on an empty line.
    End,
    /// The line is not UTF-8.
    NotText,
}

enum Request {
    /// Code after this prompt, there can already be a text.
    Code { prompt: String, text: String },
    /// A line for `gets`.
    Line,
}

enum Message {
    IsUnfinished(String),
    Complete(String),
    /// The answer to a request and a problem with the history.
    Read(Result<Edited, String>, Option<String>),
}

pub struct Editor {
    /// `None` only when the editor is going away.
    requests: Option<Sender<Request>>,
    messages: Receiver<Message>,
    answers: Option<Sender<Answer>>,
    thread: Option<JoinHandle<()>>,
    /// What came to `gets` together with its line.
    rest: RefCell<Vec<String>>,
    /// Ctrl+C in `gets` ends the program.
    is_program: bool,
    trouble: Cell<Option<String>>,
}

/// Whether the editor can work here: the input is a terminal, and the terminal can do more than
/// print.
pub fn is_possible() -> bool {
    let term = env::var("TERM").unwrap_or_default();
    let mut simple = ["dumb", "cons25", "emacs"].iter();
    let is_simple = simple.any(|simple| term.eq_ignore_ascii_case(simple));
    // The editor opens the terminal itself: the output can go to a file.
    std::io::stdin().is_terminal() && !is_simple && File::open("/dev/tty").is_ok()
}

/// Opens the editor when it is needed first.
#[derive(Default)]
pub struct Keyboard {
    can_edit: bool,
    /// See `Editor::open`.
    is_program: bool,
    editor: Option<Rc<Editor>>,
}

impl Keyboard {
    pub fn new(can_edit: bool, is_program: bool) -> Self {
        Self {
            can_edit,
            is_program,
            editor: None,
        }
    }

    /// `None` if a person types to a simple terminal or it is not a person. From now on `gets`
    /// reads from the editor too: it can already hold what is typed ahead.
    pub fn editor(&mut self, input: &mut Input, errors: &mut dyn Write) -> Option<Rc<Editor>> {
        if self.can_edit && self.editor.is_none() {
            self.editor = Editor::open(self.is_program).map(Rc::new);
            self.can_edit = self.editor.is_some();
        }
        let editor = self.editor.clone()?;
        input.read_from(editor.clone());
        editor.report(errors);
        Some(editor)
    }
}

impl Editor {
    /// `is_program`: Ctrl+C in `gets` ends the program, as it does without the editor. `None` if
    /// the terminal did not open.
    pub fn open(is_program: bool) -> Option<Self> {
        let (requests, wanted) = channel();
        let (to_console, messages) = channel();
        let (answers, answered) = channel();
        let ask = Arc::new(Ask {
            channels: Mutex::new((to_console.clone(), answered)),
            is_code: AtomicBool::new(false),
            line: Mutex::new(None),
        });
        let (history, trouble) = Remembered::open();
        let mut keys = Keys::open(ask, history).ok()?;
        let work = move || {
            while let Ok(request) = wanted.recv() {
                let typed = keys.read(request);
                let trouble = keys.history.trouble.take();
                if to_console.send(Message::Read(typed, trouble)).is_err() {
                    break;
                }
            }
        };
        let thread = thread::Builder::new().name("editor".into());
        Some(Self {
            requests: Some(requests),
            messages,
            answers: Some(answers),
            thread: Some(thread.spawn(work).ok()?),
            rest: RefCell::default(),
            is_program,
            trouble: Cell::new(trouble),
        })
    }

    /// Says what has gone wrong with the history, once.
    pub fn report(&self, errors: &mut dyn Write) {
        if let Some(trouble) = self.trouble.take() {
            // The console works the same without this write.
            let _ = writeln!(errors, "dzyga: {trouble}");
        }
    }

    /// Reads an input, `answer` helps to type it.
    pub fn code(
        &self,
        prompt: &str,
        answer: &mut dyn FnMut(Question) -> Answer,
    ) -> Result<Edited, String> {
        let request = Request::Code {
            prompt: prompt.to_string(),
            text: self.rest.take().join("\n"),
        };
        self.read(request, answer)
    }

    fn read(
        &self,
        request: Request,
        answer: &mut dyn FnMut(Question) -> Answer,
    ) -> Result<Edited, String> {
        let gone = |_| "the editor has stopped".to_string();
        let requests = self.requests.as_ref().expect("the editor is here");
        let answers = self.answers.as_ref().expect("the editor is here");
        requests.send(request).map_err(|_| gone(()))?;
        loop {
            let answer = match self.messages.recv().map_err(|_| gone(()))? {
                Message::IsUnfinished(text) => answer(Question::IsUnfinished(&text)),
                Message::Complete(text) => answer(Question::Complete(&text)),
                Message::Read(typed, trouble) => {
                    if trouble.is_some() {
                        self.trouble.set(trouble);
                    }
                    return typed;
                }
            };
            answers.send(answer).map_err(|_| gone(()))?;
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        // Without the answers the editor stops waiting for keys and gives the terminal back.
        self.requests = None;
        self.answers = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Lines for Editor {
    fn line(&self) -> Result<Option<String>, NoLine> {
        let mut rest = self.rest.borrow_mut();
        if !rest.is_empty() {
            return Ok(Some(rest.remove(0)));
        }
        let typed = self.read(Request::Line, &mut |question| match question {
            Question::IsUnfinished(_) => Answer::IsUnfinished(false),
            Question::Complete(text) => Answer::Complete(text.len(), Vec::new()),
        });
        match typed {
            Ok(Edited::Text(text)) => {
                // Several lines can be pasted at once.
                rest.extend(text.split('\n').map(String::from));
                Ok(Some(rest.remove(0)))
            }
            Ok(Edited::End) => Ok(None),
            Ok(Edited::NotText) => Err(NoLine::Failed(NOT_TEXT.into())),
            Ok(Edited::Cancelled) => {
                if self.is_program {
                    let _ = signal_hook::low_level::emulate_default_handler(SIGINT);
                }
                Err(NoLine::Stopped)
            }
            Err(reason) => {
                let message = format!("could not read the input: {reason}");
                Err(NoLine::Failed(message))
            }
        }
    }
}

/// What works in the thread of the editor.
struct Keys {
    editor: rustyline::Editor<Assistant, FileHistory>,
    ask: Arc<Ask>,
    history: Remembered,
}

impl Keys {
    fn open(ask: Arc<Ask>, mut history: Remembered) -> rustyline::Result<Self> {
        let known = history.known.take().unwrap_or_default();
        let mut editor = rustyline::Editor::with_history(config(), known)?;
        editor.set_helper(Some(Assistant {
            ask: ask.clone(),
            has_colors: env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
        }));
        let mut bind = |code, modifiers, key| {
            let handler = Key {
                ask: ask.clone(),
                key,
            };
            let handler = EventHandler::Conditional(Box::new(handler));
            editor.bind_sequence(KeyEvent(code, modifiers), handler);
        };
        bind(KeyCode::Enter, Modifiers::NONE, '\n');
        // Enter that was pressed before the editor has opened comes like this.
        bind(KeyCode::Char('J'), Modifiers::CTRL, '\n');
        bind(KeyCode::Tab, Modifiers::NONE, '\t');
        // The last letters of the words that stand one level out.
        for letter in "defy)]}".chars() {
            bind(KeyCode::Char(letter), Modifiers::NONE, letter);
        }
        Ok(Self {
            editor,
            ask,
            history,
        })
    }

    fn read(&mut self, request: Request) -> Result<Edited, String> {
        let is_code = matches!(request, Request::Code { .. });
        self.ask.is_code.store(is_code, Ordering::Relaxed);
        let result = match request {
            Request::Code { prompt, text } => {
                let result = self.editor.readline_with_initial(&prompt, (&text, ""));
                if let Ok(text) = &result {
                    self.history.add(&mut self.editor, text);
                }
                result
            }
            Request::Line => {
                // The answers are not code: the arrows must not show it.
                let known = std::mem::take(self.editor.history_mut());
                let result = self.editor.readline("");
                *self.editor.history_mut() = known;
                result
            }
        };
        match result {
            Ok(text) => Ok(Edited::Text(text)),
            Err(ReadlineError::Eof) => Ok(Edited::End),
            Err(ReadlineError::Interrupted) => Ok(Edited::Cancelled),
            Err(ReadlineError::Io(error)) if error.kind() == ErrorKind::InvalidData => {
                Ok(Edited::NotText)
            }
            Err(error) => Err(error.to_string()),
        }
    }
}

fn config() -> Config {
    let config = Config::builder()
        .behavior(Behavior::PreferTerm)
        .completion_type(CompletionType::List)
        .completion_prompt_limit(MAX_SHOWN);
    let config = config.max_history_size(HISTORY);
    config.expect("the number is not negative").build()
}

/// The history and the file with it.
struct Remembered {
    /// What was in the file, until the editor takes it.
    known: Option<FileHistory>,
    /// `None` if the history lives only until the end.
    file: Option<PathBuf>,
    trouble: Option<String>,
}

impl Remembered {
    fn open() -> (Self, Option<String>) {
        let mut known = FileHistory::with_config(&config());
        let home = env::var_os("HOME").filter(|home| !home.is_empty());
        let mut file = home.map(|home| PathBuf::from(home).join(FILE));
        let mut trouble = None;
        match file.as_ref().map(|file| known.load(file)) {
            None => {
                let reason = "`HOME` is not set";
                trouble = Some(format!(
                    "could not find the file with the history: {reason}"
                ));
            }
            Some(Err(error)) if !is_missing(&error) => {
                trouble = Some(problem("read", file.take(), &error));
            }
            Some(_) => {}
        }
        let known = Some(known);
        let remembered = Self {
            known,
            file,
            trouble: None,
        };
        (remembered, trouble)
    }

    /// Remembers an input. It gets to the file at once: the console can be stopped while the input
    /// is running.
    fn add(&mut self, editor: &mut rustyline::Editor<Assistant, FileHistory>, text: &str) {
        if text.trim().is_empty() || !editor.add_history_entry(text).unwrap_or(false) {
            return;
        }
        let Some(file) = &self.file else { return };
        let made = make_private(file).map_err(ReadlineError::from);
        if let Err(error) = made.and_then(|()| editor.append_history(file)) {
            self.trouble = Some(problem("write", self.file.take(), &error));
        }
    }
}

/// Another console can be making the same file now, so it is not emptied.
fn make_private(file: &PathBuf) -> std::io::Result<()> {
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file).map(drop)
}

fn is_missing(error: &ReadlineError) -> bool {
    matches!(error, ReadlineError::Io(error) if error.kind() == ErrorKind::NotFound)
}

fn problem(what: &str, file: Option<PathBuf>, error: &ReadlineError) -> String {
    let file = file.unwrap_or_default();
    format!("could not {what} the history, {}: {error}", file.display())
}

/// Asks the thread with the console.
struct Ask {
    /// Only this thread uses it, the lock is for the compiler.
    channels: Mutex<(Sender<Message>, Receiver<Answer>)>,
    /// Whether a person types code and not a line for `gets`.
    is_code: AtomicBool,
    /// The new text of the line before the cursor. No command of the editor replaces it and leaves
    /// the cursor at its end, but the completion does.
    line: Mutex<Option<String>>,
}

impl Ask {
    fn is_code(&self) -> bool {
        self.is_code.load(Ordering::Relaxed)
    }

    /// `None` if there is nobody to answer.
    fn send(&self, message: Message) -> Option<Answer> {
        let channels = self.channels.lock().ok()?;
        channels.0.send(message).ok()?;
        channels.1.recv().ok()
    }
}

/// Enter, Tab and the letters that end a word one level out.
struct Key {
    ask: Arc<Ask>,
    key: char,
}

impl ConditionalEventHandler for Key {
    fn handle(&self, _: &Event, _: RepeatCount, _: bool, context: &EventContext) -> Option<Cmd> {
        let is_code = self.ask.is_code();
        let before = &context.line()[..context.pos()];
        match self.key {
            '\n' if is_code => {
                let message = Message::IsUnfinished(context.line().to_string());
                match self.ask.send(message) {
                    Some(Answer::IsUnfinished(true)) => {
                        let line = format!("\n{}", typing::next_indent(before));
                        Some(Cmd::Insert(1, line))
                    }
                    Some(_) => Some(Cmd::AcceptLine),
                    None => Some(Cmd::Interrupt),
                }
            }
            '\n' => Some(Cmd::AcceptLine),
            '\t' if !is_code => Some(Cmd::Insert(1, "\t".into())),
            '\t' => {
                let line = before.rsplit('\n').next().unwrap_or_default();
                let is_blank = line.trim().is_empty();
                is_blank.then(|| Cmd::Insert(1, typing::INDENT.into()))
            }
            letter if is_code => {
                *self.ask.line.lock().ok()? = Some(typing::dedented(before, letter)?);
                Some(Cmd::Complete)
            }
            _ => None,
        }
    }
}

/// Completes and colors what is typed.
struct Assistant {
    ask: Arc<Ask>,
    has_colors: bool,
}

impl Helper for Assistant {}
impl Validator for Assistant {}
impl Hinter for Assistant {
    type Hint = String;
}

impl Completer for Assistant {
    type Candidate = String;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<String>)> {
        let changed = self.ask.line.lock().ok().and_then(|mut line| line.take());
        if let Some(changed) = changed {
            let start = line[..pos].rfind('\n').map_or(0, |at| at + 1);
            return Ok((start, vec![changed]));
        }
        match self.ask.send(Message::Complete(line[..pos].to_string())) {
            Some(Answer::Complete(start, found)) => Ok((start, found)),
            Some(_) => Ok((pos, Vec::new())),
            None => Err(ReadlineError::Interrupted),
        }
    }
}

impl Highlighter for Assistant {
    fn highlight<'l>(&self, line: &'l str, _: usize) -> Cow<'l, str> {
        if self.has_colors && self.ask.is_code() {
            Cow::Owned(typing::colored(line))
        } else {
            Cow::Borrowed(line)
        }
    }

    fn highlight_char(&self, _: &str, _: usize, kind: CmdKind) -> bool {
        self.has_colors && self.ask.is_code() && kind != CmdKind::MoveCursor
    }
}
