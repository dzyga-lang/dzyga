//! What a spin can have directly in its files.

use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{Error, Spin, Tree};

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
