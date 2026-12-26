//! Arguments before they become values: how to choose them, how to make them simpler and how to
//! write them as code.

use std::rc::Rc;

use dzyga_ir::{FieldId, Function, InstrKind, Program, Ty};

use super::rng::Rng;
use super::shapes::Shapes;
use crate::value::quoted;

/// How deep values lie in each other before only the smallest ones are chosen.
const DEPTH: usize = 4;
/// Numbers from the code that are bigger than this are not arguments, most likely.
const MAX_LITERAL: i64 = 1_000_000;

#[derive(Clone, Debug, PartialEq)]
pub enum Plan {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Symbol(Rc<str>),
    Range {
        start: Option<i64>,
        end: Option<i64>,
        exclusive: bool,
    },
    /// The elements of an array, of a `Set` or of a tuple.
    Items(Vec<Plan>),
    Pairs(Vec<(Plan, Plan)>),
    /// The number of the variant and its data.
    Variant(usize, Vec<Plan>),
    Object {
        /// For the own `new`.
        args: Vec<Plan>,
        fields: Vec<(FieldId, Plan)>,
    },
    /// The value of this type in a place for a mixin.
    Of(Ty, Box<Plan>),
}

/// What is written in the code of the function: its conditions often want exactly this.
#[derive(Default)]
pub struct Literals {
    ints: Vec<i64>,
    floats: Vec<f64>,
    texts: Vec<Rc<str>>,
    symbols: Vec<Rc<str>>,
}

impl Literals {
    pub fn add(&mut self, function: &Function) {
        fn add<T: PartialEq>(list: &mut Vec<T>, value: T) {
            if !list.contains(&value) {
                list.push(value);
            }
        }
        for instr in function.instrs() {
            match &instr.kind {
                InstrKind::Int(value) if value.unsigned_abs() <= MAX_LITERAL as u64 => {
                    add(&mut self.ints, *value);
                }
                InstrKind::Float(value) if value.is_finite() => add(&mut self.floats, *value),
                InstrKind::Str(text) if text.len() <= 100 => add(&mut self.texts, text.clone()),
                InstrKind::Symbol(name) => add(&mut self.symbols, name.clone()),
                _ => {}
            }
        }
    }
}

/// Chooses arguments.
pub struct Chooser<'a> {
    pub program: &'a Program,
    pub shapes: &'a Shapes,
    pub literals: &'a Literals,
    pub rng: &'a mut Rng,
    /// How big values can be, 0 is for the smallest ones.
    pub size: usize,
    /// Simple values of this call: two equal ones are met too.
    pub used: Vec<(Ty, Plan)>,
}

