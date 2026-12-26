//! `patch Http::Client`: finds the methods that patches of a project fix and checks that they can be
//! fixed. The code of spins is looked at as it is written, macros are not run for it.

use std::collections::{HashMap, HashSet};

use dzyga_syntax::ast::{
    Class, ClassKind, Def, Expr, ExprKind, Method, Module, Patch, TypePath, Until,
};
use dzyga_syntax::{
    Error, LockedPatch, Op, Patched, Sources, Span, Spin, Targets, Token, TokenKind, Tree, Version,
    has_patch, lex, similar, words, words_of,
};

const ONLY_THESE: &str = "only methods of a class, a struct, an actor, a mixin and functions of a \
                          module can be patched";

/// A method of a spin.
pub struct Original<'a> {
    /// `Http::Client#read_body`
    pub name: String,
    def: &'a Def,
    /// Where its first line starts, a decorator is above `def`.
    start: usize,
    /// The word `def`.
    at: usize,
    end: usize,
    is_private: bool,
    is_internal: bool,
    is_abstract: bool,
}

/// What is wrong with a patch. The number of its file among the trees and its number there.
type Bad = HashSet<(usize, usize)>;

/// What was found for the patches of a project.
#[derive(Default)]
pub struct Checked {
    pub targets: Targets,
    /// For the files with these numbers.
    pub fixes: Vec<(usize, usize)>,
    pub errors: Vec<Error>,
    /// Patches that cannot be used, or that are for another program of the repository.
    pub dropped: Bad,
}

/// The trees of spins by their numbers.
pub type Raw = [(usize, Vec<Tree>)];

pub fn patches(body: &[Expr]) -> impl Iterator<Item = (&Expr, &Patch)> {
    body.iter().filter_map(|expr| match &expr.kind {
        ExprKind::Patch(patch) => Some((expr, &**patch)),
        _ => None,
    })
}

/// Checks the patches in these trees of the project. `files` are the numbers of their files,
/// `expanded` are the trees of all spins with macros.
pub fn check(
    sources: &Sources,
    raw: &Raw,
    expanded: &[Tree],
    files: &[usize],
    trees: &[Tree],
) -> Checked {
    let mut checked = Checked::default();
    let mut known: HashMap<String, Span> = HashMap::new();
    for (number, (file, tree)) in files.iter().zip(trees).enumerate() {
        if patches(&tree.body).next().is_none() {
            continue;
        }
        if let Err(error) = check_file(sources, *file, tree) {
            checked.errors.push(error);
            let all = patches(&tree.body).enumerate();
            checked
                .dropped
                .extend(all.map(|(patch, _)| (number, patch)));
            continue;
        }
        let mut fixes = None;
        for (at, (_, patch)) in patches(&tree.body).enumerate() {
            let result = check_patch(sources, raw, (expanded, trees), patch, &mut known);
            let found = match result {
                Ok(Some(found)) => found,
                other => {
                    checked.errors.extend(other.err());
                    checked.dropped.insert((number, at));
                    continue;
                }
            };
            let (spin, target) = found;
            if *fixes.get_or_insert(spin) != spin {
                checked.errors.push(Error {
                    span: patch.ty.span,
                    message: "patches in one file are for one spin, move this one to another file"
                        .into(),
                });
                checked.dropped.insert((number, at));
                continue;
            }
            checked.targets.insert(patch.class.name.clone(), target);
        }
        checked.fixes.extend(fixes.map(|spin| (*file, spin)));
    }
    checked
}

fn check_file(sources: &Sources, file: usize, tree: &Tree) -> Result<(), Error> {
    let fail = |span, message: String| Err(Error { span, message });
    let file = &sources.files()[file];
    let first = patches(&tree.body).next().map(|(expr, _)| expr.span);
    if let (Some(top), Some(span), false) = (&sources.patches.top, first, file.is_common) {
        let message = format!(
            "patches of a repository are only in its root, all its programs get them: move this \
             file to `{top}`"
        );
        return fail(span, message);
    }
    let other = tree.body.iter();
    let mut other = other.filter(|expr| !matches!(expr.kind, ExprKind::Patch(_)));
    match other.next() {
        None => Ok(()),
        Some(other) => fail(
            other.span,
            "a file with `patch` can only have patches, move this to another file".into(),
        ),
    }
}

