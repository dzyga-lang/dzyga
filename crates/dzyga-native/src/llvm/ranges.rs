//! A range lies in memory as three numbers: the start, the end and what kind of range it is, see
//! `dzyga-runtime/src/native.rs`.

use dzyga_ir::{InstrKind, Ty, VarId};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::range::no_next;
use dzyga_syntax::Span;

use super::Code;

const HAS_START: u8 = 1;
const HAS_END: u8 = 2;
const EXCLUSIVE: u8 = 4;

impl Code<'_, '_> {
    /// A new range, its methods and `for` over it.
    pub fn with_range(&mut self, target: VarId, kind: &InstrKind, span: Span) {
        match kind {
            InstrKind::Range {
                start,
                end,
                exclusive,
            } => self.new_range(target, [*start, *end], *exclusive),
            InstrKind::Walk { items, .. } => {
                self.flush();
                let (site, range) = (self.module.site(span), self.range_args(*items));
                let passes = self.value(&format!("call i64 @dzyga_range_passes({site}, {range})"));
                self.store(target, Ty::Int, &passes);
            }
            InstrKind::Item { items, index, .. } => {
                let [start, ..] = self.range(*items);
                let index = self.load(*index);
                let both = self.value(&format!(
                    "call {{ i64, i1 }} @llvm.sadd.with.overflow.i64(i64 {start}, i64 {index})"
                ));
                let item = self.value(&format!("extractvalue {{ i64, i1 }} {both}, 0"));
                let overflow = self.value(&format!("extractvalue {{ i64, i1 }} {both}, 1"));
                let reason = self.module.text(&ErrorKind::Overflow.title(&no_next()));
                self.panic_if(&overflow, "dzyga_panic_ready", &reason, span);
                self.store(target, Ty::Int, &item);
            }
            InstrKind::Method {
                receiver,
                name,
                args,
                ..
            } => self.range_method(target, *receiver, name, args, span),
            InstrKind::Member { object, name, .. } => {
                self.range_method(target, *object, name, &[], span);
            }
            _ => unreachable!("only ranges get here"),
        }
    }

    fn new_range(&mut self, target: VarId, bounds: [Option<VarId>; 2], exclusive: bool) {
        let mut kind = if exclusive { EXCLUSIVE } else { 0 };
        let bounds = bounds.into_iter().zip([HAS_START, HAS_END]);
        for (i, (bound, bit)) in bounds.enumerate() {
            let value = match bound {
                Some(bound) => {
                    kind |= bit;
                    self.load(bound)
                }
                None => "0".into(),
            };
            self.set_number(target, i, &value);
        }
        self.set_number(target, 2, &kind.to_string());
        self.is_written(target);
    }

    fn set_number(&mut self, target: VarId, part: usize, value: &str) {
        let place = self.part_of(Ty::Range, &format!("%v{target}"), part);
        self.line(&format!("store i64 {value}, ptr {place}"));
    }

    /// The three numbers of a range.
    fn range(&mut self, id: VarId) -> [String; 3] {
        let pointer = self.pointer(id);
        [0, 1, 2].map(|part| {
            let place = self.part_of(Ty::Range, &pointer, part);
            self.value(&format!("load i64, ptr {place}"))
        })
    }

    pub fn range_args(&mut self, id: VarId) -> String {
        let [start, end, kind] = self.range(id);
        format!("i64 {start}, i64 {end}, i64 {kind}")
    }

    fn range_method(&mut self, target: VarId, id: VarId, name: &str, args: &[VarId], span: Span) {
        if let [wanted] = args {
            let there = self.is_there(*wanted);
            let inside = self.in_range(id, *wanted);
            let found = self.value(&format!("select i1 {there}, i1 {inside}, i1 false"));
            return self.store(target, Ty::Bool, &found);
        }
        self.flush();
        let site = self.module.site(span);
        let (name, range) = (self.module.text(name), self.range_args(id));
        let number = self.value(&format!(
            "call i64 @dzyga_range_number({site}, {name}, {range})"
        ));
        self.store(target, Ty::Int, &number);
    }

    /// Whether the number is between the bounds.
    pub fn in_range(&mut self, range: VarId, wanted: VarId) -> String {
        match self.module.bare(self.ty(wanted)) {
            Ty::Int => {}
            Ty::Float => {
                let (range, wanted) = (self.range_args(range), self.load(wanted));
                return self.value(&format!(
                    "call zeroext i1 @dzyga_range_float({range}, double {wanted})"
                ));
            }
            // `nil` is not in any range.
            _ => return "false".into(),
        }
        let [start, end, kind] = self.range(range);
        let wanted = self.load(wanted);
        let has_start = self.has_bit(&kind, HAS_START);
        let after = self.value(&format!("icmp sle i64 {start}, {wanted}"));
        let after = self.value(&format!("select i1 {has_start}, i1 {after}, i1 true"));
        let has_end = self.has_bit(&kind, HAS_END);
        let exclusive = self.has_bit(&kind, EXCLUSIVE);
        let less = self.value(&format!("icmp slt i64 {wanted}, {end}"));
        let same = self.value(&format!("icmp sle i64 {wanted}, {end}"));
        let before = self.value(&format!("select i1 {exclusive}, i1 {less}, i1 {same}"));
        let before = self.value(&format!("select i1 {has_end}, i1 {before}, i1 true"));
        self.value(&format!("and i1 {after}, {before}"))
    }

    fn has_bit(&mut self, kind: &str, bit: u8) -> String {
        let part = self.value(&format!("and i64 {kind}, {bit}"));
        self.value(&format!("icmp ne i64 {part}, 0"))
    }
}
