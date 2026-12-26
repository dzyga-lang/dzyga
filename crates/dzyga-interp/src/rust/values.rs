//! Values on their way to Rust and back. Numbers have 8 bytes, the low one goes first. A string is
//! its length and bytes, an array is the count and the elements, `nil` is 0, and before any other
//! value of `T?` there is 1.

use dzyga_ir::{Program, RustType, Ty};

use crate::tags;
use crate::value::Value;

/// The name of the type in Dzyga.
pub fn shown(ty: &RustType) -> String {
    match ty {
        RustType::Int => "Int".into(),
        RustType::Float => "Float".into(),
        RustType::Bool => "Bool".into(),
        RustType::Text => "String".into(),
        RustType::Array(item) => format!("Array({})", shown(item)),
        RustType::Optional(item) => format!("{}?", shown(item)),
        RustType::Tuple(parts) => {
            let parts: Vec<String> = parts.iter().map(shown).collect();
            format!("({})", parts.join(", "))
        }
    }
}

/// `Err` is the type of the value that does not fit: a dynamic file can give anything.
pub fn write(ty: &RustType, value: &Value, to: &mut Vec<u8>) -> Result<(), String> {
    match (ty, value.inner()) {
        (RustType::Int, Value::Int(number)) => to.extend(number.to_le_bytes()),
        (RustType::Float, Value::Float(number)) => to.extend(number.to_le_bytes()),
        (RustType::Bool, Value::Bool(value)) => to.push(u8::from(*value)),
        (RustType::Text, Value::Str(text)) => {
            to.extend((text.len() as u64).to_le_bytes());
            to.extend(text.as_bytes());
        }
        (RustType::Array(item), Value::Array(array)) => {
            let items = array.items.borrow();
            to.extend((items.len() as u64).to_le_bytes());
            for value in items.iter() {
                write(item, value, to)?;
            }
        }
        (RustType::Optional(_), Value::Nil) => to.push(0),
        (RustType::Optional(item), value) => {
            to.push(1);
            write(item, value, to)?;
        }
        (RustType::Tuple(types), Value::Tuple(tuple)) if types.len() == tuple.parts.len() => {
            for (ty, value) in types.iter().zip(&tuple.parts) {
                write(ty, value, to)?;
            }
        }
        (_, value) => return Err(value.type_name().into()),
    }
    Ok(())
}

/// `None` if these bytes are not a value of this type. A wrong length takes no memory: it is
/// compared with what is really there.
pub fn read(program: &Program, ty: Ty, mut from: &[u8]) -> Option<Value> {
    let value = part(program, ty, &mut from)?;
    from.is_empty().then_some(value)
}

fn part(program: &Program, ty: Ty, from: &mut &[u8]) -> Option<Value> {
    let types = &program.types;
    Some(match ty {
        Ty::Nil => Value::Nil,
        Ty::Int => Value::Int(i64::from_le_bytes(number(from)?)),
        Ty::Float => Value::Float(f64::from_le_bytes(number(from)?)),
        Ty::Bool => Value::Bool(flag(from)?),
        Ty::Text => {
            let size = usize::try_from(u64::from_le_bytes(number(from)?)).ok()?;
            let text = from.split_off(..size)?;
            Value::Str(std::str::from_utf8(text).ok()?.into())
        }
        Ty::Array(id) => {
            let count = usize::try_from(u64::from_le_bytes(number(from)?)).ok()?;
            // Every value has at least one byte.
            if count > from.len() {
                return None;
            }
            let item = types.item(id);
            let mut items = Vec::new();
            for _ in 0..count {
                items.push(part(program, item, from)?);
            }
            let value = Value::array(items);
            if tags::are_needed(program) {
                tags::mark(program, ty, &value, None);
            }
            value
        }
        Ty::Optional(id) => {
            if flag(from)? {
                part(program, types.item(id), from)?
            } else {
                Value::Nil
            }
        }
        Ty::Tuple(id) => {
            let parts = types.parts(id);
            let parts = parts.iter().map(|ty| part(program, *ty, from));
            Value::tuple(parts.collect::<Option<_>>()?)
        }
        _ => return None,
    })
}

fn number(from: &mut &[u8]) -> Option<[u8; 8]> {
    from.split_off(..8)?.try_into().ok()
}

fn flag(from: &mut &[u8]) -> Option<bool> {
    match from.split_off_first()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use dzyga_ir::{InstrKind, lower, rust_functions};
    use dzyga_syntax::parse;

    use super::*;

    /// The program with one function and the type of its result.
    fn program(ty: &str) -> (Program, Ty) {
        let source = format!("rust def f : {ty}\nf\n");
        let program = lower(&parse(&source).unwrap()).program.unwrap();
        assert_eq!(rust_functions(&program).len(), 1);
        let functions = program.functions.iter();
        let mut code = functions
            .flat_map(|one| &one.blocks)
            .flat_map(|one| &one.instrs);
        let ty = code.find_map(|instr| match &instr.kind {
            InstrKind::Rust { ty, .. } => Some(*ty),
            _ => None,
        });
        (program, ty.unwrap())
    }

    fn number(number: u64) -> Vec<u8> {
        number.to_le_bytes().to_vec()
    }

    #[test]
    fn strange_bytes_are_not_values() {
        for (ty, bytes) in [
            ("Int", vec![0; 7]),
            ("Int", vec![0; 9]),
            ("Bool", vec![2]),
            ("Bool", vec![]),
            ("Int?", vec![3, 0]),
            ("Int?", vec![1]),
            ("Int?", vec![0, 0]),
            ("String", number(1)),
            ("String", number(u64::MAX)),
            ("String", [number(1), vec![0xff]].concat()),
            ("Array(Int)", number(u64::MAX)),
            ("Array(Int)", number(1 << 40)),
            ("Array(Bool)", [number(3), vec![1, 1]].concat()),
            ("Array(String)", [number(1), number(1 << 62)].concat()),
            ("(Int, Bool)", number(1)),
        ] {
            let (program, ty) = program(ty);
            assert!(read(&program, ty, &bytes).is_none(), "{bytes:?}");
        }
    }

    #[test]
    fn right_bytes_are_values() {
        let (program, ty) = program("Array((Int, Bool?))");
        let bytes = [number(2), number(5), vec![0], number(6), vec![1, 1]].concat();
        assert!(read(&program, ty, &bytes).is_some());
        for end in 0..bytes.len() {
            assert!(read(&program, ty, &bytes[..end]).is_none(), "{end}");
        }
    }
}