/// `None` for a patch that is for another program of the repository.
fn check_patch(
    sources: &Sources,
    raw: &Raw,
    (expanded, own): (&[Tree], &[Tree]),
    patch: &Patch,
    known: &mut HashMap<String, Span>,
) -> Result<Option<(usize, Patched)>, Error> {
    let fail = |span, message: String| Err(Error { span, message });
    let Some(number) = find_spin(sources, &patch.ty.path[0]) else {
        return no_spin(sources, own, &patch.ty);
    };
    let spin = &sources.spins[number];
    if let Some(until) = &patch.until {
        check_until(spin, patch, until)?;
    }
    let trees = trees_of(raw, number);
    let target = find_target(spin, trees, &patch.ty)?;
    for method in &patch.class.methods {
        let original = target.method(sources, method.def.name.as_str(), method.on_class);
        let Some(original) = original else {
            return Err(no_method(
                sources,
                (raw, expanded),
                &target,
                patch,
                method,
                &spin.name,
            ));
        };
        let span = method.def.name_span;
        if method.on_class && method.def.name == "new" {
            return fail(span, "not supported yet: a patch for `def self.new`".into());
        }
        if original.is_abstract {
            let message = format!("`{}` has no body, there is nothing to patch", original.name);
            return fail(span, message);
        }
        if let Some(first) = known.insert(original.name.clone(), span) {
            let (line, _) = sources.line_col(first.start);
            let place = format!("{}:{line}", sources.file(first.start).name);
            let message = format!("`{}` already has a patch in {place}", original.name);
            return fail(span, message);
        }
        let (new, old) = (patched(sources, method), &original);
        if new.header(sources) != old.header(sources) {
            let message = format!(
                "a patch cannot change the first line of a method. In spin `{}` it is `{}`",
                spin.name,
                old.shown_header(sources)
            );
            return fail(span, message);
        }
        check_code(sources, spin, old, span)?;
    }
    let patched = target.patched(expanded, &patch.ty.path);
    Ok(Some((number, patched)))
}

/// Whether the method is still the one that the patch was written for.
fn check_code(
    sources: &Sources,
    spin: &Spin,
    original: &Original,
    span: Span,
) -> Result<(), Error> {
    let name = &original.name;
    let fail = |message| Err(Error { span, message });
    let locked = sources.patches.locked.iter();
    let Some(locked) = locked.clone().find(|one| one.name == *name) else {
        return fail(format!(
            "the patched method `{name}` is not in `Spinfile.lock`: run `dzyga install`"
        ));
    };
    let code = original.code(sources);
    if is_same(&locked.code, &code) {
        return Ok(());
    }
    let command = format!("dzyga patch {} {name}", spin.name);
    fail(format!(
        "`{name}` has changed in spin `{}`. The patch was written for this code:\n\n{}\n\nand now it \
         is:\n\n{}\n\nCheck the patch and then run `{command}`",
        spin.name,
        shifted(&locked.code),
        shifted(&code)
    ))
}

/// Whether two pieces of code differ only in spaces, empty lines and comments.
fn is_same(one: &str, other: &str) -> bool {
    words(one, false) == words(other, false)
}

