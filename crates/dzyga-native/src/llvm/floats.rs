//! Operations with `Float`. Several of them share one check.

use std::collections::HashMap;
use std::fmt::Write;

use dzyga_ir::{BinaryOp, Ty, VarId};
use dzyga_syntax::Span;

use super::Code;

/// How many operations with `Float` share one check at most. The operands of all of them stay alive
/// until the check.
const MAX_GROUP: usize = 64;

const INFINITY: &str = "0x7FF0000000000000";

/// An operation with `Float` that is computed but not checked yet.
pub struct FloatOp {
    kind: FloatKind,
    result: String,
    /// Infinity or `NaN` here also spoils a later result of the group, so checking that one is
    /// enough.
    carried: bool,
}

pub enum FloatKind {
    Neg(String),
    Abs(String),
    Binary {
        op: BinaryOp,
        a: String,
        b: String,
        span: Span,
    },
}

pub fn float(value: f64) -> String {
    format!("0x{:016X}", value.to_bits())
}

impl Code<'_, '_> {
    pub fn load_float(&mut self, id: VarId) -> String {
        let value = self.load(id);
        // The value of `Int?` too.
        if self.module.bare(self.ty(id)) == Ty::Int {
            return self.value(&format!("sitofp i64 {value} to double"));
        }
        value
    }

    pub fn floats(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let compare = match op {
            BinaryOp::Eq => Some("oeq"),
            BinaryOp::NotEq => Some("une"),
            BinaryOp::Less => Some("olt"),
            BinaryOp::LessEq => Some("ole"),
            BinaryOp::Greater => Some("ogt"),
            BinaryOp::GreaterEq => Some("oge"),
            BinaryOp::Compare => {
                return self.order("fcmp olt double", "fcmp ogt double", a, b);
            }
            _ => None,
        };
        if let Some(compare) = compare {
            return self.value(&format!("fcmp {compare} double {a}, {b}"));
        }
        let result = self.float_result(op, a, b);
        // Infinity and `NaN` go through everything except the divisor: `1 / inf` is 0.
        self.carry(a);
        if !matches!(op, BinaryOp::Div | BinaryOp::Rem) {
            self.carry(b);
        }
        let (a, b) = (a.to_string(), b.to_string());
        self.group.push(FloatOp {
            kind: FloatKind::Binary { op, a, b, span },
            result: result.clone(),
            carried: false,
        });
        if self.group.len() == MAX_GROUP {
            self.flush();
        }
        result
    }

    /// The result without checks: division by zero gives infinity or `NaN`.
    fn float_result(&mut self, op: BinaryOp, a: &str, b: &str) -> String {
        let name = match op {
            BinaryOp::Add => "fadd",
            BinaryOp::Sub => "fsub",
            BinaryOp::Mul => "fmul",
            BinaryOp::Div => "fdiv",
            BinaryOp::Rem => "frem",
            _ => unreachable!("types do not let it through"),
        };
        let result = self.value(&format!("{name} double {a}, {b}"));
        if op != BinaryOp::Rem {
            return result;
        }
        let some = self.value(&format!("fcmp one double {result}, 0.0"));
        let below = self.value(&format!("fcmp olt double {result}, 0.0"));
        let divisor = self.value(&format!("fcmp olt double {b}, 0.0"));
        let differ = self.value(&format!("xor i1 {below}, {divisor}"));
        let fix = self.value(&format!("and i1 {some}, {differ}"));
        let fixed = self.value(&format!("fadd double {result}, {b}"));
        self.value(&format!("select i1 {fix}, double {fixed}, double {result}"))
    }

    pub fn float_abs(&mut self, value: &str) -> String {
        self.value(&format!("call double @llvm.fabs.f64(double {value})"))
    }

    /// Whether this is infinity or `NaN`.
    fn not_finite(&mut self, value: &str) -> String {
        let size = self.float_abs(value);
        self.value(&format!("fcmp ueq double {size}, {INFINITY}"))
    }

    /// If this is a result from the group, the operation being added spoils its own result too.
    /// `true` if it is from the group.
    fn carry(&mut self, value: &str) -> bool {
        let from = self.group.iter_mut().find(|known| known.result == value);
        from.map(|known| known.carried = true).is_some()
    }

