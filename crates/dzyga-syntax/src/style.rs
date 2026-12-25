use crate::spinfile::{fail, next_line, whole};
use crate::{Error, Keyword, Op, Token, TokenKind, similar};

/// The names of all settings.
const SETTINGS: [&str; 5] = [
    "indent",
    "indent_branches",
    "max_blank_lines",
    "hash_spaces",
    "align_columns",
];

/// More is most likely a typo.
const MAX_NUMBER: usize = 8;

const BLOCK: &str = "write the style like this: `format do`, then every setting on its own line, \
                     like `indent 2`, then `end`";

/// How `dzyga fmt` writes code: `format do ... end` in `Spinfile`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Style {
    /// Spaces in one step of the indent.
    pub indent: usize,
    /// Whether `in` stands deeper than its `case`.
    pub indent_branches: bool,
    /// How many empty lines in a row are left.
    pub max_blank_lines: usize,
    /// `{ "a" => 1 }` and not `{"a" => 1}`.
    pub hash_spaces: bool,
    /// Whether columns that the author has aligned with spaces stay aligned.
    pub align_columns: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            indent: 2,
            indent_branches: true,
            max_blank_lines: 1,
            hash_spaces: false,
            align_columns: true,
        }
    }
}

impl Style {
    /// Reads `format do ... end`. `first` is its first line, the others are taken from `rest`.
    pub(crate) fn read(first: &[Token], rest: &mut &[Token]) -> Result<Self, Error> {
        let (word, args) = first.split_first().expect("empty lines are skipped");
        let is_do = |token: &Token| token.kind == TokenKind::Keyword(Keyword::Do);
        match args {
            [] => return fail(word.span, BLOCK),
            [one] if is_do(one) => {}
            [one, more @ ..] if is_do(one) => return fail(whole(more), BLOCK),
            _ => return fail(whole(args), BLOCK),
        }
        let mut style = Self::default();
        let mut known: Vec<&str> = Vec::new();
        while let Some(line) = next_line(rest) {
            let (word, args) = line.split_first().expect("empty lines are skipped");
            if word.kind == TokenKind::Keyword(Keyword::End) {
                return match args {
                    [] => Ok(style),
                    _ => fail(whole(args), "there is nothing after `end` of `format`"),
                };
            }
            let TokenKind::Name(name) = &word.kind else {
                return fail(whole(line), BLOCK);
            };
            if known.contains(&name.as_str()) {
                let message = format!("setting `{name}` already exists in `format`");
                return fail(whole(line), message);
            }
            style.set(name, word, args)?;
            known.push(name);
        }
        fail(word.span, "`format do` has no `end`")
    }

    fn set(&mut self, name: &str, word: &Token, args: &[Token]) -> Result<(), Error> {
        match name {
            "indent" => self.indent = number(name, word, args)?,
            "indent_branches" => self.indent_branches = switch(name, word, args)?,
            "max_blank_lines" => self.max_blank_lines = number(name, word, args)?,
            "hash_spaces" => self.hash_spaces = switch(name, word, args)?,
            "align_columns" => self.align_columns = switch(name, word, args)?,
            _ => {
                let advice = match similar(name, SETTINGS.iter()) {
                    Some(known) => format!("maybe you meant `{known}`"),
                    None => {
                        let names = SETTINGS.map(|known| format!("`{known}`"));
                        format!("there are {}", names.join(", "))
                    }
                };
                let message = format!("`format` has no setting `{name}`, {advice}");
                return fail(word.span, message);
            }
        }
        Ok(())
    }
}

fn number(name: &str, word: &Token, args: &[Token]) -> Result<usize, Error> {
    let message = format!("`{name}` is a number from 1 to {MAX_NUMBER}: `{name} 2`");
    let read = |token: &Token| match token.kind {
        TokenKind::Int(number) => usize::try_from(number).ok(),
        _ => None,
    };
    let read = |token: &Token| read(token).filter(|number| (1..=MAX_NUMBER).contains(number));
    value(word, args, read, message)
}

fn switch(name: &str, word: &Token, args: &[Token]) -> Result<bool, Error> {
    let message = format!("`{name}` is `true` or `false`: `{name} true`");
    let read = |token: &Token| match token.kind {
        TokenKind::Keyword(Keyword::True) => Some(true),
        TokenKind::Keyword(Keyword::False) => Some(false),
        _ => None,
    };
    value(word, args, read, message)
}

/// The only value of a setting.
fn value<T>(
    word: &Token,
    args: &[Token],
    read: impl Fn(&Token) -> Option<T>,
    message: String,
) -> Result<T, Error> {
    let Some((first, rest)) = args.split_first() else {
        return fail(word.span, message);
    };
    match rest {
        [] => read(first).map_or_else(|| fail(first.span, message), Ok),
        // Point at the extra value, not at the comma before it.
        [comma, more @ ..] if comma.kind == TokenKind::Op(Op::Comma) && !more.is_empty() => {
            fail(whole(more), message)
        }
        _ => fail(whole(args), message),
    }
}
