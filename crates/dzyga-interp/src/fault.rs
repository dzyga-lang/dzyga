//! Why the code of a program cannot go on. Each reason has the name of its error, so `rescue` can
//! catch it.

use std::fmt;

use dzyga_ir::{ClassId, Miss, Program};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::{Error, Span};

use crate::actors;
use crate::falls;
use crate::value::{Raised, Value};

/// The reason of an operation that has failed. It has no place yet. Not in a box: with a result that
/// small arithmetic of the interpreter is 3 % slower.
#[derive(Debug)]
pub struct Fault(Reason);

#[derive(Debug)]
struct Reason {
    /// `None` if nothing can catch this, see `Fault::last`.
    kind: Option<ErrorKind>,
    text: String,
}

impl Fault {
    #[cold]
    pub fn new(kind: ErrorKind, text: impl Into<String>) -> Self {
        let (kind, text) = (Some(kind), text.into());
        Self(Reason { kind, text })
    }

    /// Nothing can catch this: there is no memory, or a macro has told what is wrong with its call.
    /// The text is shown as it is.
    #[cold]
    pub fn last(text: impl Into<String>) -> Self {
        let text = text.into();
        Self(Reason { kind: None, text })
    }

    /// A call with `!` has got `nil`. `name` is without `!`.
    #[cold]
    pub fn got_nil(name: &str, is_method: bool) -> Self {
        let text = dzyga_runtime::got_nil(&format!("{name}!"));
        Self::new(ErrorKind::of_nil(name, is_method), text)
    }

    /// For `map_err`: gives a text the name of its error.
    pub fn of(kind: ErrorKind) -> impl Fn(String) -> Self {
        move |text| Self::new(kind, text)
    }

    /// The same error with another text.
    pub fn told(mut self, text: impl FnOnce(&str) -> String) -> Self {
        self.0.text = text(&self.0.text);
        self
    }

    pub fn at(self, span: Span) -> Broken {
        let what = self.0.kind.map_or(What::Final, What::Code);
        Broken::new(what, span, self.0.text)
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0.text)
    }
}

/// What has gone wrong.
#[derive(Clone, Debug)]
pub enum What {
    /// An error of the language itself.
    Code(ErrorKind),
    /// `CodeError` or its heir that the program has raised.
    Raised(Value),
    /// The actor that was called gives no answer.
    Miss(Miss),
    /// An actor cannot start or will not start again. It goes up to the owner past any `rescue`,
    /// and those who wait for the owner get `Miss`.
    Actor,
    /// Nothing catches this: Ctrl+C, no memory, a failed check. The text has no name.
    Final,
}

/// An error in the code on its way up. If nobody catches it, the actor falls or the program stops.
#[derive(Clone, Debug)]
pub struct Broken {
    pub what: What,
    pub span: Span,
    /// The `message` of the error.
    pub text: String,
    /// What to tell about an actor that has fallen because of this instead of `text`.
    cause: Option<String>,
}

impl Broken {
    pub fn new(what: What, span: Span, text: String) -> Self {
        Self {
            what,
            span,
            text,
            cause: None,
        }
    }

    pub fn code(kind: ErrorKind, span: Span, text: String) -> Self {
        Self::new(What::Code(kind), span, text)
    }

    /// Nothing catches this. The text is shown as it is.
    pub fn last(error: Error) -> Self {
        Self::new(What::Final, error.span, error.message)
    }

    /// The call of an actor has no answer. `cause` is why the actor has fallen.
    pub fn miss(miss: Miss, span: Span, text: String, cause: Option<String>) -> Self {
        Self {
            cause,
            ..Self::new(What::Miss(miss), span, text)
        }
    }

    pub fn raised(program: &Program, error: Value) -> Self {
        let Value::Error(raised) = &error else {
            unreachable!("only an error is raised: `Raised` has already checked");
        };
        let span = raised.place.expect("`raise` has recorded the place");
        let text = raised.message(program);
        // An error about an actor is raised again: its text already tells what has fallen.
        let is_miss = program.miss_of(raised.object.class).is_some();
        let cause = (!is_miss).then(|| raised.title(program));
        Self {
            cause,
            ..Self::new(What::Raised(error), span, text)
        }
    }

    /// Whether nothing catches this, not even the one who waits for the actor where it has happened.
    pub fn is_final(&self) -> bool {
        matches!(self.what, What::Final)
    }

    /// For another actor: the error of the program is copied together with its fields.
    pub fn copied(mut self) -> Self {
        if let What::Raised(error) = &self.what {
            match actors::copy(error) {
                Ok(error) => self.what = What::Raised(error),
                Err(fault) => return fault.at(self.span),
            }
        }
        self
    }

    /// Why an actor has fallen: the text without the name of the error, if the name is from the
    /// language. The actor that waited for another one tells why the first one has fallen.
    pub fn reason(&self) -> &str {
        self.cause.as_ref().unwrap_or(&self.text)
    }

    /// What is shown if nobody catches it.
    pub fn title(&self, program: &Program) -> String {
        match &self.what {
            What::Code(kind) => kind.title(&self.text),
            What::Raised(Value::Error(error)) => error.title(program),
            What::Miss(miss) => format!("{}: {}", miss.name(), self.text),
            What::Actor => format!("ActorError: {}", self.text),
            What::Raised(_) | What::Final => self.text.clone(),
        }
    }

    pub fn error(&self, program: &Program) -> Error {
        Error {
            span: self.span,
            message: self.title(program),
        }
    }

    /// What `rescue` with these names gets, `None` if it does not catch this.
    pub fn caught(&self, program: &Program, by: Option<&[ClassId]>) -> Option<Value> {
        let class = match &self.what {
            What::Code(kind) => program.code_class(kind.name())?,
            What::Miss(miss) => program.miss_class(*miss)?,
            What::Raised(error) => error.as_object().class,
            What::Actor | What::Final => return None,
        };
        if !program.catches(by, class) {
            return None;
        }
        Some(match &self.what {
            What::Raised(error) => error.clone(),
            What::Miss(miss) => falls::error(program, *miss, self.text.clone(), self.span),
            _ => {
                let error = crate::json::error(program, class, self.text.clone());
                Raised::value(error, Some(self.span))
            }
        })
    }
}
