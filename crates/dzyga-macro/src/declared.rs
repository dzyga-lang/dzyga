//! What is declared in the program: macros, who sees them and names they cannot have.

use std::collections::{HashMap, HashSet};

use dzyga_syntax::ast::{Class, ClassKind, Expr, ExprKind, Macro};
use dzyga_syntax::{Error, Known, Tree};

/// Names that mean something else in a program.
const TAKEN: &[&str] = &[
    "puts",
    "panic",
    "exit",
    "gets",
    "dbg",
    "loop",
    "assert",
    "assert_raises",
    "compile_error",
    "test",
    "describe",
    "context",
    "it",
    "let",
    "before",
    "after",
    "stub",
    "error",
    "private",
    "writable",
    "lazy",
    "abstract",
    "extend",
    "use",
    "decorator",
];
/// A macro runs before the program, so it has nobody to talk to.
const ONLY_IN_PROGRAM: &[&str] = &["puts", "gets", "exit", "ARGS", "Log"];

/// Everything that the files declare.
#[derive(Clone, Default)]
pub struct Declared {
    pub macros: Vec<Macro>,
    /// Macros declared directly in files.
    files: HashMap<String, usize>,
    types: HashMap<Vec<String>, TypeText>,
    /// Functions directly in files.
    functions: HashSet<String>,
    /// Constants, types and modules directly in files.
    constants: HashSet<String>,
}

/// What a class, a struct or a mixin has in its text.
#[derive(Clone, Default)]
struct TypeText {
    includes: Vec<Vec<String>>,
    macros: HashMap<String, usize>,
}

impl Declared {
    /// Adds what these files have. `vars` are variables that already exist.
    pub fn add(&mut self, trees: &[Tree], vars: &[String]) -> Result<(), Vec<Error>> {
        let first = self.macros.len();
        let mut errors = Vec::new();
        for tree in trees {
            self.add_body(&tree.body, &mut Vec::new(), &mut errors);
        }
        for declared in &self.macros[first..] {
            if self.functions.contains(&declared.name) || vars.contains(&declared.name) {
                errors.push(Error {
                    span: declared.name_span,
                    message: format!(
                        "`{}` already exists, choose another name for the macro",
                        declared.name
                    ),
                });
            }
            errors.extend(self.wrong_names(declared));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn add_body(&mut self, body: &[Expr], path: &mut Vec<String>, errors: &mut Vec<Error>) {
        for expr in body {
            let name = match &expr.kind {
                ExprKind::Def(def) => {
                    if path.is_empty() {
                        self.functions.insert(def.name.clone());
                    }
                    continue;
                }
                ExprKind::Macro(declared) => {
                    if let Some(id) = self.add_macro(declared, errors) {
                        let old = self.files.insert(declared.name.clone(), id);
                        errors.extend(old.map(|_| repeated(declared, "")));
                    }
                    continue;
                }
                ExprKind::Class(class) => {
                    self.add_class(class, path, errors);
                    &class.name
                }
                ExprKind::Module(module) => {
                    path.push(module.name.clone());
                    self.add_body(&module.body, path, errors);
                    path.pop();
                    &module.name
                }
                ExprKind::Enum(declared) => &declared.name,
                ExprKind::Assign { target, .. } => match &target.kind {
                    ExprKind::Const(name) => name,
                    _ => continue,
                },
                _ => continue,
            };
            if path.is_empty() {
                self.constants.insert(name.clone());
            }
        }
    }

    fn add_class(&mut self, class: &Class, path: &mut Vec<String>, errors: &mut Vec<Error>) {
        path.push(class.name.clone());
        let includes = class.includes.iter();
        let mut text = TypeText {
            includes: includes.map(|include| include.mixin.path.clone()).collect(),
            macros: HashMap::new(),
        };
        if class.kind == ClassKind::Mixin {
            for item in &class.items {
                if let ExprKind::Macro(declared) = &item.kind
                    && let Some(id) = self.add_macro(declared, errors)
                {
                    let old = text.macros.insert(declared.name.clone(), id);
                    errors.extend(old.map(|_| repeated(declared, " in this mixin")));
                }
            }
        } else {
            self.add_body(&class.items, path, errors);
        }
        self.types.insert(path.clone(), text);
        path.pop();
    }

    fn add_macro(&mut self, declared: &Macro, errors: &mut Vec<Error>) -> Option<usize> {
        let name = &declared.name;
        if TAKEN.contains(&name.as_str()) {
            errors.push(Error {
                span: declared.name_span,
                message: format!(
                    "`{name}` is a word of the language, choose another name for the macro"
                ),
            });
            return None;
        }
        self.macros.push(declared.clone());
        Some(self.macros.len() - 1)
    }

    /// Names in the body of a macro that only the program can use.
    fn wrong_names(&self, declared: &Macro) -> Vec<Error> {
        let names = declared.outside.iter().filter_map(|(name, span)| {
            let plain = name.strip_suffix('!').unwrap_or(name);
            let message = if ONLY_IN_PROGRAM.contains(&plain) {
                format!("`{plain}` is not allowed in a macro: its code runs before the program")
            } else if self.functions.contains(plain) {
                format!("not supported yet: function `{plain}` of the program in the code of a macro")
            } else if self.constants.contains(plain) && plain != "File" {
                format!("not supported yet: `{plain}` of the program in the code of a macro")
            } else if self.macros.iter().any(|known| known.name == plain) {
                format!("not supported yet: a call of macro `{plain}` in the code of a macro, write it in `quote`")
            } else {
                return None;
            };
            Some(Error {
                span: *span,
                message,
            })
        });
        names.collect()
    }

    /// Who sees which macro.
    pub fn known(&self) -> Known {
        let mut types = HashMap::new();
        for path in self.types.keys() {
            let mut seen = HashMap::new();
            self.see(path, &mut Vec::new(), &mut seen);
            if !seen.is_empty() {
                types.insert(path.clone(), seen);
            }
        }
        Known {
            files: self.files.clone(),
            types,
            declared: HashMap::new(),
        }
    }

    /// The macros of this type and of everything it includes. A later `include` is more important,
    /// and its own macros are more important than all of them.
    fn see<'a>(
        &'a self,
        path: &'a [String],
        around: &mut Vec<&'a [String]>,
        seen: &mut HashMap<String, usize>,
    ) {
        if around.contains(&path) {
            return;
        }
        let Some(text) = self.types.get(path) else {
            return;
        };
        around.push(path);
        for include in &text.includes {
            if let Some(mixin) = self.find(&path[..path.len() - 1], include) {
                self.see(mixin, around, seen);
            }
        }
        around.pop();
        let own = text.macros.iter();
        seen.extend(own.map(|(name, id)| (name.clone(), *id)));
    }

    /// The type called `name` in code inside these modules.
    fn find(&self, modules: &[String], name: &[String]) -> Option<&[String]> {
        (0..=modules.len()).rev().find_map(|count| {
            let path = [&modules[..count], name].concat();
            let found = self.types.get_key_value(&path);
            found.map(|(path, _)| path.as_slice())
        })
    }
}

fn repeated(declared: &Macro, place: &str) -> Error {
    Error {
        span: declared.name_span,
        message: format!("macro `{}` already exists{place}", declared.name),
    }
}
