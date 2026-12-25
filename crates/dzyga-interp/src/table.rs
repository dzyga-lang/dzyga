//! The table behind `Hash` and `Set`. Remembers the order of adding. It does not compare keys
//! and does not compute `hash` itself: that can be program code, `keys` drives it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use dzyga_ir::Ty;

use crate::value::{Value, release};

/// What collection this is. `Set` always has `nil` instead of values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hash,
    Set,
    /// `shared Name : Table(K, V)`: a `Hash` among the constants, code never gets the table itself.
    Table,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hash => "Hash",
            Self::Set => "Set",
            Self::Table => "Table",
        }
    }
}

#[derive(Debug)]
pub struct Table {
    pub kind: Kind,
    /// See `tags`: `Never` is no mark.
    pub ty: Cell<Ty>,
    data: RefCell<Data>,
    /// How many times the collection is being iterated now. While it is not 0, the size cannot be
    /// changed.
    walks: Cell<usize>,
    /// How many key lookups are going on in it now. The size cannot be changed either.
    searches: Cell<usize>,
}

/// The number of an entry, it does not change while the entry exists.
pub type EntryId = u64;

#[derive(Debug)]
struct Entry {
    id: EntryId,
    /// What the `hash` of the key was when it was written.
    hash: i64,
    key: Value,
    value: Value,
    /// The place of the next entry with the same `hash`.
    next: Option<usize>,
}

#[derive(Debug, Default)]
struct Data {
    /// In the order of adding. A removed entry leaves `None` in its place.
    entries: Vec<Option<Entry>>,
    /// The place of the first entry with this `hash`.
    first: HashMap<i64, usize>,
    size: usize,
    next_id: EntryId,
    /// There are no entries before this place. So removing from the start needs no compaction.
    start: usize,
    /// There are no keys except `nil` before this place. It moves on reads too: `sample` is called
    /// when somebody is already reading the table, for example in `h == h`.
    typed: Cell<usize>,
}

impl Data {
    fn live(&self) -> impl Iterator<Item = &Entry> {
        self.entries[self.start..].iter().flatten()
    }

    /// The places of the entries with this `hash` in the order of adding.
    fn chain(&self, hash: i64) -> impl Iterator<Item = (usize, &Entry)> {
        let entry = |place: usize| {
            let entry = self.entries[place].as_ref();
            (place, entry.expect("a chain has only live entries"))
        };
        let first = self.first.get(&hash).map(|place| entry(*place));
        std::iter::successors(first, move |(_, last)| last.next.map(entry))
    }

    fn place(&self, hash: i64, id: EntryId) -> usize {
        let found = self.chain(hash).find(|(_, entry)| entry.id == id);
        found.expect("there is an entry with this number").0
    }

    fn at(&mut self, place: usize) -> &mut Entry {
        let entry = self.entries[place].as_mut();
        entry.expect("there is a live entry at this place")
    }

    /// Puts the entry at this place at the end of the chain.
    fn link(&mut self, hash: i64, place: usize) {
        let last = self.chain(hash).last().map(|(place, _)| place);
        match last {
            Some(last) => self.at(last).next = Some(place),
            None => {
                self.first.insert(hash, place);
            }
        }
    }

    /// Removes empty places, the order stays.
    fn squeeze(&mut self) {
        let old = std::mem::take(&mut self.entries);
        self.first.clear();
        self.start = 0;
        self.typed.set(0);
        // The last places of the chains, so as not to walk them again for every entry.
        let mut ends: HashMap<i64, usize> = HashMap::with_capacity(self.size);
        self.entries.reserve(self.size);
        for mut entry in old.into_iter().flatten() {
            let place = self.entries.len();
            entry.next = None;
            match ends.insert(entry.hash, place) {
                Some(last) => self.at(last).next = Some(place),
                None => {
                    self.first.insert(entry.hash, place);
                }
            }
            self.entries.push(Some(entry));
        }
    }
}

impl Table {
    pub fn new(kind: Kind) -> Rc<Self> {
        Rc::new(Self {
            kind,
            ty: Cell::new(Ty::Never),
            data: RefCell::default(),
            walks: Cell::new(0),
            searches: Cell::new(0),
        })
    }

    /// A new table of this type with other values. The keys stay the same.
    pub fn converted<E>(
        &self,
        ty: Ty,
        mut change: impl FnMut(&Value, &Value) -> Result<Value, E>,
    ) -> Result<Rc<Self>, E> {
        let new = Self::new(self.kind);
        new.ty.set(ty);
        for entry in self.data.borrow().live() {
            let value = change(&entry.key, &entry.value)?;
            new.add(entry.hash, entry.key.clone(), value);
        }
        Ok(new)
    }

    pub fn value(self: Rc<Self>) -> Value {
        match self.kind {
            Kind::Hash | Kind::Table => Value::Hash(self),
            Kind::Set => Value::Set(self),
        }
    }

    pub fn size(&self) -> usize {
        self.data.borrow().size
    }

