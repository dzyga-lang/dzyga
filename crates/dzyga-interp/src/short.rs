//! The short way for ordinary calls: a function, a method of an object or an own operator with
//! arguments that are ready. The usual way looks at actors, contracts, `stub`, dynamic files and
//! parameters by name. Here a call that needs any of this is left to it, errors too.

use dzyga_ir::{
    BinaryOp, Class, ClassId, FuncId, Instr, InstrKind, Literal, MethodParam, Package, Program,
    VarId, Wanted,
};

use crate::lent;
use crate::ready;
use crate::run::{Frame, Stack};
use crate::steps::{as_self, check_method};
use crate::tags;
use crate::value::{Lock, Object, Value};

/// How many found methods we remember. The place is the lower bits of the address of the
/// instruction.
const PLACES: usize = 256;

/// Whether calls of this program can go the short way at all.
pub fn are_possible(program: &Program) -> bool {
    !tags::are_needed(program)
}

/// What an instruction has called for an object of this class. The program does not change while
/// this list lives, so the address says which instruction it is.
#[derive(Clone, Copy)]
struct Found {
    instr: *const Instr,
    class: ClassId,
    /// `None` if the call has to go the usual way.
    func: Option<FuncId>,
}

#[derive(Default)]
pub struct Methods(Vec<Option<Found>>);

impl Methods {
    fn find(
        &mut self,
        instr: &Instr,
        class: ClassId,
        look: impl FnOnce() -> Option<FuncId>,
    ) -> Option<FuncId> {
        if self.0.is_empty() {
            self.0.resize(PLACES, None);
        }
        let address: *const Instr = instr;
        let place = &mut self.0[address as usize / size_of::<Instr>() % PLACES];
        if let Some(found) = place
            && found.instr == address
            && found.class == class
        {
            return found.func;
        }
        let func = look();
        *place = Some(Found {
            instr: address,
            class,
            func,
        });
        func
    }
}

/// Whether `call` can do anything with this instruction.
#[inline(always)]
pub fn is_call(kind: &InstrKind) -> bool {
    matches!(
        kind,
        InstrKind::Call { .. } | InstrKind::Method { .. } | InstrKind::Binary { .. }
    )
}

/// Starts the call if it can go the short way.
#[inline(never)]
pub fn call(program: &Program, frames: &mut Stack, methods: &mut Methods, instr: &Instr) -> bool {
    if running(frames).is_dynamic {
        return false;
    }
    let (func, receiver, args): (_, _, &[VarId]) = match &instr.kind {
        InstrKind::Call {
            func,
            args,
            block: None,
        } => {
            if program.functions[*func].refuses {
                return false;
            }
            let frame = running(frames);
            let first = args.first().map(|first| &frame.vars[*first]);
            if let Some(Value::Object(object)) = first
                && !is_plain(program, object)
            {
                return false;
            }
            (*func, None, args)
        }
        InstrKind::Method {
            receiver,
            name,
            bang: false,
            args,
            written,
            block: None,
        } if written.labels.is_empty() => {
            let frame = running(frames);
            let receiver = &frame.vars[*receiver];
            let Some(object) = plain_object(program, receiver) else {
                return false;
            };
            let found = methods.find(instr, object.class, || {
                let is_ready = ready::find(program, receiver, name, args.len()).is_some();
                if is_ready || matches!(&**name, "to_s" | "hash") {
                    return None;
                }
                let class = &program.classes[object.class];
                let code = &program.functions[frame.func];
                let from = (code.class, &code.package);
                let literals = (0..args.len()).map(|i| written.literal(i));
                method(program, class, name, from, literals)
            });
            let Some(func) = found else {
                return false;
            };
            (func, Some(as_self(receiver)), args)
        }
        InstrKind::Binary {
            op,
            left,
            right,
            literal,
        } if matches!(
            op,
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Rem
        ) =>
        {
            let frame = running(frames);
            let left = &frame.vars[*left];
            let Some(object) = plain_object(program, left) else {
                return false;
            };
            let found = methods.find(instr, object.class, || {
                let class = &program.classes[object.class];
                let owner = class.method(op.text())?.owner;
                let literals = std::iter::once(*literal);
                let from = (Some(owner), &program.functions[frame.func].package);
                method(program, class, op.text(), from, literals)
            });
            let Some(func) = found else {
                return false;
            };
            let lock = Lock::Operator(op.text().into());
            let receiver = left.inner().clone().at(Some(lock));
            (func, Some(receiver), std::slice::from_ref(right))
        }
        _ => return false,
    };
    if !frames.has_room() {
        return false;
    }
    let mut vars = frames.spare_vars();
    vars.reserve(program.functions[func].vars.len());
    vars.extend(receiver);
    let frame = running(frames);
    vars.extend(args.iter().map(|id| frame.vars[*id].clone()));
    if lent::are_shared(&program.functions[func], &vars) {
        return false;
    }
    frames.push(Frame::new(program, func, vars, instr.target));
    true
}

fn running<'a>(frames: &'a Stack) -> &'a Frame {
    frames.last().expect("its instruction is running now")
}

/// The object or the struct in this value, if nothing has to be done around its methods.
fn plain_object<'a>(program: &Program, value: &'a Value) -> Option<&'a Object> {
    match value.inner() {
        Value::Object(object) if is_plain(program, object) => Some(object),
        Value::Struct(object) => Some(object),
        _ => None,
    }
}

/// Not an actor, and it has no `invariant`.
fn is_plain(program: &Program, object: &Object) -> bool {
    object.actor().is_none() && program.classes[object.class].invariants.is_empty()
}

/// The function of the method, if the arguments go to it in order and just as they are.
fn method(
    program: &Program,
    class: &Class,
    name: &str,
    from: (Option<ClassId>, &Package),
    literals: impl ExactSizeIterator<Item = Literal>,
) -> Option<FuncId> {
    let method = class.method(name)?;
    check_method(program, method, from).ok()?;
    let is_plain = !method.block
        && !program.functions[method.func].refuses
        && method.params.len() == literals.len()
        && (method.params.iter().zip(literals)).all(|(param, literal)| fits(param, literal));
    is_plain.then_some(method.func)
}

/// Whether an argument written like this does not change on the way to the parameter.
fn fits(param: &MethodParam, literal: Literal) -> bool {
    let changes = matches!(
        (param.wanted, literal),
        (Some(Wanted::Float), Literal::Int) | (Some(Wanted::Enum(_)), Literal::Symbol)
    );
    !param.rest && !changes
}