fn shifted(code: &str) -> String {
    let lines = code.lines().map(|line| match line {
        "" => String::new(),
        line => format!("  {line}"),
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn check_until(spin: &Spin, patch: &Patch, until: &Until) -> Result<(), Error> {
    let fail = |message| {
        let span = until.span;
        Err(Error { span, message })
    };
    let Some(version) = Version::parse(&until.version) else {
        return fail(format!(
            "`{}` is not a version, write all three numbers: `until: \"1.4.0\"`",
            until.version
        ));
    };
    match &spin.version {
        None => fail(format!(
            "spin `{}` has no version, `until` cannot work: remove it or add `{}.spinspec` with \
             `version` to the spin",
            spin.name, spin.name
        )),
        Some(own) if *own >= version => fail(format!(
            "spin `{}` is already {own}, the patch of `{}` was needed until {version}: remove it",
            spin.name, patch.class.name
        )),
        Some(_) => Ok(()),
    }
}

fn find_spin(sources: &Sources, module: &str) -> Option<usize> {
    let mut spins = sources.spins.iter();
    spins.position(|spin| spin.module == module)
}

/// There is no spin with the first name of the path.
fn no_spin<T>(sources: &Sources, own: &[Tree], ty: &TypePath) -> Result<Option<T>, Error> {
    let (first, full) = (&ty.path[0], ty.path.join("::"));
    let fail = |message| {
        let span = ty.span;
        Err(Error { span, message })
    };
    if dzyga_ir::is_builtin(first) {
        return fail(format!(
            "`{full}` is a part of the language, it cannot be patched"
        ));
    }
    if own.iter().any(|tree| !level(&tree.body, first).is_empty()) {
        return fail(format!(
            "`{full}` is in the project itself, change its code there"
        ));
    }
    if sources.patches.is_shared {
        return Ok(None);
    }
    Err(unknown_spin(sources, first, ty.span))
}

fn unknown_spin(sources: &Sources, module: &str, span: Span) -> Error {
    let modules = sources.spins.iter().map(|spin| &spin.module);
    let hint = did_you_mean(module, modules.map(String::as_str));
    Error {
        span,
        message: format!("the program has no spin with module `{module}`{hint}"),
    }
}

fn did_you_mean<'a>(name: &str, known: impl Iterator<Item = &'a str>) -> String {
    let found = similar(name, known);
    found.map_or(String::new(), |name| format!(". Did you mean `{name}`?"))
}

/// Patches in the texts starting with the number `first` for spins that the program does not have.
/// The errors tell about them.
pub fn foreign(sources: &Sources, first: usize) -> Vec<(String, Error)> {
    let files = sources.files()[first..].iter();
    let files = files.filter(|file| file.spin.is_none() && has_patch(&file.text));
    let mut found = Vec::new();
    for file in files {
        let Ok(tree) = dzyga_syntax::parse_at(&file.text, file.start) else {
            continue;
        };
        for (_, patch) in patches(&tree) {
            let module = &patch.ty.path[0];
            if find_spin(sources, module).is_none() && !dzyga_ir::is_builtin(module) {
                let error = unknown_spin(sources, module, patch.ty.span);
                found.push((module.clone(), error));
            }
        }
    }
    found
}

fn trees_of(raw: &Raw, spin: usize) -> &[Tree] {
    let found = raw.iter().find(|(number, _)| *number == spin);
    found.map_or(&[], |(_, trees)| trees)
}

/// What a patch fixes: a type, or all parts of a module.
enum Target<'a> {
    Class(&'a Class, String, &'a [Tree]),
    Module(Vec<&'a Module>, String, &'a [Tree]),
}

/// The declarations with this name in a body.
fn level<'a>(body: &'a [Expr], name: &str) -> Vec<&'a Expr> {
    let found = body.iter().filter(|expr| match &expr.kind {
        ExprKind::Class(class) => class.name == name,
        ExprKind::Enum(declared) => declared.name == name,
        ExprKind::Module(module) => module.name == name,
        ExprKind::Config(config) => config.class.name == name,
        ExprKind::Table(table) => table.name == name,
        ExprKind::Assign { target, .. } => {
            matches!(&target.kind, ExprKind::Const(own) if own == name)
        }
        _ => false,
    });
    found.collect()
}

fn inside(expr: &Expr) -> &[Expr] {
    match &expr.kind {
        ExprKind::Module(module) => &module.body,
        ExprKind::Class(class) => &class.items,
        _ => &[],
    }
}

/// Everything with this full name. If there is nothing, the number of the first wrong name and what
/// is around it.
fn find<'a>(trees: &'a [Tree], path: &[String]) -> Result<Vec<&'a Expr>, (usize, Vec<&'a [Expr]>)> {
    let mut bodies: Vec<&[Expr]> = trees.iter().map(|tree| &*tree.body).collect();
    let mut found = Vec::new();
    for (at, name) in path.iter().enumerate() {
        found = bodies.iter().flat_map(|body| level(body, name)).collect();
        if found.is_empty() {
            return Err((at, bodies));
        }
        bodies = found.iter().map(|expr| inside(expr)).collect();
    }
    Ok(found)
}

