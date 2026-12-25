//! `factory`, `build` and `build_list`. Each value of a factory is a function without parameters,
//! and `build(User, name: "Oleg")` is `User.new` with the results of these functions. A value that
//! was replaced is not computed.

use std::collections::HashMap;
use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{
    Arg, BlockArg, ClassKind, Expr, ExprKind, Factory, FactoryValue, SlotKind,
};

use super::ClassInfo;
use crate::ir::BinaryOp;
use crate::lower::scopes::{Missing, Named, Scope, path_names};
use crate::lower::{Builder, Context, Owner, Place, split_bang};
use crate::names::similar;
use crate::{Access, ClassId, End, FieldId, FuncId, Function, InstrKind, Ty, VarId};

const BUILD: &str = "build";
const BUILD_LIST: &str = "build_list";
const SEQUENCE: &str = "sequence";
const NEEDS_BLOCK: &str =
    "`sequence` needs a block with one parameter: `sequence { |n| \"user#{n}\" }`";

#[derive(Default)]
pub struct Factories {
    pub texts: Vec<Rc<Factory>>,
    known: HashMap<ClassId, Rc<Known>>,
    /// Values that are not lowered yet.
    code: Vec<(ClassId, Made, Expr)>,
}

/// A factory of one type.
struct Known {
    place: Span,
    values: Vec<Made>,
    traits: Vec<(String, Vec<Made>)>,
}

/// What gives a value to the field.
#[derive(Clone, Copy)]
struct Made {
    field: FieldId,
    func: FuncId,
    ty: Ty,
}

impl ClassInfo {
    /// Why this field is not passed to `new`.
    pub fn not_for_new(&self, id: FieldId) -> Option<&'static str> {
        let field = &self.fields[id];
        if field.lazy {
            Some("`lazy`")
        } else if field.access == Access::Private && field.default.is_some() {
            Some("`private` with a default value")
        } else {
            None
        }
    }
}

impl Context {
    /// Checks names in factories. Code of tests can be lowered after it.
    pub fn declare_factories(&mut self) {
        for text in std::mem::take(&mut self.factories.texts) {
            let Some(id) = self.factory_class(&text) else {
                continue;
            };
            if let Some(known) = self.factories.known.get(&id) {
                let name = &self.classes[id].name;
                let message = format!("`factory {name}` already exists");
                let other = known.place;
                self.repeated(text.path_span, message, other);
                continue;
            }
            let values = self.factory_values(id, &text.values);
            let mut traits: Vec<(String, Vec<Made>)> = Vec::new();
            for one in &text.traits {
                let values = self.factory_values(id, &one.values);
                if traits.iter().any(|(name, _)| *name == one.name) {
                    let message = format!("`trait :{}` already exists in this factory", one.name);
                    self.error(one.name_span, message);
                } else {
                    traits.push((one.name.clone(), values));
                }
            }
            self.check_factory(id, &text);
            let place = text.path_span;
            let known = Known {
                place,
                values,
                traits,
            };
            self.factories.known.insert(id, Rc::new(known));
        }
    }

    pub fn lower_factories(&mut self) {
        for (class, made, value) in std::mem::take(&mut self.factories.code) {
            let function = self.factory_value(class, made, &value);
            self.put_block(made.func, function);
        }
    }

    fn factory_class(&mut self, text: &Factory) -> Option<ClassId> {
        let path: Vec<&str> = text.path.iter().map(String::as_str).collect();
        let name = path.join("::");
        let problem = match self.find_path(Scope::FILE, &path) {
            Ok(Named::Class(id)) => {
                let class = &self.classes[id];
                match class.kind {
                    _ if class.broken => return None,
                    _ if class.own_new().is_some() => {
                        format!(
                            "not supported yet: `factory` of {} with its own `new`",
                            class.title()
                        )
                    }
                    ClassKind::Class | ClassKind::Struct if class.params.is_empty() => {
                        return Some(id);
                    }
                    ClassKind::Class | ClassKind::Struct => {
                        format!(
                            "not supported yet: `factory` of {} with types",
                            class.title()
                        )
                    }
                    ClassKind::Actor => {
                        format!("not supported yet: `factory` of {}", class.title())
                    }
                    ClassKind::Error | ClassKind::Mixin => {
                        format!(
                            "`factory` is for a class or a struct, and this is {}",
                            class.title()
                        )
                    }
                }
            }
            Ok(Named::Enum(_)) => {
                format!("`factory` is for a class or a struct, and `{name}` is an `enum`")
            }
            Ok(Named::Module(_)) => {
                format!("`factory` is for a class or a struct, and `{name}` is a module")
            }
            Ok(Named::Const(_)) => {
                format!("`factory` is for a class or a struct, and `{name}` is a constant")
            }
            Ok(Named::Table(_)) => {
                format!("`factory` is for a class or a struct, and `{name}` is a shared table")
            }
            Ok(Named::Root) => {
                format!("`factory` is for a class or a struct, and `{name}` is a supervisor")
            }
            Err(Missing::Error(message)) => message,
            Err(Missing::Told | Missing::Parent(_)) => return None,
        };
        self.error(text.path_span, problem);
        None
    }

