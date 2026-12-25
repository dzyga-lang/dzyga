//! `shared_examples` and `it_behaves_like`. The set becomes an ordinary nested group in every place
//! that names it, before anything is collected.

use std::collections::HashMap;

use dzyga_syntax::ast::{Behaves, Expr, ExprKind, Group, GroupItemKind, GroupName, Let};
use dzyga_syntax::{Sources, Span};

use super::Context;
use super::classes::show_type;
use crate::names::similar;

/// How many groups and tests all sets can add together: sets in sets grow quickly.
const MAX_ADDED: usize = 100_000;
/// How deep the groups of a set can be.
const MAX_DEPTH: usize = 100;

/// Something wrong with the sets, and the place of the first one with the same name.
struct Problem {
    span: Span,
    message: String,
    other: Option<Span>,
}

/// The files where sets are already in their places.
#[derive(Default)]
pub struct Unfolded {
    /// Empty if nothing has changed.
    pub files: Vec<Vec<Expr>>,
    problems: Vec<Problem>,
    /// The texts of all sets.
    sets: Vec<Span>,
    /// `file:line` of every `it_behaves_like` and `should` by the start of the name there.
    places: HashMap<usize, String>,
}

/// A set with other sets already inside.
struct Ready {
    group: Group,
    size: usize,
    depth: usize,
}

struct Unfolding<'a> {
    sets: HashMap<&'a str, &'a Group>,
    ready: HashMap<String, Ready>,
    /// The sets we are inside of.
    open: Vec<String>,
    added: usize,
    /// It has been told that there are too many.
    is_full: bool,
    problems: Vec<Problem>,
}

pub fn unfold(files: &[&[Expr]], sources: Option<&Sources>) -> Unfolded {
    let mut found = Unfolded::default();
    let mut names = Vec::new();
    let mut sets: HashMap<&str, &Group> = HashMap::new();
    for expr in files.iter().flat_map(|body| body.iter()) {
        match &expr.kind {
            ExprKind::Shared(set) => {
                found.sets.push(expr.span);
                note_names(set, &mut names);
                let name = title(set);
                if let Some(known) = sets.get(name) {
                    found.problems.push(Problem {
                        span: set.name_span,
                        message: format!("`shared_examples \"{name}\"` already exists"),
                        other: Some(known.name_span),
                    });
                } else {
                    sets.insert(name, set);
                }
            }
            ExprKind::Group(group) => note_names(group, &mut names),
            _ => {}
        }
    }
    if let Some(sources) = sources {
        let place = |(span, _): &(Span, bool)| {
            let (line, _) = sources.line_col(span.start);
            (
                span.start,
                format!("{}:{line}", sources.file(span.start).name),
            )
        };
        found.places = names.iter().map(place).collect();
    }
    if !names.iter().any(|(_, is_set)| *is_set) {
        return found;
    }
    let mut all: Vec<&str> = sets.keys().copied().collect();
    all.sort_by_key(|name| sets[name].name_span.start);
    let mut unfolding = Unfolding {
        sets,
        ready: HashMap::new(),
        open: Vec::new(),
        added: 0,
        is_full: false,
        problems: std::mem::take(&mut found.problems),
    };
    // Also the ones that nobody uses: they can have errors.
    for name in all {
        unfolding.prepare(name);
    }
    found.files = files.iter().map(|body| body.to_vec()).collect();
    for expr in found.files.iter_mut().flatten() {
        if let ExprKind::Group(group) = &mut expr.kind {
            unfolding.group(group);
        }
    }
    found.problems = unfolding.problems;
    found
}

/// The name of a set: the parser gives only quoted ones.
fn title(set: &Group) -> &str {
    match &set.name {
        GroupName::Text(name) => name,
        GroupName::Path(_) => unreachable!("the parser gives only quoted names"),
    }
}

/// The names after `it_behaves_like` and `should`, and whether it is the first of these words.
fn note_names(group: &Group, names: &mut Vec<(Span, bool)>) {
    for item in &group.items {
        match &item.kind {
            GroupItemKind::Behaves(behaves) => names.push((behaves.name_span, true)),
            GroupItemKind::Should(should) => names.push((should.name_span, false)),
            GroupItemKind::Group(inner) => note_names(inner, names),
            _ => {}
        }
    }
}

