//! `requires` and `ensures` at the start of a `def`, `invariant` in a class. The words are reserved
//! only there, and `old` and `result` only in `ensures`.

use super::{Error, Keyword, Op, Parsed, Parser, TokenKind, fail};
use crate::ast::{Class, ClassKind, Contract, ContractKind, Expr, ExprKind};

pub const NO_INVARIANT: &str = "`invariant` is only allowed in `class` and `actor`";
pub const NO_INVARIANT_IN_STRUCT: &str = "`invariant` is only allowed in `class`, `actor` and a \
                                          struct of one value like `struct Email(String)`: the \
                                          fields of other structs can be changed from outside \
                                          without a method";
const AT_THE_START: &str = "is written at the start of a `def`, on its own line before the code";
const RESULT: &str = "result";
const OLD: &str = "old";

/// The contract we are reading.
pub struct Place {
    kind: ContractKind,
    /// The name of the method.
    name: String,
    has_result: bool,
    /// What is already there before the method: the parameters.
    params: Vec<String>,
    /// Inside `old(...)`: the names that are not there yet.
    hidden: Option<Vec<String>>,
}

impl Parser<'_> {
    /// Whether this is `word` with a condition after it.
    pub(super) fn at_contract(&self, word: &str) -> bool {
        let starts_condition = |at: usize| {
            self.tokens.get(at).is_some_and(|token| {
                token.space_before
                    && matches!(
                        token.kind,
                        TokenKind::Keyword(Keyword::If | Keyword::Unless)
                    )
            })
        };
        self.at_name(word) && (self.value_follows(self.pos + 1) || starts_condition(self.pos + 1))
    }

    /// `requires` and `ensures` right after the first line of `def`.
    pub(super) fn contracts(&mut self, name: &str, has_result: bool) -> Parsed<Vec<Contract>> {
        let mut contracts = Vec::new();
        loop {
            let kind = if self.at_contract("requires") {
                ContractKind::Requires
            } else if self.at_contract("ensures") {
                ContractKind::Ensures
            } else {
                return Ok(contracts);
            };
            contracts.push(self.contract(kind, name, has_result)?);
            self.end_of_line()?;
            self.skip_newlines();
        }
    }

    /// `invariant` in the body of a class.
    pub(super) fn invariant(&mut self, class: &mut Class) -> Parsed<()> {
        match class.kind {
            ClassKind::Class | ClassKind::Actor => {}
            // One name in parentheses: only the end of the body tells whether it is a parameter.
            ClassKind::Struct
                if class.is_wrapper || class.params.len() == 1 && class.fields.is_empty() => {}
            ClassKind::Struct => return fail(self.span(), NO_INVARIANT_IN_STRUCT),
            ClassKind::Mixin | ClassKind::Error => return fail(self.span(), NO_INVARIANT),
        }
        let contract = self.contract(ContractKind::Invariant, "", false)?;
        class.invariants.push(contract);
        Ok(())
    }

    fn contract(&mut self, kind: ContractKind, name: &str, has_result: bool) -> Parsed<Contract> {
        let start = self.bump_span().start;
        let params = self.locals.clone();
        let gone = self.gone.len();
        let known = self.macros.params.len();
        if kind == ContractKind::Ensures {
            self.locals.push(RESULT.into());
            self.macros.params.push(RESULT.into());
        }
        let place = Place {
            kind,
            name: name.into(),
            has_result,
            params: params.clone(),
            hidden: None,
        };
        let outer = self.contract.replace(place);
        let condition = self.value()?;
        self.contract = outer;
        self.macros.params.truncate(known);
        self.gone.truncate(gone);
        self.locals = params;
        let span = self.span_from(start);
        let word = kind.word();
        if self.at_op(Op::Comma) {
            let message = format!("one `{word}` takes one condition, write the next one below");
            return fail(self.span(), message);
        }
        if let Some(after) = self.condition_word() {
            let instead = if after == Keyword::If {
                "!a || b"
            } else {
                "a || b"
            };
            let message = format!(
                "`{word}` is always checked, there is no `{}` after it: `{word} {instead}`",
                after.text()
            );
            return fail(self.span(), message);
        }
        Ok(Contract {
            kind,
            condition,
            span,
        })
    }

    /// `old(...)` and what cannot be read in a contract. The name is already read.
    pub(super) fn contract_name(&mut self, start: usize, name: &str) -> Parsed<Option<Expr>> {
        let Some(place) = &self.contract else {
            return Ok(None);
        };
        let is_call = self.at_op(Op::LParen) && !self.space_before();
        let span = self.span_from(start);
        if let Some(hidden) = &place.hidden {
            if name == OLD {
                return fail(span, "`old` cannot be inside `old`");
            }
            if name == RESULT && !is_call {
                let message = "there is no `result` before the method, take it out of `old`";
                return fail(span, message);
            }
            if hidden.iter().any(|one| one == name) && !self.locals.iter().any(|one| one == name) {
                let message = format!(
                    "`{name}` is not known before the method: in `old` there can only be \
                     parameters and what belongs to the object"
                );
                return fail(span, message);
            }
            return Ok(None);
        }
        if place.kind != ContractKind::Ensures {
            return Ok(None);
        }
        if name == RESULT && !is_call && !place.has_result {
            let message = format!(
                "`{}` returns nothing, so there is no `result`. Write the type of the result after \
                 the parameters",
                place.name
            );
            return fail(span, message);
        }
        if name != OLD {
            return Ok(None);
        }
        if !is_call {
            return fail(span, "`old` takes a value in parentheses: `old(size)`");
        }
        self.old(start).map(Some)
    }

    /// We are at the parenthesis.
    fn old(&mut self, start: usize) -> Parsed<Expr> {
        let place = self.contract.as_mut().expect("we are in `ensures`");
        let mut params = place.params.clone();
        params.retain(|name| name != RESULT);
        let around = std::mem::replace(&mut self.locals, params);
        place.hidden = Some(around.clone());
        self.pos += 1;
        self.skip_newlines();
        if self.at_op(Op::RParen) {
            return fail(self.span_from(start), "`old` takes a value: `old(size)`");
        }
        let value = self.with_do(true, Self::arg_value)?;
        self.skip_newlines();
        if self.at_op(Op::Comma) {
            return fail(self.span(), "`old` takes one value");
        }
        if !self.eat_op(Op::RParen) {
            return self.expected("`)`");
        }
        self.locals = around;
        if let Some(place) = &mut self.contract {
            place.hidden = None;
        }
        Ok(self.expr(start, ExprKind::Old(Box::new(value))))
    }

    /// A call that looks like a contract in a wrong place, if there is no such function.
    pub(super) fn note_contract_word(&mut self, name: &str, start: usize) {
        let message = match name {
            "requires" | "ensures" => format!("`{name}` {AT_THE_START}"),
            "invariant" => NO_INVARIANT.to_string(),
            OLD => "`old` is only allowed in `ensures`".to_string(),
            _ => return,
        };
        let end = start + name.len();
        let span = crate::Span { start, end };
        self.note_unknown(name, Error { span, message });
    }

    /// `result` that is not a variable, if there is no such function.
    pub(super) fn note_result(&mut self, name: &str, start: usize) {
        if name != RESULT || self.is_field(name) || self.gone.iter().any(|(gone, _)| gone == name) {
            return;
        }
        let message = "there is no `result` here, it is the result of the method only in `ensures`";
        let error = Error {
            span: self.span_from(start),
            message: message.into(),
        };
        self.note_unknown(name, error);
    }
}