    /// Gives functions to the values whose names are right.
    fn factory_values(&mut self, id: ClassId, values: &[FactoryValue]) -> Vec<Made> {
        let class = self.classes[id].clone();
        let mut known: Vec<Made> = Vec::new();
        for value in values {
            let name = &value.name;
            let problem = match class.field(name) {
                None => {
                    let fields = class.fields.iter().map(|field| &*field.name);
                    let advice = similar(name, fields);
                    let advice = advice.map_or(String::new(), |known| {
                        format!(", maybe you meant `{known}`")
                    });
                    format!("{} has no field `{name}`{advice}", class.title())
                }
                Some(field) if known.iter().any(|made| made.field == field) => {
                    format!("`{name}` already has a value here")
                }
                Some(field) => match class.not_for_new(field) {
                    Some(what) => {
                        let new = &class.name;
                        format!("field `{name}` is {what}, it is not passed to `{new}.new`")
                    }
                    None => {
                        let func = self.take_block();
                        let made = Made {
                            field,
                            func,
                            ty: class.new_type(name),
                        };
                        known.push(made);
                        let code = (id, made, value.value.clone());
                        self.factories.code.push(code);
                        continue;
                    }
                },
            };
            self.error(value.name_span, problem);
        }
        known
    }

    /// All the fields that `new` needs must be in the factory itself.
    fn check_factory(&mut self, id: ClassId, text: &Factory) {
        let class = &self.classes[id];
        let missing = class.fields.iter().filter(|field| {
            let has_value = text.values.iter().any(|value| *value.name == *field.name);
            !field.lazy && field.default.is_none() && !has_value
        });
        let missing: Vec<String> = missing.map(|field| format!("`{}`", field.name)).collect();
        if missing.is_empty() {
            return;
        }
        let word = if missing.len() == 1 {
            "field"
        } else {
            "fields"
        };
        let message = format!(
            "`factory {}` has no value for the required {word} {}",
            class.name,
            missing.join(", ")
        );
        self.error(text.path_span, message);
    }

    fn factory_value(&mut self, id: ClassId, made: Made, value: &Expr) -> Function {
        let class = self.classes[id].clone();
        let name = class.fields[made.field].name.clone();
        let code = std::slice::from_ref(value);
        let mut function = Builder::new(self, Place::Value, Owner::FILE, made.func, code);
        function.in_tests = true;
        function.factory = Some(id);
        let result = match function.sequence_block(value) {
            Some((args, block)) => function.sequence(made.ty, args, block, value.span),
            None => function.value_as(value, made.ty),
        };
        function.expect_in(&format!("field `{name}`: "), made.ty, result, value.span);
        function.end(End::Return(result));
        function.check_no_errors("but no error can leave a value of a factory");
        let mut function = function.finish(format!("factory {}.{name}", class.name), 0);
        function.result = made.ty;
        self.results.insert(made.func, made.ty);
        function
    }
}

