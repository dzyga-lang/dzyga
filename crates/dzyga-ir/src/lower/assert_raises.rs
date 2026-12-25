//! `assert_raises(NotFound) { ... }`: the block is lowered in place, like a `begin` body with
//! `rescue`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, TypePath};

use super::flow::place_of;
use super::rescue::Caught;
use super::scopes::path_names;
use super::{Builder, Context, Loop};
use crate::{Bang, ClassId, End, InstrKind, Ty, VarId};
use std::rc::Rc;

const NAME: &str = "assert_raises";

impl Context {
    /// Remembers a file that has its own `assert_raises` function or method.
    pub fn note_own_check(&mut self, name: &str, span: Span) {
        if name == NAME {
            let file = self.file(span);
            self.own_checks.insert(file);
        }
    }

    pub fn has_own_check(&self, span: Span) -> bool {
        self.own_checks.contains(&self.file(span))
    }
}

impl Builder<'_> {
    /// Whether this is the check: an own function or method with this name leaves the name ordinary
    /// in the whole file.
    /// `span` is a place in this file.
    pub fn is_assert_raises(&self, name: &str, span: Span) -> bool {
        name == NAME && self.own_field(name).is_none() && !self.cx.has_own_check(span)
    }

    /// The result is the caught error.
    pub fn assert_raises(
        &mut self,
        bang: bool,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if bang && let Err(message) = Bang::Useless.check(NAME) {
            self.cx.error(span, message);
        }
        if args.is_empty() {
            let message = "`assert_raises` needs the name of an error: `assert_raises(NotFound) \
                           { ... }`. For any error write `assert_raises(Error)`";
            self.cx.error(span, message);
        }
        let caught = args.iter().filter_map(|arg| self.expected_error(arg));
        let caught: Vec<Caught> = caught.collect();
        let body = match block {
            Some(BlockArg::Code(block)) => {
                if !block.params.is_empty() {
                    let message = "the `assert_raises` block has no parameters, the error is \
                                   returned: `e = assert_raises(...) { ... }`";
                    self.cx.error(block.span, message);
                    // Without the parameters each use of their names would be an error.
                    return self.emit(InstrKind::Nil, span);
                }
                &block.body
            }
            Some(other) => {
                let message = "write the block itself here: `assert_raises(...) { ... }`";
                self.cx.error(other.span(), message);
                return self.emit(InstrKind::Nil, span);
            }
            None => {
                // How to write it has already been said.
                if !args.is_empty() {
                    self.needs_block(NAME, span);
                }
                return self.emit(InstrKind::Nil, span);
            }
        };
        let expected = self.error_names(&caught);
        let failed = |b: &mut Self, got| {
            let unexpected = InstrKind::Unexpected {
                what: NAME,
                expected: expected.as_str().into(),
                got,
            };
            b.emit(unexpected, span);
        };
        let code = |b: &mut Self| b.body(body);
        self.expect_error(&caught, code, failed, (place_of(body), span))
    }

    /// `Error` or the names of these errors.
    pub fn error_names(&self, caught: &[Caught]) -> String {
        let names = caught.iter().map(|caught| match caught {
            Caught::Any => "Error",
            Caught::Only(class) => &self.cx.classes[*class].name,
        });
        names.collect::<Vec<_>>().join(", ")
    }

    /// `failed` stops the program: it gets the error that came instead or `None` if there was no
    /// error. `place` is the code itself, `span` is the whole check.
    pub fn expect_error(
        &mut self,
        caught: &[Caught],
        code: impl FnOnce(&mut Self),
        failed: impl Fn(&mut Self, Option<VarId>),
        (place, span): (Span, Span),
    ) -> VarId {
        let result = self.var(None);
        let after = self.block();
        let nothing = self.block();
        let other = self.block();
        let down = caught.iter().any(|caught| match caught {
            Caught::Any => true,
            Caught::Only(id) => Some(*id) == self.cx.actor_down(),
        });
        let (error, _, _) = self.rescued(nothing, down, place, span, |b| {
            // A `try` before the check itself does not apply to the code in the block.
            let tries = std::mem::take(&mut b.f.tries);
            b.f.loops.push(Loop {
                after: nothing,
                next: nothing,
                asserts: true,
                breaks: Vec::new(),
            });
            code(b);
            b.f.loops.pop();
            b.f.tries = tries;
        });
        let known = self.flow_now();
        self.check_error(error, caught.iter().copied(), span, other);
        let classes = caught.iter().map(|caught| match caught {
            Caught::Any => None,
            Caught::Only(id) => Some(*id),
        });
        let classes: Option<Rc<[ClassId]>> = classes.collect();
        match classes.as_deref() {
            Some([id]) => self.f.vars[error].ty = Ty::Error(Some(*id)),
            _ => {
                self.f
                    .errors
                    .extend(classes.map(|classes| (result, classes)));
            }
        }
        self.emit_to(result, InstrKind::Move(error), span);
        self.f.vars[error].ty = Ty::Error(None);
        self.end(End::Jump(after));
        for (block, raised) in [(nothing, None), (other, Some(error))] {
            self.f.current = block;
            failed(self, raised);
            self.end(End::Jump(after));
        }
        self.f.current = after;
        self.flow = known;
        result
    }

    /// The type in the parentheses. Reports a wrong one itself.
    fn expected_error(&mut self, arg: &Arg) -> Option<Caught> {
        let value = &arg.value;
        let names = path_names(value).filter(|_| arg.name.is_none());
        let Some(names) = names else {
            let message = "`assert_raises` needs the name of an error in parentheses: \
                           `assert_raises(NotFound)`";
            self.cx.error(value.span, message);
            return None;
        };
        let path = names.into_iter().map(String::from).collect();
        let span = value.span;
        self.caught(&TypePath { path, span })
    }

    /// Whether a `return` from here leaves the `assert_raises` block. A lambda has its own loops
    /// and blocks.
    pub fn leaves_check(&self) -> bool {
        let mut codes = std::iter::once(&self.f).chain(&self.outer);
        codes.any(|code| code.loops.iter().any(|around| around.asserts))
    }

    pub fn no_leaving_check(&mut self, word: &str, span: Span) {
        let message = format!(
            "`{word}` is not allowed in an `assert_raises` block: it would leave before the check"
        );
        self.cx.error(span, message);
    }
}