    /// Why the size cannot be changed now.
    pub fn busy(&self) -> Option<&'static str> {
        if self.walks.get() > 0 {
            Some("it is being iterated")
        } else if self.searches.get() > 0 {
            Some("a key is being looked up in it")
        } else {
            None
        }
    }

    /// Calls `action` for the key and value of each entry in order, until there is an error.
    pub fn each<E>(
        &self,
        mut action: impl FnMut(&Value, &Value) -> Result<(), E>,
    ) -> Result<(), E> {
        let data = self.data.borrow();
        data.live()
            .try_for_each(|entry| action(&entry.key, &entry.value))
    }

    /// The `hash`, the key and the value of each entry in order.
    pub fn entries(&self) -> Vec<(i64, Value, Value)> {
        let data = self.data.borrow();
        let entries = data.live();
        entries
            .map(|entry| (entry.hash, entry.key.clone(), entry.value.clone()))
            .collect()
    }

    /// The first key that is not `nil`: the types of the others are checked against it.
    pub fn sample(&self) -> Option<Value> {
        let data = self.data.borrow();
        let from = data.typed.get().max(data.start);
        let has_type = |entry: &Entry| !matches!(entry.key, Value::Nil);
        let rest = &data.entries[from..];
        let found = rest
            .iter()
            .position(|entry| entry.as_ref().is_some_and(has_type));
        data.typed.set(from + found.unwrap_or(rest.len()));
        let entry = data.entries[from + found?].as_ref()?;
        Some(entry.key.clone())
    }

    /// The keys with this `hash` in the order of adding.
    pub fn candidates(&self, hash: i64) -> Vec<(EntryId, Value)> {
        let data = self.data.borrow();
        let chain = data.chain(hash);
        chain
            .map(|(_, entry)| (entry.id, entry.key.clone()))
            .collect()
    }

    /// The value itself, without copying a struct.
    pub fn get(&self, hash: i64, id: EntryId) -> Value {
        let data = self.data.borrow();
        let entry = data.entries[data.place(hash, id)].as_ref();
        entry.expect("the place was just found").value.clone()
    }

    /// Changes the value and gives back the old one.
    pub fn replace(&self, hash: i64, id: EntryId, value: Value) -> Value {
        let mut data = self.data.borrow_mut();
        let place = data.place(hash, id);
        let place = &mut data.at(place).value;
        let value = place.replaced(value);
        std::mem::replace(place, value)
    }

    /// Adds a key at the end. It is already checked that there is no such key yet.
    pub fn add(&self, hash: i64, key: Value, value: Value) {
        let mut data = self.data.borrow_mut();
        let (id, place) = (data.next_id, data.entries.len());
        data.link(hash, place);
        data.entries.push(Some(Entry {
            id,
            hash,
            key,
            value,
            next: None,
        }));
        data.next_id += 1;
        data.size += 1;
    }

    /// Removes the entry and gives back its key and value.
    pub fn remove(&self, hash: i64, id: EntryId) -> (Value, Value) {
        let data = &mut *self.data.borrow_mut();
        let place = data.place(hash, id);
        let before = data.chain(hash).take_while(|(at, _)| *at != place).last();
        let before = before.map(|(at, _)| at);
        let entry = data.entries[place]
            .take()
            .expect("the place was just found");
        match (before, entry.next) {
            (Some(before), next) => data.at(before).next = next,
            (None, Some(next)) => {
                data.first.insert(hash, next);
            }
            (None, None) => {
                data.first.remove(&hash);
            }
        }
        data.size -= 1;
        while let Some(None) = data.entries.last() {
            data.entries.pop();
        }
        while let Some(None) = data.entries.get(data.start) {
            data.start += 1;
        }
        // There can be fewer places now than there were empty ones at the start.
        data.start = data.start.min(data.entries.len());
        data.typed.set(data.typed.get().min(data.entries.len()));
        if data.size * 2 < data.entries.len() {
            data.squeeze();
        }
        (entry.key, entry.value)
    }

    /// The key and value by number. Only during iteration: it removes empty places.
    pub fn entry(&self, index: usize) -> (Value, Value) {
        let data = self.data.borrow();
        let entry = data.entries[data.start + index].as_ref();
        let entry = entry.expect("there are no empty places during iteration");
        (entry.key.clone(), entry.value.clone())
    }

    pub fn start_walk(&self) {
        let mut data = self.data.borrow_mut();
        if data.entries.len() - data.start > data.size {
            data.squeeze();
        }
        self.walks.set(self.walks.get() + 1);
    }

    pub fn end_walk(&self) {
        self.walks.set(self.walks.get() - 1);
    }

    /// Takes everything stored here to free it in a loop.
    pub fn take(&mut self) -> impl Iterator<Item = Value> {
        let entries = std::mem::take(&mut self.data.get_mut().entries);
        let entries = entries.into_iter().flatten();
        entries.flat_map(|entry| [entry.key, entry.value])
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        release(self.take().collect());
    }
}

/// A key lookup. It ends when this value is dropped.
pub struct Searching(Rc<Table>);

impl Searching {
    pub fn new(table: &Rc<Table>) -> Self {
        table.searches.set(table.searches.get() + 1);
        Self(table.clone())
    }
}

