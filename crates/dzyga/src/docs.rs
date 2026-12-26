//! Descriptions from comments: the `dzyga doc` command with its `--html` and `--json`, `doc` in the
//! console and `dzyga check --docs`. Everything is found in the text of the program, nothing is run.

pub mod check;
pub mod export;
mod html;
mod json;
pub mod look;
mod show;

use std::collections::{HashMap, HashSet};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use dzyga_ir::{is_builtin, similar};
use dzyga_macro::Expander;
use dzyga_syntax::ast::{Class, Expr, ExprKind, Extend, Include, TypeKind};
use dzyga_syntax::docs::{Comment, Declared, DeclaredKind, declarations};
use dzyga_syntax::{Sources, Span, Tree};

use crate::project::Project;
use crate::wrong_output;

/// How many second names of types can go one after another.
const MAX_NAMES: usize = 100;

/// Prints the description of `name` from the project with this root.
pub fn doc(root: &Path, name: &str) -> Result<u8, ()> {
    let mut project = Project::read_all(root)?;
    let (trees, macros, errors) = project.open_good(&mut io::stderr());
    project.show(errors);
    let docs = Docs::new(&project.sources, &trees, &macros, None);
    let text = docs.describe(name).map_err(|problem| {
        eprintln!("dzyga: {problem}");
    })?;
    let out = &mut BufWriter::new(io::stdout().lock());
    let printed = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    printed.map(|()| 0).map_err(wrong_output)
}

/// What only the console has.
#[derive(Clone, Copy)]
pub struct Inputs<'a> {
    /// Where the first input starts.
    pub start: usize,
    /// Comments that were written before an input, by the start of the input.
    pub comments: &'a HashMap<usize, Comment>,
}

/// Everything the program declares.
pub struct Docs<'a> {
    sources: &'a Sources,
    inputs: Option<Inputs<'a>>,
    /// In the order of the files.
    entries: Vec<Entry<'a>>,
    /// Numbers of the entries with this name, for `def self.find` with both of them.
    index: HashMap<String, Vec<usize>>,
    /// Mixins that `extend` adds to a type.
    extensions: Vec<&'a Extend>,
    /// Names after `use` by the start of the file.
    uses: HashMap<usize, Vec<String>>,
}

struct Entry<'a> {
    declared: Declared<'a>,
    /// Where it is written: for the code of a macro this is the call.
    place: usize,
    from_macro: bool,
}

impl Entry<'_> {
    fn is_module(&self) -> bool {
        matches!(self.declared.kind, DeclaredKind::Module(_))
    }

    /// `def self.find`
    fn on_class(&self) -> bool {
        matches!(self.declared.kind, DeclaredKind::Method(method) if method.on_class)
    }

    fn is_type(&self) -> bool {
        matches!(
            self.declared.kind,
            DeclaredKind::Class(_) | DeclaredKind::Enum(_) | DeclaredKind::Module(_)
        )
    }

    fn is_closed(&self) -> bool {
        self.declared.is_internal || self.declared.kind.is_private()
    }

    /// `User.self.find` for a method of the class itself.
    fn full_name(&self) -> String {
        let name = &self.declared.name;
        let outer = &self.declared.outer;
        if self.on_class() {
            format!("{outer}.self{}", &name[outer.len()..])
        } else {
            name.clone()
        }
    }

    /// The name without the path.
    fn own_name(&self) -> &str {
        let (name, outer) = (&self.declared.name, &self.declared.outer);
        let own = &name[outer.len()..];
        if outer.is_empty() {
            return own;
        }
        let dot = if own.starts_with("::") { 2 } else { 1 };
        &own[dot..]
    }
}

