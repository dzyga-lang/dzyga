/// A place in the code, in bytes. `Sources` finds the file and the place in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    /// Whether there was a space before the token. The parser uses it to tell `foo -1` from
    /// `foo - 1` and `foo [1]` from `foo[1]`.
    pub space_before: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    /// A name that starts with a small letter: `count`, `blank?`, `create!`.
    /// Words reserved only in their own place (`actor`, `raises`) also come here.
    Name(String),
    /// A name that starts with a capital letter: `User`, `MAX_NAME`.
    Const(String),
    Keyword(Keyword),
    /// Whether the number fits its type is checked later.
    Int(u64),
    Float(f64),
    /// `:ok`, without the colon.
    Symbol(String),
    /// A string. `tag` is the word right before the quote: `sql"..."`.
    Str {
        tag: Option<String>,
        parts: Vec<StrPart>,
    },
    Op(Op),
    /// A comment together with `#`. Needed for documentation and the formatter.
    Comment(String),
    Newline,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrPart {
    Text(String),
    /// Code from `#{}`.
    Code(Vec<Token>),
}

macro_rules! spelled {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $text:literal,)* }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $name { $($variant,)* }

        impl $name {
            pub const ALL: &[$name] = &[$($name::$variant,)*];

            pub fn text(self) -> &'static str {
                match self { $($name::$variant => $text,)* }
            }
        }
    };
}

spelled! {
    /// Words that are always reserved.
    Keyword {
        Def = "def",
        Class = "class",
        Struct = "struct",
        Enum = "enum",
        Module = "module",
        Mixin = "mixin",
        Macro = "macro",
        Quote = "quote",
        Include = "include",
        If = "if",
        Unless = "unless",
        Elsif = "elsif",
        Else = "else",
        Case = "case",
        In = "in",
        Then = "then",
        While = "while",
        For = "for",
        Do = "do",
        End = "end",
        Begin = "begin",
        Rescue = "rescue",
        Finally = "finally",
        Raise = "raise",
        Try = "try",
        Return = "return",
        Break = "break",
        Next = "next",
        SelfKw = "self",
        Super = "super",
        Nil = "nil",
        True = "true",
        False = "false",
    }
}

spelled! {
    /// Signs. Long ones come before short ones: the lexer takes the first that fits.
    Op {
        CoalesceAssign = "??=",
        Compare = "<=>",
        RangeExclusive = "...",
        Coalesce = "??",
        SafeDot = "?.",
        ColonColon = "::",
        Range = "..",
        EqEq = "==",
        NotEq = "!=",
        ShlAssign = "<<=",
        ShrAssign = ">>=",
        Shl = "<<",
        Shr = ">>",
        AndAnd = "&&",
        OrOr = "||",
        AmpAssign = "&=",
        PipeAssign = "|=",
        CaretAssign = "^=",
        LessEq = "<=",
        GreaterEq = ">=",
        FatArrow = "=>",
        Arrow = "->",
        PlusAssign = "+=",
        MinusAssign = "-=",
        StarAssign = "*=",
        SlashAssign = "/=",
        PercentAssign = "%=",
        WrappingPlus = "+%",
        WrappingMinus = "-%",
        WrappingStar = "*%",
        Assign = "=",
        Plus = "+",
        Minus = "-",
        Star = "*",
        Slash = "/",
        Percent = "%",
        Less = "<",
        Greater = ">",
        Bang = "!",
        Question = "?",
        Dot = ".",
        Colon = ":",
        Comma = ",",
        Amp = "&",
        Pipe = "|",
        Caret = "^",
        Tilde = "~",
        Dollar = "$",
        At = "@",
        LParen = "(",
        RParen = ")",
        LBracket = "[",
        RBracket = "]",
        LBrace = "{",
        RBrace = "}",
    }
}
