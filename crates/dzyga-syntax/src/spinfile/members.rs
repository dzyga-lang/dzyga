//! The `members` command: other projects of the same repository.

use super::{fail, next_line, plain_text, whole};
use crate::{Error, Op, Span, Token, TokenKind, lex_at};

const RIGHT: &str = "write the folders of the members like this: `members \"apps/*\"` or `members \
                     \"apps/*\", \"tools/cli\"`";

/// `members "apps/*"`
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Members {
    /// There is at least one.
    pub paths: Vec<MemberPath>,
    /// The whole command.
    pub span: Span,
}

/// One path from the command, `apps/*`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberPath {
    pub text: String,
    pub span: Span,
}

impl MemberPath {
    /// Names of folders one inside of another. `None` stands for any name.
    pub fn parts(&self) -> impl Iterator<Item = Option<&str>> {
        let parts = self.text.split('/');
        parts.map(|part| (part != ANY).then_some(part))
    }

    /// Whether the folder with this path from the root is among the members. A hidden folder has to
    /// be named.
    pub fn has(&self, folder: &[&str]) -> bool {
        self.parts().count() == folder.len()
            && self.parts().zip(folder).all(|(part, name)| match part {
                Some(part) => part == *name,
                None => !name.starts_with('.'),
            })
    }
}

const ANY: &str = "*";

pub fn read(line: &[Token]) -> Result<Members, Error> {
    let (word, args) = line.split_first().expect("empty lines are skipped");
    let mut args = args.iter().filter(|t| t.kind != TokenKind::Newline);
    let mut paths = Vec::new();
    let mut last = word.span;
    loop {
        let Some(token) = args.next() else {
            return fail(last, RIGHT);
        };
        let Some(text) = plain_text(token).filter(|text| !text.is_empty()) else {
            return fail(token.span, RIGHT);
        };
        if let Some(problem) = wrong_path(&text) {
            return fail(token.span, problem);
        }
        let span = token.span;
        paths.push(MemberPath { text, span });
        last = match args.next() {
            None => break,
            Some(comma) if comma.kind == TokenKind::Op(Op::Comma) => comma.span,
            Some(other) => return fail(other.span, RIGHT),
        };
    }
    let span = whole(line);
    Ok(Members { paths, span })
}

fn wrong_path(text: &str) -> Option<String> {
    let is_out = text.starts_with('/') || text.split('/').any(|part| part == "..");
    if is_out {
        return Some(format!(
            "`{text}` is not inside of the folder of this `Spinfile`, and members have to be there"
        ));
    }
    let is_wrong = |part: &str| {
        matches!(part, "" | ".") || part != ANY && part.contains(['*', '\\']) || part.contains('\0')
    };
    text.split('/').any(is_wrong).then(|| {
        format!(
            "`{text}` is not a path to members: names of folders stand between `/`, and `*` stands \
             for one whole name, like in `apps/*`"
        )
    })
}

/// Finds the command in a `Spinfile` that can have mistakes in other places. `None` if there is no
/// such command.
pub fn find_members(source: &str) -> Option<Result<Members, Error>> {
    let mut lexed = lex_at(source, 0);
    let is_code = |token: &Token| !matches!(token.kind, TokenKind::Comment(_));
    lexed.tokens.retain(is_code);
    let mut rest = &lexed.tokens[..];
    while let Some(line) = next_line(&mut rest) {
        if matches!(&line[0].kind, TokenKind::Name(name) if name == "members") {
            return Some(read(line));
        }
    }
    None
}
