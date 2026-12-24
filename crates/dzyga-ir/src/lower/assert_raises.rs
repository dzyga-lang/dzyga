//! `assert_raises(NotFound) { ... }`: блок переводим на месте, как тело `begin` с `rescue`.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, BlockArg, Body, TypePath};

use super::rescue::Caught;
use super::scopes::path_names;
use super::{Builder, Context, Loop};
use crate::{Bang, End, InstrKind, VarId};

const NAME: &str = "assert_raises";

impl Context {
    /// Запоминает файл, где есть своя функция или метод `assert_raises`.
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
    /// Проверка ли это: своя функция или метод с таким именем оставляет его обычным во всём файле.
    /// `span` это место в этом файле.
    pub fn is_assert_raises(&self, name: &str, span: Span) -> bool {
        name == NAME && self.own_field(name).is_none() && !self.cx.has_own_check(span)
    }

    /// Результат это пойманная ошибка.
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
            let message = "после `assert_raises` нужно имя ошибки: `assert_raises(NotFound) \
                           { ... }`. Для любой ошибки пиши `assert_raises(Error)`";
            self.cx.error(span, message);
        }
        let caught = args.iter().filter_map(|arg| self.expected_error(arg));
        let caught: Vec<Caught> = caught.collect();
        let body = match block {
            Some(BlockArg::Code(block)) => {
                if !block.params.is_empty() {
                    let message = "у блока `assert_raises` нет параметров, ошибку он возвращает: \
                                   `e = assert_raises(...) { ... }`";
                    self.cx.error(block.span, message);
                    // Без параметров ошибкой стало бы каждое их имя.
                    return self.emit(InstrKind::Nil, span);
                }
                &block.body
            }
            Some(other) => {
                let message = "напиши здесь сам блок: `assert_raises(...) { ... }`";
                self.cx.error(other.span(), message);
                return self.emit(InstrKind::Nil, span);
            }
            None => {
                // О том, как писать, уже сказали.
                if !args.is_empty() {
                    self.needs_block(NAME, span);
                }
                return self.emit(InstrKind::Nil, span);
            }
        };
        self.expect_error(&caught, body, span)
    }

    fn expect_error(&mut self, caught: &[Caught], body: &Body, span: Span) -> VarId {
        let names = caught.iter().map(|caught| match caught {
            Caught::Any => "Error",
            Caught::Only(class) => &self.cx.classes[*class].name,
        });
        let expected = names.collect::<Vec<_>>().join(", ");
        let failed = |raised| InstrKind::NoError {
            expected: expected.as_str().into(),
            raised,
        };

        let result = self.var(None);
        let after = self.block();
        let nothing = self.block();
        let other = self.block();
        let error = self.rescued(nothing, |b| {
            // `try` перед самой проверкой к коду в блоке не относится.
            let tries = std::mem::take(&mut b.f.tries);
            b.f.loops.push(Loop {
                after: nothing,
                next: nothing,
                asserts: true,
            });
            b.body(body);
            b.f.loops.pop();
            b.f.tries = tries;
        });
        self.check_error(error, caught, span, other);
        self.emit_to(result, InstrKind::Move(error), span);
        self.end(End::Jump(after));
        for (block, raised) in [(nothing, None), (other, Some(error))] {
            self.f.current = block;
            self.emit(failed(raised), span);
            self.end(End::Jump(after));
        }
        self.f.current = after;
        result
    }

    /// Тип в скобках. О неверном говорит сам.
    fn expected_error(&mut self, arg: &Arg) -> Option<Caught> {
        let value = &arg.value;
        let names = path_names(value).filter(|_| arg.name.is_none());
        let Some(names) = names else {
            let message = "в скобках `assert_raises` нужно имя ошибки: `assert_raises(NotFound)`";
            self.cx.error(value.span, message);
            return None;
        };
        let path = names.into_iter().map(String::from).collect();
        let span = value.span;
        self.caught(&TypePath { path, span })
    }

    /// Выйдет ли `return` отсюда из блока `assert_raises`. У лямбды циклы и блоки свои.
    pub fn leaves_check(&self) -> bool {
        let mut codes = std::iter::once(&self.f).chain(&self.outer);
        codes.any(|code| code.loops.iter().any(|around| around.asserts))
    }

    pub fn no_leaving_check(&mut self, word: &str, span: Span) {
        let message =
            format!("`{word}` в блоке `assert_raises` нельзя: он вышел бы раньше самой проверки");
        self.cx.error(span, message);
    }
}
