//! What the modules, types and files of a program declare, and what a name means in the code of a
//! macro: it is looked up where the `quote` is written, and only then where the macro was called.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::lexer::lex_as;
use crate::parser::TEST_WORDS;
use crate::{StrPart, Token, TokenKind};

/// The first name of a path that only the code of macros has: the module of any spin or a name
/// directly in a file of the project. It looks like `::` for a person.
pub const ANYWHERE: &str = "\u{E000}0";
/// The same for a name of the language itself.
pub const LANGUAGE: &str = "\u{E000}1";

/// The built-in functions that have a full name: `Kernel.puts`.
pub const KERNEL_FUNCTIONS: &[&str] = &["puts", "gets", "exit", "loop", "dbg", "marks"];
/// Other names that mean something without a declaration.
const WORDS: &[&str] = &[
    "panic",
    "debugger",
    "test",
    "assert_raises",
    "compile_error",
    "build",
    "build_list",
    "raise",
];

/// Whether the path starts from the top: `::Http`.
pub fn is_root(name: &str) -> bool {
    name.is_empty() || name == ANYWHERE || name == LANGUAGE
}

/// What stands directly in a module, a type or the files of the project.
#[derive(Clone, Debug, Default)]
pub struct BodyNames {
    pub is_module: bool,
    /// Functions, and for a type its methods and fields. `true` if a person wrote it, `false` if a
    /// macro did.
    pub functions: HashMap<String, bool>,
    /// Constants, types and modules.
    pub constants: HashSet<String>,
    /// The macros of a module and of files.
    pub macros: HashMap<String, usize>,
    /// The decorators of a module and of files. `true` if only its own package sees it.
    pub decorators: HashMap<String, bool>,
    /// The parent of a class.
    pub parent: Option<Vec<String>>,
    pub includes: Vec<Vec<String>>,
    /// Whether macros are called here: they can declare anything.
    pub has_calls: bool,
}

/// Where a macro is declared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Home {
    /// The modules around, and for a macro of a mixin the mixin too.
    pub path: Vec<String>,
    /// The spin of the code.
    pub spin: Option<usize>,
    /// Where its file starts.
    pub file: usize,
    pub in_mixin: bool,
    /// Whether only its own package sees it.
    pub is_internal: bool,
}

/// A macro and its full name.
pub type Used = (usize, String);

#[derive(Clone, Debug, Default)]
pub struct Names {
    /// By the full path, files have an empty one. The module of a spin has a name that nothing
    /// else has, so there is no number of the spin here.
    pub bodies: HashMap<Vec<String>, BodyNames>,
    /// The spin of a module.
    pub spins: HashMap<String, usize>,
    /// The names of spins.
    pub spin_names: Vec<String>,
    /// The spins that every spin uses.
    pub uses: Vec<Vec<usize>>,
    /// The same for the project.
    pub own_uses: Vec<usize>,
    /// By the numbers of macros.
    pub homes: Vec<Home>,
    /// Macros from `use` by the start of the file.
    pub used: HashMap<usize, HashMap<String, Vec<Used>>>,
    /// The modules of decorators from `use`, also by the start of the file.
    pub used_decorators: HashMap<usize, HashMap<String, Vec<Vec<String>>>>,
    /// Whether the language has such a type or a module.
    pub in_language: Option<fn(&str) -> bool>,
}

/// Where the code stands.
#[derive(Clone, Copy, Debug)]
pub struct Place<'a> {
    pub path: &'a [String],
    pub spin: Option<usize>,
    pub file: usize,
}

/// What a name with a small letter means where a `quote` is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Meaning {
    Macro(usize),
    /// Several `use` give it: their full names.
    Several(Vec<String>),
    /// The function of this module, or of the files if the path is empty.
    Function(Vec<String>),
    /// A built-in function with a full name.
    Kernel,
    /// A word of the language or a method of the mixin: it is read as usual.
    Usual,
}

/// The module or the constant that a path means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Here(Vec<String>),
    Language,
    /// The spin is in the program, but the code does not use it.
    Hidden(usize),
    /// Some class around has an ancestor that is not known.
    Unclear,
    Nowhere,
}

/// How long a chain of ancestors can be: classes may inherit each other in a circle.
const MAX_ANCESTORS: usize = 100;

