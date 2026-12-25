//! Operations with `Int` and `Bool`, and what is common for all numbers.

use dzyga_ir::{BinaryOp, InstrKind, Ty, UnaryOp, VarId};
use dzyga_syntax::Span;

use super::Code;
use super::floats::{FloatKind, float};

/// 2^63 and -2^63: they are exact in `Float`.
const INT_LIMIT: &str = "0x43E0000000000000";
const INT_MIN: &str = "0xC3E0000000000000";

impl Code<'_, '_> {
    /// A number, a `Bool` or an operation with them.
    pub fn number(&mut self, target: VarId, kind: &InstrKind, span: Span) -> bool {
        let value = match kind {
            InstrKind::Bool(value) => value.to_string(),
            InstrKind::Int(value) => value.to_string(),
            InstrKind::Float(value) => float(*value),
            InstrKind::Unary(op, value) => self.unary(*op, *value, span),
            InstrKind::Binary {
                op, left, right, ..
            } => self.binary(*op, *left, *right, span),
            InstrKind::Method {
                receiver: value,
                name,
                ..
            }
            | InstrKind::Member {
                object: value,
                name,
                ..
            } => self.method(*value, name, span),
            _ => unreachable!("`check` does not let it through"),
        };
        self.store(target, self.module.bare(self.ty(target)), &value);
        false
    }

    fn unary(&mut self, op: UnaryOp, id: VarId, span: Span) -> String {
        let value = match op {
            UnaryOp::Truth | UnaryOp::Not => self.condition(id),
            _ => self.load(id),
        };
        match op {
            UnaryOp::Truth => value,
            UnaryOp::Not => self.value(&format!("xor i1 {value}, true")),
            UnaryOp::BitNot => self.value(&format!("xor i64 {value}, -1")),
            UnaryOp::Neg if self.ty(id) == Ty::Float => {
                let result = self.value(&format!("fneg double {value}"));
                self.pass_on(&value, FloatKind::Neg(value.clone()), &result);
                result
            }
            UnaryOp::Neg => {
                let smallest = self.is_smallest(&value);
                let args = format!("i64 {value}");
                self.panic_if(&smallest, "dzyga_panic_neg", &args, span);
                self.value(&format!("sub i64 0, {value}"))
            }
        }
    }

    fn is_smallest(&mut self, value: &str) -> String {
        self.value(&format!("icmp eq i64 {value}, {}", i64::MIN))
    }

    pub fn binary(&mut self, op: BinaryOp, left: VarId, right: VarId, span: Span) -> String {
        let types = [left, right].map(|side| self.module.bare(self.ty(side)));
        match (types[0], types[1]) {
            (Ty::Text, _) => self.strings(op, left, right, span),
            (Ty::Bool, _) => {
                let (a, b) = (self.load(left), self.load(right));
                let op = if op == BinaryOp::Eq { "eq" } else { "ne" };
                self.value(&format!("icmp {op} i1 {a}, {b}"))
            }
            (Ty::Int, Ty::Int) | (Ty::Symbol, _) => {
                let (a, b) = (self.load(left), self.load(right));
                self.ints(op, &a, &b, span)
            }
            _ => {
                let (a, b) = (self.load_float(left), self.load_float(right));
                self.floats(op, &a, &b, span)
            }
        }
    }

    fn ints(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let simple = match op {
            BinaryOp::Add => return self.checked("sadd", op, a, b, span),
            BinaryOp::Sub => return self.checked("ssub", op, a, b, span),
            BinaryOp::Mul => return self.checked("smul", op, a, b, span),
            BinaryOp::Div | BinaryOp::Rem => return self.divide(op, a, b, span),
            BinaryOp::Push | BinaryOp::Shr => return self.shift(op, a, b, span),
            BinaryOp::Compare => return self.order("icmp slt i64", "icmp sgt i64", a, b),
            BinaryOp::WrappingAdd => "add",
            BinaryOp::WrappingSub => "sub",
            BinaryOp::WrappingMul => "mul",
            BinaryOp::BitAnd => "and",
            BinaryOp::BitOr => "or",
            BinaryOp::BitXor => "xor",
            BinaryOp::Eq => "icmp eq",
            BinaryOp::NotEq => "icmp ne",
            BinaryOp::Less => "icmp slt",
            BinaryOp::LessEq => "icmp sle",
            BinaryOp::Greater => "icmp sgt",
            BinaryOp::GreaterEq => "icmp sge",
        };
        self.value(&format!("{simple} i64 {a}, {b}"))
    }

    fn checked(&mut self, name: &str, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let both = self.value(&format!(
            "call {{ i64, i1 }} @llvm.{name}.with.overflow.i64(i64 {a}, i64 {b})"
        ));
        let result = self.value(&format!("extractvalue {{ i64, i1 }} {both}, 0"));
        let overflow = self.value(&format!("extractvalue {{ i64, i1 }} {both}, 1"));
        self.int_overflow(&overflow, op, a, b, span);
        result
    }

    fn int_overflow(&mut self, condition: &str, op: BinaryOp, a: &str, b: &str, span: Span) {
        let op = self.module.text(op.text());
        let args = format!("{op}, i64 {a}, i64 {b}");
        self.panic_if(condition, "dzyga_panic_int", &args, span);
    }