impl Chooser<'_> {
    pub fn all(&mut self, types: &[Ty]) -> Vec<Plan> {
        types.iter().map(|ty| self.one(*ty, 0)).collect()
    }

    fn one(&mut self, ty: Ty, depth: usize) -> Plan {
        let is_simple = matches!(ty, Ty::Int | Ty::Float | Ty::Text | Ty::Symbol);
        if !is_simple {
            return self.value(ty, depth);
        }
        if self.rng.percent(10) {
            let same = self.used.iter().filter(|(known, _)| *known == ty);
            let same: Vec<&Plan> = same.map(|(_, plan)| plan).collect();
            if !same.is_empty() {
                return (*self.rng.pick(&same)).clone();
            }
        }
        let plan = self.value(ty, depth);
        self.used.push((ty, plan.clone()));
        plan
    }

    fn value(&mut self, ty: Ty, depth: usize) -> Plan {
        let types = &self.program.types;
        match ty {
            Ty::Bool => Plan::Bool(self.rng.percent(50)),
            Ty::Int => Plan::Int(self.int()),
            Ty::Float => Plan::Float(self.float()),
            Ty::Text => Plan::Text(self.text()),
            Ty::Symbol => {
                let literals = &self.literals.symbols;
                if !literals.is_empty() && self.rng.percent(70) {
                    return Plan::Symbol(self.rng.pick(literals).clone());
                }
                Plan::Symbol((*self.rng.pick(&["a", "b", "c"])).into())
            }
            Ty::Range => self.range(),
            Ty::Optional(id) => {
                let item = types.item(id);
                if depth >= DEPTH || !self.shapes.is_possible(item) || self.rng.percent(25) {
                    return Plan::Nil;
                }
                self.one(item, depth)
            }
            Ty::Array(id) => {
                let item = types.item(id);
                Plan::Items(self.items(item, depth))
            }
            Ty::Set(id) => {
                let item = types.item(id);
                Plan::Items(without_repeats(self.items(item, depth)))
            }
            Ty::Hash(id) => {
                let (key, value) = types.pair(id);
                if !self.shapes.is_possible(value) {
                    return Plan::Pairs(Vec::new());
                }
                let keys = without_repeats(self.items(key, depth));
                let pairs = keys.into_iter();
                Plan::Pairs(pairs.map(|key| (key, self.one(value, depth + 1))).collect())
            }
            Ty::Tuple(id) => {
                let parts = types.parts(id);
                Plan::Items(parts.iter().map(|ty| self.one(*ty, depth + 1)).collect())
            }
            Ty::Enum(id) => {
                let variants = &self.program.enums[id].variants;
                let variants = variants.iter().enumerate();
                let heights = variants.filter_map(|(number, variant)| {
                    let height = self.shapes.height_of_all(&variant.types)?;
                    Some((height, number, &variant.types))
                });
                let heights: Vec<_> = heights.collect();
                let (_, number, data) = if depth >= DEPTH {
                    // The smallest one: otherwise it may never end.
                    let smallest = heights.iter().min_by_key(|(height, ..)| *height);
                    *smallest.expect("there are values of this type")
                } else {
                    *self.rng.pick(&heights)
                };
                Plan::Variant(
                    number,
                    data.iter().map(|ty| self.one(*ty, depth + 1)).collect(),
                )
            }
            Ty::Mixin(_) => {
                let mut fitting = self.shapes.with_mixin(self.program, ty);
                fitting.retain(|ty| self.shapes.is_possible(*ty));
                let height = |ty: &Ty| self.shapes.height_of_all(&[*ty]);
                let ty = if depth >= DEPTH {
                    *fitting
                        .iter()
                        .min_by_key(|ty| height(ty))
                        .expect("one fits")
                } else {
                    *self.rng.pick(&fitting)
                };
                Plan::Of(ty, Box::new(self.one(ty, depth + 1)))
            }
            Ty::Class(_) | Ty::Struct(_) => {
                let maker = self.shapes.maker(self.program, ty);
                let maker = maker.expect("there are values of this type");
                let params = maker.new.map_or(Vec::new(), |(_, params)| params);
                let args = params.iter().map(|ty| self.one(*ty, depth + 1)).collect();
                let mut fields = Vec::new();
                for field in maker.fields {
                    let is_given = field.default.is_none()
                        || field.is_open
                            && depth < DEPTH
                            && self.shapes.is_possible(field.given)
                            && self.rng.percent(if self.size == 0 { 30 } else { 60 });
                    if is_given {
                        fields.push((field.id, self.one(field.given, depth + 1)));
                    }
                }
                Plan::Object { args, fields }
            }
            _ => Plan::Nil,
        }
    }

    fn items(&mut self, ty: Ty, depth: usize) -> Vec<Plan> {
        if depth >= DEPTH || !self.shapes.is_possible(ty) {
            return Vec::new();
        }
        let most = if self.size == 0 { 1 } else { 8 >> depth };
        let count = self.rng.below(most + 1);
        (0..count).map(|_| self.one(ty, depth + 1)).collect()
    }

    fn int(&mut self) -> i64 {
        if self.size == 0 {
            return *self.rng.pick(&[0, 0, 0, 1, 1, 2, -1]);
        }
        let chance = self.rng.below(100);
        if chance < 25 && !self.literals.ints.is_empty() {
            let near = *self.rng.pick(&[0, 0, 1, -1]);
            let value = self.rng.pick(&self.literals.ints) + near;
            return if self.rng.percent(10) { -value } else { value };
        }
        if chance > 97 {
            return *self.rng.pick(&[i64::MAX, -i64::MAX, 1 << 40, -(1 << 40)]);
        }
        let limits = [3, 20, 100, 1000];
        let limit = limits[self.rng.below(self.size.min(limits.len()))];
        self.rng.below(2 * limit + 1) as i64 - limit as i64
    }

    fn float(&mut self) -> f64 {
        if self.size > 0 && self.rng.percent(20) && !self.literals.floats.is_empty() {
            return *self.rng.pick(&self.literals.floats);
        }
        let parts = *self.rng.pick(&[1.0, 1.0, 2.0, 10.0, 100.0]);
        let value = self.int() as f64;
        if self.size == 0 { value } else { value / parts }
    }

    fn text(&mut self) -> String {
        const LETTERS: [char; 16] = [
            'a', 'b', 'c', 'd', 'x', 'y', 'z', 'A', 'B', 'Z', '0', '1', '9', ' ', '-', 'é',
        ];
        let literals = &self.literals.texts;
        let mut text = String::new();
        if self.size > 0 && !literals.is_empty() && self.rng.percent(40) {
            text.push_str(self.rng.pick(literals));
            if self.rng.percent(60) {
                return text;
            }
        }
        let most = if self.size == 0 { 1 } else { 8 };
        for _ in 0..self.rng.below(most + 1) {
            let letter = *self.rng.pick(&LETTERS);
            if self.rng.percent(50) {
                text.push(letter);
            } else {
                text.insert(0, letter);
            }
        }
        text
    }

    fn range(&mut self) -> Plan {
        let start = self.int();
        let end = if self.rng.percent(80) {
            start.saturating_add(self.rng.below(10) as i64)
        } else {
            self.int()
        };
        let has_start = self.size == 0 || !self.rng.percent(5);
        let has_end = !has_start || self.size == 0 || !self.rng.percent(5);
        Plan::Range {
            start: has_start.then_some(start),
            end: has_end.then_some(end),
            exclusive: self.rng.percent(20),
        }
    }
}