impl<'a> Docs<'a> {
    pub fn new(
        sources: &'a Sources,
        trees: &'a [Tree],
        macros: &'a Expander,
        inputs: Option<Inputs<'a>>,
    ) -> Self {
        let mut entries: Vec<Entry> = Vec::new();
        for tree in trees {
            for declared in declarations(tree) {
                let at = declared.at;
                let (place, made) = sources.place(Span {
                    start: at,
                    end: at + 1,
                });
                entries.push(Entry {
                    declared,
                    place: place.start,
                    from_macro: made.is_some(),
                });
            }
        }
        // They are not in the trees after macros.
        for (id, one) in macros.macros().iter().enumerate() {
            let at = one.span.start;
            if entries.iter().any(|entry| entry.place == at) {
                continue;
            }
            let (outer, is_internal) = macros.module_of(id).unwrap_or_default();
            let name = match &*outer {
                "" => one.name.clone(),
                outer => format!("{outer}.{}", one.name),
            };
            // The part of the module with the macro.
            let has = |expr: &Expr| {
                let place = sources.place(expr.span).0;
                (place.start..place.end).contains(&at)
            };
            let mut tops = trees.iter().map(|tree| tree.body.iter().position(has));
            let top = tops.find_map(|top| top).unwrap_or(0);
            entries.push(Entry {
                declared: Declared {
                    name,
                    kind: DeclaredKind::Macro(one),
                    start: at,
                    at,
                    outer,
                    is_internal,
                    top,
                },
                place: at,
                from_macro: false,
            });
        }
        entries.sort_by_key(|entry| entry.place);
        let bodies = trees.iter().flat_map(|tree| &tree.body);
        let extensions = bodies.filter_map(|expr| match &expr.kind {
            ExprKind::Extend(extend) => Some(&**extend),
            _ => None,
        });
        let mut uses: HashMap<usize, Vec<String>> = HashMap::new();
        for expr in trees.iter().flat_map(|tree| &tree.body) {
            if let ExprKind::Use(path) = &expr.kind {
                let file = sources.file(sources.place(expr.span).0.start).start;
                uses.entry(file).or_default().push(path.path.join("::"));
            }
        }
        let mut docs = Self {
            sources,
            inputs,
            entries,
            uses,
            index: HashMap::new(),
            extensions: extensions.collect(),
        };
        docs.forget_old();
        for (number, entry) in docs.entries.iter().enumerate() {
            let name = entry.declared.name.clone();
            docs.index.entry(name).or_default().push(number);
            if entry.on_class() {
                docs.index
                    .entry(entry.full_name())
                    .or_default()
                    .push(number);
            }
        }
        docs
    }

    /// In the console a new declaration replaces the old one with everything inside. A module only
    /// gets a new part.
    fn forget_old(&mut self) {
        let Some(inputs) = self.inputs else {
            return;
        };
        let mut known: HashMap<String, usize> = HashMap::new();
        for entry in self.entries.iter().filter(|entry| !entry.is_module()) {
            let last = known.entry(entry.full_name()).or_default();
            *last = self.input_of(entry, inputs).max(*last);
        }
        let is_old = |entry: &Entry| {
            let input = self.input_of(entry, inputs);
            let of_type = known.get(&entry.declared.outer);
            let own = known.get(&entry.full_name());
            let last = of_type.into_iter().chain(own).max();
            last.is_some_and(|last| *last > input)
        };
        let old: Vec<bool> = self.entries.iter().map(is_old).collect();
        let mut old = old.into_iter();
        self.entries
            .retain(|_| !old.next().expect("one for each entry"));
    }

    /// The start of the input, zero for the files of the project.
    fn input_of(&self, entry: &Entry, inputs: Inputs) -> usize {
        let file = self.sources.file(entry.place).start;
        if file < inputs.start { 0 } else { file }
    }

    /// The comment above, if a person has written it for this.
    fn comment(&self, entry: &Entry) -> Option<Comment> {
        if entry.from_macro {
            return None;
        }
        // The comment above belongs to the struct.
        if matches!(entry.declared.kind, DeclaredKind::Field(field) if field.is_unnamed()) {
            return None;
        }
        let start = entry.declared.start;
        let (place, _) = self.sources.place(Span {
            start,
            end: start + 1,
        });
        let file = self.sources.file(place.start);
        let is_first = !file.text[..place.start - file.start].contains('\n');
        let written = self.inputs.filter(|_| is_first);
        let written = written.and_then(|inputs| inputs.comments.get(&file.start).cloned());
        written.or_else(|| Comment::above(self.sources, place.start))
    }