fn find_target<'a>(spin: &Spin, trees: &'a [Tree], ty: &TypePath) -> Result<Target<'a>, Error> {
    let fail = |message| {
        let span = ty.span;
        Err(Error { span, message })
    };
    let found = match find(trees, &ty.path) {
        Ok(found) => found,
        Err((at, around)) => {
            let names = around
                .into_iter()
                .flatten()
                .filter_map(|expr| name_of(expr));
            let hint = did_you_mean(&ty.path[at], names);
            let name = ty.path[..=at].join("::");
            return fail(format!("spin `{}` has no `{name}`{hint}", spin.name));
        }
    };
    let name = ty.path.join("::");
    match &found[0].kind {
        ExprKind::Class(class) if class.kind != ClassKind::Error => {
            Ok(Target::Class(class, name, trees))
        }
        ExprKind::Module(_) => {
            let parts = found.iter().filter_map(|expr| match &expr.kind {
                ExprKind::Module(module) => Some(&**module),
                _ => None,
            });
            Ok(Target::Module(parts.collect(), name, trees))
        }
        _ => fail(format!("`{name}` cannot be patched: {ONLY_THESE}")),
    }
}

fn name_of(expr: &Expr) -> Option<&str> {
    match &expr.kind {
        ExprKind::Class(class) => Some(&class.name),
        ExprKind::Module(module) => Some(&module.name),
        _ => None,
    }
}

impl<'a> Target<'a> {
    fn name(&self) -> &str {
        match self {
            Self::Class(_, name, _) | Self::Module(_, name, _) => name,
        }
    }

    fn internals(&self) -> impl Iterator<Item = usize> {
        let (Self::Class(_, _, trees) | Self::Module(_, _, trees)) = self;
        trees.iter().flat_map(|tree| tree.internals.iter().copied())
    }

    /// `Http::Client#read_body`, `Http::Client.open` or `Http.get`
    fn full_name(&self, method: &str, on_class: bool) -> String {
        let is_module = matches!(self, Self::Module(..));
        let dot = if on_class || is_module { '.' } else { '#' };
        format!("{}{dot}{method}", self.name())
    }

    fn methods(&self) -> Vec<&'a str> {
        match self {
            Self::Class(class, ..) => methods(class),
            Self::Module(parts, ..) => {
                let body = parts.iter().flat_map(|part| &part.body);
                let functions = body.filter_map(|expr| match &expr.kind {
                    ExprKind::Def(def) => Some(&*def.name),
                    _ => None,
                });
                functions.collect()
            }
        }
    }

    fn method(&self, sources: &Sources, name: &str, on_class: bool) -> Option<Original<'a>> {
        let (def, span, private, is_abstract) = match self {
            Self::Class(class, ..) => {
                let mut methods = class.methods.iter();
                let method =
                    methods.find(|one| one.def.name == name && one.on_class == on_class)?;
                let is_private = method.private.is_some();
                (&method.def, method.span, is_private, method.is_abstract)
            }
            Self::Module(parts, ..) => {
                let mut body = parts.iter().flat_map(|part| &part.body);
                let found = body.find_map(|expr| match &expr.kind {
                    ExprKind::Def(def) if def.name == name => Some((&**def, expr.span)),
                    _ => None,
                });
                let (def, span) = found.filter(|_| !on_class)?;
                (def, span, false, false)
            }
        };
        let is_internal = self.internals().any(|start| start == span.start);
        Some(Original {
            name: self.full_name(name, on_class),
            start: first_line(sources, def, span),
            at: span.start,
            end: span.end,
            def,
            is_private: private,
            is_internal,
            is_abstract,
        })
    }

    /// What the parser needs. Macros can add fields and methods, so `trees` are the ones after them.
    fn patched(&self, trees: &[Tree], path: &[String]) -> Patched {
        let modules = (0..path.len()).take_while(|count| {
            let found = find(trees, &path[..=*count]);
            found.is_ok_and(|found| matches!(found[0].kind, ExprKind::Module(_)))
        });
        let modules = modules.count();
        let full = find(trees, path).ok();
        let class = full.and_then(|found| match &found[0].kind {
            ExprKind::Class(class) => Some(&**class),
            _ => None,
        });
        let Some(class) = class else {
            return Patched {
                kind: None,
                modules,
                fields: Vec::new(),
                methods: self.methods().into_iter().map(String::from).collect(),
                includes: Vec::new(),
                parent: None,
            };
        };
        Patched {
            kind: Some(class.kind),
            modules,
            fields: class
                .fields
                .iter()
                .map(|field| field.name.clone())
                .collect(),
            methods: methods(class).into_iter().map(String::from).collect(),
            includes: class.includes.clone(),
            parent: class
                .parent
                .as_ref()
                .and_then(|parent| parent.path.last().cloned()),
        }
    }
}

