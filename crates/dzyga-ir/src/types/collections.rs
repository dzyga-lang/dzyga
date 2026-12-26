//! Types of arrays, `Hash`, `Set` and tuples: what fits where, what lies in them and their methods.

use std::collections::HashSet;

use super::{
    Dotted, Known, Outcome, Problem, Wants, accepts, no_block, same, told, type_name, unknown,
    wrong_count,
};
use crate::ir::{extended_types, have_common, inherits, related};
use dzyga_syntax::bang_hint;

use crate::names::{AWAIT, similar};
use crate::parallel::{LIMIT, NEEDS_LIMIT, PARALLEL_MAP};
use crate::{
    BinaryOp, ClassKind, Classes, Enums, ItemPart, Literal, MethodParam, Misfit, ParamId, Spread,
    SpreadCall, Ty, Types, VarId, Written, arrange,
};

/// The advice for taking a part of a tuple.
const UNPACK: &str = ", get the parts of a tuple like this: `a, b = t`";
/// The error about `reduce` without an argument.
const NO_START: &str = "`reduce` needs a value to start with, for example \
                        `items.reduce(0) { |sum, n| sum + n }`";

/// What a built-in method takes.
#[derive(Clone, Copy)]
enum Takes {
    Nothing,
    /// A string that can be left out.
    MaybeText,
    /// What can be compared with an element or with a key.
    Item,
    /// A block. Its parameter is an element, and for `Hash` there are two: a key and a value.
    Block(Wants),
    /// An integer.
    Count,
    /// A block with an element and its number.
    Indexed,
    /// The size of a part and a block that gets the parts.
    Parts,
    /// A value to start with and a block that gets it together with an element and gives the next
    /// one.
    Fold,
    /// How many blocks can run at once, by name, and a block.
    Limit,
}

impl Takes {
    fn needs_block(self) -> bool {
        matches!(
            self,
            Self::Block(_) | Self::Indexed | Self::Parts | Self::Fold | Self::Limit
        )
    }
}

#[derive(Clone, Copy)]
enum Gives {
    Type(Ty),
    /// The same type as before the dot.
    Same,
    Item,
    /// It can be `nil`.
    MaybeItem,
    MaybeValue,
    Keys,
    Values,
    Ints,
    /// An array of what the block gives.
    Mapped,
    /// An array of elements.
    Items,
    /// The array the block gives.
    Flat,
    /// What the block gives itself.
    Folded,
    /// Arrays of elements by what the block gives.
    Groups,
    /// Two arrays of elements.
    Two,
}

/// What a method of `Enumerable` gives, if it does not depend on the types.
pub struct LibraryKind(Gives);

impl LibraryKind {
    pub fn fits(&self, types: &Types, got: Ty) -> bool {
        match self.0 {
            Gives::Type(ty) => ty == got,
            Gives::Mapped | Gives::Items | Gives::Flat => matches!(got, Ty::Array(_)),
            Gives::Groups => matches!(got, Ty::Hash(_)),
            Gives::Two => match got {
                Ty::Tuple(id) => {
                    let parts = types.parts(id);
                    parts.len() == 2 && parts.iter().all(|part| matches!(part, Ty::Array(_)))
                }
                _ => false,
            },
            _ => true,
        }
    }

    pub fn text(&self) -> &'static str {
        match self.0 {
            Gives::Type(Ty::Int) => "`Int`",
            Gives::Type(_) => "`Bool`",
            Gives::Groups => "a `Hash`",
            Gives::Two => "a tuple of two arrays",
            _ => "an array",
        }
    }
}

pub fn library_kind(name: &str) -> Option<LibraryKind> {
    let (.., gives) = library_row(name, 0)?;
    Some(LibraryKind(*gives))
}

type Row = (&'static str, Takes, Gives);

const EACH: Row = ("each", Takes::Block(Wants::Nothing), Gives::Same);
const MAP: Row = ("map", Takes::Block(Wants::Any(Ty::Unknown)), Gives::Mapped);

const INT: &[Row] = &[
    ("to_f", Takes::Nothing, Gives::Type(Ty::Float)),
    ("abs", Takes::Nothing, Gives::Same),
];

const FLOAT: &[Row] = &[
    ("to_i", Takes::Nothing, Gives::Type(Ty::Int)),
    ("abs", Takes::Nothing, Gives::Same),
    ("floor", Takes::Nothing, Gives::Type(Ty::Int)),
    ("round", Takes::Nothing, Gives::Type(Ty::Int)),
];

const RANGE: &[Row] = &[
    ("size", Takes::Nothing, Gives::Type(Ty::Int)),
    ("sum", Takes::Nothing, Gives::Type(Ty::Int)),
    ("include?", Takes::Item, Gives::Type(Ty::Bool)),
    ("to_a", Takes::Nothing, Gives::Ints),
    EACH,
    MAP,
    ("select", Takes::Block(Wants::Condition), Gives::Ints),
];

const ARRAY: &[Row] = &[
    ("size", Takes::Nothing, Gives::Type(Ty::Int)),
    ("empty?", Takes::Nothing, Gives::Type(Ty::Bool)),
    ("first", Takes::Nothing, Gives::MaybeItem),
    ("last", Takes::Nothing, Gives::MaybeItem),
    ("first!", Takes::Nothing, Gives::Item),
    ("last!", Takes::Nothing, Gives::Item),
    ("include?", Takes::Item, Gives::Type(Ty::Bool)),
    ("sum", Takes::Nothing, Gives::Item),
    ("sort", Takes::Nothing, Gives::Same),
    ("sort_in_place", Takes::Nothing, Gives::Same),
    ("max", Takes::Nothing, Gives::MaybeItem),
    ("min", Takes::Nothing, Gives::MaybeItem),
    ("max!", Takes::Nothing, Gives::Item),
    ("min!", Takes::Nothing, Gives::Item),
    ("join", Takes::MaybeText, Gives::Type(Ty::Text)),
    EACH,
    MAP,
    ("select", Takes::Block(Wants::Condition), Gives::Same),
];

const HASH: &[Row] = &[
    ("size", Takes::Nothing, Gives::Type(Ty::Int)),
    ("empty?", Takes::Nothing, Gives::Type(Ty::Bool)),
    ("key?", Takes::Item, Gives::Type(Ty::Bool)),
    ("keys", Takes::Nothing, Gives::Keys),
    ("values", Takes::Nothing, Gives::Values),
    ("delete", Takes::Item, Gives::MaybeValue),
    EACH,
];

const SET: &[Row] = &[
    ("size", Takes::Nothing, Gives::Type(Ty::Int)),
    ("empty?", Takes::Nothing, Gives::Type(Ty::Bool)),
    ("include?", Takes::Item, Gives::Type(Ty::Bool)),
    ("delete", Takes::Item, Gives::Type(Ty::Bool)),
    EACH,
];

const CONDITION: Takes = Takes::Block(Wants::Condition);
const VALUE: Takes = Takes::Block(Wants::Any(Ty::Unknown));

/// What everything with `each` has, see `std/methods.dzg`. A row for the type itself goes first.
const ENUMERABLE: &[Row] = &[
    MAP,
    ("select", CONDITION, Gives::Items),
    ("reject", CONDITION, Gives::Items),
    ("find", CONDITION, Gives::MaybeItem),
    ("any?", CONDITION, Gives::Type(Ty::Bool)),
    ("all?", CONDITION, Gives::Type(Ty::Bool)),
    ("none?", CONDITION, Gives::Type(Ty::Bool)),
    ("count", CONDITION, Gives::Type(Ty::Int)),
    ("include?", Takes::Item, Gives::Type(Ty::Bool)),
    ("first", Takes::Nothing, Gives::MaybeItem),
    ("first!", Takes::Nothing, Gives::Item),
    ("to_a", Takes::Nothing, Gives::Items),
    ("flat_map", VALUE, Gives::Flat),
    ("reduce", Takes::Fold, Gives::Folded),
    ("sum", Takes::Nothing, Gives::Item),
    ("each_with_index", Takes::Indexed, Gives::Same),
    ("each_slice", Takes::Parts, Gives::Same),
    ("group_by", VALUE, Gives::Groups),
    ("partition", CONDITION, Gives::Two),
    ("sort", Takes::Nothing, Gives::Items),
    ("sort_by", VALUE, Gives::Items),
    ("max", Takes::Nothing, Gives::MaybeItem),
    ("min", Takes::Nothing, Gives::MaybeItem),
    ("max!", Takes::Nothing, Gives::Item),
    ("min!", Takes::Nothing, Gives::Item),
    ("max_by", VALUE, Gives::MaybeItem),
    ("min_by", VALUE, Gives::MaybeItem),
    (PARALLEL_MAP, Takes::Limit, Gives::Mapped),
];

/// `items.first(2)`
const FIRST_SOME: Row = ("first", Takes::Count, Gives::Items);

fn library_row(name: &str, args: usize) -> Option<&'static Row> {
    if name == "first" && args > 0 {
        return Some(&FIRST_SOME);
    }
    ENUMERABLE.iter().find(|(known, ..)| *known == name)
}

