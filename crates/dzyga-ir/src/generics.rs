//! Types with parameters: `Stack(T)` is described once, and `Stack(Int)` is made from it when
//! somebody asks for it. `class Node(T)` with a field `Array(Node(Array(T)))` never ends, so only
//! one step is made at a time.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Deref, Index};
use std::rc::Rc;

use crate::{Class, ClassId, Enum, ParamId, Ty, Types, Variant};

/// Numbers of classes and enums with types in parentheses start here, the rest is the number in
/// `Types`. A program cannot have so many classes of its own.
const MADE: usize = 1 << 40;

/// The number in `Types`, if the class or the `enum` was made from another one.
pub(crate) fn made_number(id: usize) -> Option<usize> {
    id.checked_sub(MADE)
}

pub(crate) fn made_id(number: usize) -> usize {
    MADE + number
}

/// Values that are computed once and never move: the next list is twice as long.
#[derive(Debug)]
struct Made<T> {
    lists: [OnceCell<Box<[OnceCell<T>]>>; 40],
}

impl<T> Default for Made<T> {
    fn default() -> Self {
        Self {
            lists: [const { OnceCell::new() }; 40],
        }
    }
}

impl<T> Made<T> {
    fn get(&self, number: usize, make: impl FnOnce() -> T) -> &T {
        let list = (number + 1).ilog2();
        let first = (1_usize << list) - 1;
        let cells = self.lists[list as usize]
            .get_or_init(|| (0..=first).map(|_| OnceCell::new()).collect());
        cells[number - first].get_or_init(make)
    }
}

/// Classes or enums of the program by number, also those with types in parentheses.
#[derive(Debug)]
pub struct Table<T> {
    own: Vec<T>,
    made: Made<T>,
    /// Numbers of the made ones that a compiled program uses, see `copies`.
    used: Vec<usize>,
    types: Rc<Types>,
}

pub type Classes = Table<Class>;
pub type Enums = Table<Enum>;

/// What can have parameters.
pub trait Generic: Sized {
    /// The same with types instead of the parameters.
    fn with(&self, types: &Types, args: &[Ty]) -> Self;
}

impl<T> Table<T> {
    pub fn new(own: Vec<T>, types: Rc<Types>) -> Self {
        Self {
            own,
            made: Made::default(),
            used: Vec::new(),
            types,
        }
    }

    pub fn types(&self) -> &Types {
        &self.types
    }

    /// The list in the program itself. Everything made from it will be made again.
    pub(crate) fn own_mut(&mut self) -> &mut Vec<T> {
        self.made = Made::default();
        &mut self.own
    }

    /// The same list, but types are looked up in another table.
    pub(crate) fn set_types(&mut self, types: Rc<Types>) {
        self.made = Made::default();
        self.types = types;
    }
}

impl<T: Generic> Table<T> {
    pub fn get(&self, id: usize) -> Option<&T> {
        let Some(number) = made_number(id) else {
            return self.own.get(id);
        };
        let (base, args) = self.types.made_from(number);
        let base = self.own.get(base)?;
        Some(self.made.get(number, || base.with(&self.types, &args)))
    }
}

impl<T: Generic> Table<T> {
    /// Everything that a compiled program uses, with its number.
    pub fn numbered(&self) -> impl Iterator<Item = (usize, &T)> {
        let used = self.used.iter().map(|id| (*id, &self[*id]));
        self.own.iter().enumerate().chain(used)
    }

    /// Puts changed classes here. Nobody has asked this table for made ones yet.
    pub(crate) fn put_copies(&mut self, changed: BTreeMap<usize, T>, used: BTreeSet<usize>) {
        for (id, class) in changed {
            match made_number(id) {
                Some(number) => {
                    self.made.get(number, || class);
                }
                None => self.own[id] = class,
            }
        }
        self.used = used
            .into_iter()
            .filter(|id| made_number(*id).is_some())
            .collect();
    }
}

impl<T: Generic> Index<usize> for Table<T> {
    type Output = T;

    fn index(&self, id: usize) -> &T {
        self.get(id).expect("the number is from this program")
    }
}

impl<T> Default for Table<T> {
    fn default() -> Self {
        Self::new(Vec::new(), Rc::default())
    }
}

impl<T: Clone> Clone for Table<T> {
    fn clone(&self) -> Self {
        Self::new(self.own.clone(), self.types.clone())
    }
}

impl<T: PartialEq> PartialEq for Table<T> {
    fn eq(&self, other: &Self) -> bool {
        self.own == other.own
    }
}

/// Only what is written in the program itself.
impl<T> Deref for Table<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.own
    }
}

impl<'a, T> IntoIterator for &'a Table<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.own.iter()
    }
}

impl Generic for Class {
    fn with(&self, types: &Types, args: &[Ty]) -> Self {
        let ty = |ty: Ty| types.replace(ty, &self.params, args);
        let mut made = self.clone();
        made.kin = self.kin.map(|kin| match ty(Ty::Class(kin)) {
            Ty::Class(id) => id,
            // The type is too big.
            _ => types.base(kin),
        });
        made.items = self.items.map(ty);
        for field in &mut made.fields {
            field.ty = ty(field.ty);
            field.wanted = types.wanted(field.ty);
        }
        for method in &mut made.methods {
            method.result = ty(method.result);
            for param in &mut method.params {
                param.ty = ty(param.ty);
                param.wanted = types.wanted(param.ty);
            }
        }
        made
    }
}

impl Generic for Enum {
    fn with(&self, types: &Types, args: &[Ty]) -> Self {
        let variants = self.variants.iter().map(|variant| Variant {
            types: variant
                .types
                .iter()
                .map(|ty| types.replace(*ty, &self.params, args))
                .collect(),
            ..variant.clone()
        });
        Self {
            name: self.name.clone(),
            params: self.params.clone(),
            variants: variants.collect(),
            is_dynamic: self.is_dynamic,
        }
    }
}

/// The class, its parent with its types, the parent of its parent and so on.
fn line(classes: &Classes, class: ClassId) -> impl Iterator<Item = ClassId> {
    std::iter::successors(Some(class), |id| classes.get(*id)?.kin)
}

/// The ancestor with this number among the ancestors of the class, together with its types.
pub(crate) fn as_ancestor(classes: &Classes, class: ClassId, ancestor: ClassId) -> Option<ClassId> {
    let types = classes.types();
    let ancestor = types.base(ancestor);
    line(classes, class).find(|id| types.base(*id) == ancestor)
}

impl Classes {
    /// The ancestor with this number among the ancestors of the class and the class itself,
    /// together with its types.
    pub fn as_ancestor(&self, class: ClassId, ancestor: ClassId) -> Option<ClassId> {
        as_ancestor(self, class, ancestor)
    }
}

/// `T` and `U` in `class Pair(T, U)` or `forall T, U`.
pub type Params = Rc<[ParamId]>;
