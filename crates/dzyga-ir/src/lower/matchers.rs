//! `matcher` and `should`. A `should` is a test with one check. The code of the matcher is lowered
//! again for each `should`: it knows the type of its `subject`.

use std::rc::Rc;

use dzyga_syntax::Span;
use dzyga_syntax::ast::{Def, Expr, ExprKind, Matcher, Param, Should};

use super::{Builder, Context, FuncId, Owner, ParamInfo, Place, Signature, borrows, end_of, told};
use crate::names::similar;
use crate::{Bang, Checked, ClassId, End, Function, InstrKind, Kept, Params, Ty};

/// The `let` that `should` checks.
pub const SUBJECT: &str = "subject";

/// The value that `match` gets, for default values of parameters: they do not see it.
const HIDDEN: &str = "<value>";

impl Context {
    pub fn collect_matcher(&mut self, matcher: &Matcher) {
        let (name, span) = (&matcher.def.name, matcher.def.name_span);
        if let Some(known) = self.matchers.get(name) {
            let other = known.def.name_span;
            self.repeated(span, format!("`matcher {name}` already exists"), other);
            return;
        }
        self.matchers.insert(name.clone(), Rc::new(matcher.clone()));
    }

    /// Errors in matchers are told even if no test uses them.
    pub fn check_matchers(&mut self) {
        let mut matchers: Vec<Rc<Matcher>> = self.matchers.values().cloned().collect();
        matchers.sort_by_key(|matcher| matcher.def.name_span.start);
        for matcher in matchers {
            let count = self.error_count();
            let blocks = self.blocks.len();
            let unsupported = self.unsupported.len();
            let given = self.given.len();
            let notes = self.notes.clone();
            // Nobody will call these functions.
            self.matcher(&matcher, told());
            self.blocks.truncate(blocks);
            self.unsupported.truncate(unsupported);
            self.given.truncate(given);
            self.notes = notes;
            self.tell_once(count, &[text_of(&matcher)], "");
        }
    }

    /// Lowers the matcher for a value of this type.
    fn matcher(&mut self, matcher: &Matcher, ty: Ty) -> Signature {
        let def = &matcher.def;
        let params: Vec<&Param> = def.params.iter().collect();
        let known = params.iter().enumerate().map(|(i, param)| ParamInfo {
            name: param.name.clone(),
            ty: self.param_type(Owner::FILE.scope, param),
            default: param.default.as_ref().map(|default| {
                let func = self.take_block();
                let function = self.matcher_default(def, (&params[..i], param, default), ty, func);
                self.put_block(func, function);
                func
            }),
            borrow: param.borrow,
            rest: param.rest,
        });
        let known = known.collect();
        let func = self.take_block();
        let function = self.match_code(matcher, &params, ty, func);
        let gives = function.result;
        self.results.insert(func, gives);
        self.put_block(func, function);
        Signature {
            id: func,
            params: known,
            result: gives,
            gives,
            forall: Params::default(),
            on: None,
            bang: Bang::Useless,
            block: None,
            block_name: None,
            is_dynamic: self.is_dynamic(def.name_span),
            is_loose: false,
            internal: None,
        }
    }

    /// The number of a new function after all the known ones.
    pub fn take_block(&mut self) -> FuncId {
        self.blocks.push(None);
        self.first_block + self.blocks.len() - 1
    }

    fn match_code(
        &mut self,
        matcher: &Matcher,
        params: &[&Param],
        ty: Ty,
        func: FuncId,
    ) -> Function {
        let def = &matcher.def;
        let end = def.body.last().map_or(def.name_span, |last| last.span);
        let is_dynamic = self.is_dynamic(def.name_span);
        let mut function = Builder::new(self, Place::Match, Owner::FILE, func, &def.body);
        function.is_dynamic = is_dynamic;
        function.file = function.cx.unit(def.name_span);
        let (value, span) = &matcher.value;
        let own = std::iter::once((value.as_str(), ty, *span));
        let typed = function.typed(params.iter().copied());
        function.params(own.chain(typed));
        function.check_signature(def);
        let result = function.tail(&def.body, Ty::Bool, end);
        let mut gives = function.f.vars[result].ty;
        if function.is_reachable() && gives != Ty::Bool {
            gives = Ty::Dynamic;
            let check = InstrKind::Assert {
                value: result,
                compared: Checked::Match,
            };
            function.emit(check, end);
        }
        function.end(End::Return(result));
        let mut function = function.finish(format!("match of {}", def.name), 1 + params.len());
        function.is_dynamic = is_dynamic;
        function.borrows = borrows(params, 1);
        function.rest = params.iter().position(|param| param.rest).map(|i| 1 + i);
        function.result = gives;
        function
    }

