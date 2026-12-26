//! What a spin can have directly in its files.

use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{Error, Sources, Spin, Tree};

/// Tests and what only they need.
fn is_for_tests(kind: &ExprKind) -> bool {
    matches!(
        kind,
        ExprKind::Test(_)
            | ExprKind::TestSetup(_)
            | ExprKind::Group(_)
            | ExprKind::Shared(_)
            | ExprKind::Matcher(_)
            | ExprKind::Factory(_)
    )
}

/// The project that needs the spin does not have its tests.
pub fn drop_tests(tree: &mut Tree) {
    tree.body.retain(|expr| !is_for_tests(&expr.kind));
}

/// All code of a spin is in one module. If not all its files were read, the module can be there.
pub fn check(spin: &Spin, trees: &[Tree], is_read: bool) -> Vec<Error> {
    let Spin { name, module, .. } = spin;
    let mut has_module = false;
    let mut errors = Vec::new();
    for expr in trees.iter().flat_map(|tree| &tree.body) {
        let what = match &expr.kind {
            kind if is_for_tests(kind) => continue,
            ExprKind::Module(own) if own.name == *module => {
                has_module = true;
                continue;
            }
            ExprKind::Extend(extend) if extend.name.is_none() => continue,
            ExprKind::Extend(_) => "an extension with a name cannot be in a spin",
            _ => "this cannot be directly in a file of a spin",
        };
        errors.push(Error {
            span: expr.span,
            message: format!("{what}: all code of `{name}` must be in `module {module}`"),
        });
    }
    if !has_module && errors.is_empty() && is_read {
        errors.push(Error {
            span: spin.place,
            message: format!(
                "spin `{name}` has no `module {module}`: all code of a spin must be in this module"
            ),
        });
    }
    errors
}

/// The files with these numbers and trees that have code without checks. A file with tests alone is
/// not in the program.
pub fn dynamic_files<'a>(
    sources: &'a Sources,
    files: &'a [usize],
    trees: &'a [Tree],
) -> impl Iterator<Item = usize> + 'a {
    let has_code = |tree: &Tree| tree.body.iter().any(|expr| !is_for_tests(&expr.kind));
    let files = files.iter().copied().zip(trees);
    files.filter_map(move |(file, tree)| {
        let is_dynamic = sources.files()[file].dynamic.is_some();
        (is_dynamic && has_code(tree)).then_some(file)
    })
}

/// What `allow_dynamic false` does not allow: one error for a spin.
pub fn banned_dynamic(sources: &Sources, files: &[(usize, usize)]) -> Vec<Error> {
    let mut errors = Vec::new();
    for files in files.chunk_by(|a, b| a.0 == b.0) {
        let (spin, file) = files[0];
        let Some(span) = sources.files()[file].dynamic else {
            continue;
        };
        if !sources.no_dynamic.contains(&spin) {
            continue;
        }
        let name = &sources.spins[spin].name;
        let message = format!(
            "spin `{name}` is dynamic, and the `Spinfile` of the project has `allow_dynamic false`. \
             To allow this one: `allow_dynamic false, except: [\"{name}\"]`"
        );
        errors.push(Error { span, message });
    }
    errors
}