impl Names {
    pub fn home(&self, id: usize) -> Place<'_> {
        let home = &self.homes[id];
        Place {
            path: &home.path,
            spin: home.spin,
            file: home.file,
        }
    }

    /// Whether code of this package cannot call the macro.
    pub fn is_closed(&self, id: usize, spin: Option<usize>) -> bool {
        self.homes[id].is_internal && self.homes[id].spin != spin
    }

    /// The name of the package of the macro.
    pub fn package_of(&self, id: usize) -> Option<&str> {
        self.homes[id].spin.map(|spin| &*self.spin_names[spin])
    }

    /// The names directly in files that code of this package sees.
    fn at_top(&self, spin: Option<usize>, name: &str) -> Found {
        let uses = match spin {
            Some(spin) => &self.uses[spin],
            None => &self.own_uses,
        };
        if let Some(known) = self.spins.get(name) {
            return if spin == Some(*known) || uses.contains(known) {
                Found::Here(vec![name.to_string()])
            } else {
                Found::Hidden(*known)
            };
        }
        let files = self.bodies.get(&[][..]);
        if spin.is_none() && files.is_some_and(|files| files.constants.contains(name)) {
            return Found::Here(vec![name.to_string()]);
        }
        if self.in_language.is_some_and(|has| has(name)) {
            return Found::Language;
        }
        Found::Nowhere
    }

    /// What a name with a capital letter means here.
    pub fn constant(&self, place: Place, name: &str) -> Found {
        self.constant_around(place, name, 0)
    }

    fn constant_around(&self, place: Place, name: &str, depth: usize) -> Found {
        for count in (1..=place.path.len()).rev() {
            let path = &place.path[..count];
            let Some(body) = self.bodies.get(path) else {
                continue;
            };
            if body.constants.contains(name) {
                return Found::Here(with(path, name));
            }
            if let Some(parent) = &body.parent {
                match self.inherited(path, parent, place, name, depth) {
                    Found::Nowhere => {}
                    found => return found,
                }
            }
        }
        self.at_top(place.spin, name)
    }

    /// The same for the ancestors of the class `path`.
    fn inherited(
        &self,
        path: &[String],
        parent: &[String],
        place: Place,
        name: &str,
        depth: usize,
    ) -> Found {
        if depth > MAX_ANCESTORS {
            return Found::Unclear;
        }
        let around = Place {
            path: &path[..path.len() - 1],
            ..place
        };
        let Found::Here(parent) = self.path_from(around, parent, depth + 1) else {
            return Found::Unclear;
        };
        let Some(body) = self.bodies.get(&parent) else {
            return Found::Unclear;
        };
        if body.constants.contains(name) {
            return Found::Here(with(&parent, name));
        }
        match &body.parent {
            Some(next) => self.inherited(&parent, next, place, name, depth + 1),
            None => Found::Nowhere,
        }
    }

    /// What a path means here: `Http::Client`, `::Http`.
    pub fn path(&self, place: Place, path: &[String]) -> Found {
        self.path_from(place, path, 0)
    }

    fn path_from(&self, place: Place, path: &[String], depth: usize) -> Found {
        let Some((first, rest)) = path.split_first() else {
            return Found::Nowhere;
        };
        let (first, rest) = match &**first {
            LANGUAGE => return Found::Language,
            root if is_root(root) => {
                let Some((name, rest)) = rest.split_first() else {
                    return Found::Here(Vec::new());
                };
                let found = if root == ANYWHERE {
                    Found::Here(vec![name.clone()])
                } else {
                    self.at_top(place.spin, name)
                };
                (found, rest)
            }
            name => (self.constant_around(place, name, depth), rest),
        };
        let Found::Here(mut found) = first else {
            return first;
        };
        for name in rest {
            let has = self.bodies.get(&found);
            if !has.is_some_and(|body| body.constants.contains(name)) {
                return Found::Nowhere;
            }
            found.push(name.clone());
        }
        Found::Here(found)
    }

    /// Whether the type has a method or a field with this name, its own or from an ancestor or a
    /// mixin. `None` if something in the chain is not known. `by_hand`: what macros have made does
    /// not count.
    pub fn has_member(&self, place: Place, name: &str, by_hand: bool) -> Option<bool> {
        self.member(place, name, by_hand, 0)
    }

    fn member(&self, place: Place, name: &str, by_hand: bool, depth: usize) -> Option<bool> {
        let body = self.bodies.get(place.path)?;
        if let Some(is_written) = body.functions.get(name)
            && (*is_written || !by_hand)
        {
            return Some(true);
        }
        if depth > MAX_ANCESTORS {
            return None;
        }
        let around = Place {
            path: &place.path[..place.path.len().saturating_sub(1)],
            ..place
        };
        let mut is_known = true;
        for next in body.parent.iter().chain(&body.includes) {
            let found = match self.path(around, next) {
                Found::Here(path) => {
                    let next = Place {
                        path: &path,
                        ..place
                    };
                    self.member(next, name, by_hand, depth + 1)
                }
                _ => None,
            };
            match found {
                Some(true) => return Some(true),
                Some(false) => {}
                None => is_known = false,
            }
        }
        is_known.then_some(false)
    }

    /// The function or the macro with this name in the modules around and in the files of the
    /// project. `by_hand`: functions that macros have made do not count.
    pub fn around(&self, place: Place, name: &str, by_hand: bool) -> Option<Meaning> {
        for count in (0..=place.path.len()).rev() {
            if count == 0 && place.spin.is_some() {
                break;
            }
            let path = &place.path[..count];
            let Some(body) = self.bodies.get(path) else {
                continue;
            };
            if !(body.is_module || count == 0) {
                continue;
            }
            if let Some(id) = body.macros.get(name) {
                return Some(Meaning::Macro(*id));
            }
            if let Some(is_written) = body.functions.get(name)
                && (*is_written || !by_hand)
            {
                return Some(Meaning::Function(path.to_vec()));
            }
        }
        None
    }

    /// The closest macro with this name in the modules around and in the files of the project.
    pub fn own_macro(&self, place: Place, name: &str) -> Option<usize> {
        let last = usize::from(place.spin.is_some());
        let mut counts = (last..=place.path.len()).rev();
        counts.find_map(|count| {
            let body = self.bodies.get(&place.path[..count])?;
            body.macros.get(name).copied()
        })
    }

    /// The macro that `use` in this file gives.
    pub fn from_use(&self, file: usize, name: &str) -> Option<Meaning> {
        let found = self.used.get(&file)?.get(name)?;
        Some(match &found[..] {
            [(id, _)] => Meaning::Macro(*id),
            several => Meaning::Several(several.iter().map(|(_, name)| name.clone()).collect()),
        })
    }

    /// What a name in a `quote` of this macro means there. `of_mixin` are the macros that its mixin
    /// sees.
    pub fn at_home(
        &self,
        id: usize,
        written: &str,
        of_mixin: Option<&HashMap<String, usize>>,
    ) -> Option<Meaning> {
        let home = self.home(id);
        let name = written.strip_suffix('!').unwrap_or(written);
        if self.homes[id].in_mixin {
            if let Some(id) = of_mixin.and_then(|macros| macros.get(name)) {
                return Some(Meaning::Macro(*id));
            }
            if self.has_member(home, name, false) == Some(true) {
                return Some(Meaning::Usual);
            }
        }
        let found = self.around(home, name, false);
        let found = found.or_else(|| self.from_use(home.file, name));
        found.or_else(|| {
            if KERNEL_FUNCTIONS.contains(&name) {
                return Some(Meaning::Kernel);
            }
            (WORDS.contains(&name) || TEST_WORDS.contains(&name)).then_some(Meaning::Usual)
        })
    }

    /// The modules of the decorator that a bare name means here, an empty path is for the files of
    /// the project. There are several only if several `use` give it.
    pub fn decorator(&self, place: Place, name: &str) -> Vec<Vec<String>> {
        let last = usize::from(place.spin.is_some());
        let own = (last..=place.path.len()).rev().find_map(|count| {
            let path = &place.path[..count];
            let body = self.bodies.get(path)?;
            body.decorators.contains_key(name).then(|| path.to_vec())
        });
        if let Some(own) = own {
            return vec![own];
        }
        let used = self.used_decorators.get(&place.file);
        let used = used.and_then(|used| used.get(name));
        used.cloned().unwrap_or_default()
    }

    /// The advice about a macro of some module that code of this package can call.
    pub fn advice(&self, spin: Option<usize>, name: &str) -> Option<String> {
        let modules = self.bodies.iter().filter(|(path, _)| !path.is_empty());
        let found = modules.filter_map(|(path, body)| {
            let id = *body.macros.get(name)?;
            let is_seen = matches!(self.at_top(spin, &path[0]), Found::Here(_));
            (is_seen && !self.is_closed(id, spin)).then_some(path)
        });
        Some(macro_advice(found.min()?, name))
    }
}