impl Builder<'_> {
    /// Whether the name is one of the words for factories, and nothing else here has it.
    pub fn is_factory_word(&self, name: &str) -> bool {
        [BUILD, BUILD_LIST, SEQUENCE].contains(&name) && self.own_field(name).is_none()
    }

    fn sequence_block<'e>(&self, value: &'e Expr) -> Option<(&'e [Arg], Option<&'e BlockArg>)> {
        match &value.kind {
            ExprKind::Call {
                receiver: None,
                name,
                args,
                block,
                ..
            } if name == SEQUENCE && self.cx.function(self.scope, SEQUENCE).is_none() => {
                Some((args, block.as_ref()))
            }
            _ => None,
        }
    }

    /// The block runs right here, `n` is the next number.
    fn sequence(&mut self, want: Ty, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        let block = match block {
            Some(BlockArg::Code(block)) if args.is_empty() => block,
            _ => return self.wrong_sequence(args, block, span),
        };
        let name = match &block.params[..] {
            [param] => match &param.kind {
                SlotKind::Name(name) => Some((name, param.span)),
                SlotKind::Skip => None,
                _ => return self.wrong_sequence(&[], None, span),
            },
            _ => return self.wrong_sequence(&[], None, span),
        };
        self.scoped(|b| {
            let next = InstrKind::Sequence(b.f.id);
            match name {
                Some((name, place)) => {
                    b.declare(name, Ty::Unknown, next, place);
                }
                None => {
                    b.emit(next, span);
                }
            }
            b.tail(&block.body, want, block.span)
        })
    }

    fn wrong_sequence(&mut self, args: &[Arg], block: Option<&BlockArg>, span: Span) -> VarId {
        self.cx.error(word_of(span, SEQUENCE), NEEDS_BLOCK);
        self.check_rest(SEQUENCE, args, block);
        self.emit(InstrKind::Nil, span)
    }

    /// `build(User, :admin, name: "Oleg")`, `build_list(User, 3)` or `sequence` in a wrong place.
    pub fn factory_call(
        &mut self,
        written: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        let (name, _) = split_bang(written);
        let problem = if !self.in_tests {
            Some(format!(
                "there is no function `{name}`, and `{name}` of factories only works in tests"
            ))
        } else if name == SEQUENCE {
            Some(
                "`sequence` can only be the whole value of a field in `factory` and `trait`: \
                 `email = sequence { |n| \"user#{n}\" }`"
                    .into(),
            )
        } else {
            None
        };
        if let Some(problem) = problem {
            self.cx.error(word_of(span, name), problem);
            self.check_after_type(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        if args.iter().any(Arg::is_splat) {
            self.no_splats(name, args);
            self.check_after_type(name, args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let mut places = args.iter().filter(|arg| arg.name.is_none());
        let Some((id, known)) = self.built_class(name, places.next(), span) else {
            self.check_after_type(name, args, block);
            return self.emit(InstrKind::Nil, span);
        };
        let count = (name == BUILD_LIST).then(|| self.count(places.next(), span));
        let class = self.cx.classes[id].clone();
        let mut chosen = known.values.clone();
        for arg in places {
            let values = self.chosen_trait(name, &class, &known, arg);
            for made in values {
                chosen.retain(|old| old.field != made.field);
                chosen.push(*made);
            }
        }
        chosen.sort_by_key(|made| made.field);
        let fields: Vec<Arg> = args.iter().filter(|a| a.name.is_some()).cloned().collect();
        let (values, wrong_args) = self.new_args(&class, &format!("{}.new", class.name), &fields);
        if let Some(block) = block {
            self.method_block(name, Some(block));
            self.no_block(name, block);
        }
        let make = |b: &mut Self, mut values: Vec<Option<VarId>>| {
            for made in &chosen {
                if values[made.field].is_none() {
                    let call = InstrKind::Call {
                        func: made.func,
                        args: Vec::new(),
                        block: None,
                    };
                    let value = b.emit_typed_call(call, Some(made.ty), None, span);
                    values[made.field] = Some(value);
                }
            }
            b.make(id, &class, written, (values, wrong_args), span)
        };
        match count {
            None => make(self, values),
            Some(count) => self.build_list(id, count, span, |b| {
                let values = values.iter().map(|value| {
                    // Each object has its own copy of a struct.
                    value.map(|value| b.emit(InstrKind::Copy(value), span))
                });
                let values = values.collect();
                make(b, values)
            }),
        }
    }

    /// Looks for errors in the arguments of a wrong call. The type is not a value.
    fn check_after_type(&mut self, name: &str, args: &[Arg], block: Option<&BlockArg>) {
        for arg in args {
            if arg.name.is_some() || path_names(&arg.value).is_none() {
                self.value(&arg.value);
            }
        }
        self.method_block(name, block);
    }

    fn built_class(
        &mut self,
        name: &str,
        arg: Option<&Arg>,
        span: Span,
    ) -> Option<(ClassId, Rc<Known>)> {
        let usage = if name == BUILD {
            "`build` needs a type with a factory: `build(User)`"
        } else {
            "`build_list` needs a type with a factory and a number: `build_list(User, 3)`"
        };
        let Some(arg) = arg else {
            self.cx.error(span, usage);
            return None;
        };
        let place = arg.value.span;
        let Some(path) = path_names(&arg.value) else {
            self.cx.error(place, usage);
            return None;
        };
        let id = match self.cx.find_path(self.scope, &path) {
            Ok(Named::Class(id)) => id,
            Ok(_) => {
                self.cx.error(place, usage);
                return None;
            }
            Err(Missing::Error(message)) => {
                self.cx.error(place, message);
                return None;
            }
            Err(Missing::Told | Missing::Parent(_)) => return None,
        };
        if let Some(known) = self.cx.factories.known.get(&id) {
            return Some((id, Rc::clone(known)));
        }
        let class = &self.cx.classes[id];
        let written = path.join("::");
        let is_built = matches!(class.kind, ClassKind::Class | ClassKind::Struct);
        // The class has an error or its factory has one.
        if class.broken || is_built && !class.params.is_empty() && !self.cx.errors.is_empty() {
            return None;
        }
        let message = if is_built {
            let mut parent = class.parent;
            while let Some(id) = parent
                && !self.cx.factories.known.contains_key(&id)
            {
                parent = self.cx.classes[id].parent;
            }
            let parent = parent.map_or(String::new(), |parent| {
                let parent = &self.cx.classes[parent].name;
                format!(". `factory {parent}` is only for `{parent}`")
            });
            format!("there is no factory for `{written}`, write `factory {written} do`{parent}")
        } else {
            usage.into()
        };
        self.cx.error(place, message);
        None
    }

    fn chosen_trait<'k>(
        &mut self,
        name: &str,
        class: &ClassInfo,
        known: &'k Known,
        arg: &Arg,
    ) -> &'k [Made] {
        let place = arg.value.span;
        let ExprKind::Symbol(symbol) = &arg.value.kind else {
            self.value(&arg.value);
            let start = if name == BUILD { "User" } else { "User, 3" };
            let message = format!(
                "after the type there can only be a `trait` and fields: `{name}({start}, :admin, \
                 name: \"Oleg\")`"
            );
            self.cx.error(place, message);
            return &[];
        };
        if let Some((_, values)) = known.traits.iter().find(|(name, _)| name == symbol) {
            return values;
        }
        let advice = similar(symbol, known.traits.iter().map(|(name, _)| name));
        let advice = advice.map_or(String::new(), |known| {
            format!(", maybe you meant `:{known}`")
        });
        let message = format!("`factory {}` has no `trait :{symbol}`{advice}", class.name);
        self.cx.error(place, message);
        &[]
    }

    fn count(&mut self, arg: Option<&Arg>, span: Span) -> VarId {
        let Some(arg) = arg else {
            let message = "`build_list` needs the number of objects: `build_list(User, 3)`";
            self.cx.error(span, message);
            return self.emit(InstrKind::Int(0), span);
        };
        let place = arg.value.span;
        let count = self.value_as(&arg.value, Ty::Int);
        self.expect_in("the number of objects: ", Ty::Int, count, place);
        count
    }

    /// An array of `count` objects.
    fn build_list(
        &mut self,
        id: ClassId,
        count: VarId,
        span: Span,
        mut make: impl FnMut(&mut Self) -> VarId,
    ) -> VarId {
        let zero = self.emit(InstrKind::Int(0), span);
        let negative = self.emit(InstrKind::binary(BinaryOp::Less, count, zero), span);
        let (wrong, right) = (self.block(), self.block());
        self.branch(negative, wrong, right);
        self.f.current = wrong;
        let text = "`build_list` cannot make a negative number of objects";
        let text = self.emit(InstrKind::Str(text.into()), span);
        self.emit(InstrKind::Wrong(text, crate::Wrong::Call), span);
        self.end(End::Jump(right));

        self.f.current = right;
        let ty = self.cx.types.array(Ty::Class(id));
        let list = self.emit_typed(InstrKind::Array(Vec::new()), ty, span);
        let counter = self.emit(InstrKind::Move(zero), span);
        let (check, pass, after) = (self.block(), self.block(), self.block());
        self.end(End::Jump(check));
        self.f.current = check;
        let more = self.emit(InstrKind::binary(BinaryOp::Less, counter, count), span);
        self.branch(more, pass, after);
        self.f.current = pass;
        let object = make(self);
        self.emit(InstrKind::binary(BinaryOp::Push, list, object), span);
        let one = self.emit(InstrKind::Int(1), span);
        self.emit_to(
            counter,
            InstrKind::binary(BinaryOp::Add, counter, one),
            span,
        );
        self.end(End::Jump(check));
        self.f.current = after;
        list
    }
}

/// The first word of the call.
fn word_of(call: Span, word: &str) -> Span {
    Span {
        start: call.start,
        end: call.start + word.len(),
    }
}