fn without_repeats(items: Vec<Plan>) -> Vec<Plan> {
    let mut all: Vec<Plan> = Vec::new();
    for item in items {
        if !all.contains(&item) {
            all.push(item);
        }
    }
    all
}

/// The same lists with one simpler value, the simplest go first.
pub fn simpler_lists(plans: &[Plan], types: &[Ty], at: &Place) -> Vec<Vec<Plan>> {
    let mut lists = Vec::new();
    for (i, plan) in plans.iter().enumerate() {
        for simpler in plan.simpler(types[i], at) {
            let mut list = plans.to_vec();
            list[i] = simpler;
            lists.push(list);
        }
    }
    lists
}

/// The list without some of its parts: big ones go first.
fn shorter<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    let mut lists = Vec::new();
    let mut size = items.len();
    while size > 0 {
        for start in (0..items.len()).step_by(size) {
            let end = (start + size).min(items.len());
            lists.push([&items[..start], &items[end..]].concat());
        }
        size /= 2;
    }
    lists
}

fn simpler_ints(value: i64) -> Vec<i64> {
    let mut found = Vec::new();
    if value < 0 {
        found.extend(value.checked_neg());
    }
    let mut part = value;
    while part != 0 {
        found.push(value - part);
        part /= 2;
    }
    found
}

/// What is needed to look inside a value.
pub struct Place<'a> {
    pub program: &'a Program,
    pub shapes: &'a Shapes,
}