    /// An operation that cannot panic itself. The group needs it only between other operations.
    pub fn pass_on(&mut self, value: &str, kind: FloatKind, result: &str) {
        if self.carry(value) {
            self.group.push(FloatOp {
                kind,
                result: result.into(),
                carried: false,
            });
        }
    }

    /// Checks all operations of the group at once. This must happen before anything that can be
    /// seen from outside: output, a call, a jump or another check.
    ///
    /// Results that nothing else carries are added together. If the sum is infinity or `NaN`, a
    /// separate function repeats the operations one by one and panics at the right one. When only
    /// the sum itself does not fit, that function finds nothing and the program goes on.
    pub fn flush(&mut self) {
        let group = std::mem::take(&mut self.group);
        let mut results = group.iter().filter(|op| !op.carried).map(|op| &op.result);
        let Some(first) = results.next() else {
            return;
        };
        let mut sum = first.clone();
        let mut returns = false;
        for result in results {
            sum = self.value(&format!("fadd double {sum}, {result}"));
            returns = true;
        }
        let bad = self.not_finite(&sum);
        let call = self.slow(&group, returns);
        let (slow, good) = (self.name(), self.name());
        self.line(&format!("br i1 {bad}, label %l{slow}, label %l{good}"));
        writeln!(self.text, "l{good}:").unwrap();
        let next = if returns {
            format!("br label %l{good}")
        } else {
            "unreachable".into()
        };
        write!(self.panics, "l{slow}:\n  {call}\n  {next}\n").unwrap();
    }

    /// Writes the function that repeats the group and gives its call.
    fn slow(&mut self, group: &[FloatOp], returns: bool) -> String {
        let text = std::mem::take(&mut self.text);
        let panics = std::mem::take(&mut self.panics);
        // Values from outside the group become parameters.
        let mut own: HashMap<&str, String> = HashMap::new();
        let (mut params, mut args) = (Vec::new(), Vec::new());
        for FloatOp { kind, result, .. } in group {
            let mut operand = |value| {
                let name = own.entry(value).or_insert_with(|| {
                    // A number from the code.
                    if !value.starts_with('%') {
                        return value.to_string();
                    }
                    let name = format!("%x{}", params.len());
                    params.push(format!("double {name}"));
                    args.push(format!("double {value}"));
                    name
                });
                name.clone()
            };
            let again = match kind {
                FloatKind::Neg(value) => {
                    let value = operand(value);
                    self.value(&format!("fneg double {value}"))
                }
                FloatKind::Abs(value) => {
                    let value = operand(value);
                    self.float_abs(&value)
                }
                FloatKind::Binary { op, a, b, span } => {
                    let (a, b) = (operand(a), operand(b));
                    self.checked_float(*op, &a, &b, *span)
                }
            };
            own.insert(result, again);
        }
        self.line(if returns { "ret void" } else { "unreachable" });
        let text = std::mem::replace(&mut self.text, text);
        let panics = std::mem::replace(&mut self.panics, panics);

        // Those that do not fit into registers go through the stack.
        self.slow_args = self.slow_args.max(args.len());
        let id = self.module.slow_count;
        self.module.slow_count += 1;
        let noreturn = if returns { "" } else { " noreturn" };
        writeln!(
            self.module.slow,
            "define internal void @slow{id}({}) cold noinline nounwind{noreturn} {{\n{text}{panics}}}",
            params.join(", ")
        )
        .unwrap();
        format!("call void @slow{id}({})", args.join(", "))
    }

    /// The operation with its own checks.
    fn checked_float(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        if matches!(op, BinaryOp::Div | BinaryOp::Rem) {
            let zero = self.value(&format!("fcmp oeq double {b}, 0.0"));
            self.panic_if(&zero, "dzyga_panic_zero", "", span);
        }
        let result = self.float_result(op, a, b);
        // Operands are always finite here, so the result is infinite only after an overflow.
        let overflow = self.not_finite(&result);
        let args = format!("{}, double {a}, double {b}", self.module.text(op.text()));
        self.panic_if(&overflow, "dzyga_panic_float", &args, span);
        result
    }
}
