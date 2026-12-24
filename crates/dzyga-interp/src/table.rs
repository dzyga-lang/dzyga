//! Таблица, на которой держатся `Hash` и `Set`. Помнит порядок добавления. Сама она ключи не
//! сравнивает и `hash` не считает: это может быть код программы, его ведёт `keys`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::value::{Value, release};

/// Что это за коллекция. У `Set` вместо значений всегда `nil`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hash,
    Set,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Hash => "Hash",
            Self::Set => "Set",
        }
    }
}

#[derive(Debug)]
pub struct Table {
    pub kind: Kind,
    data: RefCell<Data>,
    /// Сколько раз коллекцию сейчас обходят. Пока не 0, размер менять нельзя.
    walks: Cell<usize>,
    /// Сколько раз в ней сейчас ищут ключ. Размер тоже менять нельзя.
    searches: Cell<usize>,
}

/// Номер записи, который не меняется, пока она есть.
pub type EntryId = u64;

#[derive(Debug)]
struct Entry {
    id: EntryId,
    /// Каким `hash` ключа был при записи.
    hash: i64,
    key: Value,
    value: Value,
    /// Место следующей записи с тем же `hash`.
    next: Option<usize>,
}

#[derive(Debug, Default)]
struct Data {
    /// В порядке добавления. На месте удалённой записи остаётся `None`.
    entries: Vec<Option<Entry>>,
    /// Место первой записи с таким `hash`.
    first: HashMap<i64, usize>,
    size: usize,
    next_id: EntryId,
    /// До этого места записей нет. Поэтому удалять с начала можно без сжатия.
    start: usize,
    /// До этого места нет ключей, кроме `nil`. Двигаем и при чтении: `sample` вызывают, когда
    /// таблицу уже кто-то читает, например в `h == h`.
    typed: Cell<usize>,
}

impl Data {
    fn live(&self) -> impl Iterator<Item = &Entry> {
        self.entries[self.start..].iter().flatten()
    }

    /// Места записей с этим `hash` в порядке добавления.
    fn chain(&self, hash: i64) -> impl Iterator<Item = (usize, &Entry)> {
        let entry = |place: usize| {
            let entry = self.entries[place].as_ref();
            (place, entry.expect("в цепочке только живые записи"))
        };
        let first = self.first.get(&hash).map(|place| entry(*place));
        std::iter::successors(first, move |(_, last)| last.next.map(entry))
    }

    fn place(&self, hash: i64, id: EntryId) -> usize {
        let found = self.chain(hash).find(|(_, entry)| entry.id == id);
        found.expect("запись с этим номером есть").0
    }

    fn at(&mut self, place: usize) -> &mut Entry {
        let entry = self.entries[place].as_mut();
        entry.expect("на этом месте живая запись")
    }

    /// Ставит запись на этом месте в конец цепочки.
    fn link(&mut self, hash: i64, place: usize) {
        let last = self.chain(hash).last().map(|(place, _)| place);
        match last {
            Some(last) => self.at(last).next = Some(place),
            None => {
                self.first.insert(hash, place);
            }
        }
    }

    /// Убирает пустые места, порядок остаётся.
    fn squeeze(&mut self) {
        let old = std::mem::take(&mut self.entries);
        self.first.clear();
        self.start = 0;
        self.typed.set(0);
        // Последние места цепочек, чтобы не проходить их заново для каждой записи.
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
            data: RefCell::default(),
            walks: Cell::new(0),
            searches: Cell::new(0),
        })
    }

    pub fn value(self: Rc<Self>) -> Value {
        match self.kind {
            Kind::Hash => Value::Hash(self),
            Kind::Set => Value::Set(self),
        }
    }

    pub fn size(&self) -> usize {
        self.data.borrow().size
    }

    /// Почему сейчас нельзя менять размер.
    pub fn busy(&self) -> Option<&'static str> {
        if self.walks.get() > 0 {
            Some("его сейчас обходят")
        } else if self.searches.get() > 0 {
            Some("в нём сейчас ищут ключ")
        } else {
            None
        }
    }

    /// Вызывает `action` для ключа и значения каждой записи по порядку, пока нет ошибки.
    pub fn each<E>(
        &self,
        mut action: impl FnMut(&Value, &Value) -> Result<(), E>,
    ) -> Result<(), E> {
        let data = self.data.borrow();
        data.live()
            .try_for_each(|entry| action(&entry.key, &entry.value))
    }

    /// Первый ключ, который не `nil`: с ним сверяют типы остальных.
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

    /// Ключи с этим `hash` в порядке добавления.
    pub fn candidates(&self, hash: i64) -> Vec<(EntryId, Value)> {
        let data = self.data.borrow();
        let chain = data.chain(hash);
        chain
            .map(|(_, entry)| (entry.id, entry.key.clone()))
            .collect()
    }

    /// Само значение, без копии структуры.
    pub fn get(&self, hash: i64, id: EntryId) -> Value {
        let data = self.data.borrow();
        let entry = data.entries[data.place(hash, id)].as_ref();
        entry.expect("место только что нашли").value.clone()
    }

    /// Меняет значение и отдаёт старое.
    pub fn replace(&self, hash: i64, id: EntryId, value: Value) -> Value {
        let mut data = self.data.borrow_mut();
        let place = data.place(hash, id);
        std::mem::replace(&mut data.at(place).value, value)
    }

    /// Добавляет ключ в конец. Что такого ещё нет, уже проверили.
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

    /// Убирает запись и отдаёт её ключ и значение.
    pub fn remove(&self, hash: i64, id: EntryId) -> (Value, Value) {
        let data = &mut *self.data.borrow_mut();
        let place = data.place(hash, id);
        let before = data.chain(hash).take_while(|(at, _)| *at != place).last();
        let before = before.map(|(at, _)| at);
        let entry = data.entries[place].take().expect("место только что нашли");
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
        // Мест может стать меньше, чем было пустых в начале.
        data.start = data.start.min(data.entries.len());
        data.typed.set(data.typed.get().min(data.entries.len()));
        if data.size * 2 < data.entries.len() {
            data.squeeze();
        }
        (entry.key, entry.value)
    }

    /// Ключ и значение по номеру. Только во время обхода: он убирает пустые места.
    pub fn entry(&self, index: usize) -> (Value, Value) {
        let data = self.data.borrow();
        let entry = data.entries[data.start + index].as_ref();
        let entry = entry.expect("во время обхода пустых мест нет");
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

    /// Забирает всё, что здесь лежит, чтобы освободить это циклом.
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

/// Поиск ключа. Заканчивается, когда это значение уничтожают.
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

    /// `hash` у нескольких ключей один, чтобы были и цепочки.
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
            _ => panic!("здесь только числа"),
        }
    }

    /// Проверяет порядок, поиск каждого ключа и чтение по номеру.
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
        // Пустых мест не больше половины.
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
        // С начала и с конца удаляем без сжатия и без пустых мест внутри.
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
        assert_eq!(table.busy(), Some("в нём сейчас ищут ключ"));
        table.start_walk();
        assert_eq!(table.busy(), Some("его сейчас обходят"));
        table.end_walk();
        drop(search);
        assert_eq!(table.busy(), None);
    }
}
