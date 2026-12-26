//! `requires` and `ensures` are one more function around the method, outside its decorators:
//! `return`, `break` and an error leave the method in different ways, and around it only an ordinary
//! result comes back. `invariant` is a hidden function of the class, the interpreter decides when to
//! call it.

use std::rc::Rc;

use dzyga_syntax::ast::{Class, Contract, ContractKind, Def, Expr, ExprKind, Param};
use dzyga_syntax::{Span, plain_name};

use super::decorators::{BLOCK, CALL, PARAM, Wrapped};
use super::{Builder, Context, LocalKind, Owner, Place, Signature, path, sign};
use crate::names::{SELF, olds};
use crate::types::collections::old_problem;
use crate::{End, FuncId, Function, InstrKind, RegionKind, Ty, VarId};

const RESULT: &str = "result";

/// The variable with the value of `old(...)` that starts here. A program cannot write this name.
pub fn old_name(place: Span) -> String {
    format!("old.{}", place.start)
}

/// How many functions stand around the method.
pub fn wrappers(def: &Def) -> usize {
    def.decorators.len() + usize::from(!def.contracts.is_empty())
}

/// `first` is the number by which the method is called, so it is the number of this function.
pub fn lower_contracts(
    cx: &mut Context,
    def: &Def,
    owner: Owner,
    first: FuncId,
    full_name: &str,
    functions: &mut Vec<Function>,
) {
    let own = owner.hidden_params(cx, def);
    let own_locals = usize::from(owner.object);
    let params: Vec<&Param> = def.params.iter().filter(|param| !param.block).collect();
    let conditions = def.contracts.iter().map(|one| one.condition.clone());
    let conditions: Vec<Expr> = conditions.collect();
    let mut function = Builder::with_params(cx, def, owner, first, &params, &conditions);
    for (i, param) in params.iter().enumerate() {
        let ty = function.cx.param_var_type(owner.scope, param);
        function.f.vars[own + i].ty = ty;
    }
    let block = def.params.iter().find(|param| param.block);
    if let Some(block) = block {
        let ty = function.cx.block_type(owner.scope, block.ty.as_ref());
        for name in [&*block.name, BLOCK] {
            let (ty, in_lambda) = (ty.clone(), false);
            function.add_local(name, LocalKind::Block { ty, in_lambda });
        }
    }
    function.keep_params();
    // Names can repeat: `_`. And a check for `nil` must not change what the method gets.
    let names: Vec<String> = (0..params.len()).map(|i| format!("{PARAM}{i}")).collect();
    for (i, name) in names.iter().enumerate() {
        let kind = function.f.locals[own_locals + i].kind.clone();
        function.add_local(name, kind);
    }
    let next = Signature {
        id: first + 1,
        ..function.cx.decorated[&first].1.clone()
    };
    let rests = params.iter().map(|param| param.rest);
    function.wrapped = Some(Rc::new(Wrapped {
        name: plain_name(&def.name).into(),
        signature: Rc::new(next),
        owner,
        params: names.into_iter().zip(rests).collect(),
        has_block: block.is_some(),
    }));
    function.around_method(def, owner, &conditions);
    let mut function = function.finish(full_name.into(), own + params.len());
    function.is_dynamic = cx.is_dynamic(def.name_span);
    function.refuses = true;
    sign(cx, def, owner, first, &mut function);
    functions.push(function);
}

/// Checks all `invariant` lines of the class. The object is the only parameter.
pub fn lower_invariants(
    cx: &mut Context,
    class: &Class,
    owner: Owner,
    functions: &mut Vec<Function>,
) {
    let Some(first) = class.invariants.first() else {
        return;
    };
    let conditions = class.invariants.iter().map(|one| one.condition.clone());
    let conditions: Vec<Expr> = conditions.collect();
    let mut function = Builder::new(cx, Place::Value, owner, functions.len(), &conditions);
    function.params(std::iter::once((SELF, Ty::Unknown, first.span)));
    for contract in &class.invariants {
        function.contract(contract);
    }
    let nil = function.emit(InstrKind::Nil, first.span);
    function.end(End::Return(nil));
    let name = owner.class.map(|id| function.cx.classes[id].name.clone());
    let name = name.expect("only a class has them");
    let mut function = function.finish(format!("{name}.invariant"), 1);
    function.result = Ty::Nil;
    functions.push(function);
}