fn methods(class: &Class) -> Vec<&str> {
    let methods = class.methods.iter().map(|method| &*method.def.name);
    methods
        .filter(|name| !dzyga_syntax::is_hidden(name))
        .collect()
}

/// The start of the line with `def`, or with the first decorator above it.
fn first_line(sources: &Sources, def: &Def, span: Span) -> usize {
    let first = def.decorators.first().map_or(span, |first| first.span);
    let file = sources.file(first.start);
    let before = &file.text[..first.start - file.start];
    file.start + before.rfind('\n').map_or(0, |at| at + 1)
}

/// Why there is no such method.
fn no_method(
    sources: &Sources,
    (raw, expanded): (&Raw, &[Tree]),
    target: &Target,
    patch: &Patch,
    method: &Method,
    spin: &str,
) -> Error {
    let (name, on_class) = (&method.def.name, method.on_class);
    let full = target.full_name(name, on_class);
    let error = |message| Error {
        span: method.def.name_span,
        message,
    };
    if on_class && matches!(target, Target::Module(..)) {
        return error(format!(
            "`self.` is not needed in a module, write `def {name}`"
        ));
    }
    if target.method(sources, name, !on_class).is_some() {
        let (is, other) = if on_class {
            ("a method of an object", format!("def {name}"))
        } else {
            ("a method of the type itself", format!("def self.{name}"))
        };
        return error(format!("`{name}` is {is}, write `{other}`"));
    }
    if let Target::Class(class, _, trees) = target
        && let Some(owner) = owner_above(class, &patch.ty.path, trees, name, on_class)
    {
        return error(format!(
            "`{full}` is declared in `{owner}`, write `patch {owner}`"
        ));
    }
    let everything = raw.iter().flat_map(|(_, trees)| trees).chain(expanded);
    let mut extends = everything.flat_map(|tree| &tree.body);
    let is_extended = extends.any(|expr| match &expr.kind {
        ExprKind::Extend(extend) => {
            extend.ty.path == patch.ty.path && methods(&extend.class).contains(&&**name)
        }
        _ => false,
    });
    if is_extended {
        return error(format!("`{full}` is from `extend`, it cannot be patched"));
    }
    let made = find(expanded, &patch.ty.path).unwrap_or_default();
    let is_made = made.iter().any(|expr| match &expr.kind {
        ExprKind::Class(class) => methods(class).contains(&&**name),
        ExprKind::Module(module) => module
            .body
            .iter()
            .any(|expr| matches!(&expr.kind, ExprKind::Def(def) if def.name == *name)),
        _ => false,
    });
    if is_made {
        return error(format!("`{full}` is made by a macro, it cannot be patched"));
    }
    let hint = did_you_mean(name, target.methods().into_iter());
    error(format!("spin `{spin}` has no `{full}`{hint}"))
}

/// The parent or the mixin of the same spin that has the method.
fn owner_above(
    class: &Class,
    path: &[String],
    trees: &[Tree],
    name: &str,
    on_class: bool,
) -> Option<String> {
    let mut seen = HashSet::new();
    let mut next = vec![(class, path.to_vec())];
    while let Some((class, path)) = next.pop() {
        if !seen.insert(path.clone()) {
            continue;
        }
        if seen.len() > 1 {
            let mut methods = class.methods.iter();
            if methods.any(|one| one.def.name == name && one.on_class == on_class) {
                return Some(path.join("::"));
            }
        }
        let mixins = class.includes.iter().map(|include| &include.mixin);
        for above in class.parent.iter().chain(mixins) {
            let above = above.clone().in_file().path;
            // From the closest body to the top.
            let found = (0..path.len()).rev().find_map(|count| {
                let full = [&path[..count], &above[..]].concat();
                let found = find(trees, &full).ok()?;
                match &found[0].kind {
                    ExprKind::Class(class) => Some((&**class, full)),
                    _ => None,
                }
            });
            next.extend(found);
        }
    }
    None
}

/// The new method in the same form as the old one.
fn patched<'a>(sources: &Sources, method: &'a Method) -> Original<'a> {
    let start = method.private.unwrap_or(method.span).start;
    let file = sources.file(start);
    let before = file.text[..method.span.start - file.start].trim_end();
    Original {
        name: String::new(),
        def: &method.def,
        start,
        at: method.span.start,
        end: method.span.end,
        is_private: method.private.is_some(),
        is_internal: before.ends_with("internal"),
        is_abstract: false,
    }
}