    /// The entries that are written with this name.
    fn named(&self, name: &str) -> impl Iterator<Item = &Entry<'a>> {
        let numbers = self.index.get(name).map_or(&[][..], Vec::as_slice);
        numbers.iter().map(|number| &self.entries[*number])
    }

    /// Everything with this name: `Shop::Cart`, `Shop::Cart.total`, `User.self.find` or `with_fee`.
    /// A method of a parent or a mixin is here too.
    fn find(&self, name: &str) -> Vec<&Entry<'a>> {
        let own: Vec<&Entry> = self.named(name).collect();
        if !own.is_empty() {
            return own;
        }
        let Some((ty, member)) = name.split_once('.') else {
            return own;
        };
        let mut seen = HashSet::new();
        self.inherited(ty, member, &mut seen)
    }

    /// The member of the closest parent or mixin that has it.
    fn inherited(&self, ty: &str, member: &str, seen: &mut HashSet<String>) -> Vec<&Entry<'a>> {
        if !seen.insert(ty.to_string()) {
            return Vec::new();
        }
        for above in self.above(ty) {
            let name = format!("{above}.{member}");
            // `private` belongs to the parent itself.
            let own = self.named(&name);
            let own = own.filter(|entry| !entry.declared.kind.is_private());
            let own: Vec<&Entry> = own.collect();
            if !own.is_empty() {
                return own;
            }
            let found = self.inherited(&above, member, seen);
            if !found.is_empty() {
                return found;
            }
        }
        Vec::new()
    }

    /// Full names of mixins and the parent of this type, the ones that win come first.
    fn above(&self, ty: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut add = |include: &Include, near: &str| {
            found.extend(self.type_near(&include.mixin.path.join("::"), near));
        };
        for extend in &self.extensions {
            if extend.class.name == ty {
                extend.class.includes.iter().for_each(|one| add(one, ""));
            }
        }
        for (entry, class) in self.classes(ty) {
            let near = &entry.declared.outer;
            class.includes.iter().rev().for_each(|one| add(one, near));
        }
        for (entry, class) in self.classes(ty) {
            let parent = class.parent.as_ref().map(|parent| parent.path.join("::"));
            found.extend(parent.and_then(|name| self.type_near(&name, &entry.declared.outer)));
        }
        found
    }

    fn classes(&self, ty: &str) -> impl Iterator<Item = (&Entry<'a>, &'a Class)> {
        self.named(ty)
            .filter_map(|entry| match entry.declared.kind {
                DeclaredKind::Class(class) => Some((entry, class)),
                _ => None,
            })
    }

    /// The full name of a type as the code inside `near` sees it.
    fn type_near(&self, name: &str, near: &str) -> Option<String> {
        names_near(name, near).find_map(|full| self.real_type(&full))
    }

    /// The same name if it is a type, and for a second name the type that it means.
    fn real_type(&self, full: &str) -> Option<String> {
        let mut name = full.to_string();
        // Second names can go in a circle, that is an error of the program.
        for _ in 0..MAX_NAMES {
            if self.named(&name).any(Entry::is_type) {
                return Some(name);
            }
            let (one, near) = self
                .named(&name)
                .find_map(|entry| match entry.declared.kind {
                    DeclaredKind::TypeName(one) => Some((one, &entry.declared.outer)),
                    _ => None,
                })?;
            let TypeKind::Named { path, .. } = &one.ty.kind else {
                return None;
            };
            name = names_near(&path.join("::"), near).find(|full| {
                let mut all = self.named(full);
                all.any(|entry| {
                    entry.is_type() || matches!(entry.declared.kind, DeclaredKind::TypeName(_))
                })
            })?;
        }
        None
    }

    /// The text for `dzyga doc`, or what is wrong with the name.
    pub fn describe(&self, name: &str) -> Result<String, String> {
        // Names here are always from the file.
        let name = name.strip_prefix("::").unwrap_or(name);
        let found = self.find(name);
        if found.is_empty() {
            return Err(self.unknown(name));
        }
        let open: Vec<&Entry> = found
            .iter()
            .copied()
            .filter(|one| !one.is_closed())
            .collect();
        let Some(first) = open.first() else {
            let word = if found[0].declared.kind.is_private() {
                "private"
            } else {
                "internal"
            };
            return Err(format!("`{name}` is `{word}`, only its own code sees it"));
        };
        if first.is_type() {
            return Ok(self.type_text(&open));
        }
        // `find` comes before `self.find`.
        let mut open = open.clone();
        open.sort_by_key(|entry| entry.on_class());
        let texts: Vec<String> = open.iter().map(|entry| self.member_text(entry)).collect();
        Ok(texts.join("\n"))
    }

    fn unknown(&self, name: &str) -> String {
        let first = name.split(['.', ':']).next().unwrap_or_default();
        let is_own = self.named(first).next().is_some();
        if is_builtin(first) && !is_own {
            return format!(
                "`{first}` is a part of the language, for now only names of the project are shown"
            );
        }
        let open = self.entries.iter().filter(|entry| !entry.is_closed());
        let known = open.map(|entry| entry.full_name());
        let advice = similar(name, known).map(|known| format!(", maybe you meant `{known}`"));
        format!("there is no `{name}`{}", advice.unwrap_or_default())
    }

    /// Whether the program has its own function `doc` directly in a file.
    /// Everything that `describe` can tell about.
    pub fn names(&self) -> Vec<String> {
        let open = self.entries.iter().filter(|entry| !entry.is_closed());
        open.map(Entry::full_name).collect()
    }

    pub fn has_own_doc(&self) -> bool {
        self.named("doc").next().is_some()
    }
}

/// Where a name can be if it is written inside `near`: from the closest type to the file. `::Http`
/// is only directly in a file.
fn names_near(name: &str, near: &str) -> impl Iterator<Item = String> {
    let (name, near) = match name.strip_prefix("::") {
        Some(name) => (name, ""),
        None => (name, near),
    };
    let parts: Vec<String> = near
        .split("::")
        .filter(|part| !part.is_empty())
        .map(String::from)
        .collect();
    let name = name.to_string();
    (0..=parts.len()).rev().map(move |count| {
        let mut path = parts[..count].to_vec();
        path.push(name.clone());
        path.join("::")
    })
}