    /// The default value of the parameter `of`, `before` are the parameters before it.
    fn matcher_default(
        &mut self,
        def: &Def,
        (before, of, default): (&[&Param], &Param, &Expr),
        ty: Ty,
        func: FuncId,
    ) -> Function {
        let code = std::slice::from_ref(default);
        let mut function = Builder::new(self, Place::Value, Owner::FILE, func, code);
        function.in_param = true;
        function.in_tests = true;
        let own = std::iter::once((HIDDEN, ty, default.span));
        let typed = function.typed(before.iter().copied());
        function.params(own.chain(typed));
        for param in before {
            let ty = function.cx.param_type(Owner::FILE.scope, param);
            function.set_declared(&param.name, ty);
        }
        let ty = function.cx.param_type(Owner::FILE.scope, of);
        let value = function.value_as(default, ty);
        function.expect(ty, value, default.span);
        function.end(End::Return(value));
        function.check_no_errors("but no error can leave the default value of a parameter");
        let name = format!("{}.{}", def.name, of.name);
        let mut function = function.finish(name, 1 + before.len());
        function.result = ty;
        function.is_default = true;
        function.kept = of.borrow.map_or(Kept::Always, Kept::Borrowed);
        function.borrows = borrows(before, 1);
        self.results.insert(func, ty);
        function
    }
}

/// From the name of the matcher to the end of its code.
fn text_of(matcher: &Matcher) -> Span {
    let def = &matcher.def;
    Span {
        start: def.name_span.start,
        end: end_of(&def.body).end.max(matcher.value.1.end),
    }
}

/// The test of this `should` in a group.
pub fn lower_should(
    cx: &mut Context,
    class: ClassId,
    should: &Should,
    functions: &mut Vec<Function>,
) {
    let subject = Expr {
        kind: ExprKind::Name(SUBJECT.into()),
        span: should.name_span,
    };
    let owner = Owner::of_object(cx, class);
    let code = std::slice::from_ref(&subject);
    let mut function = Builder::new(cx, Place::Test, owner, functions.len(), code);
    function.group_object(should.span);
    function.should(class, should, &subject);
    let nil = function.emit(InstrKind::Nil, should.span);
    function.end(End::Return(nil));
    functions.push(function.finish("<test>".into(), 1));
}

impl Builder<'_> {
    fn should(&mut self, class: ClassId, should: &Should, subject: &Expr) {
        let info = &self.cx.classes[class];
        let has_subject = info.field(SUBJECT).is_some_and(|field| info.is_let(field));
        if !has_subject {
            let word = Span {
                start: should.span.start,
                end: should.span.start + "should".len(),
            };
            let message = "`should` checks `subject`, and the group does not have it. Write \
                           `let subject = ...` in the group";
            self.cx.error(word, message);
        }
        let Some(matcher) = self.cx.matchers.get(&should.name).cloned() else {
            let known = similar(&should.name, self.cx.matchers.keys());
            let advice = known.map_or(String::new(), |known| {
                format!(", maybe you meant `{known}`")
            });
            let message = format!("there is no `matcher {}`{advice}", should.name);
            self.cx.error(should.name_span, message);
            return;
        };
        if !has_subject {
            return;
        }
        let value = self.value(subject);
        let ty = self.f.vars[value].ty;
        let count = self.cx.error_count();
        let signature = self.cx.matcher(&matcher, ty);
        let place = self.cx.places.get(&should.name_span.start);
        let note = place.map_or(String::new(), |place| format!(". Used at: {place}"));
        self.cx.tell_once(count, &[text_of(&matcher)], &note);
        let object = Some(value);
        let result = self.call_function(
            &should.name,
            &signature,
            object,
            &should.args,
            None,
            should.span,
        );
        let compared = Checked::Subject(value);
        let check = InstrKind::Assert {
            value: result,
            compared,
        };
        self.emit(check, should.span);
    }
}
