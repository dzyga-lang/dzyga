/// Место в коде, в байтах. Файл и место в нём находит `Sources`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
    /// Был ли пробел перед токеном. По нему парсер отличает `foo -1` от `foo - 1`
    /// и `foo [1]` от `foo[1]`.
    pub space_before: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    /// Имя с маленькой буквы: `count`, `blank?`, `create!`.
    /// Слова, занятые только в своём месте (`actor`, `raises`), тоже приходят сюда.
    Name(String),
    /// Имя с большой буквы: `User`, `MAX_NAME`.
    Const(String),
    Keyword(Keyword),
    /// Поместится ли число в свой тип, проверяют позже.
    Int(u64),
    Float(f64),
    /// `:ok`, без двоеточия.
    Symbol(String),
    /// Строка. `tag` это слово вплотную к кавычке: `sql"..."`.
    Str {
        tag: Option<String>,
        parts: Vec<StrPart>,
    },
    Op(Op),
    /// Комментарий вместе с `#`. Нужен для документации и форматтера.
    Comment(String),
    Newline,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StrPart {
    Text(String),
    /// Код из `#{}`.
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
    /// Слова, которые заняты всегда.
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
    /// Знаки. Длинные стоят раньше коротких: лексер берёт первый подходящий.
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
