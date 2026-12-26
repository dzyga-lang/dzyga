//! Methods from `extend` that are found at run time: the receiver is in a dynamic file, or only its
//! mixin is known.

use dzyga_ir::{
    ClassId, Method, Package, Program, Target, closed_extension, extension_method, is_extended,
};
use dzyga_runtime::error_kind::ErrorKind;

use crate::fault::Fault;
use crate::run::{Called, Frame, MethodCall, accept, needs_block, no_block};
use crate::steps::{Steps, arrange};
use crate::value::Value;

fn target(value: &Value) -> Option<Target> {
    Some(match value.inner() {
        Value::Object(object) | Value::Struct(object) => Target::Class(object.class),
        Value::Variant(variant) => Target::Enum(variant.of),
        Value::Bool(_)
        | Value::Int(_)
        | Value::Float(_)
        | Value::Str(_)
        | Value::Symbol(_)
        | Value::Range(_)
        | Value::Array(_)
        | Value::Hash(_)
        | Value::Set(_) => Target::Builtin(built_in(value.type_name())?),
        _ => return None,
    })
}

fn built_in(name: &str) -> Option<&'static str> {
    Target::BUILTIN.into_iter().find(|known| *known == name)
}

/// The method that code in the file `file` and in the text of the class `from` sees. The type itself
/// must not have this name.
pub fn find<'a>(
    program: &'a Program,
    receiver: &Value,
    name: &str,
    (from, file, package): (Option<ClassId>, usize, &Package),
) -> Option<&'a Method> {
    let target = target(receiver)?;
    let own = from.map(|id| &program.classes[id]);
    let own = own.filter(|class| {
        let extension = class.extension.as_ref();
        extension.is_some_and(|extension| extension.fits(&program.classes, target))
    });
    if let Some(method) = own.and_then(|class| class.method(name)) {
        return Some(method);
    }
    let (_, method) = extension_method(&program.classes, target, name, (file, package))?;
    (!method.private).then_some(method)
}

/// Why there is no such method here, if another file has it or it is `private`.
pub fn closed(program: &Program, call: &MethodCall) -> Option<String> {
    let target = target(call.receiver)?;
    let ty = call.receiver.type_name();
    closed_extension(
        &program.classes,
        ty,
        target,
        call.name,
        (call.file, call.package),
    )
}

/// Calls the method that `find` gave.
pub fn call(program: &Program, method: &Method, call: MethodCall) -> Result<Called, Fault> {
    if let Some(message) = method.closed(&program.classes, call.package) {
        return Err(Fault::new(ErrorKind::NoMethod, message));
    }
    call.check_bang(method.bang, program)?;
    let title = format!("`{}` of `{}`", call.name, call.receiver.type_name());
    let rest = arrange(program, &method.params, &title, call.args, call.written)?;
    if method.block && call.block.is_none() {
        return Err(Fault::new(ErrorKind::Call, needs_block(call.name)));
    }
    if !method.block && call.block.is_some() {
        return Err(Fault::new(ErrorKind::Call, no_block(call.name)));
    }
    let steps = Steps::Method {
        func: method.func,
        // A struct is a copy there.
        ready: vec![call.receiver.copy()?],
        rest,
        passed: accept(program, method.func, call.block)?,
        waits: false,
    };
    Ok(Called::Frame(Box::new(Frame::steps(steps))))
}

/// Whether an `extend` has added this mixin to the type of the value.
pub fn has_mixin(program: &Program, value: &Value, mixin: ClassId) -> bool {
    target(value).is_some_and(|target| is_extended(&program.classes, target, mixin))
}

#[cfg(test)]
mod tests {
    use dzyga_ir::{Ty, Types, block_methods, builtin_methods};

    use crate::ops;
    use crate::range::Range;
    use crate::run::is_builtin;
    use crate::table::{Kind, Table};
    use crate::value::Value;

    /// `extend` asks the table of types which names are taken, a dynamic call asks the interpreter.
    #[test]
    fn both_tables_have_the_same_methods() {
        let types = Types::default();
        let range = Range {
            start: Some(1),
            end: Some(2),
            exclusive: false,
        };
        for (value, ty) in [
            (Value::Int(1), Ty::Int),
            (Value::Float(1.0), Ty::Float),
            (Value::Bool(true), Ty::Bool),
            (Value::Str("a".into()), Ty::Text),
            (Value::Symbol("a".into()), Ty::Symbol),
            (Value::array(Vec::new()), types.array(Ty::Int)),
            (Value::Range(range.into()), Ty::Range),
            (Table::new(Kind::Set).value(), types.set(Ty::Int)),
            (Table::new(Kind::Hash).value(), types.hash(Ty::Int, Ty::Int)),
        ] {
            let mut known = builtin_methods(ty);
            known.extend(block_methods(ty));
            for name in &known {
                assert!(is_builtin(&value, name), "{}.{name}", value.type_name());
            }
            for name in ops::methods(&value) {
                assert!(known.contains(name), "{}.{name}", value.type_name());
            }
        }
    }
}