/// Whether the type has the methods of `Enumerable`. A class has them if it includes the mixin.
fn is_enumerable(receiver: Ty) -> bool {
    matches!(
        receiver,
        Ty::Array(_) | Ty::Set(_) | Ty::Range | Ty::Class(_) | Ty::Struct(_) | Ty::Mixin(_)
    ) || matches!(receiver, Ty::Error(Some(_)))
}

/// The method of this type for a call with so many arguments.
fn row(receiver: Ty, name: &str, args: usize) -> Option<&'static Row> {
    let own = rows(receiver).iter().find(|(known, ..)| *known == name);
    let own = own.filter(|_| name != "first" || args == 0);
    own.or_else(|| library_row(name, args).filter(|_| is_enumerable(receiver)))
}

/// The rows for the type itself.
fn rows(receiver: Ty) -> &'static [Row] {
    match receiver {
        Ty::Int => INT,
        Ty::Float => FLOAT,
        Ty::Range => RANGE,
        Ty::Array(_) => ARRAY,
        Ty::Hash(_) => HASH,
        Ty::Set(_) => SET,
        _ => &[],
    }
}

/// The names of built-in methods without a block, except `to_s` and `hash`: every value has them.
pub fn builtin_methods(receiver: Ty) -> Vec<&'static str> {
    match receiver {
        Ty::Text => super::TEXT_METHODS.to_vec(),
        _ => names(receiver, |takes| !takes.needs_block()),
    }
}

/// The names of built-in methods that need a block.
pub fn block_methods(receiver: Ty) -> Vec<&'static str> {
    names(receiver, |takes| takes.needs_block())
}

fn names(receiver: Ty, wanted: fn(&Takes) -> bool) -> Vec<&'static str> {
    let own = rows(receiver);
    let ready = ENUMERABLE.iter().filter(|_| is_enumerable(receiver));
    let ready = ready.filter(|(name, ..)| own.iter().all(|(known, ..)| known != name));
    let rows = own.iter().chain(ready);
    let rows = rows.filter(|(_, takes, _)| wanted(takes));
    rows.map(|(name, ..)| *name).collect()
}

/// The names of all methods that a value of this type has by itself. Objects and structs have only
/// `to_s` and `hash`.
pub fn ready_names(receiver: Ty) -> Vec<&'static str> {
    let common = ["to_s", "hash"].into_iter();
    let json = super::is_to_json(receiver, super::TO_JSON).then_some(super::TO_JSON);
    let special = match receiver {
        Ty::Function(_) => Some("call"),
        Ty::Future(_) => Some(AWAIT),
        Ty::Error(None) => Some("message"),
        _ => None,
    };
    // The table does not know which classes include `Enumerable`.
    let is_ready = receiver.class().is_none();
    let own = builtin_methods(receiver).into_iter();
    own.chain(block_methods(receiver))
        .filter(|_| is_ready)
        .chain(common)
        .chain(json)
        .chain(special)
        .collect()
}

/// An element, or a key and a value.
fn item_and_value(classes: &Classes, types: &Types, receiver: Ty) -> (Ty, Ty) {
    match receiver {
        Ty::Array(id) | Ty::Set(id) => (types.item(id), Ty::Never),
        Ty::Hash(id) => types.pair(id),
        _ => {
            let class = receiver.class().and_then(|id| classes.get(id));
            let items = class.and_then(|class| class.items);
            (items.unwrap_or(Ty::Int), Ty::Never)
        }
    }
}

/// Types of the parameters of the block for this built-in method and what it must give. `start` is
/// the type of the first argument.
pub fn block_of(
    classes: &Classes,
    types: &Types,
    receiver: Ty,
    name: &str,
    start: Option<Ty>,
) -> Option<(Vec<Ty>, Wants)> {
    let (_, takes, _) = row(receiver, name, usize::from(start.is_some()))?;
    let (item, value) = item_and_value(classes, types, receiver);
    Some(match takes {
        Takes::Block(wants) if matches!(receiver, Ty::Hash(_)) => (vec![item, value], *wants),
        Takes::Block(wants) => (vec![item], *wants),
        Takes::Indexed => (vec![item, Ty::Int], Wants::Nothing),
        Takes::Parts => (vec![types.array(item)], Wants::Nothing),
        Takes::Fold => {
            let start = start.unwrap_or_default();
            let wants = match start {
                Ty::Unknown => Wants::Unknown,
                start => Wants::Type(start),
            };
            (vec![start, item], wants)
        }
        Takes::Limit => (vec![item], Wants::Any(Ty::Unknown)),
        _ => return None,
    })
}

impl Ty {
    /// `[]`, `{}` or `Set[]` until we know what lies in it.
    pub fn is_empty(self) -> bool {
        matches!(self, Self::Array(0) | Self::Hash(0) | Self::Set(0))
    }

