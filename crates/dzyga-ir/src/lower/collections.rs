//! Collections in the code: which type they have and what stands in them.

use std::collections::HashSet;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Expr, ExprKind};

use super::spread::has_splat;
use super::{Builder, LocalKind};
use crate::methods::{SUPER_LIBRARY, library_method, without_super};
use crate::types::{self, told};
use crate::{BinaryOp, Instr, InstrKind, Ty, VarId};

/// A value in `[ ]`, `{ }` or `Set[ ]`, or what `*items` adds there.
pub struct Element {
    /// `None` for `*items`.
    pub value: Option<VarId>,
    pub ty: Ty,
    pub span: Span,
}

impl Element {
    pub fn new(value: VarId, span: Span) -> Self {
        let ty = Ty::Unknown;
        let value = Some(value);
        Self { value, ty, span }
    }
}

/// How to talk about the elements in an error.
pub struct Elements {
    /// "elements of an array"
    name: &'static str,
    /// How to write the type when all the elements are `nil`.
    example: &'static str,
    /// The collection stands next to another one, for example in `==`, so `nil` alone is fine.
    nil_is_known: bool,
}

impl Builder<'_> {
    /// `[a, b]` for a place of this type.
    pub fn new_array(&mut self, items: &[Expr], place: Ty, span: Span) -> VarId {
        let nil_is_known = self.has_place(place);
        let place = self.item_place(place);
        let what = Elements {
            name: "elements of an array",
            example: "items : Array(Int?) = [nil]",
            nil_is_known,
        };
        if has_splat(items) {
            return self.joined(items, place, &what, span).0;
        }
        let elements = self.elements(items, place);
        let item = self.element_type(&elements, place, &what);
        let ty = self.cx.array_of(item);
        self.emit_typed(InstrKind::Array(values(&elements)), ty, span)
    }

    /// `Set[a, b]`
    pub fn new_set(&mut self, items: &[Expr], place: Ty, span: Span) -> VarId {
        let nil_is_known = self.has_place(place);
        let place = self.set_place(place);
        let what = Elements {
            name: "elements of a `Set`",
            example: "items : Set(Int?) = Set[nil]",
            nil_is_known,
        };
        let (kind, item) = if has_splat(items) {
            let (array, item) = self.joined(items, place, &what, span);
            (InstrKind::SetFrom(array), item)
        } else {
            let elements = self.elements(items, place);
            let item = self.element_type(&elements, place, &what);
            (InstrKind::NewSet(values(&elements)), item)
        };
        if let Some(first) = items.first() {
            self.check_key(item, place, first.span);
        }
        let ty = self.cx.types.set(item);
        self.emit_typed(kind, ty, span)
    }

    /// `{a => b}`
    pub fn new_hash(&mut self, pairs: &[(Expr, Expr)], place: Ty, span: Span) -> VarId {
        let nil_is_known = self.has_place(place);
        let (key_place, value_place) = self.pair_place(place);
        let (mut keys, mut all) = (Vec::new(), Vec::new());
        for (key, value) in pairs {
            keys.push(Element::new(self.value_as(key, key_place), key.span));
            all.push(Element::new(self.value_as(value, value_place), value.span));
        }
        let what = Elements {
            name: "keys of a `Hash`",
            example: "names : Hash(Int?, String) = {nil => \"a\"}",
            nil_is_known,
        };
        let key = self.element_type(&keys, key_place, &what);
        let what = Elements {
            name: "values of a `Hash`",
            example: "ages : Hash(String, Int?) = {\"a\" => nil}",
            nil_is_known,
        };
        let value = self.element_type(&all, value_place, &what);
        if let Some((first, _)) = pairs.first() {
            self.check_key(key, key_place, first.span);
        }
        let ty = self.cx.types.hash(key, value);
        let pairs = values(&keys).into_iter().zip(values(&all)).collect();
        self.emit_typed(InstrKind::NewHash(pairs), ty, span)
    }

    /// `(a, b)`
    pub fn new_tuple(&mut self, parts: &[Expr], place: Ty, span: Span) -> VarId {
        let places = self.part_places(place, parts.len());
        let parts = parts.iter().zip(places);
        let parts = parts.map(|(part, place)| {
            let value = self.value_as(part, place);
            if place != Ty::Unknown {
                self.expect(place, value, part.span);
            }
            value
        });
        let parts: Vec<VarId> = parts.collect();
        let types = parts.iter().map(|part| self.f.vars[*part].ty).collect();
        let ty = self.cx.types.tuple(types);
        self.emit_typed(InstrKind::Tuple(parts), ty, span)
    }

    fn elements(&mut self, items: &[Expr], place: Ty) -> Vec<Element> {
        let items = items.iter();
        items
            .map(|item| Element::new(self.value_as(item, place), item.span))
            .collect()
    }

    /// The array for `[a, *b, c]` and the type of its elements. Values are computed left to right,
    /// and `*b` is copied at once: `b` may change later.
    fn joined(&mut self, items: &[Expr], place: Ty, what: &Elements, span: Span) -> (VarId, Ty) {
        let mut arrays = Vec::new();
        let mut plain = Vec::new();
        let mut elements = Vec::new();
        for item in items {
            let ExprKind::Splat(from) = &item.kind else {
                let value = self.value_as(item, place);
                plain.push(value);
                elements.push(Element::new(value, item.span));
                continue;
            };
            if !plain.is_empty() {
                arrays.push(self.emit(InstrKind::Array(std::mem::take(&mut plain)), span));
            }
            let value = self.value(from);
            let ty = self.f.vars[value].ty;
            arrays.push(self.emit(InstrKind::Elements(value), item.span));
            let parts = types::parts_after_star(&self.cx.types, ty);
            // What cannot be there has already been reported.
            let parts = parts.map_or(vec![Ty::Unknown], types::Parts::types);
            // `*[]` adds nothing.
            let parts = parts.into_iter().filter(|ty| *ty != Ty::Never);
            elements.extend(parts.map(|ty| Element {
                value: None,
                ty,
                span: from.span,
            }));
        }
        if !plain.is_empty() {
            arrays.push(self.emit(InstrKind::Array(plain), span));
        }
        let item = self.element_type(&elements, place, what);
        let ty = self.cx.array_of(item);
        for array in &arrays {
            self.f.vars[*array].ty = ty;
        }
        let array = match arrays[..] {
            [only] => only,
            _ => self.emit_typed(InstrKind::Join(arrays), ty, span),
        };
        (array, item)
    }

    /// The place for a new value of a variable. If its type is not written, a collection still gets
    /// the type the variable has: `items = [1]`, `items = []`.
    pub fn var_place(&mut self, name: &str, span: Span) -> Ty {
        let Some((_, LocalKind::Var { id, hint, .. })) = self.local(name) else {
            return Ty::Unknown;
        };
        let (id, hint) = (*id, *hint);
        if hint != Ty::Unknown || self.cx.is_dynamic(span) {
            return hint;
        }
        let level = self.local(name).map_or(0, |(level, _)| level);
        let ty = self.code(level).vars[id].ty;
        if self.cx.without_nil(ty).is_collection() {
            ty
        } else {
            Ty::Unknown
        }
    }

    /// The place for `value` in `items << value`. In a dynamic file only integers in the code
    /// change, and only if `Array(Float)` is written for the variable.
    pub fn pushed_place(&mut self, items: VarId, written: Option<&Expr>, span: Span) -> Ty {
        if self.cx.is_dynamic(span) {
            return written.map_or(Ty::Unknown, |array| self.item_hint(array));
        }
        match self.cx.without_nil(self.f.vars[items].ty) {
            ty @ Ty::Array(_) => self.item_place(ty),
            ty => self.set_place(ty),
        }
    }

    /// The places for the index and the value in `target[index] = value`.
    pub fn index_places(&mut self, target: VarId, written: &Expr) -> (Ty, Ty) {
        if self.cx.is_dynamic(written.span) {
            return (Ty::Unknown, self.item_hint(written));
        }
        match self.cx.without_nil(self.f.vars[target].ty) {
            ty @ Ty::Array(_) => (Ty::Unknown, self.item_place(ty)),
            ty => self.pair_place(ty),
        }
    }

    /// The place for a value on the other side of `==` or for what a method looks for.
    pub fn compared_place(&mut self, ty: Ty) -> Ty {
        types::compared_place(&self.cx.types, ty)
    }

    /// The place for an argument of a built-in method that looks for an element or a key.
    /// `hint` is the place of the call.
    pub fn wanted_place(&mut self, receiver: VarId, name: &str, hint: Ty, span: Span) -> Ty {
        let ty = self.cx.without_nil(self.f.vars[receiver].ty);
        if self.cx.is_dynamic(span) {
            return Ty::Unknown;
        }
        let is_ready = self.has_ready(ty, name);
        let name = without_super(name);
        if name == "reduce" && is_ready {
            return match self.whole_place(hint) {
                Ty::Dynamic => Ty::Unknown,
                place => place,
            };
        }
        if !matches!(name, "include?" | "key?" | "delete") {
            return Ty::Unknown;
        }
        let item = match ty {
            _ if ty.class().is_some() => self.ready_items(ty).unwrap_or_default(),
            Ty::Array(_) => self.item_place(ty),
            Ty::Set(_) => self.set_place(ty),
            _ => self.pair_place(ty).0,
        };
        self.compared_place(item)
    }

    /// The type of an element for the methods of `Enumerable`.
    pub fn ready_items(&self, ty: Ty) -> Option<Ty> {
        match ty {
            Ty::Array(id) | Ty::Set(id) => Some(self.cx.types.item(id)),
            Ty::Range => Some(Ty::Int),
            _ => self.cx.classes.get(ty.class()?)?.items,
        }
    }

    /// Whether `name` for a value of this type is a method that comes with `Enumerable`.
    pub fn has_ready(&self, ty: Ty, name: &str) -> bool {
        library_method(name, 0).is_some()
            && self.ready_items(ty).is_some()
            && ty.class().is_none_or(|id| {
                name.starts_with(SUPER_LIBRARY) || self.cx.classes[id].has_library(name)
            })
    }

    /// The type of the first value for `reduce`. If the value itself says too little, the place of
    /// the call helps: `found : Song? = list.reduce(nil) { ... }`.
    pub fn start_type(&self, start: VarId, hint: Ty) -> Ty {
        let ty = self.f.vars[start].ty;
        let is_poor = ty == Ty::Nil || self.cx.has_empty(ty);
        if is_poor && hint != Ty::Dynamic && hint.is_known() && self.cx.accepts(hint, ty) {
            hint
        } else {
            ty
        }
    }

    /// Whether something is known about the collection from its place.
    fn has_place(&self, place: Ty) -> bool {
        let place = self.whole_place(place);
        place.is_collection() && !place.is_empty()
    }

    /// The type of the place without `?`, if nothing is known it is `Unknown`.
    fn whole_place(&self, place: Ty) -> Ty {
        match self.cx.without_nil(place) {
            Ty::Never => Ty::Unknown,
            place => place,
        }
    }

    /// The place for an element of an array that goes to `place`.
    pub fn item_place(&self, place: Ty) -> Ty {
        match self.whole_place(place) {
            ty @ Ty::Array(id) if !ty.is_empty() => self.cx.types.item(id),
            _ => Ty::Unknown,
        }
    }

    pub fn set_place(&self, place: Ty) -> Ty {
        match self.whole_place(place) {
            ty @ Ty::Set(id) if !ty.is_empty() => self.cx.types.item(id),
            _ => Ty::Unknown,
        }
    }

    /// The places for a key and a value of a `Hash` that goes to `place`.
    pub fn pair_place(&self, place: Ty) -> (Ty, Ty) {
        match self.whole_place(place) {
            ty @ Ty::Hash(id) if !ty.is_empty() => self.cx.types.pair(id),
            _ => (Ty::Unknown, Ty::Unknown),
        }
    }

    /// The places for parts of a tuple.
    pub fn part_places(&self, place: Ty, count: usize) -> Vec<Ty> {
        let mut parts = match self.whole_place(place) {
            Ty::Tuple(id) => self.cx.types.parts(id).to_vec(),
            _ => Vec::new(),
        };
        parts.resize(count, Ty::Unknown);
        parts
    }

    /// Whether we know all the types in the place: then the value has the type of the place.
    fn is_complete(&self, place: Ty) -> bool {
        types::is_complete(&self.cx.types, place)
    }

    /// An instruction whose type is already known.
    pub fn emit_typed(&mut self, kind: InstrKind, ty: Ty, span: Span) -> VarId {
        let target = self.var(None);
        self.f.vars[target].ty = ty;
        if self.is_reachable() {
            let block = &mut self.f.blocks[self.f.current];
            block.instrs.push(Instr { target, kind, span });
        }
        target
    }

    /// The type of elements that stand in one collection. `place` is the type for them.
    pub fn element_type(&mut self, elements: &[Element], place: Ty, what: &Elements) -> Ty {
        for element in elements.iter().filter(|_| place != Ty::Unknown) {
            match element.value {
                Some(value) => self.expect(place, value, element.span),
                None if self.cx.accepts(place, element.ty) => {}
                None => {
                    self.unexpected("", place, element.ty, element.span);
                    return place;
                }
            }
        }
        if elements.is_empty() || self.is_complete(place) {
            return if place == Ty::Unknown || !self.is_dynamic && !self.is_complete(place) {
                Ty::Never
            } else {
                place
            };
        }
        let types: Vec<Ty> = elements.iter().map(|one| self.type_of(one)).collect();
        if types.iter().all(|ty| *ty == Ty::Nil) {
            if what.nil_is_known {
                return Ty::Nil;
            }
            let Elements { name, example, .. } = what;
            let message =
                format!("the type of {name} is not known from `nil`, write it: `{example}`");
            self.type_error(elements[0].span, message);
            return told();
        }
        match self.cx.common(&types) {
            Ok(ty) => {
                if !ty.is_known() {
                    self.forget_empty(elements);
                }
                ty
            }
            Err((first, second)) => {
                let (a, b) = (types[first], types[second]);
                let (a, b) = (self.cx.type_name(a), self.cx.type_name(b));
                let what = what.name;
                let message =
                    format!("{what} must have the same type, but here are `{a}` and `{b}`");
                self.type_error(elements[second].span, message);
                self.forget_empty(elements);
                told()
            }
        }
    }

    /// Nobody knows what `[]` is among such elements, and one error is enough.
    fn forget_empty(&mut self, elements: &[Element]) {
        for element in elements {
            if let Some(value) = element.value {
                self.empty_goes_away(value, element.span);
            }
        }
    }

    fn type_of(&self, element: &Element) -> Ty {
        element
            .value
            .map_or(element.ty, |value| self.f.vars[value].ty)
    }

    /// A key that has no `hash`. A type written for the place has been checked where it is written.
    pub fn check_key(&mut self, key: Ty, place: Ty, span: Span) {
        if !self.is_complete(place)
            && let Some(message) = self.cx.key_problem(key)
        {
            self.type_error(span, message);
        }
    }

    /// An array for `*parts`.
    pub fn rest_array(&mut self, items: Vec<VarId>, item: Ty, span: Span) -> VarId {
        let ty = self.cx.array_of(item);
        self.emit_typed(InstrKind::Array(items), ty, span)
    }

    /// Gives a type to every `[]`, `{}` and `Set[]` whose value went to a place with a type, and
    /// tells about the others. Called when all the code is ready.
    pub fn settle_empty(&mut self) {
        let mut changed = self.f.vars.iter().any(|var| self.cx.has_empty(var.ty));
        if !changed {
            return;
        }
        while changed {
            changed = false;
            let mut known = Vec::new();
            for block in self.f.blocks.iter().rev() {
                for instr in block.instrs.iter().rev() {
                    self.pass_down(instr, &mut known);
                    for (id, ty) in known.drain(..) {
                        let var = &self.f.vars[id];
                        if var.name.is_some() || !self.cx.has_empty(var.ty) {
                            continue;
                        }
                        if let Some(ty) = self.join_types(var.ty, ty).filter(|ty| *ty != var.ty) {
                            self.f.vars[id].ty = ty;
                            changed = true;
                        }
                    }
                }
            }
        }
        let instrs = self.f.blocks.iter().flat_map(|block| &block.instrs);
        // `*[]` adds nothing, its type does not matter.
        let after_star = instrs.clone().filter_map(|instr| match instr.kind {
            InstrKind::Splat(from) | InstrKind::Elements(from) => Some(from),
            _ => None,
        });
        let after_star: HashSet<VarId> = after_star.collect();
        let unknown = instrs.filter(|instr| {
            let is_new = match &instr.kind {
                InstrKind::Array(items) => items.is_empty(),
                InstrKind::NewHash(pairs) => pairs.is_empty(),
                InstrKind::NewSet(items) => items.is_empty(),
                // `[*[]]`
                InstrKind::Elements(_) => true,
                _ => false,
            };
            is_new && self.f.vars[instr.target].ty.is_empty() && !after_star.contains(&instr.target)
        });
        let unknown: Vec<(Span, Ty)> = unknown
            .map(|instr| (instr.span, self.f.vars[instr.target].ty))
            .collect();
        for (span, ty) in unknown {
            let (what, example) = match ty {
                Ty::Hash(_) => ("{}", "x : Hash(String, Int) = {}"),
                Ty::Set(_) => ("Set[]", "x : Set(Int) = Set[]"),
                _ => ("[]", "items : Array(Int) = []"),
            };
            let message = format!("the type of `{what}` is not known here, write it: `{example}`");
            self.type_error(span, message);
        }
    }

    /// What the type of the result says about the values it is made of.
    fn pass_down(&self, instr: &Instr, known: &mut Vec<(VarId, Ty)>) {
        let ty = self.cx.without_nil(self.f.vars[instr.target].ty);
        let types = &self.cx.types;
        match (&instr.kind, ty) {
            _ if ty.is_empty() => {}
            (InstrKind::Copy(from) | InstrKind::Move(from) | InstrKind::Message(from), ty) => {
                known.push((*from, ty));
            }
            (
                InstrKind::Binary {
                    op: BinaryOp::Push,
                    left,
                    ..
                },
                ty,
            ) => known.push((*left, ty)),
            (InstrKind::Join(arrays), ty) => known.extend(arrays.iter().map(|id| (*id, ty))),
            (InstrKind::Array(items), Ty::Array(id)) | (InstrKind::NewSet(items), Ty::Set(id)) => {
                known.extend(items.iter().map(|item| (*item, types.item(id))));
            }
            (InstrKind::SetFrom(array), Ty::Set(id)) => {
                let item = types.item(id);
                known.push((*array, self.cx.array_of(item)));
            }
            (InstrKind::NewHash(pairs), Ty::Hash(id)) => {
                let (key, value) = types.pair(id);
                known.extend(pairs.iter().flat_map(|(k, v)| [(*k, key), (*v, value)]));
            }
            (InstrKind::Tuple(parts), Ty::Tuple(id)) => {
                known.extend(parts.iter().copied().zip(types.parts(id).iter().copied()));
            }
            _ => {}
        }
    }
}

fn values(elements: &[Element]) -> Vec<VarId> {
    elements.iter().filter_map(|one| one.value).collect()
}
