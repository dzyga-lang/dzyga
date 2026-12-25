//! Numbers of the new version of the program among the numbers of the old one.

use std::collections::HashMap;

use dzyga_syntax::{Sources, Span};

use super::ids::Ids;
use crate::generics::made_number;
use crate::lower::library::is_library;
use crate::{ClassId, ConstId, EnumId, FieldId, FuncId, ParamId, Program, Ty, Types};

/// By the number in the new version. A number that is not known means that the program has to start
/// again.
pub struct Map<'a> {
    /// The types of the running program: they only grow.
    pub types: &'a Types,
    pub new: &'a Program,
    pub classes: Vec<Option<ClassId>>,
    pub enums: Vec<Option<EnumId>>,
    pub constants: Vec<Option<ConstId>>,
    pub funcs: HashMap<FuncId, FuncId>,
    /// Bodies of blocks and lambdas.
    pub codes: HashMap<FuncId, FuncId>,
    pub params: HashMap<ParamId, ParamId>,
    pub places: Places<'a>,
    known: HashMap<Ty, Ty>,
    pub has_failed: bool,
}

/// Where the files of the new version are.
pub struct Places<'a> {
    pub new: &'a Sources,
    /// For each of its files: the start and the number, see `Function::file`.
    pub starts: Vec<usize>,
    pub numbers: Vec<usize>,
}

impl Places<'_> {
    fn span(&self, span: Span) -> Span {
        if is_library(span) {
            return span;
        }
        let files = self.new.files();
        let file = files.partition_point(|file| file.start <= span.start);
        let Some(file) = file.checked_sub(1) else {
            return span;
        };
        let (from, to) = (files[file].start, self.starts[file]);
        Span {
            start: to + (span.start - from),
            end: to + span.end.saturating_sub(from),
        }
    }
}

impl<'a> Map<'a> {
    pub fn new(types: &'a Types, new: &'a Program, places: Places<'a>) -> Self {
        Self {
            types,
            new,
            classes: vec![None; new.classes.len()],
            enums: vec![None; new.enums.len()],
            constants: vec![None; new.constants.len()],
            funcs: HashMap::new(),
            codes: HashMap::new(),
            params: HashMap::new(),
            places,
            known: HashMap::new(),
            has_failed: false,
        }
    }

    fn found(&mut self, id: Option<usize>) -> usize {
        self.has_failed |= id.is_none();
        id.unwrap_or_default()
    }

    /// A class or an `enum` with types in parentheses, or one without them.
    fn base(&mut self, id: usize, own: impl Fn(&Self) -> Option<usize>) -> usize {
        let Some(number) = made_number(id) else {
            let id = own(self);
            return self.found(id);
        };
        let (base, args) = self.new.types.made_of(number);
        let base = self.translate(base);
        let args = args.iter().map(|arg| self.translate(*arg)).collect();
        match self.types.with_args(base, args) {
            Ty::Class(id) | Ty::Struct(id) | Ty::Enum(id) => id,
            _ => self.found(None),
        }
    }

    fn class_id(&mut self, id: ClassId) -> ClassId {
        self.base(id, |map| map.classes[id])
    }

    fn enum_id(&mut self, id: EnumId) -> EnumId {
        self.base(id, |map| map.enums[id])
    }

    pub fn param_id(&mut self, id: ParamId) -> ParamId {
        if let Some(known) = self.params.get(&id) {
            return *known;
        }
        let name = self.new.types.param_name(id);
        let new = self.types.new_params(std::iter::once(name))[0];
        self.params.insert(id, new);
        new
    }

    pub fn translate(&mut self, ty: Ty) -> Ty {
        if let Some(known) = self.known.get(&ty) {
            return *known;
        }
        let from = &self.new.types;
        let new = match ty {
            Ty::Never
            | Ty::Unknown
            | Ty::Dynamic
            | Ty::Int
            | Ty::Float
            | Ty::Bool
            | Ty::Nil
            | Ty::Text
            | Ty::Symbol
            | Ty::Range
            | Ty::Error(None) => ty,
            Ty::Struct(id) => Ty::Struct(self.class_id(id)),
            Ty::Class(id) => Ty::Class(self.class_id(id)),
            Ty::Mixin(id) => Ty::Mixin(self.class_id(id)),
            Ty::Error(Some(id)) => Ty::Error(Some(self.class_id(id))),
            Ty::Enum(id) => Ty::Enum(self.enum_id(id)),
            Ty::Array(id) => {
                let item = self.translate(from.item(id));
                self.types.array(item)
            }
            Ty::Set(id) => {
                let item = self.translate(from.item(id));
                self.types.set(item)
            }
            Ty::Optional(id) => {
                let item = self.translate(from.item(id));
                self.types.optional(item)
            }
            Ty::Hash(id) => {
                let (key, value) = from.pair(id);
                let (key, value) = (self.translate(key), self.translate(value));
                self.types.hash(key, value)
            }
            Ty::Tuple(id) => {
                let parts = from.parts(id);
                let parts = parts.iter().map(|part| self.translate(*part)).collect();
                self.types.tuple(parts)
            }
            Ty::Function(id) | Ty::Future(id) => {
                let function = from.function_type(id);
                let params = function.params.iter();
                let params = params.map(|param| self.translate(*param)).collect();
                let result = self.translate(function.result);
                let raises = function.raises.iter();
                let raises = raises.map(|id| id.map(|id| self.class_id(id)));
                let mut raises: Vec<Option<ClassId>> = raises.collect();
                raises.sort_unstable();
                match ty {
                    Ty::Future(_) => self.types.future(result, raises),
                    _ => self.types.function(params, result, raises),
                }
            }
            Ty::Type(id) => {
                let of = self.translate(from.item(id));
                self.types.type_of(of)
            }
            Ty::Param(id) => Ty::Param(self.param_id(id)),
        };
        self.known.insert(ty, new);
        new
    }
}