    pub fn is_collection(self) -> bool {
        matches!(
            self,
            Self::Array(_) | Self::Hash(_) | Self::Set(_) | Self::Tuple(_)
        )
    }
}

/// Whether some type inside or this one itself is like this.
fn any_inside(types: &Types, ty: Ty, wanted: &dyn Fn(Ty) -> bool) -> bool {
    wanted(ty)
        || match ty {
            _ if ty.is_empty() => false,
            Ty::Array(id) | Ty::Set(id) | Ty::Optional(id) | Ty::Type(id) => {
                any_inside(types, types.item(id), wanted)
            }
            Ty::Hash(id) => {
                let (key, value) = types.pair(id);
                any_inside(types, key, wanted) || any_inside(types, value, wanted)
            }
            Ty::Tuple(id) => {
                let parts = types.parts(id);
                parts.iter().any(|part| any_inside(types, *part, wanted))
            }
            Ty::Function(id) | Ty::Future(id) => {
                let ty = types.function_type(id);
                let mut inside = ty.params.iter().chain([&ty.result]);
                inside.any(|ty| any_inside(types, *ty, wanted))
            }
            _ => false,
        }
}

/// Whether there is `[]`, `{}` or `Set[]` whose type is not known yet, maybe inside.
pub fn has_empty(types: &Types, ty: Ty) -> bool {
    any_inside(types, ty, &Ty::is_empty)
}

/// Whether a number, a symbol or a lambda from the code depends on this type.
pub fn changes_literals(types: &Types, ty: Ty) -> bool {
    any_inside(types, ty, &|ty| {
        matches!(ty, Ty::Float | Ty::Enum(_) | Ty::Function(_))
    })
}

pub fn has_lambda(types: &Types, ty: Ty) -> bool {
    any_inside(types, ty, &|ty| matches!(ty, Ty::Function(_)))
}

/// Whether we know the type of everything inside.
pub fn is_complete(types: &Types, ty: Ty) -> bool {
    !any_inside(types, ty, &|ty| {
        ty.is_empty() || matches!(ty, Ty::Never | Ty::Unknown)
    })
}

/// The errors of both.
fn both(a: &[Option<crate::ClassId>], b: &[Option<crate::ClassId>]) -> Vec<Option<crate::ClassId>> {
    let mut raises = [a, b].concat();
    if raises.contains(&None) {
        return vec![None];
    }
    raises.sort_unstable();
    raises.dedup();
    raises
}

/// One type out of two that differ only in what is not known: `[]` gets the elements of the other.
fn unify(types: &Types, a: Ty, b: Ty) -> Option<Ty> {
    if a == b {
        return Some(a);
    }
    let b_type = b;
    Some(match (a, b) {
        (Ty::Never, ty) | (ty, Ty::Never) => ty,
        (Ty::Unknown, _) | (_, Ty::Unknown) => Ty::Unknown,
        (Ty::Function(a), Ty::Function(b)) => {
            let (a, b) = (types.function_type(a), types.function_type(b));
            if a.params.len() != b.params.len() {
                return None;
            }
            let params = a.params.iter().zip(&b.params);
            let params = params.map(|(a, b)| unify(types, *a, *b));
            let params = params.collect::<Option<Vec<_>>>()?;
            let result = unify(types, a.result, b.result)?;
            types.function(params, result, both(&a.raises, &b.raises))
        }
        (Ty::Future(a), Ty::Future(b)) => {
            let (a, b) = (types.function_type(a), types.function_type(b));
            let result = unify(types, a.result, b.result)?;
            types.future(result, both(&a.raises, &b.raises))
        }
        (Ty::Array(a), Ty::Array(b)) => {
            let item = unify(types, types.item(a), types.item(b))?;
            types.array(item)
        }
        (Ty::Set(a), Ty::Set(b)) => {
            let item = unify(types, types.item(a), types.item(b))?;
            types.set(item)
        }
        (Ty::Optional(a), Ty::Optional(b)) => {
            let inner = unify(types, types.item(a), types.item(b))?;
            types.optional(inner)
        }
        (Ty::Hash(a), Ty::Hash(b)) => {
            let ((a, x), (b, y)) = (types.pair(a), types.pair(b));
            let (key, value) = (unify(types, a, b)?, unify(types, x, y)?);
            types.hash(key, value)
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            let (a, b) = (types.parts(a), types.parts(b));
            if a.len() != b.len() {
                return None;
            }
            let parts = a.iter().zip(&*b).map(|(a, b)| unify(types, *a, *b));
            let parts = parts.collect::<Option<Vec<_>>>()?;
            types.tuple(parts)
        }
        (Ty::Class(_), Ty::Class(_))
        | (Ty::Struct(_), Ty::Struct(_))
        | (Ty::Enum(_), Ty::Enum(_)) => {
            let base = types.base_type(a);
            let (a, b) = (types.args(a)?, types.args(b)?);
            if base != types.base_type(b_type) {
                return None;
            }
            let args = a.iter().zip(&*b).map(|(a, b)| unify(types, *a, *b));
            let args = args.collect::<Option<Vec<_>>>()?;
            types.with_args(base, args)
        }
        _ => return None,
    })
}

/// The type of a value that has one type in one branch and another type in another. The same rule
/// is for elements of an array.
pub fn join(classes: &Classes, types: &Types, a: Ty, b: Ty) -> Option<Ty> {
    let with_nil = [a, b]
        .iter()
        .any(|ty| matches!(ty, Ty::Nil | Ty::Optional(_)));
    let (a, b) = (types.without_nil(a), types.without_nil(b));
    let joined = match (a, b) {
        (Ty::Dynamic, _) | (_, Ty::Dynamic) => return Some(Ty::Dynamic),
        (Ty::Tuple(x), Ty::Tuple(y)) if a != b => {
            let (x, y) = (types.parts(x), types.parts(y));
            if x.len() != y.len() {
                return None;
            }
            let parts = x.iter().zip(&*y);
            let parts = parts.map(|(a, b)| join(classes, types, *a, *b));
            let parts = parts.collect::<Option<Vec<_>>>()?;
            types.tuple(parts)
        }
        _ => match unify(types, a, b) {
            Some(ty) => ty,
            None if accepts(classes, types, a, b) => a,
            None if accepts(classes, types, b, a) => b,
            None => return None,
        },
    };
    Some(if with_nil {
        types.optional(joined)
    } else {
        joined
    })
}

