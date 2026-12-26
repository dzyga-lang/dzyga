//! Turns chosen arguments into code of the program: objects are made as `new` makes them.

use std::rc::Rc;

use dzyga_ir::{Function, Instr, InstrKind, Known, Program, Ty, Var, VarId};
use dzyga_syntax::Span;

use super::plan::Plan;
use super::shapes::Shapes;

pub struct Code<'a> {
    program: &'a Program,
    shapes: &'a Shapes,
    span: Span,
    vars: Vec<Var>,
    instrs: Vec<Instr>,
    made: Vec<(VarId, Ty)>,
    given: Vec<(VarId, Rc<Known>)>,
}

impl<'a> Code<'a> {
    /// `params` are the types of the parameters.
    pub fn new(program: &'a Program, shapes: &'a Shapes, span: Span, params: &[Ty]) -> Self {
        let vars = params.iter().map(|ty| Var {
            name: None,
            ty: *ty,
        });
        Self {
            program,
            shapes,
            span,
            vars: vars.collect(),
            instrs: Vec::new(),
            made: Vec::new(),
            given: Vec::new(),
        }
    }

    pub fn emit(&mut self, kind: InstrKind, ty: Ty) -> VarId {
        let target = self.vars.len();
        self.vars.push(Var { name: None, ty });
        let span = self.span;
        self.instrs.push(Instr { target, kind, span });
        target
    }

    /// `known` is what the call says about types.
    pub fn call(&mut self, func: usize, args: Vec<VarId>, ty: Ty, known: Option<Known>) -> VarId {
        let block = None;
        let target = self.emit(InstrKind::Call { func, args, block }, ty);
        self.given
            .extend(known.map(|known| (target, Rc::new(known))));
        target
    }

    /// Gives the value of the last instruction.
    pub fn finish(self, params: usize, file: usize) -> Function {
        let calls = self.instrs.iter();
        let calls = calls.filter(|instr| matches!(instr.kind, InstrKind::Call { .. }));
        let raises = calls.map(|instr| (instr.target, vec![None])).collect();
        Function {
            file,
            raises,
            made: self.made,
            given: self.given,
            ..Function::straight("contract", params, self.vars, self.instrs)
        }
    }

    /// Remembers the types in parentheses of a new value.
    fn note(&mut self, target: VarId, ty: Ty) {
        if self.program.types.args(ty).is_some() {
            self.made.push((target, ty));
        }
    }

    pub fn list(&mut self, plans: &[Plan], types: &[Ty]) -> Vec<VarId> {
        let plans = plans.iter().zip(types);
        plans.map(|(plan, ty)| self.value(plan, *ty)).collect()
    }

    pub fn value(&mut self, plan: &Plan, ty: Ty) -> VarId {
        let program = self.program;
        let types = &program.types;
        if let Ty::Optional(id) = ty
            && *plan != Plan::Nil
        {
            return self.value(plan, types.item(id));
        }
        let kind = match plan {
            Plan::Nil => InstrKind::Nil,
            Plan::Bool(value) => InstrKind::Bool(*value),
            Plan::Int(value) => InstrKind::Int(*value),
            Plan::Float(value) => InstrKind::Float(*value),
            Plan::Text(text) => InstrKind::Str(text.as_str().into()),
            Plan::Symbol(name) => InstrKind::Symbol(name.clone()),
            Plan::Range {
                start,
                end,
                exclusive,
            } => {
                let mut bound =
                    |value: &Option<i64>| Some(self.emit(InstrKind::Int((*value)?), Ty::Int));
                InstrKind::Range {
                    start: bound(start),
                    end: bound(end),
                    exclusive: *exclusive,
                }
            }
            Plan::Items(items) => match ty {
                Ty::Tuple(id) => InstrKind::Tuple(self.list(items, &types.parts(id))),
                ty => {
                    let inside = vec![types.inside(ty)[0]; items.len()];
                    let items = self.list(items, &inside);
                    match ty {
                        Ty::Set(_) => InstrKind::NewSet(items),
                        _ => InstrKind::Array(items),
                    }
                }
            },
            Plan::Pairs(pairs) => {
                let inside = types.inside(ty);
                let pairs = pairs.iter().map(|(key, value)| {
                    let key = self.value(key, inside[0]);
                    (key, self.value(value, inside[1]))
                });
                InstrKind::NewHash(pairs.collect())
            }
            Plan::Variant(variant, data) => {
                let Ty::Enum(id) = ty else {
                    unreachable!("the plan is for this type");
                };
                let data = self.list(data, &program.enums[id].variants[*variant].types);
                let kind = InstrKind::Variant {
                    of: types.base(id),
                    variant: *variant,
                    data,
                };
                let target = self.emit(kind, ty);
                self.note(target, ty);
                return target;
            }
            Plan::Object { args, fields } => return self.object(args, fields, ty),
            Plan::Of(ty, plan) => return self.value(plan, *ty),
        };
        self.emit(kind, ty)
    }

    fn object(&mut self, args: &[Plan], fields: &[(usize, Plan)], ty: Ty) -> VarId {
        let maker = self.shapes.maker(self.program, ty);
        let maker = maker.expect("the plan is for this type");
        let class = maker.class;
        let object = if let Some((new, params)) = &maker.new {
            let args = self.list(args, params);
            let mut values = Vec::new();
            for field in &maker.fields {
                if let Some((id, plan)) = fields.iter().find(|(id, _)| *id == field.id) {
                    values.push((*id, self.value(plan, field.given)));
                }
            }
            // An object of the class itself, see `Seed`.
            let is_own = self.program.functions[*new].class == Some(class);
            let seed = if is_own {
                self.emit(InstrKind::Nil, Ty::Nil)
            } else {
                let from = None;
                let seed = InstrKind::Seed {
                    class,
                    from,
                    values,
                };
                let seed = self.emit(seed, ty);
                self.note(seed, ty);
                seed
            };
            let args = std::iter::once(seed).chain(args).collect();
            let known = Known {
                of: ty.class(),
                ..Known::default()
            };
            self.call(*new, args, ty, Some(known))
        } else {
            let object = self.emit(InstrKind::New(class), ty);
            self.note(object, ty);
            for field in &maker.fields {
                let given = fields.iter().find(|(id, _)| *id == field.id);
                let value = match (given, field.default) {
                    (Some((_, plan)), _) => self.value(plan, field.given),
                    (None, Some(default)) => self.call(default, vec![object], field.ty, None),
                    (None, None) => continue,
                };
                if let Some(setter) = field.setter {
                    self.call(setter, vec![object, value], Ty::Dynamic, None);
                } else {
                    let write = InstrKind::SetField {
                        object,
                        class,
                        field: field.id,
                        value,
                    };
                    self.emit(write, field.ty);
                }
            }
            object
        };
        let ready = self.emit(InstrKind::Ready(object), ty);
        let about = &self.program.classes[class];
        if about.is_wrapper {
            for func in &about.invariants {
                self.call(*func, vec![ready], Ty::Nil, None);
            }
        }
        ready
    }
}