/// The end of an error about a bare name: some module has a macro called so.
pub fn macro_advice(module: &[String], name: &str) -> String {
    let module = module.join("::");
    format!(
        ". There is also macro `{module}.{name}`: write its full name or `use {module}` in the file"
    )
}

/// The error about a decorator that several `use` give.
pub fn several_decorators(name: &str, modules: &[Vec<String>]) -> String {
    let full = modules.iter();
    let full: Vec<String> = full
        .map(|module| format!("`@{}.{name}`", module.join("::")))
        .collect();
    format!(
        "several `use` have decorator `{name}`, write its full name: {}",
        full.join(" or ")
    )
}

fn with(path: &[String], name: &str) -> Vec<String> {
    let mut path = path.to_vec();
    path.push(name.to_string());
    path
}

/// Which macro wrote a name in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Origin {
    /// The number of the macro.
    pub id: usize,
    /// The step and the number of the call in it.
    pub call: (usize, usize),
}

/// The names of the text that macros wrote, by the places where they start.
pub type Origins = Rc<HashMap<usize, Origin>>;

/// Where names start in a text that begins at `base`, also inside strings.
pub fn name_places(text: &str, base: usize) -> Vec<usize> {
    fn add(tokens: &[Token], found: &mut Vec<usize>) {
        for token in tokens {
            match &token.kind {
                TokenKind::Name(_) | TokenKind::Const(_) => found.push(token.span.start),
                TokenKind::Str { tag, parts } => {
                    found.extend(tag.is_some().then_some(token.span.start));
                    for part in parts {
                        if let StrPart::Code(tokens) = part {
                            add(tokens, found);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut found = Vec::new();
    add(&lex_as(text, base, true).tokens, &mut found);
    found
}