/// The type all of these values have, or two types that do not fit together: the numbers of the
/// values.
pub fn common(classes: &Classes, types: &Types, all: &[Ty]) -> Result<Ty, (usize, usize)> {
    let mut joined = Ty::Never;
    let mut wrong = None;
    for (i, ty) in all.iter().enumerate() {
        match join(classes, types, joined, *ty) {
            // The type of `nil` alone is `nil`, the next one gives `T?`.
            _ if i == 0 => joined = *ty,
            Some(ty) => joined = ty,
            None => {
                wrong = Some(i);
                break;
            }
        }
    }
    let Some(second) = wrong else {
        return Ok(joined);
    };
    // `[Dog.new, Cat.new, Animal.new]`: a type below can fit all of them.
    let with_nil = all.iter().any(|ty| matches!(ty, Ty::Nil | Ty::Optional(_)));
    let mut tried = HashSet::new();
    for ty in all {
        let ty = types.without_nil(*ty);
        if ty == Ty::Never || !tried.insert(ty) {
            continue;
        }
        let ty = if with_nil { types.optional(ty) } else { ty };
        if all.iter().all(|got| accepts(classes, types, ty, *got)) {
            return Ok(ty);
        }
    }
    let first = (0..second).find(|first| {
        let first = all[*first];
        first != Ty::Nil && join(classes, types, first, all[second]).is_none()
    });
    Err((first.unwrap_or(0), second))
}

/// The place for a value on the other side of `==`. A number or an object there can be of another
/// type, so only what changes the value is left, and collections for `[]`.
pub fn compared_place(types: &Types, ty: Ty) -> Ty {
    match types.without_nil(ty) {
        ty @ Ty::Enum(_) => ty,
        Ty::Array(id) => {
            let item = compared_place(types, types.item(id));
            types.array(item)
        }
        Ty::Set(id) => {
            let item = compared_place(types, types.item(id));
            types.set(item)
        }
        Ty::Hash(id) => {
            let (key, value) = types.pair(id);
            let (key, value) = (compared_place(types, key), compared_place(types, value));
            types.hash(key, value)
        }
        Ty::Tuple(id) => {
            let parts = types.parts(id);
            let parts = parts.iter().map(|part| compared_place(types, *part));
            let parts = parts.collect();
            types.tuple(parts)
        }
        _ => Ty::Unknown,
    }
}

/// Whether values of these types can be compared with `==`. `nil` can be compared with anything.
fn comparable(classes: &Classes, types: &Types, a: Ty, b: Ty) -> bool {
    let inside = |a, b| comparable(classes, types, a, b);
    let (a, b) = (types.without_nil(a), types.without_nil(b));
    match (a, b) {
        (Ty::Dynamic, _) | (_, Ty::Dynamic) => false,
        (Ty::Nil, _) | (_, Ty::Nil) => true,
        (a, b) if a.is_number() && b.is_number() => true,
        (Ty::Array(a), Ty::Array(b)) | (Ty::Set(a), Ty::Set(b)) => {
            a == b || inside(types.item(a), types.item(b))
        }
        (Ty::Hash(a), Ty::Hash(b)) => {
            let ((a, x), (b, y)) = (types.pair(a), types.pair(b));
            inside(a, b) && inside(x, y)
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            let (a, b) = (types.parts(a), types.parts(b));
            a.len() == b.len() && a.iter().zip(&*b).all(|(a, b)| inside(*a, *b))
        }
        (Ty::Struct(_), Ty::Struct(_)) if same(types, a, b) => true,
        (
            Ty::Class(a) | Ty::Struct(a) | Ty::Mixin(a),
            Ty::Class(b) | Ty::Struct(b) | Ty::Mixin(b),
        ) => related(classes, a, b) || have_common(classes, a, b),
        (Ty::Mixin(_), _) => accepts(classes, types, a, b),
        (_, Ty::Mixin(_)) => accepts(classes, types, b, a),
        (Ty::Error(_), Ty::Error(_)) => true,
        (a, b) => same(types, a, b),
    }
}

/// `enum Tree(T)` with a variant of type `Tree(Array(T))` has no end.
const MAX_SEEN: usize = 1000;

/// Why a value of this type cannot be a key of `Hash` or a value of `Set`. `is_copied` is set for a
/// shared table: a copy of an object is another object.
pub fn key_problem(
    classes: &Classes,
    enums: &Enums,
    types: &Types,
    key: Ty,
    is_copied: bool,
    params: &mut Vec<ParamId>,
) -> Option<String> {
    let mut seen = HashSet::from([key]);
    let mut queue = vec![(key, String::new())];
    while let Some((ty, place)) = queue.pop() {
        if seen.len() > MAX_SEEN {
            return None;
        }
        let mut inside = Vec::new();
        match ty {
            Ty::Array(_)
            | Ty::Hash(_)
            | Ty::Set(_)
            | Ty::Function(_)
            | Ty::Future(_)
            | Ty::Type(_)
            | Ty::Dynamic => {
                let ty = type_name(classes, enums, types, ty);
                return Some(format!(
                    "`{ty}` cannot be a key of `Hash` or a value of `Set`{place}"
                ));
            }
            Ty::Class(id)
                if is_copied
                    && let Some(class) = classes.get(id)
                    && !class.is_actor()
                    && class.method("==").is_none() =>
            {
                return Some(format!(
                    "an object of `{}` cannot be a key of a shared table{place}: the table has a \
                     copy, and it is not equal to the object. Write `def ==` and `def hash` in \
                     the class",
                    class.name
                ));
            }
            Ty::Param(id) => params.push(id),
            Ty::Optional(id) => inside.push((types.item(id), place)),
            Ty::Tuple(id) => {
                let parts = types.parts(id);
                inside.extend(parts.iter().map(|part| (*part, place.clone())));
            }
            // A struct with this mixin can have a field that cannot be a key.
            Ty::Mixin(mixin) => {
                let real = classes.iter().enumerate();
                let structs = real.filter(|(id, class)| {
                    class.is_struct() && class.has_objects() && inherits(classes, *id, mixin)
                });
                inside.extend(structs.map(|(id, _)| (Ty::Struct(id), place.clone())));
                if is_copied {
                    let real = classes.iter().enumerate();
                    let objects = real.filter(|(id, class)| {
                        class.kind == ClassKind::Class
                            && class.has_objects()
                            && inherits(classes, *id, mixin)
                    });
                    inside.extend(objects.map(|(id, _)| (Ty::Class(id), place.clone())));
                }
                let added = extended_types(classes, mixin);
                inside.extend(added.map(|ty| (ty, place.clone())));
            }
            Ty::Struct(id) | Ty::Error(Some(id)) => {
                let Some(class) = classes.get(id) else {
                    continue;
                };
                if class.is_struct() && class.method("hash").is_some() {
                    continue;
                }
                let title = class.title();
                inside.extend(class.fields.iter().map(|field| {
                    let place = format!(", it is in field `{}` of {title}", field.name);
                    (field.ty, place)
                }));
            }
            Ty::Enum(id) => {
                let about = &enums[id];
                for variant in &about.variants {
                    let place =
                        format!(", it is in variant `{}` of `{}`", variant.name, about.name);
                    inside.extend(variant.types.iter().map(|ty| (*ty, place.clone())));
                }
            }
            _ => {}
        }
        // The first of them is told about.
        let new = inside.into_iter().rev();
        queue.extend(new.filter(|(ty, _)| seen.insert(*ty)));
    }
    None
}