impl Unfolding<'_> {
    /// Unfolds everything inside. Returns how many parts there are and how deep the groups are.
    fn group(&mut self, group: &mut Group) -> (usize, usize) {
        let mut size = 1;
        let mut depth = 0;
        for mut item in std::mem::take(&mut group.items) {
            let (parts, inner) = match &mut item.kind {
                GroupItemKind::Group(inner) => self.group(inner),
                GroupItemKind::Behaves(behaves) => {
                    let Some((inner, size, depth)) = self.insert(behaves) else {
                        continue;
                    };
                    item.kind = GroupItemKind::Group(Box::new(inner));
                    (size, depth)
                }
                _ => (1, 0),
            };
            size += parts;
            depth = depth.max(inner);
            group.items.push(item);
        }
        (size, depth + 1)
    }

    /// Unfolds what is in the set with this name. `false` if we are already inside of it.
    fn prepare(&mut self, name: &str) -> bool {
        if self.ready.contains_key(name) {
            return true;
        }
        if self.open.iter().any(|open| open == name) {
            return false;
        }
        self.open.push(name.into());
        let mut group = self.sets[name].clone();
        let (size, depth) = self.group(&mut group);
        self.open.pop();
        let ready = Ready { group, size, depth };
        self.ready.insert(name.into(), ready);
        true
    }

    /// The group instead of this `it_behaves_like`, its size and depth.
    fn insert(&mut self, behaves: &mut Behaves) -> Option<(Group, usize, usize)> {
        let (name, span) = (&behaves.name, behaves.name_span);
        if !self.sets.contains_key(name.as_str()) {
            let known = similar(name, self.sets.keys());
            let advice = known.map_or(String::new(), |known| {
                format!(", maybe you meant `\"{known}\"`")
            });
            let message = format!("there is no `shared_examples \"{name}\"`{advice}");
            return self.problem(span, message);
        }
        if !self.prepare(name) {
            let message = format!("`shared_examples \"{name}\"` cannot include itself");
            return self.problem(span, message);
        }
        let ready = &self.ready[name];
        let (size, depth) = (ready.size, ready.depth);
        if self.is_full {
            return None;
        }
        if self.added + size > MAX_ADDED {
            self.is_full = true;
            let message = format!(
                "`it_behaves_like` adds too many tests: there can be {MAX_ADDED} in a program"
            );
            return self.problem(span, message);
        }
        if depth > MAX_DEPTH {
            let message = format!("`shared_examples` are deeper than {MAX_DEPTH} in each other");
            return self.problem(span, message);
        }
        self.added += size;
        let mut group = ready.group.clone();
        group.name = GroupName::Text(format!("behaves like {name}"));
        group.included = Some(span);
        for value in std::mem::take(&mut behaves.lets) {
            self.replace_let(&mut group, value);
        }
        Some((group, size, depth))
    }

    fn problem<T>(&mut self, span: Span, message: String) -> Option<T> {
        // A set can be too large again in every place.
        let is_told = self.problems.iter().any(|known| known.span == span);
        if !is_told {
            self.problems.push(Problem {
                span,
                message,
                other: None,
            });
        }
        None
    }

    /// The written type of the set stays if there is no other.
    fn replace_let(&mut self, group: &mut Group, mut value: Let) {
        let mut lets = group.class.lets.iter_mut();
        let Some(known) = lets.find(|known| known.name == value.name) else {
            group.class.lets.push(value);
            return;
        };
        match (&value.ty, &known.ty) {
            (None, ty) => value.ty.clone_from(ty),
            (Some(ty), Some(own)) if show_type(ty) != show_type(own) => {
                let (name, own) = (&value.name, show_type(own));
                let message = format!(
                    "`let {name}` in `shared_examples` has another type, write the same one: \
                     `let {name} : {own}`"
                );
                self.problem::<()>(value.name_span, message);
            }
            _ => {}
        }
        *known = value;
    }
}

impl Context {
    /// Takes what is known about the sets before the names are collected.
    pub fn note_shared(&mut self, shared: &Unfolded) {
        for problem in &shared.problems {
            let (span, message) = (problem.span, problem.message.clone());
            match problem.other {
                Some(other) => self.repeated(span, message, other),
                None => self.error(span, message),
            }
        }
        self.sets.clone_from(&shared.sets);
        self.places.clone_from(&shared.places);
    }

    /// How many errors there are now, for `tell_once`.
    pub fn error_count(&self) -> (usize, usize) {
        (self.errors.len(), self.type_errors.len())
    }

    /// The code in these places is lowered several times. Of its errors after `count` only the new
    /// ones stay, with a note.
    pub fn tell_once(&mut self, count: (usize, usize), places: &[Span], note: &str) {
        let is_inside = |span: Span| {
            let mut places = places.iter();
            places.any(|place| place.start <= span.start && span.end <= place.end)
        };
        let told = &mut self.told_once;
        let lists = [
            (&mut self.errors, count.0),
            (&mut self.type_errors, count.1),
        ];
        for (errors, from) in lists {
            for mut error in errors.split_off(from) {
                if is_inside(error.span) {
                    if !told.insert((error.span.start, error.message.clone())) {
                        continue;
                    }
                    error.message += note;
                }
                errors.push(error);
            }
        }
    }
}