impl Plan {
    /// Values that are a bit simpler, the simplest go first.
    fn simpler(&self, ty: Ty, at: &Place) -> Vec<Self> {
        let types = &at.program.types;
        if let Ty::Optional(id) = ty {
            if *self == Self::Nil {
                return Vec::new();
            }
            let mut all = vec![Self::Nil];
            all.extend(self.simpler(types.item(id), at));
            return all;
        }
        match self {
            Self::Nil | Self::Bool(false) | Self::Symbol(_) => Vec::new(),
            Self::Bool(true) => vec![Self::Bool(false)],
            Self::Int(value) => simpler_ints(*value).into_iter().map(Self::Int).collect(),
            Self::Float(value) => {
                let mut all = Vec::new();
                if *value < 0.0 {
                    all.push(-value);
                }
                let whole = value.trunc();
                if whole != *value {
                    all.extend([0.0, whole, whole + value.signum()]);
                } else if value.abs() < 1e18 {
                    let ints = simpler_ints(whole as i64);
                    all.extend(ints.into_iter().map(|value| value as f64));
                } else {
                    all.extend([0.0, (value / 2.0).trunc()]);
                }
                all.into_iter().map(Self::Float).collect()
            }
            Self::Text(text) => {
                let letters: Vec<char> = text.chars().collect();
                let mut all = shorter(&letters);
                for (i, letter) in letters.iter().enumerate() {
                    if *letter != 'a' {
                        let mut same = letters.clone();
                        same[i] = 'a';
                        all.push(same);
                    }
                }
                let all = all.into_iter();
                all.map(|text| Self::Text(text.into_iter().collect()))
                    .collect()
            }
            Self::Range {
                start,
                end,
                exclusive,
            } => {
                let range = |start, end, exclusive| Self::Range {
                    start,
                    end,
                    exclusive,
                };
                let mut all = Vec::new();
                if *exclusive {
                    all.push(range(*start, *end, false));
                }
                for start in start.iter().flat_map(|start| simpler_ints(*start)) {
                    all.push(range(Some(start), *end, *exclusive));
                }
                for end in end.iter().flat_map(|end| simpler_ints(*end)) {
                    all.push(range(*start, Some(end), *exclusive));
                }
                all
            }
            Self::Items(items) => {
                let (inside, mut all) = match ty {
                    Ty::Tuple(id) => (types.parts(id).to_vec(), Vec::new()),
                    ty => (vec![types.inside(ty)[0]; items.len()], shorter(items)),
                };
                all.extend(simpler_lists(items, &inside, at));
                let all = all.into_iter().map(|items| match ty {
                    Ty::Set(_) => without_repeats(items),
                    _ => items,
                });
                all.map(Self::Items).collect()
            }
            Self::Pairs(pairs) => {
                let inside = types.inside(ty);
                let mut all = shorter(pairs);
                for (i, (key, value)) in pairs.iter().enumerate() {
                    let known = |key: &Self| pairs.iter().any(|(known, _)| known == key);
                    let keys = key.simpler(inside[0], at).into_iter();
                    let keys = keys.filter(|key| !known(key));
                    let keys = keys.map(|key| (key, value.clone()));
                    let values = value.simpler(inside[1], at).into_iter();
                    for pair in keys.chain(values.map(|value| (key.clone(), value))) {
                        let mut same = pairs.clone();
                        same[i] = pair;
                        all.push(same);
                    }
                }
                all.into_iter().map(Self::Pairs).collect()
            }
            Self::Variant(number, data) => {
                let Ty::Enum(id) = ty else {
                    return Vec::new();
                };
                let variants = &at.program.enums[id].variants;
                let is_simpler = |one: &usize| {
                    variants[*one].types.is_empty() && (*one < *number || !data.is_empty())
                };
                let empty = (0..variants.len()).filter(is_simpler);
                let mut all: Vec<_> = empty.map(|one| Self::Variant(one, Vec::new())).collect();
                let lists = simpler_lists(data, &variants[*number].types, at);
                all.extend(lists.into_iter().map(|data| Self::Variant(*number, data)));
                all
            }
            Self::Object { args, fields } => {
                let Some(maker) = at.shapes.maker(at.program, ty) else {
                    return Vec::new();
                };
                let mut all = Vec::new();
                let same = |fields| Self::Object {
                    args: args.clone(),
                    fields,
                };
                for (i, (id, value)) in fields.iter().enumerate() {
                    let field = maker.fields.iter().find(|field| field.id == *id);
                    let field = field.expect("the plan is for this class");
                    if field.default.is_some() {
                        let mut fields = fields.clone();
                        fields.remove(i);
                        all.push(same(fields));
                    }
                    for value in value.simpler(field.given, at) {
                        let mut fields = fields.clone();
                        fields[i].1 = value;
                        all.push(same(fields));
                    }
                }
                let params = maker.new.map_or(Vec::new(), |(_, params)| params);
                let lists = simpler_lists(args, &params, at);
                all.extend(lists.into_iter().map(|args| Self::Object {
                    args,
                    fields: fields.clone(),
                }));
                all
            }
            Self::Of(ty, plan) => {
                let all = plan.simpler(*ty, at).into_iter();
                all.map(|plan| Self::Of(*ty, Box::new(plan))).collect()
            }
        }
    }

    /// How complicated it is.
    pub fn weight(&self) -> u64 {
        let int = |value: i64| {
            let bits = u64::from(64 - value.unsigned_abs().leading_zeros());
            2 * bits + u64::from(value < 0)
        };
        let all = |plans: &[Self]| plans.iter().map(Self::weight).sum::<u64>();
        match self {
            Self::Nil | Self::Bool(false) | Self::Symbol(_) => 0,
            Self::Bool(true) => 1,
            Self::Int(value) => int(*value),
            Self::Float(value) => int(*value as i64) + u64::from(value.fract() != 0.0),
            Self::Text(text) => {
                let letters = text.chars();
                letters.map(|letter| 2 + u64::from(letter != 'a')).sum()
            }
            Self::Range {
                start,
                end,
                exclusive,
            } => start.iter().chain(end).map(|end| int(*end)).sum::<u64>() + u64::from(*exclusive),
            Self::Items(items) => 2 * items.len() as u64 + all(items),
            Self::Pairs(pairs) => {
                let pairs = pairs.iter();
                pairs.map(|(a, b)| 3 + a.weight() + b.weight()).sum()
            }
            Self::Variant(number, data) => *number as u64 + 3 * data.len() as u64 + all(data),
            Self::Object { args, fields } => {
                let fields = fields.iter().map(|(_, value)| 5 + value.weight());
                all(args) + fields.sum::<u64>()
            }
            Self::Of(_, plan) => plan.weight(),
        }
    }