/// What a method can change in a value of this type, and where it lies: ", it is in field `items` of
/// struct `Cart`". `T` and a mixin can be anything, they are checked at run time.
pub fn old_problem(
    classes: &Classes,
    enums: &Enums,
    types: &Types,
    value: Ty,
) -> Option<(String, String)> {
    let mut seen = HashSet::from([value]);
    let mut queue = vec![(value, String::new())];
    while let Some((ty, place)) = queue.pop().filter(|_| seen.len() <= MAX_SEEN) {
        let mut inside = Vec::new();
        match ty {
            Ty::Array(_) | Ty::Hash(_) | Ty::Set(_) | Ty::Function(_) | Ty::Class(_) => {
                return Some((type_name(classes, enums, types, ty), place));
            }
            Ty::Optional(id) => inside.push((types.item(id), place)),
            Ty::Tuple(id) => {
                let parts = types.parts(id);
                inside.extend(parts.iter().map(|part| (*part, place.clone())));
            }
            Ty::Struct(id) | Ty::Error(Some(id)) => {
                let Some(class) = classes.get(id) else {
                    continue;
                };
                let title = class.title();
                let fields = class.fields.iter().filter(|field| field.lazy.is_none());
                inside.extend(fields.map(|field| {
                    let place = format!(", it is in field `{}` of {title}", field.name);
                    (field.ty, place)
                }));
            }
            Ty::Enum(id) => {
                let about = &enums[id];
                for variant in &about.variants {
                    let place =
                        format!(", it is in variant `{}` of `{}`", variant.name, about.name);
                    inside.extend(variant.types.iter().map(|ty| (*ty, place.clone())));
                }
            }
            _ => {}
        }
        let new = inside.into_iter().rev();
        queue.extend(new.filter(|(ty, _)| seen.insert(*ty)));
    }
    None
}

/// The parts of a value after `*`.
pub enum Parts {
    /// Any number of values of this type.
    Many(Ty),
    /// The parts of a tuple.
    Tuple(Vec<Ty>),
}

impl Parts {
    pub fn types(self) -> Vec<Ty> {
        match self {
            Self::Many(ty) => vec![ty],
            Self::Tuple(parts) => parts,
        }
    }
}

/// What `*` gives for a value of this type. `None` if it cannot be there.
pub fn parts_after_star(types: &Types, ty: Ty) -> Option<Parts> {
    Some(match ty {
        Ty::Array(id) | Ty::Set(id) => Parts::Many(types.item(id)),
        Ty::Range => Parts::Many(Ty::Int),
        Ty::Tuple(id) => Parts::Tuple(types.parts(id).to_vec()),
        Ty::Never | Ty::Unknown => Parts::Many(Ty::Unknown),
        _ => return None,
    })
}

