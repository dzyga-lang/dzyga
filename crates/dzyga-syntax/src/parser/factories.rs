//! `factory User do ... end`: values of fields for tests. `build` and `sequence` are ordinary calls
//! for the parser.

use super::{Keyword, Op, Parsed, Parser, Span, TokenKind, fail};
use crate::ast::{Factory, FactoryValue, Trait};

const IN_FACTORY: &str =
    "directly in `factory` there can only be `field = value` and `trait :name do ... end`";
const IN_TRAIT: &str = "directly in `trait` there can only be `field = value`";
const NEEDS_TYPE: &str = "`factory` needs the name of a class or a struct: `factory User do`";

impl Parser<'_> {
    /// We are at the word `factory`.
    pub(super) fn factory(&mut self) -> Parsed<Factory> {
        self.enter()?;
        let word = self.bump_span();
        if !matches!(self.peek(), Some(TokenKind::Const(_))) && !self.at_root(self.pos) {
            return fail(self.span(), NEEDS_TYPE);
        }
        let path = self.type_path("name with a capital letter")?.in_file();
        self.open_body()?;
        // Variables of the file are not visible.
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let mut factory = Factory {
            path: path.path,
            path_span: path.span,
            values: Vec::new(),
            traits: Vec::new(),
        };
        self.factory_lines(word, |p| {
            if p.at_name("trait") && p.at_symbol(p.pos + 1) {
                let found = p.factory_trait()?;
                factory.traits.push(found);
            } else {
                let value = p.factory_value(IN_FACTORY)?;
                factory.values.push(value);
            }
            Ok(())
        })?;
        self.locals = outer;
        self.gone = outer_gone;
        self.depth -= 1;
        Ok(factory)
    }

    fn at_symbol(&self, at: usize) -> bool {
        let token = self.tokens.get(at);
        token.is_some_and(|token| matches!(token.kind, TokenKind::Symbol(_)))
    }

    /// Lines until `end`.
    fn factory_lines(
        &mut self,
        word: Span,
        mut line: impl FnMut(&mut Self) -> Parsed<()>,
    ) -> Parsed<()> {
        self.skip_newlines();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            line(self)?;
            // Variables from a value are not visible further.
            self.locals.clear();
            self.gone.clear();
            if self.at_keyword(Keyword::End) {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)
    }

    /// `trait :admin do ... end`
    fn factory_trait(&mut self) -> Parsed<Trait> {
        let word = self.bump_span();
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Symbol(name)) => name.clone(),
            _ => return self.expected("the name of the `trait`"),
        };
        self.pos += 1;
        self.open_body()?;
        let mut values = Vec::new();
        self.factory_lines(word, |p| {
            values.push(p.factory_value(IN_TRAIT)?);
            Ok(())
        })?;
        Ok(Trait {
            name,
            name_span,
            values,
        })
    }

    /// `name = "Anya"`
    fn factory_value(&mut self, wrong: &str) -> Parsed<FactoryValue> {
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Name(name)) => name.clone(),
            _ => return fail(name_span, wrong),
        };
        self.pos += 1;
        if !self.eat_op(Op::Assign) {
            return fail(name_span, wrong);
        }
        self.skip_newlines();
        let value = self.with_do(true, Self::value)?;
        Ok(FactoryValue {
            name,
            name_span,
            value,
        })
    }
}