impl Builder<'_> {
    /// All the code of the function around the method.
    fn around_method(&mut self, def: &Def, owner: Owner, conditions: &[Expr]) {
        let of = |kind| def.contracts.iter().filter(move |one| one.kind == kind);
        for contract in of(ContractKind::Requires) {
            self.contract(contract);
        }
        let place = def.name_span;
        self.emit(InstrKind::Accept, place);
        for (span, value) in olds(conditions) {
            self.old(span, &value);
        }
        let flow = self.flow_now();
        let value = self.run_method(place);
        // The call has looked at the method from outside.
        (self.scope, self.class, self.object) = (owner.scope, owner.class, owner.object);
        self.flow = flow;
        if def.result.is_some() {
            self.declare(RESULT, Ty::Unknown, InstrKind::Copy(value), place);
        }
        for contract in of(ContractKind::Ensures) {
            self.contract(contract);
        }
        let result = self.around_result(Some(def), value, place);
        self.end(End::Return(result));
        self.check_declared(def);
    }

    /// Goes on only if the condition is true.
    fn contract(&mut self, contract: &Contract) {
        let word = contract.kind.word();
        let condition = &contract.condition;
        let tested = self.guarded(condition.span, |b| {
            let thrown = b.thrown_now();
            let tested = b.condition(condition);
            if let Some((span, what)) = b.thrown_in_condition(thrown) {
                let message = format!(
                    "no error can leave `{word}`, but {what}. Catch it: `... rescue false`"
                );
                b.type_error(span, message);
            }
            b.thrown_since(thrown);
            tested
        });
        let what = format!("`{word}` must change nothing").into();
        self.cx.conditions.push((condition.span, what));
        let broken = self.block();
        self.check(tested.value, broken);
        let fine = std::mem::replace(&mut self.f.current, broken);
        self.emit(InstrKind::Broken(contract.kind), contract.span);
        self.end(End::Jump(fine));
        self.f.current = fine;
        self.flow = tested.yes;
    }

    /// The code of a condition: an error from it becomes a `panic`.
    fn guarded<T>(&mut self, span: Span, code: impl FnOnce(&mut Self) -> T) -> T {
        let outer = self.f.region;
        self.f.region = Some(self.region(RegionKind::Condition, span));
        let inside = self.block();
        self.end(End::Jump(inside));
        self.f.current = inside;
        let thrown = self.thrown_now();
        let result = code(self);
        self.thrown_since(thrown);
        self.f.region = outer;
        let after = self.block();
        self.end(End::Jump(after));
        self.f.current = after;
        result
    }

    /// Remembers the value of `old(...)`, `span` is the place of the whole `old(...)`.
    fn old(&mut self, span: Span, expr: &Expr) {
        let value = self.value(expr);
        let ty = self.f.vars[value].ty;
        let problem = old_problem(self.classes(), self.enums(), &self.cx.types, ty);
        if let Some((what, inside)) = problem {
            let text = path(expr);
            let example = match ty {
                _ if text.contains("...") || text.is_empty() => String::new(),
                Ty::Array(_) | Ty::Hash(_) | Ty::Set(_) => {
                    format!(", for example `old({text}.size)`")
                }
                _ => String::new(),
            };
            let message = format!(
                "`old` cannot keep `{what}`{inside}: the method can change it. Take a value from \
                 it{example}"
            );
            self.type_error(expr.span, message);
        }
        self.declare(&old_name(span), Ty::Unknown, InstrKind::Old(value), span);
    }

    pub fn read_old(&mut self, span: Span) -> VarId {
        let kind = ExprKind::Local(old_name(span));
        self.value(&Expr { kind, span })
    }

    /// `call.run`
    pub fn run_method(&mut self, span: Span) -> VarId {
        let (in_lambda, of_test) = (false, false);
        self.add_local(CALL, LocalKind::Call { in_lambda, of_test });
        let receiver = Box::new(Expr {
            kind: ExprKind::Local(CALL.into()),
            span,
        });
        let kind = ExprKind::Call {
            receiver: Some(receiver),
            safe: false,
            name: "run".into(),
            args: Vec::new(),
            block: None,
        };
        self.value(&Expr { kind, span })
    }
}