impl Original<'_> {
    fn text<'s>(&self, sources: &'s Sources, start: usize) -> &'s str {
        let file = sources.file(start);
        &file.text[start - file.start..self.end - file.start]
    }

    /// The first line of the method, it can take several lines of the text.
    fn first_tokens(&self, sources: &Sources) -> Vec<Token> {
        let tokens = lex(self.text(sources, self.at)).tokens;
        let mut open = 0_usize;
        let mut header: Vec<Token> = Vec::new();
        for token in tokens {
            match &token.kind {
                TokenKind::Comment(_) => continue,
                TokenKind::Newline => {
                    let last = header.last().map(|token| &token.kind);
                    if open == 0 && last != Some(&TokenKind::Op(Op::Comma)) {
                        break;
                    }
                    continue;
                }
                TokenKind::Op(Op::LParen | Op::LBracket | Op::LBrace) => open += 1,
                TokenKind::Op(Op::RParen | Op::RBracket | Op::RBrace) => {
                    open = open.saturating_sub(1);
                    if header.last().map(|token| &token.kind) == Some(&TokenKind::Op(Op::Comma)) {
                        header.pop();
                    }
                }
                // `rust def`
                TokenKind::Name(word) if header.is_empty() && word == "rust" => continue,
                _ => {}
            }
            header.push(token);
        }
        header
    }

    /// What a patch has to keep.
    fn header(&self, sources: &Sources) -> (bool, bool, Vec<String>) {
        let words = words_of(&self.first_tokens(sources), false);
        (self.is_private, self.is_internal, words)
    }

    fn marks(&self) -> &'static str {
        match (self.is_private, self.is_internal) {
            (true, _) => "private ",
            (_, true) => "internal ",
            _ => "",
        }
    }

    fn shown_header(&self, sources: &Sources) -> String {
        let tokens = self.first_tokens(sources);
        let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
            return String::new();
        };
        let text = &self.text(sources, self.at)[first.span.start..last.span.end];
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        format!("{}{}", self.marks(), lines.join(" "))
    }

    /// The whole method, its first line has no spaces in front.
    pub fn code(&self, sources: &Sources) -> String {
        without_indent(self.text(sources, self.start))
    }

    /// The code for a new patch: with the comment above it. `rust def` stays where it is, so its
    /// body calls it.
    pub fn draft(&self, sources: &Sources) -> String {
        let file = sources.file(self.start);
        let mut start = self.start - file.start;
        while let Some(end) = start.checked_sub(1) {
            let above = file.text[..end].rfind('\n').map_or(0, |at| at + 1);
            let is_dynamic = file
                .dynamic
                .is_some_and(|line| line.start == file.start + above);
            if !file.text[above..end].trim_start().starts_with('#') || is_dynamic {
                break;
            }
            start = above;
        }
        let comment = without_indent(&file.text[start..self.start - file.start]);
        let mut comment = comment.trim_end().to_string();
        if !comment.is_empty() {
            comment.push('\n');
        }
        if self.def.rust().is_some() {
            return format!("{comment}{}\n  original\nend", self.shown_header(sources));
        }
        let def = self.at - file.start;
        let line = file.text[..def].rfind('\n').map_or(0, |at| at + 1);
        // `private` can be on its own line above.
        let is_marked = file.text[line..def].contains(self.marks().trim_end());
        let marks = if is_marked { "" } else { self.marks() };
        let (above, below) = file.text[..self.end - file.start].split_at(def);
        let above = &above[self.start - file.start..];
        format!(
            "{comment}{}",
            without_indent(&format!("{above}{marks}{below}"))
        )
    }
}

