//! Answers what the editor asks about the code that a person is typing.

use dzyga_ir::{Console, Stopped};
use dzyga_macro::{Around, Expander};
use dzyga_syntax::{Op, Token, TokenKind, lex};

use crate::console::doc_command;
use crate::editor::typing::{self, at_cursor, own_names};
use crate::editor::{Answer, Question};

/// What an input is typed with.
pub struct Helper<'a> {
    pub ir: &'a mut Console,
    pub macros: &'a Expander,
    /// Variables that the input sees.
    pub vars: Vec<String>,
    /// Where the program has stopped.
    pub stopped: Option<&'a mut Stopped>,
    /// Where the input will be.
    pub start: usize,
    /// A command that is not code.
    pub command: Option<&'static str>,
    /// Set if there is the command `doc`. Gives the names for it, or `None` if the program has its
    /// own `doc`.
    pub docs: Option<&'a dyn Fn() -> Option<Vec<String>>>,
}

impl Helper<'_> {
    pub fn answer(&mut self, question: Question) -> Answer {
        match question {
            Question::IsUnfinished(text) => Answer::IsUnfinished(self.is_unfinished(text)),
            Question::Complete(before) => {
                let (start, names) = self.complete(before);
                let word = &before[start..];
                let names = names.into_iter().filter(|name| name.starts_with(word));
                let mut names: Vec<String> = names.collect();
                names.sort_unstable();
                names.dedup();
                Answer::Complete(start, names)
            }
        }
    }

    fn is_unfinished(&self, text: &str) -> bool {
        if doc_command(text).is_some() && self.documented().is_some() {
            return false;
        }
        let read = self
            .macros
            .parse_input(&format!("{text}\n"), self.start, self.around());
        read.is_err_and(|broken| broken.unfinished)
    }

    /// Names for the command `doc`, if it works here.
    fn documented(&self) -> Option<Vec<String>> {
        let docs = self
            .docs
            .filter(|_| !self.vars.iter().any(|var| var == "doc"));
        docs?()
    }

    fn around(&self) -> Around<'_> {
        Around {
            vars: &self.vars,
            stop: self.stopped.as_ref().map(|stopped| stopped.text()),
        }
    }

    /// Where the word before the cursor starts, and everything that can be in its place.
    fn complete(&mut self, before: &str) -> (usize, Vec<String>) {
        if let Some(name) = before.trim_start().strip_prefix("doc ")
            && !name.trim_start().contains(char::is_whitespace)
            && let Some(names) = self.documented()
        {
            return (before.len() - name.trim_start().len(), names);
        }
        let (place, start) = at_cursor(before);
        let names = match place {
            typing::Around::Text => Vec::new(),
            typing::Around::Name => self.names(&before[..start]),
            typing::Around::After { dot, receiver } => {
                self.members(&before[..receiver.start], &before[receiver], dot)
            }
        };
        (start, names)
    }

    fn names(&self, before: &str) -> Vec<String> {
        let mut names = self.ir.names(self.stopped.as_deref());
        names.extend(self.macros.bare_names(self.around().stop));
        let (own, in_def) = own_names(before);
        names.extend(own);
        if !in_def {
            let vars = self.vars.iter().filter(|name| *name != "_");
            names.extend(vars.cloned());
        }
        if before.trim().is_empty() {
            names.extend(self.command.map(String::from));
            names.extend(self.docs.map(|_| "doc".to_string()));
        }
        names
    }

    /// What comes after `receiver` and this dot. `before` is the text before it.
    fn members(&mut self, before: &str, receiver: &str, dot: Op) -> Vec<String> {
        let tokens = lex(receiver).tokens;
        let is_path = dot == Op::ColonColon;
        if let Some(path) = path(&tokens) {
            let names = self
                .ir
                .names_of_type(&path, is_path, self.stopped.as_deref());
            if let Some(mut names) = names {
                if !is_path {
                    names.extend(self.macros.names_after(&path, self.around().stop));
                    names.sort_unstable();
                    names.dedup();
                }
                return names;
            }
        }
        if is_path || self.is_unclear(before, &tokens) {
            return Vec::new();
        }
        match self.macros.parse_input(receiver, self.start, self.around()) {
            Ok(tree) if tree.body.len() == 1 => {
                let stopped = self.stopped.as_deref_mut();
                self.ir.members(&tree, dot == Op::SafeDot, stopped)
            }
            _ => Vec::new(),
        }
    }

    /// Whether we cannot know what this is: a name from the same input has no type yet, and a macro
    /// would have to run.
    fn is_unclear(&self, before: &str, tokens: &[Token]) -> bool {
        let (own, in_def) = own_names(before);
        let mut names = Vec::new();
        collect_names(tokens, &mut names);
        names.iter().any(|name| {
            own.contains(name)
                || in_def && self.vars.contains(name)
                || self.macros.macros().iter().any(|known| known.name == *name)
        })
    }
}

/// `Shop::Cart`. In `::Http` the first name is empty.
fn path(tokens: &[Token]) -> Option<Vec<&str>> {
    let mut path = Vec::new();
    let is_root = |token: &Token| token.kind == TokenKind::Op(Op::ColonColon);
    let tokens = match tokens {
        // Right after `::` with nothing before it.
        [] => return Some(vec![""]),
        [first, rest @ ..] if is_root(first) => {
            path.push("");
            rest
        }
        _ => tokens,
    };
    for (at, token) in tokens.iter().enumerate() {
        match &token.kind {
            TokenKind::Const(name) if at % 2 == 0 => path.push(name.as_str()),
            TokenKind::Op(Op::ColonColon) if at % 2 == 1 => {}
            _ => return None,
        }
    }
    Some(path)
}

/// All names, also in the code inside strings.
fn collect_names(tokens: &[Token], names: &mut Vec<String>) {
    for token in tokens {
        match &token.kind {
            TokenKind::Name(name) => names.push(name.trim_end_matches('!').to_string()),
            TokenKind::Str { parts, tag } => {
                names.extend(tag.clone());
                for part in parts {
                    if let dzyga_syntax::StrPart::Code(code) = part {
                        collect_names(code, names);
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
