//! Calls with `*items`. How many arguments they have is seen only at run time, so the `Spread`
//! instruction matches them to parameters. A call without `*` does not get here. `*items` in `[ ]`
//! and `Set[ ]` is here too.

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Arg, Expr, ExprKind};

use super::{Builder, FunctionType, Hint, Signature};
use crate::{
    BinaryOp, BlockSource, End, InstrKind, ItemPart, MethodParam, Spread, SpreadCall, VarId,
};

impl Signature {
    /// What must be known about the parameters at run time.
    pub fn describe_params(&self) -> Vec<MethodParam> {
        let params = self.params.iter().map(|param| MethodParam {
            name: param.name.as_str().into(),
            wanted: param.hint.wanted(),
            ty: param.ty,
            default: param.default,
            borrow: param.borrow,
            rest: param.rest,
        });
        params.collect()
    }
}

impl Builder<'_> {
    /// The array for `[a, *b, c]`. Values are computed left to right, and `*b` is copied at once:
    /// `b` may change later.
    pub fn joined(&mut self, items: &[Expr], hint: &Hint, span: Span) -> VarId {
        let mut arrays = Vec::new();
        let mut plain = Vec::new();
        for item in items {
            let ExprKind::Splat(value) = &item.kind else {
                plain.push(self.value_as(item, hint));
                continue;
            };
            if !plain.is_empty() {
                arrays.push(self.emit(InstrKind::Array(std::mem::take(&mut plain)), span));
            }
            let value = self.value(value);
            arrays.push(self.emit(InstrKind::Elements(value), item.span));
        }
        if !plain.is_empty() {
            arrays.push(self.emit(InstrKind::Array(plain), span));
        }
        match arrays[..] {
            [only] => only,
            _ => self.emit(InstrKind::Join(arrays), span),
        }
    }

    /// `values` are the values of `args`, those of `*items` are already unpacked into an array.
    pub fn spread(
        &self,
        call: SpreadCall,
        values: Vec<VarId>,
        args: &[Arg],
        block: Option<BlockSource>,
    ) -> InstrKind {
        let splats = args.iter().enumerate().filter(|(_, arg)| arg.is_splat());
        InstrKind::Spread(Box::new(Spread {
            call,
            args: values,
            splats: splats.map(|(i, _)| i).collect(),
            written: self.written(args),
            block,
        }))
    }

    /// A call of a method that is looked up at run time.
    pub fn method_call(
        &self,
        receiver: VarId,
        name: &str,
        bang: bool,
        values: Vec<VarId>,
        args: &[Arg],
        block: Option<BlockSource>,
    ) -> InstrKind {
        let name = name.into();
        if args.iter().any(Arg::is_splat) {
            let method = SpreadCall::Method {
                receiver,
                name,
                bang,
            };
            return self.spread(method, values, args, block);
        }
        InstrKind::Method {
            receiver,
            name,
            bang,
            args: values,
            written: self.written(args),
            block,
        }
    }

    /// An error about each `*items` where the number of arguments is known in advance.
    pub fn no_splats(&mut self, name: &str, args: &[Arg]) {
        for arg in args.iter().filter(|arg| arg.is_splat()) {
            let message = format!("a call to `{name}` cannot have `*`, write arguments one by one");
            self.cx.error(arg.value.span, message);
        }
    }

    /// Arguments of a block or a lambda with this type. There are as many of them as parameters, so
    /// the places after the last `*items` are counted from the end.
    pub fn typed_spread(
        &mut self,
        what: &str,
        name: &str,
        ty: &FunctionType,
        args: &[Arg],
    ) -> Vec<VarId> {
        let need = ty.params.len();
        let first = args.iter().position(Arg::is_splat).unwrap_or(args.len());
        let last = args.iter().rposition(Arg::is_splat).unwrap_or(0);
        let mut values = Vec::new();
        let mut plain = 0;
        for (i, arg) in args.iter().enumerate() {
            let place = if i < first {
                Some(i)
            } else if i > last {
                (need + i).checked_sub(args.len())
            } else {
                None
            };
            let hint = place.and_then(|place| ty.params.get(place));
            values.push(self.value_as(&arg.value, hint.unwrap_or(&Hint::default())));
            if arg.is_splat() {
                continue;
            }
            plain += 1;
            if let Some(label) = &arg.name {
                let message = format!("`{name}.call` has no named arguments");
                self.cx.error(label.span(), message);
            } else if plain > need {
                let message = format!("extra argument: {what} expects arguments: {need}");
                self.cx.error(arg.value.span, message);
            }
        }
        values
    }

    /// `puts(*items)`: each element on its own line, and an empty line without arguments.
    pub fn puts_spread(&mut self, values: Vec<VarId>, args: &[Arg], span: Span) -> VarId {
        let items = self.spread(SpreadCall::Array, values, args, None);
        let items = self.emit(items, span);
        let size = self.emit(InstrKind::Walk { items, pair: None }, span);
        let index = self.emit(InstrKind::Int(0), span);
        let one = self.emit(InstrKind::Int(1), span);
        let empty = self.block();
        let print = self.block();
        let after = self.block();
        let more = self.emit(InstrKind::binary(BinaryOp::Less, index, size), span);
        self.branch(more, print, empty);

        self.f.current = empty;
        self.emit(InstrKind::Puts(None), span);
        self.end(End::Jump(after));

        self.f.current = print;
        let part = ItemPart::Key;
        let item = self.emit(InstrKind::Item { items, index, part }, span);
        self.puts(item, span);
        self.emit_to(index, InstrKind::binary(BinaryOp::Add, index, one), span);
        let more = self.emit(InstrKind::binary(BinaryOp::Less, index, size), span);
        self.branch(more, print, after);

        self.f.current = after;
        self.emit(InstrKind::EndWalk, span);
        self.emit(InstrKind::Nil, span)
    }
}

pub fn has_splat(items: &[Expr]) -> bool {
    let is_splat = |item: &Expr| matches!(item.kind, ExprKind::Splat(_));
    items.iter().any(is_splat)
}
