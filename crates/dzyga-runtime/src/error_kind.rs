//! The errors of the language itself. The same names are in `dzyga-ir/src/std/code_errors.dzg`, where
//! `rescue` finds their parents.

use std::fmt;

/// What has gone wrong in the code of a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    Index,
    /// Arithmetic without a more exact name.
    Math,
    ZeroDivision,
    Overflow,
    /// A call with wrong arguments.
    Call,
    NoMethod,
    Type,
    Requires,
    Ensures,
    Invariant,
    ChangedWhileRead,
    Empty,
    Parse,
    Panic,
    /// No branch of `case` or `def` fits.
    Match,
    Recursion,
    ReadOnly,
    /// A constant or a field is read before it gets a value.
    NoValue,
    /// An actor is called while it waits for this very call.
    Deadlock,
    /// A call has got one value twice, and one of the parameters is `borrow mut`.
    Borrow,
}

impl ErrorKind {
    pub const ALL: [Self; 20] = [
        Self::Index,
        Self::Math,
        Self::ZeroDivision,
        Self::Overflow,
        Self::Call,
        Self::NoMethod,
        Self::Type,
        Self::Requires,
        Self::Ensures,
        Self::Invariant,
        Self::ChangedWhileRead,
        Self::Empty,
        Self::Parse,
        Self::Panic,
        Self::Match,
        Self::Recursion,
        Self::ReadOnly,
        Self::NoValue,
        Self::Deadlock,
        Self::Borrow,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Index => "IndexError",
            Self::Math => "MathError",
            Self::ZeroDivision => "ZeroDivisionError",
            Self::Overflow => "OverflowError",
            Self::Call => "CallError",
            Self::NoMethod => "NoMethodError",
            Self::Type => "TypeError",
            Self::Requires => "RequiresError",
            Self::Ensures => "EnsuresError",
            Self::Invariant => "InvariantError",
            Self::ChangedWhileRead => "ChangedWhileReadError",
            Self::Empty => "EmptyError",
            Self::Parse => "ParseError",
            Self::Panic => "PanicError",
            Self::Match => "MatchError",
            Self::Recursion => "RecursionError",
            Self::ReadOnly => "ReadOnlyError",
            Self::NoValue => "NoValueError",
            Self::Deadlock => "DeadlockError",
            Self::Borrow => "BorrowError",
        }
    }

    /// The error of a call with `!` that has got `nil`. `name` is without `!`.
    pub fn of_nil(name: &str, is_method: bool) -> Self {
        match name {
            _ if !is_method => Self::Panic,
            "first" | "last" | "max" | "min" => Self::Empty,
            "to_i" | "to_f" => Self::Parse,
            _ => Self::Panic,
        }
    }

    /// How an error that nobody has caught is shown.
    pub fn title(self, message: &str) -> String {
        format!("{self}: {message}")
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.name())
    }
}