    /// As it is written in a program.
    pub fn code(&self, ty: Ty, at: &Place) -> String {
        let types = &at.program.types;
        if let Ty::Optional(id) = ty
            && *self != Self::Nil
        {
            return self.code(types.item(id), at);
        }
        let list = |items: &[Self], ty: Ty| {
            let items = items.iter().map(|item| item.code(ty, at));
            items.collect::<Vec<_>>().join(", ")
        };
        match self {
            Self::Nil => "nil".into(),
            Self::Bool(value) => value.to_string(),
            Self::Int(value) => value.to_string(),
            Self::Float(value) => dzyga_runtime::float_text(*value),
            Self::Text(text) => format!("\"{}\"", quoted(text)),
            Self::Symbol(name) => format!(":{name}"),
            Self::Range {
                start,
                end,
                exclusive,
            } => {
                let bound = |bound: &Option<i64>| bound.map_or(String::new(), |b| b.to_string());
                let dots = if *exclusive { "..." } else { ".." };
                format!("{}{dots}{}", bound(start), bound(end))
            }
            Self::Items(items) => match ty {
                Ty::Tuple(id) => {
                    let parts = types.parts(id);
                    let items = items.iter().zip(parts.iter());
                    let items: Vec<_> = items.map(|(item, ty)| item.code(*ty, at)).collect();
                    format!("({})", items.join(", "))
                }
                Ty::Set(id) => format!("Set[{}]", list(items, types.item(id))),
                ty => format!("[{}]", list(items, types.inside(ty)[0])),
            },
            Self::Pairs(pairs) => {
                let inside = types.inside(ty);
                let pairs = pairs.iter().map(|(key, value)| {
                    format!(
                        "{} => {}",
                        key.code(inside[0], at),
                        value.code(inside[1], at)
                    )
                });
                format!("{{{}}}", pairs.collect::<Vec<_>>().join(", "))
            }
            Self::Variant(number, data) => {
                let Ty::Enum(id) = ty else {
                    return String::new();
                };
                let about = &at.program.enums[id];
                let variant = &about.variants[*number];
                if data.is_empty() {
                    return format!(":{}", variant.name);
                }
                let data = data.iter().zip(&variant.types);
                let data: Vec<_> = data.map(|(value, ty)| value.code(*ty, at)).collect();
                format!("{}.{}({})", about.name, variant.name, data.join(", "))
            }
            Self::Object { args, fields } => {
                let Some(maker) = at.shapes.maker(at.program, ty) else {
                    return String::new();
                };
                let params = maker.new.map_or(Vec::new(), |(_, params)| params);
                let args = args.iter().zip(&params);
                let mut all: Vec<_> = args.map(|(value, ty)| value.code(*ty, at)).collect();
                for (id, value) in fields {
                    let field = maker.fields.iter().find(|field| field.id == *id);
                    let field = field.expect("the plan is for this class");
                    let value = value.code(field.given, at);
                    all.push(if at.program.classes[maker.class].is_wrapper {
                        value
                    } else {
                        format!("{}: {value}", field.name)
                    });
                }
                let class = super::shapes::name(at.program, ty);
                if all.is_empty() {
                    return format!("{class}.new");
                }
                format!("{class}.new({})", all.join(", "))
            }
            Self::Of(ty, plan) => plan.code(*ty, at),
        }
    }

    /// The same before a dot.
    pub fn code_before_dot(&self, ty: Ty, at: &Place) -> String {
        let code = self.code(ty, at);
        match (self, ty) {
            (Self::Range { .. }, _) => format!("({code})"),
            (Self::Int(_) | Self::Float(_), _) if code.starts_with('-') => format!("({code})"),
            (Self::Variant(..), Ty::Enum(id)) if code.starts_with(':') => {
                format!("{}.{}", at.program.enums[id].name, &code[1..])
            }
            _ => code,
        }
    }
}