/// Puts the numbers of the running program into a part of the new version.
impl Ids for Map<'_> {
    fn class(&mut self, id: &mut ClassId) {
        *id = self.class_id(*id);
    }

    fn variants(&mut self, id: &mut EnumId) {
        *id = self.enum_id(*id);
    }

    fn constant(&mut self, id: &mut ConstId) {
        *id = self.found(self.constants[*id]);
    }

    fn func(&mut self, id: &mut FuncId) {
        if *id >= Program::FIRST_OWN {
            *id = self.found(self.funcs.get(id).copied());
        }
    }

    fn code(&mut self, id: &mut FuncId) {
        let known = self.codes.get(id).or_else(|| self.funcs.get(id)).copied();
        if *id >= Program::FIRST_OWN {
            *id = self.found(known);
        }
    }

    fn field(&mut self, _: ClassId, _: &mut FieldId) {}

    fn param(&mut self, id: &mut ParamId) {
        *id = self.param_id(*id);
    }

    fn ty(&mut self, ty: &mut Ty) {
        *ty = self.translate(*ty);
    }

    fn span(&mut self, span: &mut Span) {
        *span = self.places.span(*span);
    }

    fn file(&mut self, file: &mut usize) {
        // The library and the code without a file.
        if let Some(number) = file
            .checked_sub(1)
            .and_then(|id| self.places.numbers.get(id))
        {
            *file = *number;
        }
    }
}

const NOWHERE: Span = Span { start: 0, end: 0 };

/// The same for a comparison: places and numbers of blocks do not matter.
pub struct Plain<'m, 'a>(pub &'m mut Map<'a>);

impl Ids for Plain<'_, '_> {
    fn class(&mut self, id: &mut ClassId) {
        self.0.class(id);
    }

    fn variants(&mut self, id: &mut EnumId) {
        self.0.variants(id);
    }

    fn constant(&mut self, id: &mut ConstId) {
        self.0.constant(id);
    }

    fn func(&mut self, id: &mut FuncId) {
        self.0.func(id);
    }

    fn code(&mut self, id: &mut FuncId) {
        *id = 0;
    }

    fn field(&mut self, _: ClassId, _: &mut FieldId) {}

    fn param(&mut self, id: &mut ParamId) {
        self.0.param(id);
    }

    fn ty(&mut self, ty: &mut Ty) {
        self.0.ty(ty);
    }

    fn span(&mut self, span: &mut Span) {
        *span = NOWHERE;
    }

    fn file(&mut self, file: &mut usize) {
        self.0.file(file);
    }
}

/// The number of a field that is no longer there.
pub const GONE: FieldId = usize::MAX;

/// New numbers of the fields of the old classes.
pub type Fields = HashMap<ClassId, Vec<Option<FieldId>>>;

/// Prepares a part of the running program: with the new numbers of fields. With `is_plain` also for
/// a comparison.
pub struct Old<'m> {
    pub fields: &'m Fields,
    pub is_plain: bool,
}

impl Ids for Old<'_> {
    fn class(&mut self, _: &mut ClassId) {}
    fn variants(&mut self, _: &mut EnumId) {}
    fn constant(&mut self, _: &mut ConstId) {}
    fn func(&mut self, _: &mut FuncId) {}

    fn code(&mut self, id: &mut FuncId) {
        if self.is_plain {
            *id = 0;
        }
    }

    fn field(&mut self, class: ClassId, id: &mut FieldId) {
        if let Some(fields) = self.fields.get(&class)
            && *id != GONE
        {
            *id = fields[*id].unwrap_or(GONE);
        }
    }

    fn param(&mut self, _: &mut ParamId) {}
    fn ty(&mut self, _: &mut Ty) {}

    fn span(&mut self, span: &mut Span) {
        if self.is_plain {
            *span = NOWHERE;
        }
    }

    fn file(&mut self, _: &mut usize) {}
}