/// The text without the spaces that its first line starts with.
fn without_indent(text: &str) -> String {
    let indent = text.len() - text.trim_start_matches([' ', '\t']).len();
    let lines = text.lines().map(|line| {
        let spaces = line.len() - line.trim_start_matches([' ', '\t']).len();
        line[spaces.min(indent)..].trim_end()
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// The patches of a project and the code that they stand instead of, for `Spinfile.lock`.
#[derive(Default)]
pub struct Current {
    pub methods: Vec<LockedPatch>,
    /// Patched methods that are not found, `Http::Client#read_body` and `Http::Client.read_body`.
    pub lost: Vec<String>,
    /// Some file cannot be read, and there can be other patches.
    pub is_broken: bool,
}

/// Finds the code of the patched methods. Nothing is run, and nothing is checked.
pub fn current(sources: &Sources, raw: &Raw, trees: &[Tree]) -> Current {
    let mut current = Current::default();
    for (_, patch) in trees.iter().flat_map(|tree| patches(&tree.body)) {
        let spin = find_spin(sources, &patch.ty.path[0]);
        let target = spin.and_then(|number| {
            find_target(&sources.spins[number], trees_of(raw, number), &patch.ty).ok()
        });
        for method in &patch.class.methods {
            let name = &method.def.name;
            let target = target.as_ref();
            let original = target.and_then(|target| target.method(sources, name, method.on_class));
            match original {
                Some(original) => current.methods.push(LockedPatch {
                    code: original.code(sources),
                    name: original.name,
                }),
                None => {
                    let ty = &patch.class.name;
                    let names = ['.', '#'].map(|dot| format!("{ty}{dot}{name}"));
                    current.lost.extend(names);
                }
            }
        }
    }
    current
}

/// A method for `dzyga patch`.
pub struct Draft {
    /// `Http::Client`
    pub ty: String,
    pub code: LockedPatch,
    /// The method for the file of the patch.
    pub text: String,
    /// Types are not checked in the file of the spin.
    pub is_dynamic: bool,
}

/// Finds a method by a name like `Http::Client#read_body` in the spin with this number.
pub fn draft(sources: &Sources, raw: &Raw, spin: usize, name: &str) -> Result<Draft, String> {
    let (ty, method, is_object) = split_name(name).ok_or("this is not a name of a method")?;
    let spin_info = &sources.spins[spin];
    let path: Vec<String> = ty.split("::").map(String::from).collect();
    if path[0] != spin_info.module {
        return Err(format!(
            "`{ty}` is not in spin `{}`, all its code is in `{}`",
            spin_info.name, spin_info.module
        ));
    }
    let span = Span { start: 0, end: 0 };
    let target = find_target(spin_info, trees_of(raw, spin), &TypePath { path, span });
    let target = target.map_err(|error| error.message)?;
    let on_class = !is_object && matches!(target, Target::Class(..));
    let full = target.full_name(method, on_class);
    let original = target.method(sources, method, on_class);
    let Some(original) = original.filter(|original| original.name == name) else {
        let hint = did_you_mean(method, target.methods().into_iter());
        return Err(format!("spin `{}` has no `{name}`{hint}", spin_info.name));
    };
    if original.is_abstract {
        return Err(format!("`{full}` has no body, there is nothing to patch"));
    }
    if on_class && method == "new" {
        return Err("not supported yet: a patch for `def self.new`".into());
    }
    Ok(Draft {
        ty: ty.into(),
        text: original.draft(sources),
        is_dynamic: sources.file(original.start).dynamic.is_some(),
        code: LockedPatch {
            code: original.code(sources),
            name: original.name,
        },
    })
}

/// The type, the method and whether it is a method of an object.
pub fn split_name(name: &str) -> Option<(&str, &str, bool)> {
    let (ty, method, is_object) = match name.split_once('#') {
        Some((ty, method)) => (ty, method, true),
        None => {
            let (ty, method) = name.split_once('.')?;
            (ty, method, false)
        }
    };
    let is_type = |name: &str| name.starts_with(|c: char| c.is_uppercase());
    (ty.split("::").all(is_type) && !method.is_empty()).then_some((ty, method, is_object))
}

/// Patched methods of the program in the order of the files.
pub fn list(trees: &[Tree]) -> Vec<(Span, String)> {
    let mut found = Vec::new();
    for (_, patch) in trees.iter().flat_map(|tree| patches(&tree.body)) {
        let until = patch.until.as_ref();
        let until = until.map_or(String::new(), |until| format!(", until {}", until.version));
        for method in &patch.class.methods {
            let is_object = !method.on_class && !patch.is_module;
            let dot = if is_object { '#' } else { '.' };
            let name = format!("{}{dot}{}{until}", patch.class.name, method.def.name);
            found.push((method.private.unwrap_or(method.span), name));
        }
    }
    found
}