impl Drop for Searching {
    fn drop(&mut self) {
        self.0.searches.set(self.0.searches.get() - 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Several keys share one `hash`, so that there are chains too.
    fn hash(key: i64) -> i64 {
        key % 7
    }

    fn id(table: &Table, key: i64) -> Option<EntryId> {
        let same = |other: &Value| matches!(other, Value::Int(other) if *other == key);
        let mut candidates = table.candidates(hash(key)).into_iter();
        candidates.find(|(_, other)| same(other)).map(|(id, _)| id)
    }

    fn add(table: &Table, key: i64) {
        assert_eq!(id(table, key), None);
        table.add(hash(key), Value::Int(key), Value::Int(key * 10));
    }

    fn remove(table: &Table, key: i64) {
        table.remove(hash(key), id(table, key).unwrap());
    }

    fn number(value: &Value) -> i64 {
        match value {
            Value::Int(n) => *n,
            _ => panic!("there are only numbers here"),
        }
    }

    /// Checks the order, the lookup of every key and reading by number.
    #[track_caller]
    fn check(table: &Table, expected: &[i64]) {
        let mut keys = Vec::new();
        let read = table.each(|key, value| {
            assert_eq!(number(value), number(key) * 10);
            keys.push(number(key));
            Ok::<(), ()>(())
        });
        read.unwrap();
        assert_eq!(keys, expected);
        assert_eq!(table.size(), expected.len());
        for key in expected {
            let id = id(table, *key).unwrap();
            assert_eq!(number(&table.get(hash(*key), id)), key * 10);
        }
        assert_eq!(
            table.sample().as_ref().map(number),
            expected.first().copied()
        );
    }

    #[track_caller]
    fn check_walk(table: &Table, expected: &[i64]) {
        table.start_walk();
        for (index, key) in expected.iter().enumerate() {
            assert_eq!(number(&table.entry(index).0), *key);
        }
        table.end_walk();
        check(table, expected);
    }

    #[test]
    fn order_after_removal() {
        let table = Table::new(Kind::Hash);
        (0..6).for_each(|key| add(&table, key));
        remove(&table, 2);
        check(&table, &[0, 1, 3, 4, 5]);
        add(&table, 2);
        check(&table, &[0, 1, 3, 4, 5, 2]);
        check_walk(&table, &[0, 1, 3, 4, 5, 2]);
    }

    #[test]
    fn order_after_squeezing() {
        let table = Table::new(Kind::Hash);
        (0..100).for_each(|key| add(&table, key));
        let left: Vec<i64> = (0..100).filter(|key| key % 9 == 0).collect();
        for key in (0..100).filter(|key| key % 9 != 0) {
            remove(&table, key);
        }
        // Not more than half of the places are empty.
        assert!(table.data.borrow().entries.len() <= left.len() * 2);
        check(&table, &left);
        add(&table, 1);
        let mut left = left;
        left.push(1);
        check_walk(&table, &left);
    }

    #[test]
    fn removal_from_the_ends() {
        let table = Table::new(Kind::Hash);
        (0..10).for_each(|key| add(&table, key));
        for key in [0, 1, 2, 9, 8] {
            remove(&table, key);
        }
        // Removing from the start and from the end needs no compaction and leaves no gaps inside.
        check_walk(&table, &[3, 4, 5, 6, 7]);
        for key in [3, 7, 5, 4, 6] {
            remove(&table, key);
        }
        check_walk(&table, &[]);
        add(&table, 5);
        check_walk(&table, &[5]);
    }

    #[test]
    fn entry_keeps_its_id_after_squeezing() {
        let table = Table::new(Kind::Hash);
        (0..20).for_each(|key| add(&table, key));
        let last = id(&table, 19).unwrap();
        for key in [3, 4, 5] {
            remove(&table, key);
        }
        table.start_walk();
        table.end_walk();
        assert_eq!(number(&table.get(hash(19), last)), 190);
    }

    #[test]
    fn random_changes_keep_the_order() {
        let table = Table::new(Kind::Hash);
        let mut expected: Vec<i64> = Vec::new();
        let mut seed: i64 = 1;
        for step in 0..5000 {
            seed = seed * 1_103_515_245 % 2_147_483_647;
            let key = seed % 40;
            if let Some(place) = expected.iter().position(|other| *other == key) {
                expected.remove(place);
                remove(&table, key);
            } else {
                expected.push(key);
                add(&table, key);
            }
            if step % 5 == 0 {
                check_walk(&table, &expected);
            } else {
                check(&table, &expected);
            }
        }
    }

    #[test]
    fn size_is_locked_until_the_end() {
        let table = Table::new(Kind::Set);
        assert_eq!(table.busy(), None);
        let search = Searching::new(&table);
        assert_eq!(table.busy(), Some("a key is being looked up in it"));
        table.start_walk();
        assert_eq!(table.busy(), Some("it is being iterated"));
        table.end_walk();
        drop(search);
        assert_eq!(table.busy(), None);
    }
}