impl Known<'_> {
    fn item(&self, id: usize) -> Ty {
        self.types.item(id)
    }

    fn array_of(&self, item: Ty) -> Ty {
        self.types.array(item)
    }

    fn common_type(&self, all: &[Ty]) -> Result<Ty, (usize, usize)> {
        common(self.classes, self.types, all)
    }

    pub fn comparable(&self, a: Ty, b: Ty) -> bool {
        comparable(self.classes, self.types, a, b)
    }

    /// An array of values whose types the builder checks itself.
    pub fn array(&self, items: &[VarId]) -> Ty {
        let all: Vec<Ty> = items.iter().map(|item| self.ty(*item)).collect();
        self.array_of(self.common_type(&all).unwrap_or(Ty::Unknown))
    }

    /// The new array for `*items`.
    pub fn after_star(&self, items: VarId) -> Outcome {
        self.not_nil(items, "`*`")?;
        let got = self.ty(items);
        let parts = parts_after_star(self.types, got);
        let Some(parts) = parts else {
            let got = self.name(got);
            let message =
                format!("expected an array, `Set`, a range or a tuple after `*`, found `{got}`");
            return Err(self.wrong_place(items, message));
        };
        let item = self.common_type(&parts.types()).unwrap_or(Ty::Unknown);
        Ok(self.array_of(item))
    }

    // `[ ]`

    /// `target[args]`, where `target` is not an object.
    pub fn read_index(&self, target: VarId, args: &[VarId]) -> Outcome {
        match self.ty(target) {
            Ty::Array(id) => {
                let index = self.one_index("an array", args)?;
                self.not_nil(index, "an index")?;
                match self.ty(index) {
                    Ty::Int => Ok(self.item(id)),
                    Ty::Range => Ok(Ty::Array(id)),
                    got if got.is_known() => {
                        let got = self.name(got);
                        let message =
                            format!("an index of an array must be `Int`, but this is `{got}`");
                        Err(self.wrong_place(index, message))
                    }
                    got => Ok(unknown(&[got])),
                }
            }
            Ty::Hash(id) => {
                let key = self.one_index("`Hash`", args)?;
                let (want, value) = self.types.pair(id);
                self.looks_for(want, key, "`[]`", self.ty(target))?;
                Ok(self.optional(value))
            }
            Ty::Text => self.character(args),
            other => self.no_index(other, "[]"),
        }
    }

    /// `target[args] = value`, where `target` is not an object.
    pub fn write_index(&self, target: VarId, args: &[VarId]) -> Outcome {
        let (value, args) = args.split_last().expect("there is a value to write");
        match self.ty(target) {
            Ty::Array(id) => {
                let index = self.one_index("an array", args)?;
                self.not_nil(index, "an index")?;
                let got = self.ty(index);
                if !Ty::Int.accepts(got) {
                    let got = self.name(got);
                    let message = if got == "Range" {
                        "`[]=` of an array takes one index, a part of it cannot be written".into()
                    } else {
                        format!("an index of an array must be `Int`, but this is `{got}`")
                    };
                    return Err(self.wrong_place(index, message));
                }
                self.fits(self.item(id), *value, Literal::Other, "")?;
            }
            Ty::Hash(id) => {
                let key = self.one_index("`Hash`", args)?;
                let (want, want_value) = self.types.pair(id);
                self.fits(want, key, Literal::Other, "the key does not fit: ")?;
                self.fits(want_value, *value, Literal::Other, "")?;
            }
            other => return self.no_index(other, "[]="),
        }
        Ok(Ty::Nil)
    }

    fn one_index(&self, what: &str, args: &[VarId]) -> Result<VarId, Problem> {
        match args {
            [index] => Ok(*index),
            _ => Err(format!("{what} takes one index, got: {}", args.len()).into()),
        }
    }

    /// Whether `wanted` can be compared with the elements or keys of `place`.
    fn looks_for(&self, item: Ty, wanted: VarId, what: &str, place: Ty) -> Result<(), Problem> {
        let got = self.ty(wanted);
        if self.comparable(item, got) {
            self.empty.borrow_mut().push((wanted, item));
            return Ok(());
        }
        let (item, got, place) = (self.name(item), self.name(got), self.name(place));
        let message = format!("{what} looks for `{item}` in `{place}`, found `{got}`");
        Err(self.wrong_place(wanted, message))
    }

    /// `op` is `[]` or `[]=`.
    fn no_index(&self, target: Ty, op: &str) -> Outcome {
        if !target.is_known() {
            return Ok(unknown(&[target]));
        }
        let advice = match target {
            Ty::Tuple(_) => UNPACK,
            _ => "",
        };
        let target = self.name(target);
        Err(format!("`{op}` does not work with `{target}`{advice}").into())
    }

    /// `items << value`. `None` if this is not a collection that can grow.
    pub fn push(&self, left: VarId, right: VarId) -> Option<Outcome> {
        let left_ty = self.ty(left);
        let (Ty::Array(id) | Ty::Set(id)) = left_ty else {
            return None;
        };
        if self.ty(right) == Ty::Never {
            return Some(Ok(Ty::Never));
        }
        let fits = self.fits(self.item(id), right, Literal::Other, "");
        Some(fits.map(|()| left_ty))
    }

    // `for` and unpacking

    /// The size for `for`. `pair` is two places without parentheses.
    pub fn walk(&self, items: VarId, pair: Option<&str>) -> Outcome {
        self.not_nil(items, "`for`")?;
        let message = match (self.ty(items), pair) {
            (Ty::Never, _) => return Ok(Ty::Never),
            (Ty::Unknown, _)
            | (Ty::Array(_) | Ty::Set(_) | Ty::Range, None)
            | (Ty::Hash(_), Some(_)) => return Ok(Ty::Int),
            (Ty::Range, Some(_)) => {
                "a range gives one number at a time, the second name in `for` is extra".into()
            }
            (Ty::Hash(_), None) => {
                "`Hash` gives a key and a value together, write `for key, value in`".into()
            }
            (Ty::Set(_), Some(pair)) => format!(
                "`Set` gives one value at a time, unpack a tuple in parentheses: `for ({pair}) in`"
            ),
            (Ty::Array(_), Some(pair)) => format!(
                "an array gives one element at a time, unpack a tuple in parentheses: \
                 `for ({pair}) in`"
            ),
            (got, _) => format!("`for` cannot go over `{}`", self.name(got)),
        };
        Err(self.wrong_place(items, message))
    }

    /// The value for a place in `for`.
    pub fn walked(&self, items: VarId, part: ItemPart) -> Ty {
        match (self.ty(items), part) {
            (Ty::Array(id) | Ty::Set(id), ItemPart::Key) => self.item(id),
            (Ty::Range, ItemPart::Key) => Ty::Int,
            (Ty::Hash(id), part) => {
                let (key, value) = self.types.pair(id);
                match part {
                    ItemPart::Key => key,
                    ItemPart::Value => value,
                }
            }
            (Ty::Never, _) => Ty::Never,
            _ => told(),
        }
    }

    /// `a, b = value`. `places` are the places as written, if this is an assignment.
    pub fn check_tuple(&self, value: VarId, count: usize, places: Option<&str>) -> Outcome {
        self.not_nil(value, "taking parts")?;
        let got = self.ty(value);
        let problem = match got {
            Ty::Tuple(id) => match self.types.parts(id).len() {
                given if given == count => return Ok(Ty::Nil),
                given => format!("got: {given}"),
            },
            got if !got.is_known() => return Ok(Ty::Nil),
            got => format!("found `{}`", self.name(got)),
        };
        let advice = match (got, places) {
            (Ty::Array(_), Some(places)) => {
                format!(". Unpack an array with `*`: `{places}, *_ = ...`")
            }
            _ => String::new(),
        };
        let message = format!("expected a tuple with parts: {count}, {problem}{advice}");
        Err(self.wrong_place(value, message))
    }

    /// `a, *rest = value`, where `count` places have no `*`.
    pub fn check_parts(&self, value: VarId, count: usize) -> Outcome {
        self.not_nil(value, "taking parts")?;
        let message = match self.ty(value) {
            Ty::Tuple(id) => match self.types.parts(id).len() {
                given if given >= count => return Ok(Ty::Nil),
                given => format!(
                    "the left side of `=` needs at least this many values: {count}, the tuple \
                     has: {given}"
                ),
            },
            got if !got.is_known() || matches!(got, Ty::Array(_)) => return Ok(Ty::Nil),
            got => format!(
                "expected an array or a tuple to unpack with `*` on the left of `=`, found `{}`",
                self.name(got)
            ),
        };
        Err(self.wrong_place(value, message))
    }

    pub fn part(&self, value: VarId, index: usize, from_end: bool) -> Ty {
        match self.ty(value) {
            Ty::Array(id) => self.item(id),
            Ty::Tuple(id) => {
                let parts = self.types.parts(id);
                let index = if from_end {
                    parts.len().checked_sub(index + 1)
                } else {
                    Some(index)
                };
                // The wrong number of parts has already been reported.
                let part = index.and_then(|index| parts.get(index));
                part.copied().unwrap_or_else(told)
            }
            Ty::Never => Ty::Never,
            _ => told(),
        }
    }

    /// `*rest` on the left.
    pub fn rest(&self, value: VarId, before: usize, after: usize) -> Outcome {
        let parts = match self.ty(value) {
            ty @ (Ty::Array(_) | Ty::Never) => return Ok(ty),
            Ty::Tuple(id) => self.types.parts(id),
            _ => return Ok(told()),
        };
        let end = parts.len().saturating_sub(after);
        let parts = parts.get(before..end).unwrap_or_default();
        match self.common_type(parts) {
            // `a, *rest = (1, 2)` can take nothing, and then nobody knows the elements.
            Ok(Ty::Never) => Ok(Ty::EMPTY),
            Ok(item) => Ok(self.array_of(item)),
            Err((first, second)) => {
                let (first, second) = (self.name(parts[first]), self.name(parts[second]));
                Err(format!(
                    "elements of an array must have the same type, but here `*` takes `{first}` \
                     and `{second}`"
                )
                .into())
            }
        }
    }

    // Calls with `*`

    pub fn spread(&self, spread: &Spread) -> Outcome {
        match &spread.call {
            SpreadCall::Function {
                func, params, name, ..
            } => {
                self.spread_fits(params, &format!("`{name}`"), spread, "")?;
                Ok((self.call)(*func))
            }
            SpreadCall::Method { receiver, name } => {
                let call = Dotted {
                    name,
                    args: &spread.args,
                    written: &spread.written,
                    block: spread.block.is_some(),
                    spread: Some(spread),
                };
                self.dotted(*receiver, &call)
            }
            SpreadCall::Block { level } => {
                self.call_block(*level, &spread.args, &spread.written, Some(spread))
            }
            // For `puts`, and it takes anything.
            SpreadCall::Array => Ok(self.array_of(self.one_type(spread).unwrap_or(Ty::Dynamic))),
        }
    }

    /// The type of all arguments of the call, if it is the same.
    fn one_type(&self, spread: &Spread) -> Option<Ty> {
        let mut found = Ty::Never;
        for (i, arg) in spread.args.iter().enumerate() {
            let types = match spread.splats.contains(&i) {
                true => super::parts_after_star(self.types, (self.star)(*arg))?.types(),
                false => vec![self.ty(*arg)],
            };
            for ty in types.into_iter().filter(|ty| *ty != Ty::Never) {
                if ![Ty::Never, ty].contains(&found) {
                    return None;
                }
                found = ty;
            }
        }
        Some(found)
    }

    /// Whether the arguments with `*` fit the parameters. `title` is how to call the function or the
    /// method, `name` is the name of the method.
    pub fn spread_fits(
        &self,
        params: &[MethodParam],
        title: &str,
        spread: &Spread,
        name: &str,
    ) -> Result<(), Problem> {
        let what = |param: &MethodParam| {
            if name.is_empty() {
                String::new()
            } else {
                format!("argument `{}` of `{name}`: ", param.name)
            }
        };
        let mut args = Vec::new();
        // The number of the first argument whose place is not known.
        let mut unknown = None;
        for (i, arg) in spread.args.iter().enumerate() {
            let one = Passed {
                var: *arg,
                ty: self.ty(*arg),
                literal: spread.written.literal(i),
                in_star: false,
            };
            if !spread.splats.contains(&i) {
                args.push(one);
                continue;
            }
            let ty = (self.star)(*arg);
            let parts = parts_after_star(self.types, ty);
            let star = |ty| Passed {
                ty,
                in_star: true,
                ..one
            };
            match parts {
                Some(Parts::Tuple(parts)) => args.extend(parts.into_iter().map(star)),
                Some(Parts::Many(ty)) => {
                    unknown.get_or_insert(args.len());
                    args.push(star(ty));
                }
                None => return Ok(()),
            }
        }
        let labels = &spread.written.labels;
        let written = Written {
            labels: labels.clone(),
            ..Written::default()
        };
        let Some(unknown) = unknown else {
            let places = arrange(params, title, args.len(), &written);
            let places = places.map_err(|Misfit { arg, message }| Problem {
                place: arg.map(|arg| args[arg].var),
                span: None,
                message,
            })?;
            for (param, arg) in params.iter().zip(places) {
                if let Some(arg) = arg {
                    self.passed_fits(param, &args[arg], &what(param))?;
                }
            }
            if let Some(rest) = params.iter().position(|param| param.rest) {
                let unnamed = args.len() - labels.len();
                for arg in args[..unnamed].iter().skip(rest) {
                    self.passed_fits(&params[rest], arg, &what(&params[rest]))?;
                }
            }
            return Ok(());
        };
        // How many values there will be is seen only when the program runs, so the type must fit
        // every parameter the value can get to.
        let unnamed = args.len() - labels.len();
        let rest = params.iter().position(|param| param.rest);
        let last = rest.map_or(params.len(), |rest| rest + 1);
        let is_free = |param: &&MethodParam| !labels.contains(&param.name);
        let exact = rest.is_none() && params.iter().all(|param| param.default.is_none());
        let only = (args[..unnamed].iter()).position(|arg| arg.in_star) == Some(unknown)
            && spread.splats.len() == 1;
        for (i, arg) in args[..unnamed].iter().enumerate() {
            let after = unnamed - 1 - i;
            let free: Vec<&MethodParam> = params[..last].iter().filter(is_free).collect();
            let range = if i < unknown {
                let place = rest.map_or(i, |rest| rest.min(i));
                place..place + 1
            } else if exact && only {
                // Nothing can be left out, so the arguments after `*items` go to the end.
                let end = free.len().saturating_sub(after);
                if i == unknown {
                    unknown..end
                } else {
                    end.saturating_sub(1)..end
                }
            } else {
                unknown.min(free.len())..free.len()
            };
            for param in free.get(range).unwrap_or_default() {
                self.passed_fits(param, arg, &what(param))?;
            }
        }
        for (label, arg) in labels.iter().zip(&args[unnamed..]) {
            if let Some(param) = params.iter().find(|param| param.name == *label) {
                self.passed_fits(param, arg, &what(param))?;
            }
        }
        Ok(())
    }

    fn passed_fits(&self, param: &MethodParam, arg: &Passed, what: &str) -> Result<(), Problem> {
        if !arg.in_star {
            return self.fits(param.ty, arg.var, arg.literal, what);
        }
        if self.accepts(param.ty, arg.ty) {
            return Ok(());
        }
        Err(self.unfit(param.ty, arg.ty, arg.var, what))
    }

    // Methods

    /// The advice after "has no method".
    pub fn method_advice(&self, receiver: Ty, name: &str) -> String {
        if let Ty::Tuple(_) = receiver {
            return UNPACK.into();
        }
        let known = builtin_methods(receiver).into_iter();
        let known = known.chain(block_methods(receiver));
        if let Some(plain) = name.strip_suffix('!')
            && known.clone().any(|known| known == plain)
        {
            return bang_hint(name);
        }
        match similar(name, known) {
            Some(name) => format!(", maybe you meant `{name}`"),
            None => String::new(),
        }
    }

    /// Whether the value has a method with this name, and whether it needs a block.
    pub fn builtin_names(&self, receiver: Ty, name: &str) -> Option<bool> {
        if block_methods(receiver).contains(&name) {
            return Some(true);
        }
        let plain = builtin_methods(receiver).contains(&name);
        let is_common = matches!(name, "to_s" | "hash") || super::is_to_json(receiver, name);
        (plain || is_common).then_some(false)
    }

    /// A built-in method of a number, a range or a collection. The name is already checked.
    pub fn row_method(&self, receiver: Ty, name: &str, args: &[VarId]) -> Outcome {
        let row = row(receiver, name, args.len());
        let (_, takes, gives) = row.expect("the name is already checked");
        let (item, value) = self.item_and_value(receiver);
        match (takes, args) {
            (Takes::Nothing | Takes::MaybeText | Takes::Block(_) | Takes::Indexed, []) => {}
            (Takes::MaybeText, [text]) => {
                self.not_nil(*text, &format!("`{name}`"))?;
                let got = self.ty(*text);
                if !Ty::Text.accepts(got) {
                    let got = self.name(got);
                    let message = format!("method `{name}` expected `String`, got `{got}`");
                    return Err(self.wrong_place(*text, message));
                }
            }
            (Takes::Item, [wanted]) if receiver == Ty::Range => {
                let got = self.ty(*wanted);
                let number = self.without_nil(got);
                if number.is_known() && !number.is_number() {
                    let got = self.name(got);
                    let message =
                        format!("`include?` looks for a number in `Range`, found `{got}`");
                    return Err(self.wrong_place(*wanted, message));
                }
            }
            (Takes::Item, [wanted]) => {
                self.looks_for(item, *wanted, &format!("`{name}`"), receiver)?;
            }
            (Takes::Count | Takes::Parts | Takes::Limit, [count]) => {
                self.not_nil(*count, &format!("`{name}`"))?;
                let got = self.ty(*count);
                if !Ty::Int.accepts(got) {
                    let got = self.name(got);
                    let message = format!("method `{name}` expected `Int`, got `{got}`");
                    return Err(self.wrong_place(*count, message));
                }
            }
            // `[]` there gets the type of the result.
            (Takes::Fold, [start]) => self.empty.borrow_mut().push((*start, self.block)),
            (Takes::Fold, []) => return Err(NO_START.to_string().into()),
            (Takes::Nothing | Takes::Block(_) | Takes::Indexed, _) => {
                return Err(wrong_count(name, 0, 0).into());
            }
            (Takes::Count | Takes::Parts | Takes::Fold | Takes::Limit, _) => {
                return Err(wrong_count(name, 1, 1).into());
            }
            (Takes::MaybeText, _) => return Err(wrong_count(name, 0, 1).into()),
            (Takes::Item, _) => return Err(wrong_count(name, 1, 1).into()),
        }
        self.check_items(receiver, name, item)?;
        self.row_result(receiver, (item, value), name, *gives)
    }

    /// How many arguments such a method needs, their types and the result.
    pub fn row_takes(
        &self,
        receiver: Ty,
        name: &str,
        args: usize,
    ) -> Result<(usize, Vec<Ty>, Ty), Problem> {
        let row = row(receiver, name, args);
        let (_, takes, gives) = row.expect("the name is already checked");
        let pair = self.item_and_value(receiver);
        self.check_items(receiver, name, pair.0)?;
        let result = self.row_result(receiver, pair, name, *gives)?;
        Ok(match takes {
            Takes::Nothing | Takes::Block(_) | Takes::Indexed => (0, Vec::new(), result),
            Takes::MaybeText => (0, vec![Ty::Text], result),
            Takes::Item => (1, vec![pair.0], result),
            Takes::Count | Takes::Parts | Takes::Limit => (1, vec![Ty::Int], result),
            Takes::Fold => (1, vec![Ty::Unknown], result),
        })
    }

    fn item_and_value(&self, receiver: Ty) -> (Ty, Ty) {
        item_and_value(self.classes, self.types, receiver)
    }

    fn row_result(
        &self,
        receiver: Ty,
        (item, value): (Ty, Ty),
        name: &str,
        gives: Gives,
    ) -> Outcome {
        Ok(match gives {
            Gives::Type(ty) => ty,
            Gives::Same => receiver,
            Gives::Item => item,
            Gives::MaybeItem => self.optional(item),
            Gives::MaybeValue => self.optional(value),
            Gives::Keys => self.array_of(item),
            Gives::Values => self.array_of(value),
            Gives::Ints => self.array_of(Ty::Int),
            Gives::Mapped => self.array_of(self.block),
            Gives::Items => self.array_of(item),
            Gives::Folded => self.block,
            Gives::Groups => self.types.hash(self.block, self.array_of(item)),
            Gives::Two => {
                let part = self.array_of(item);
                self.types.tuple(vec![part, part])
            }
            Gives::Flat => match self.block {
                Ty::Never => Ty::EMPTY,
                ty @ (Ty::Array(_) | Ty::Unknown) => ty,
                ty => {
                    let ty = self.name(ty);
                    let message = format!(
                        "the block for `{name}` must give an array, but this one gives `{ty}`"
                    );
                    return Err(message.into());
                }
            },
        })
    }

    /// Whether two values of this type can be compared with their own `<=>`.
    fn has_order(&self, ty: Ty) -> bool {
        let class = ty.class().and_then(|id| self.classes.get(id));
        let method = class.and_then(|class| class.method("<=>"));
        method.is_some_and(|method| self.accepts(method.takes(), ty))
    }

    /// `sum` and `sort` do not work with every type.
    fn check_items(&self, receiver: Ty, name: &str, item: Ty) -> Result<(), Problem> {
        if !is_enumerable(receiver) {
            return Ok(());
        }
        let has_order = |ty: Ty| ty.is_number() || ty == Ty::Text || self.has_order(ty);
        let order = "works with numbers, strings and types that have `<=>`";
        let (ty, fits, what, who) = match name {
            "sum" => (
                item,
                item.is_number(),
                "adds numbers",
                "the elements here are",
            ),
            "sort" | "sort_in_place" | "max" | "min" | "max!" | "min!" => {
                (item, has_order(item), order, "the elements here are")
            }
            "sort_by" | "max_by" | "min_by" => {
                (self.block, has_order(self.block), order, "the block gives")
            }
            _ => return Ok(()),
        };
        if fits || !ty.is_known() || ty == Ty::Never {
            return Ok(());
        }
        let any = self.any_type(&[ty]);
        let ty = self.name(ty);
        Err(format!("`{name}` {what}, but {who} `{ty}`{any}").into())
    }

    /// A call with a block.
    pub(super) fn with_block(&self, receiver: Ty, call: &Dotted) -> Outcome {
        let name = call.name;
        if !receiver.is_known() {
            return Ok(unknown(&[receiver]));
        }
        match self.builtin_names(receiver, name) {
            None => self.unknown_name(receiver, name),
            // The number after `*` cannot have a name.
            Some(true) if name == PARALLEL_MAP => match (&call.written.labels[..], call.spread) {
                ([label], None) if call.args.len() == 1 && **label == *LIMIT => {
                    self.row_method(receiver, name, call.args)
                }
                _ => Err(NEEDS_LIMIT.to_string().into()),
            },
            Some(true) if !call.written.labels.is_empty() => {
                Err(format!("`{name}` cannot have named arguments").into())
            }
            // How many arguments there will be is seen only when the program runs.
            Some(true) if let Some(spread) = call.spread => {
                let (min, types, result) = self.row_takes(receiver, name, call.args.len())?;
                self.spread_row(name, min, &types, spread)?;
                Ok(result)
            }
            Some(true) => self.row_method(receiver, name, call.args),
            Some(false) => Err(no_block(name).into()),
        }
    }

    /// `==` of two collections, or `None` if none of them is a collection.
    pub fn equal_collections(&self, op: BinaryOp, left: VarId, right: VarId) -> Option<Outcome> {
        let types = [self.ty(left), self.ty(right)].map(|ty| self.without_nil(ty));
        if !types.iter().any(|ty| ty.is_collection()) {
            return None;
        }
        let [left_ty, right_ty] = types;
        if !self.comparable(left_ty, right_ty) {
            return Some(Err(self.wrong_pair(op, left_ty, right_ty).into()));
        }
        let mut empty = self.empty.borrow_mut();
        empty.extend([(left, right_ty), (right, left_ty)]);
        Some(Ok(Ty::Bool))
    }
}

/// An argument of a call with `*`.
#[derive(Clone, Copy)]
struct Passed {
    /// The value or what `*` gave.
    var: VarId,
    ty: Ty,
    literal: Literal,
    /// Whether this is an element after `*`.
    in_star: bool,
}