    /// Division rounds down, the remainder has the sign of the divisor.
    fn divide(&mut self, op: BinaryOp, a: &str, b: &str, span: Span) -> String {
        let zero = self.value(&format!("icmp eq i64 {b}, 0"));
        self.panic_if(&zero, "dzyga_panic_zero", "", span);
        // For LLVM the smallest number and -1 are undefined in both operations.
        let minus_one = self.value(&format!("icmp eq i64 {b}, -1"));
        if op == BinaryOp::Div {
            let smallest = self.is_smallest(a);
            let overflow = self.value(&format!("and i1 {smallest}, {minus_one}"));
            self.int_overflow(&overflow, op, a, b, span);
            let whole = self.value(&format!("sdiv i64 {a}, {b}"));
            let back = self.value(&format!("mul i64 {whole}, {b}"));
            let rem = self.value(&format!("sub i64 {a}, {back}"));
            let fix = self.other_sign(&rem, b);
            let fix = self.value(&format!("sext i1 {fix} to i64"));
            return self.value(&format!("add i64 {whole}, {fix}"));
        }
        let divisor = self.value(&format!("select i1 {minus_one}, i64 1, i64 {b}"));
        let rem = self.value(&format!("srem i64 {a}, {divisor}"));
        let fix = self.other_sign(&rem, b);
        let fixed = self.value(&format!("add i64 {rem}, {b}"));
        self.value(&format!("select i1 {fix}, i64 {fixed}, i64 {rem}"))
    }

    /// Whether the remainder is not zero and its sign is not the sign of the divisor.
    fn other_sign(&mut self, rem: &str, divisor: &str) -> String {
        let some = self.value(&format!("icmp ne i64 {rem}, 0"));
        let signs = self.value(&format!("xor i64 {rem}, {divisor}"));
        let differ = self.value(&format!("icmp slt i64 {signs}, 0"));
        self.value(&format!("and i1 {some}, {differ}"))
    }

    fn shift(&mut self, op: BinaryOp, a: &str, places: &str, span: Span) -> String {
        let negative = self.value(&format!("icmp slt i64 {places}, 0"));
        let args = format!("{}, i64 {places}", self.module.text(op.text()));
        self.panic_if(&negative, "dzyga_panic_places", &args, span);
        let far = self.value(&format!("icmp ugt i64 {places}, 63"));
        let near = self.value(&format!("select i1 {far}, i64 63, i64 {places}"));
        if op == BinaryOp::Shr {
            return self.value(&format!("ashr i64 {a}, {near}"));
        }
        let moved = self.value(&format!("shl i64 {a}, {near}"));
        let back = self.value(&format!("ashr i64 {moved}, {near}"));
        let lost = self.value(&format!("icmp ne i64 {back}, {a}"));
        let bad = self.value(&format!("or i1 {far}, {lost}"));
        let some = self.value(&format!("icmp ne i64 {a}, 0"));
        let bad = self.value(&format!("and i1 {some}, {bad}"));
        let args = format!("i64 {a}, i64 {places}");
        self.panic_if(&bad, "dzyga_panic_shift", &args, span);
        moved
    }

    /// `<=>`: -1, 0 or 1.
    pub fn order(&mut self, less: &str, greater: &str, a: &str, b: &str) -> String {
        let less = self.value(&format!("{less} {a}, {b}"));
        let greater = self.value(&format!("{greater} {a}, {b}"));
        let less = self.value(&format!("sext i1 {less} to i64"));
        let greater = self.value(&format!("zext i1 {greater} to i64"));
        self.value(&format!("add i64 {less}, {greater}"))
    }

    fn method(&mut self, id: VarId, name: &str, span: Span) -> String {
        let value = self.load(id);
        let round = match (self.ty(id), name) {
            (Ty::Int, "to_f") => return self.value(&format!("sitofp i64 {value} to double")),
            (Ty::Float, "abs") => {
                let result = self.float_abs(&value);
                self.pass_on(&value, FloatKind::Abs(value.clone()), &result);
                return result;
            }
            (Ty::Int, "abs") => {
                let smallest = self.is_smallest(&value);
                let args = format!("i64 {value}");
                self.panic_if(&smallest, "dzyga_panic_abs", &args, span);
                let minus = self.value(&format!("sub i64 0, {value}"));
                let below = self.value(&format!("icmp slt i64 {value}, 0"));
                return self.value(&format!("select i1 {below}, i64 {minus}, i64 {value}"));
            }
            (_, "to_i") => "trunc",
            (_, name) => name,
        };
        let whole = self.value(&format!("call double @llvm.{round}.f64(double {value})"));
        let low = self.value(&format!("fcmp olt double {whole}, {INT_MIN}"));
        let high = self.value(&format!("fcmp oge double {whole}, {INT_LIMIT}"));
        let outside = self.value(&format!("or i1 {low}, {high}"));
        let args = format!("{}, double {value}", self.module.text(name));
        self.panic_if(&outside, "dzyga_panic_to_int", &args, span);
        self.value(&format!("fptosi double {whole} to i64"))
    }
}
