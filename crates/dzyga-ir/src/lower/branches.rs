//! `in` branches. Each becomes checks from left to right: no match, go to the next one.

use dzyga_syntax::ast::{
    Branch, ClassKind, Expr, ExprKind, FieldPattern, Pattern, PatternKind, TypePath,
};
use dzyga_syntax::{Error, Op, Span, VALUE};

use super::classes::BUILTIN_TYPES;
use super::flow::Flow;
use super::scopes::{Missing, Named, with_article};
use super::{Builder, LocalKind, Place};
use crate::cover::{Cover, MAX_STEPS, Shape, Stop};
use crate::ir::have_common;
use crate::types::told;
use crate::{BlockId, ClassId, End, InstrKind, Ty, VarId, Written};

/// The number of the value whose `nil` always goes to this branch.
fn takes_nil(branch: &Branch) -> Option<usize> {
    if branch.condition.is_some() {
        return None;
    }
    let is_nil = |pattern: &Pattern| match &pattern.kind {
        PatternKind::Literal(literal) => literal.kind == ExprKind::Nil,
        _ => false,
    };
    let takes = |pattern: &Pattern| match &pattern.kind {
        PatternKind::Either(patterns) => patterns.iter().any(is_nil),
        _ => is_nil(pattern),
    };
    let any = |pattern: &Pattern| matches!(pattern.kind, PatternKind::Any | PatternKind::Name(_));
    let taken = branch.patterns.iter().position(takes)?;
    let mut others = branch.patterns.iter().enumerate();
    others
        .all(|(i, pattern)| i == taken || any(pattern))
        .then_some(taken)
}

impl Table {
    /// The same values with other branches above and with all steps left.
    fn with_rows(&self, rows: Vec<Vec<Shape>>) -> Self {
        Self {
            columns: self.columns.clone(),
            rows,
            broken: false,
            steps: MAX_STEPS,
        }
    }
}

/// The value being checked and what is known from its type.
type Checked = (VarId, Ty);

/// What the branches from the first one down to this place take.
struct Table {
    columns: Vec<Ty>,
    /// Branches without a condition.
    rows: Vec<Vec<Shape>>,
    /// Some pattern was wrong or a type is not known: it is not clear what is left.
    broken: bool,
    /// How many steps are left for everything except the last question: whether all values are
    /// covered.
    steps: usize,
}

impl Builder<'_> {
    /// Branches right in a `def` have no `value`: they check its parameters. `result` is the
    /// variable for the value, if it is needed.
    pub fn case(
        &mut self,
        value: Option<&Expr>,
        branches: &[Branch],
        result: Option<VarId>,
        hint: Ty,
        span: Span,
    ) {
        let mut broken = false;
        let (values, def, place) = match value {
            Some(value) => {
                let known = self.known(value);
                let end = span.start + "case".len();
                let place = Span { end, ..span };
                let id = self.value(value);
                if self.needs_type(id, value.span) {
                    broken = true;
                }
                (vec![(id, known)], None, place)
            }
            None => {
                let Place::Def(def) = self.place else {
                    unreachable!("branches without a value are only allowed in `def`");
                };
                (self.params_now(span), Some(def.name.as_str().into()), span)
            }
        };
        let columns = values.iter().map(|(id, _)| match self.f.vars[*id].ty {
            // It has already been told.
            Ty::Dynamic if broken => told(),
            ty => ty,
        });
        let mut table = Table {
            columns: columns.collect(),
            rows: Vec::new(),
            broken,
            steps: MAX_STEPS,
        };
        let after = self.block();
        let mut ways = Vec::new();
        for branch in branches {
            let next = self.block();
            let shapes = self.shapes(&mut table, branch);
            // A pattern changes nothing, but the condition after it can.
            let mut others = vec![self.flow_now()];
            self.scoped(|b| {
                let mut names = Vec::new();
                for (pattern, value) in branch.patterns.iter().zip(&values) {
                    b.pattern(pattern, value, next, &mut names);
                }
                for (name, value, span) in names {
                    b.branch_name(name, value, span);
                }
                for (i, shape) in shapes.iter().flatten().enumerate() {
                    if !shape.takes_nil() {
                        b.is_not_nil(value, i);
                    }
                }
                if let Some(condition) = &branch.condition {
                    let thrown = b.thrown_now();
                    let tested = b.condition(condition);
                    if let Some((span, what)) = b.thrown_in_condition(thrown) {
                        let message = format!(
                            "the condition of a branch must change nothing, and no error can leave \
                             it, but {what}. Catch it: `... rescue false`"
                        );
                        b.type_error(span, message);
                    }
                    b.thrown_since(thrown);
                    let what = "the condition of a branch must change nothing";
                    b.cx.conditions.push((condition.span, what.into()));
                    b.check(tested.value, next);
                    b.flow = tested.yes;
                    others.push(tested.no);
                }
                b.branch_body(&branch.body, result, hint, place);
            });
            ways.push(self.flow_now());
            self.end(End::Jump(after));
            self.f.current = next;
            self.flow = Flow::join(others);
            if let Some(shapes) = shapes
                && branch.condition.is_none()
            {
                table.rows.push(shapes);
            }
            for (taken, &(checked, _)) in values.iter().enumerate() {
                if takes_nil(branch) == Some(taken) || self.no_nil_left(&mut table, taken) {
                    self.f.vars[checked].ty = self.cx.without_nil(self.f.vars[checked].ty);
                    self.is_not_nil(value, taken);
                }
            }
        }
        self.check_covered(&table, branches, place);
        let values = values.into_iter().map(|(value, _)| value).collect();
        self.emit(InstrKind::NoBranch { def, values }, place);
        self.end(End::Jump(after));
        self.f.current = after;
        self.flow = Flow::join(ways);
    }

    /// The variable whose value has this number is not `nil` from here on.
    fn is_not_nil(&mut self, value: Option<&Expr>, number: usize) {
        let name = match value {
            Some(value) => match &value.kind {
                ExprKind::Local(name) => Some(name.clone()),
                _ => None,
            },
            None => {
                let params = self.def.iter().flat_map(|def| &def.params);
                let mut params = params.filter(|param| !param.block);
                params.nth(number).map(|param| param.name.clone())
            }
        };
        if let Some(name) = name {
            let flow = self.flow.clone();
            self.flow = self.with_sure(flow, &name);
        }
    }

    /// Values of the `def` parameters before the first branch. Taken by number: `_` may repeat.
    fn params_now(&mut self, span: Span) -> Vec<Checked> {
        let first = usize::from(self.object);
        let params = self.def.iter().flat_map(|def| &def.params);
        let count = params.filter(|param| !param.block).count();
        let mut values = Vec::new();
        for i in first..first + count {
            let LocalKind::Var { id, cell, hint } = self.f.locals[i].kind.clone() else {
                unreachable!("the block is the last parameter");
            };
            let read = self.read(0, id, cell, span);
            values.push((self.emit(read, span), hint));
        }
        values
    }

    /// What is known about the type of the value: it is written for a variable, a parameter, an
    /// own field or an own method, also after `self.`.
    pub fn known(&mut self, value: &Expr) -> Ty {
        if let Some(value) = self.inside_dbg(value) {
            return self.known(value);
        }
        match &value.kind {
            ExprKind::Local(name) => match self.local(name) {
                Some((_, LocalKind::Var { hint, .. })) => *hint,
                _ => Ty::Unknown,
            },
            ExprKind::Name(name) => self
                .own_field(name)
                .map(|field| field.hint)
                .or_else(|| self.own_method(name).map(|method| method.result))
                .unwrap_or_default(),
            ExprKind::Call {
                receiver: Some(receiver),
                name,
                ..
            } if receiver.kind == ExprKind::SelfRef => self.self_hint(name).unwrap_or_default(),
            _ => Ty::Unknown,
        }
    }

    /// We go on if the condition is true, otherwise to the next branch.
    pub fn check(&mut self, condition: VarId, next: BlockId) {
        let yes = self.block();
        self.branch(condition, yes, next);
        self.f.current = yes;
    }

    /// Checks a value against a pattern. `names` gets the new variables, after an error too, so that
    /// they are not reported below. They are created when all the values of the branch match.
    fn pattern<'p>(
        &mut self,
        pattern: &'p Pattern,
        checked: &Checked,
        next: BlockId,
        names: &mut Vec<(&'p str, VarId, Span)>,
    ) {
        let span = pattern.span;
        let (value, hint) = checked;
        let mut value = *value;
        match &pattern.kind {
            PatternKind::Any => {}
            PatternKind::Name(name) => names.push((name, value, span)),
            PatternKind::Literal(literal) => {
                let literal = self.value(literal);
                let same = self.emit(InstrKind::IsLiteral { value, literal }, span);
                self.check(same, next);
            }
            PatternKind::Range {
                start,
                end,
                exclusive,
            } => {
                let range = InstrKind::Range {
                    start: start.as_ref().map(|start| self.value(start)),
                    end: end.as_ref().map(|end| self.value(end)),
                    exclusive: *exclusive,
                };
                let range = self.emit(range, span);
                let inside = self.emit(InstrKind::InRange { value, range }, span);
                self.check(inside, next);
            }
            // One matched: the others are not checked.
            PatternKind::Either(patterns) => {
                let found = self.block();
                let (last, before) = patterns
                    .split_last()
                    .expect("there are two or more patterns");
                for pattern in before {
                    let other = self.block();
                    self.pattern(pattern, checked, other, names);
                    self.end(End::Jump(found));
                    self.f.current = other;
                }
                self.pattern(last, checked, next, names);
                self.end(End::Jump(found));
                self.f.current = found;
            }
            PatternKind::Variant { name, data } => {
                let known = match self.cx.without_nil(*hint) {
                    Ty::Enum(id) => Some(self.cx.enums[id].clone()),
                    _ => None,
                };
                let variant = known.as_ref().map(|e| e.about.matched(name, data.len()));
                let variant = match variant.transpose() {
                    Ok(variant) => variant,
                    Err(problem) => {
                        let end = span.start + 1 + name.len();
                        self.cx.error(Span { end, ..span }, problem);
                        None
                    }
                };
                let is_variant = InstrKind::IsVariant {
                    value,
                    name: name.as_str().into(),
                    count: data.len(),
                };
                let same = self.emit(is_variant, span);
                self.check(same, next);
                for (index, pattern) in data.iter().enumerate() {
                    if pattern.kind == PatternKind::Any {
                        continue;
                    }
                    let hint = known.as_ref().zip(variant);
                    let hint = hint.map(|(known, id)| known.data[id].params[index].ty);
                    let read = InstrKind::Data {
                        value,
                        name: name.as_str().into(),
                        index,
                    };
                    let part = self.emit(read, pattern.span);
                    if let Some(ty) = self.data_type(value, name, index) {
                        self.f.vars[part].ty = ty;
                    }
                    self.pattern(pattern, &(part, hint.unwrap_or_default()), next, names);
                }
            }
            PatternKind::Struct { path, fields } => {
                let class = self.branch_struct(path);
                let class = class.map(|class| self.branch_types(class, value));
                if let Some(class) = class {
                    let same = self.emit(InstrKind::IsClass { value, class }, span);
                    self.check(same, next);
                    value = self.narrowed(value, class, span);
                }
                let is_wrong = class.is_some_and(|class| self.wrong_fields(class, fields));
                for field in fields.iter().filter(|_| !is_wrong) {
                    let hint = class.and_then(|class| self.branch_field(class, field));
                    // Like `point.x`: through the getter, if there is one.
                    let read = InstrKind::Method {
                        receiver: value,
                        name: field.name.as_str().into(),
                        args: Vec::new(),
                        written: Written::default(),
                        block: None,
                    };
                    self.cx.getters.push(field.name_span);
                    let part = self.emit(read, field.name_span);
                    self.pattern(
                        &field.pattern,
                        &(part, hint.unwrap_or_default()),
                        next,
                        names,
                    );
                }
            }
            PatternKind::Const(path) => self.lone_name(path),
            PatternKind::Class { name, path } => {
                if let Some(class) = self.branch_class(path) {
                    let class = self.branch_types(class, value);
                    let same = self.emit(InstrKind::IsClass { value, class }, span);
                    self.check(same, next);
                    value = self.narrowed(value, class, span);
                }
                if let Some(name) = name {
                    let end = span.start + name.len();
                    names.push((name, value, Span { end, ..span }));
                }
            }
        }
    }

    /// The same value, but we know that it is an object of this class.
    fn narrowed(&mut self, value: VarId, class: ClassId, span: Span) -> VarId {
        let ty = self.self_type(class, span);
        if self.cx.accepts(ty, self.f.vars[value].ty) && self.f.vars[value].ty.is_known() {
            return value;
        }
        let same = self.emit(InstrKind::Move(value), span);
        self.f.vars[same].ty = ty;
        same
    }

    /// A new variable of the branch. It gets a struct as a copy.
    fn branch_name(&mut self, name: &str, mut value: VarId, span: Span) {
        self.check_name(name, span, "the variable");
        if self.f.not_nil.contains(&span.start) {
            let ty = self.cx.without_nil(self.f.vars[value].ty);
            value = self.emit(InstrKind::Move(value), span);
            self.f.vars[value].ty = ty;
        }
        self.declare(name, Ty::Unknown, InstrKind::Copy(value), span);
    }

    /// `in Timeout`: only a name with a capital letter.
    fn lone_name(&mut self, path: &TypePath) {
        if let Some(message) = self.cx.closed_path(self.scope, &path.path) {
            self.cx.error(path.span, message);
            return;
        }
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        let name = path.path.join("::");
        let kind = match self.cx.find_path(self.scope, &names) {
            Ok(Named::Class(id)) => Some(self.cx.classes[id].kind),
            _ if names == ["Error"] => Some(ClassKind::Error),
            _ => None,
        };
        let message = match kind {
            Some(ClassKind::Error) => {
                self.unsupported(path.span, "checking an error in an `in` branch");
                return;
            }
            Some(ClassKind::Mixin) => {
                format!("a mixin is checked in a branch like this: `in _ : {name}`")
            }
            Some(ClassKind::Actor) => {
                format!("an actor is checked in a branch like this: `in _ : {name}`")
            }
            Some(ClassKind::Class) => {
                format!("a class is checked in a branch like this: `in _ : {name}`")
            }
            Some(ClassKind::Struct) if self.is_wrapper(&names) => {
                format!("a struct is checked in a branch like this: `in {name}(_)`")
            }
            Some(ClassKind::Struct) => {
                format!("a struct is checked in a branch like this: `in {name}(field: ...)`")
            }
            None => format!(
                "a constant is not allowed in a branch, compare in a condition: `in n if n == \
                 {name}`"
            ),
        };
        self.cx.error(path.span, message);
    }

    /// What is named in the branch. `what` is what must be there.
    fn branch_type(&mut self, path: &TypePath, what: &str) -> Option<Named> {
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        let is_error = match self.cx.find_path(self.scope, &names) {
            Ok(Named::Class(id)) => self.cx.classes[id].kind == ClassKind::Error,
            _ => names == ["Error"],
        };
        if is_error {
            self.unsupported(path.span, "checking an error in an `in` branch");
            return None;
        }
        self.named_type(path, what)
    }

    /// The class, struct or `error` with this name. `what` is what must be in this place.
    pub fn named_type(&mut self, path: &TypePath, what: &str) -> Option<Named> {
        let name = path.path.join("::");
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        let message = if let Some(message) = self.cx.closed_path(self.scope, &path.path) {
            message
        } else if BUILTIN_TYPES.contains(&name.as_str()) {
            format!("`{name}` is a built-in type, but a valid {what} name is needed here")
        } else {
            match self.cx.find_path(self.scope, &names) {
                Ok(found @ Named::Class(_)) => return Some(found),
                Ok(Named::Enum(_)) => {
                    format!("`{name}` is an `enum`, but a valid {what} name is needed here")
                }
                Ok(Named::Module(_)) => {
                    format!("`{name}` is a module, but a valid {what} name is needed here")
                }
                Ok(Named::Const(_)) => {
                    format!("`{name}` is a constant, but a valid {what} name is needed here")
                }
                Ok(Named::Table(_)) => {
                    format!("`{name}` is a shared table, but a valid {what} name is needed here")
                }
                Ok(Named::Root) => {
                    format!("`{name}` is a supervisor, but a valid {what} name is needed here")
                }
                Ok(Named::TypeName(id)) => self.cx.not_a_name(id),
                Err(Missing::Error(_)) if names.len() == 1 => {
                    format!("there is no {what} `{name}`")
                }
                Err(Missing::Error(message)) => message,
                Err(Missing::Told | Missing::Parent(_)) => return None,
            }
        };
        self.cx.error(path.span, message);
        None
    }

    fn branch_class(&mut self, path: &TypePath) -> Option<ClassId> {
        let Some(Named::Class(id)) = self.branch_type(path, "class") else {
            return None;
        };
        if self.cx.classes[id].kind == ClassKind::Struct {
            let name = path.path.join("::");
            let message = format!(
                "`{name}` is a struct, but a valid class name is needed here. Unpack fields of a \
                 struct like this: `in {name}(field: ...)`"
            );
            self.cx.error(path.span, message);
            return None;
        }
        Some(id)
    }

    fn branch_struct(&mut self, path: &TypePath) -> Option<ClassId> {
        let Some(Named::Class(id)) = self.branch_type(path, "struct") else {
            return None;
        };
        if self.cx.classes[id].kind != ClassKind::Struct {
            let what = with_article(self.cx.classes[id].kind);
            let name = path.path.join("::");
            let last = path.path.last().expect("a path has at least one name");
            let short = last.chars().next().map(|c| c.to_lowercase().to_string());
            let short = short.unwrap_or_default();
            let message = format!(
                "`{name}` is {what}, but only a struct has its fields unpacked in a branch. \
                 Write `in {short} : {name}`"
            );
            self.cx.error(path.span, message);
            return None;
        }
        Some(id)
    }

    fn is_wrapper(&self, names: &[&str]) -> bool {
        let found = self.cx.find_path(self.scope, names);
        matches!(found, Ok(Named::Class(id)) if self.cx.classes[id].is_wrapper)
    }

    /// Whether the fields are written in a wrong way: names are needed for all structs but
    /// `struct OrderId(Int)`. Tells about it.
    fn wrong_fields(&mut self, class: ClassId, fields: &[FieldPattern]) -> bool {
        let class = &self.cx.classes[class];
        let Some(wrong) = fields.iter().find(|one| one.is_named == class.is_wrapper) else {
            return false;
        };
        let name = &class.name;
        let message = if class.is_wrapper {
            format!("`{name}` has one value, its pattern has no name: `{name}({VALUE})`")
        } else {
            let field = class.first_field().unwrap_or("x");
            format!("fields need names: `{name}({field}: ...)`")
        };
        self.cx.error(wrong.name_span, message);
        true
    }

    /// Checks that this field is visible here. The result is what is known from its type.
    fn branch_field(&mut self, class: ClassId, field: &FieldPattern) -> Option<Ty> {
        match self.cx.classes[class].readable(&field.name, self.text_class(), !self.is_dynamic) {
            Ok(hint) => Some(hint),
            Err(problem) => {
                self.cx.error(field.name_span, problem);
                None
            }
        }
    }
}

// What the branches take

impl Builder<'_> {
    /// Checks types in the patterns of the branch and tells if it takes nothing. `None` if there is
    /// nothing to say about it.
    fn shapes(&mut self, table: &mut Table, branch: &Branch) -> Option<Vec<Shape>> {
        let mut shapes = Vec::new();
        let mut names = Vec::new();
        for (pattern, ty) in branch.patterns.iter().zip(&table.columns) {
            shapes.push(self.shape(pattern, *ty, &mut names));
        }
        let (Some(first), Some(last)) = (branch.patterns.first(), branch.patterns.last()) else {
            return None;
        };
        let place = Span {
            end: last.span.end,
            ..first.span
        };
        let shapes: Option<Vec<Shape>> = shapes.into_iter().collect();
        let Some(shapes) = shapes else {
            table.broken = true;
            return None;
        };
        if self.cx.is_dynamic(place) {
            return Some(shapes);
        }
        if self.missing(table, &shapes) == Ok(None) {
            let mut alone = table.with_rows(Vec::new());
            let message = match self.missing(&mut alone, &shapes) {
                Ok(None) => "this branch never runs: there are no such values",
                _ => "this branch never runs: the branches above take all its values",
            };
            self.cx.warnings.push(Error {
                span: place,
                message: message.into(),
            });
        }
        // A name does not get `nil` if the branches above take it.
        for name in names {
            let columns = branch.patterns.iter().zip(&table.columns);
            let shapes = columns.map(|(pattern, ty)| self.nil_shape(pattern, *ty, name));
            let shapes: Option<Vec<Shape>> = shapes.collect();
            if shapes.is_some_and(|shapes| self.missing(table, &shapes) == Ok(None)) {
                self.f.not_nil.insert(name);
            }
        }
        Some(shapes)
    }

    /// Values that this row takes and the branches above do not.
    fn missing(&self, table: &mut Table, row: &[Shape]) -> Result<Option<Vec<String>>, Stop> {
        let is_near = |known: &&Vec<Shape>| {
            let mut pairs = known.iter().zip(row);
            !pairs.any(|(known, asked)| known.is_apart(asked))
        };
        let rows = table.rows.iter().filter(is_near);
        let rows: Vec<Vec<&Shape>> = rows.map(|row| row.iter().collect()).collect();
        let mut cover = Cover {
            classes: self.classes(),
            enums: self.enums(),
            types: &self.cx.types,
            steps: &mut table.steps,
        };
        cover.missing(&rows, row.iter().collect(), table.columns.clone())
    }

    /// Whether the branches above take `nil` in this column with any other values.
    fn no_nil_left(&self, table: &mut Table, column: usize) -> bool {
        if !matches!(table.columns[column], Ty::Optional(_)) {
            return false;
        }
        let mut row = vec![Shape::Any; table.columns.len()];
        row[column] = Shape::Nil;
        self.missing(table, &row) == Ok(None)
    }

    /// An error if there are values without a branch.
    fn check_covered(&mut self, table: &Table, branches: &[Branch], place: Span) {
        let takes_all = |row: &Vec<Shape>| row.iter().all(|shape| *shape == Shape::Any);
        if table.broken || self.cx.is_dynamic(place) || table.rows.iter().any(takes_all) {
            return;
        }
        let any = vec!["_"; table.columns.len()].join(", ");
        let mut table = table.with_rows(table.rows.clone());
        let row = vec![Shape::Any; table.columns.len()];
        let message = match self.missing(&mut table, &row) {
            Ok(None) | Err(Stop::UnknownType) => return,
            Err(Stop::TooLong) => format!("too many cases to check, add `in {any}` at the end"),
            Ok(Some(values)) => {
                let values = values.join(", ");
                let is_partial = branches.iter().any(|branch| branch.condition.is_some());
                let note = if is_partial {
                    ". A branch with a condition does not count"
                } else {
                    ""
                };
                if values == any {
                    format!("other values have no branch, add `in {any}`{note}")
                } else {
                    format!("`{values}` has no branch, add `in {values}` or `in {any}`{note}")
                }
            }
        };
        self.type_error(place, message);
    }

    /// The type of the data of the variant, if the type of the value is known.
    fn data_type(&self, value: VarId, name: &str, index: usize) -> Option<Ty> {
        let Ty::Enum(id) = self.cx.without_nil(self.f.vars[value].ty) else {
            return None;
        };
        let about = &self.enums()[id];
        let variant = about.variant(name).ok()?;
        about.variants[variant].types.get(index).copied()
    }

    /// The same as `shape`, but the name from this place takes only `nil`. Has no errors.
    fn nil_shape(&mut self, pattern: &Pattern, ty: Ty, name: usize) -> Option<Shape> {
        self.f.only_nil = Some(name);
        let shape = self.shape(pattern, ty, &mut Vec::new());
        self.f.only_nil = None;
        shape
    }

    /// What the pattern takes from the values of this type. `None` if the pattern has an error or
    /// the type is not known. `names` gets places of names that can be `nil`.
    fn shape(&mut self, pattern: &Pattern, ty: Ty, names: &mut Vec<usize>) -> Option<Shape> {
        let span = pattern.span;
        let inner = self.cx.without_nil(ty);
        match &pattern.kind {
            PatternKind::Any => return Some(Shape::Any),
            PatternKind::Name(_) => {
                if self.f.only_nil == Some(span.start) {
                    return Some(Shape::Nil);
                }
                if inner != ty {
                    names.push(span.start);
                }
                return Some(Shape::Any);
            }
            PatternKind::Either(patterns) => {
                let shapes = patterns.iter().map(|part| self.shape(part, ty, names));
                let shapes: Vec<_> = shapes.collect();
                return Some(Shape::Either(shapes.into_iter().collect::<Option<_>>()?));
            }
            _ if !ty.is_known() => return None,
            PatternKind::Literal(literal) if literal.kind == ExprKind::Nil => {
                return Some(if inner == ty {
                    Shape::Nothing
                } else {
                    Shape::Nil
                });
            }
            _ => {}
        }
        let is_mixin = matches!(inner, Ty::Mixin(_));
        match (&pattern.kind, inner) {
            (PatternKind::Literal(literal), _) => {
                let (got, shape) = literal_shape(literal, inner)?;
                if let Some(shape) = shape {
                    return Some(shape);
                }
                let got = self.cx.type_name(got);
                self.wrong_pattern(&format!("`{got}`"), ty, span);
                None
            }
            (
                PatternKind::Range {
                    start,
                    end,
                    exclusive,
                },
                Ty::Int | Ty::Float,
            ) => {
                let first = start
                    .as_ref()
                    .map_or(Some(i64::MIN), |start| number(start))?;
                let last = end.as_ref().map_or(Some(i64::MAX), |end| number(end))?;
                let is_open = *exclusive && end.is_some();
                if first > last || is_open && first == last {
                    return Some(Shape::Nothing);
                }
                Some(if inner == Ty::Int {
                    Shape::Int(first, last - i64::from(is_open))
                } else {
                    Shape::Key(format!("{first}..{last} {is_open}"))
                })
            }
            (PatternKind::Range { .. }, _) => {
                self.wrong_pattern("a range of numbers", ty, span);
                None
            }
            (PatternKind::Variant { name, data }, Ty::Enum(id)) => {
                let about = self.enums()[id].clone();
                match about.matched(name, data.len()) {
                    Ok(variant) => {
                        let types = &about.variants[variant].types;
                        let shapes = data.iter().zip(types);
                        let shapes = shapes.map(|(part, ty)| self.shape(part, *ty, names));
                        let shapes: Vec<_> = shapes.collect();
                        let shapes = shapes.into_iter().collect::<Option<_>>()?;
                        Some(Shape::Variant(variant, shapes))
                    }
                    Err(problem) => {
                        let end = span.start + 1 + name.len();
                        self.type_error(Span { end, ..span }, problem);
                        None
                    }
                }
            }
            (PatternKind::Variant { name, data }, Ty::Symbol) => {
                if data.is_empty() {
                    return Some(Shape::Key(name.clone()));
                }
                let message = format!("`:{name}` is a plain symbol here, it has no data");
                self.type_error(span, message);
                None
            }
            (PatternKind::Variant { name, .. }, _) => {
                self.wrong_pattern(&format!("variant `:{name}`"), ty, span);
                None
            }
            (PatternKind::Struct { path, fields }, _) => {
                let class = self.shape_class(path, inner)?;
                let object = Ty::Struct(class);
                if inner != object && !(is_mixin && self.cx.accepts(inner, object)) {
                    let name = self.cx.described[class].name.clone();
                    self.wrong_pattern(&format!("`{name}`"), ty, path.span);
                    return None;
                }
                let mut shapes = Vec::new();
                for part in fields {
                    let about = self.cx.classes[class].clone();
                    let ty = about
                        .readable(&part.name, self.text_class(), !self.is_dynamic)
                        .ok()?;
                    let id = about.field(&part.name)?;
                    shapes.push((id, ty, self.shape(&part.pattern, ty, names)));
                }
                let shapes = shapes.into_iter();
                let shapes = shapes.map(|(id, ty, shape)| Some((id, ty, shape?)));
                let class = self.cx.types.base(class);
                Some(Shape::Struct(class, shapes.collect::<Option<_>>()?))
            }
            (PatternKind::Class { path, .. }, _) => {
                let class = self.shape_class(path, inner)?;
                let object = self.self_type(class, span);
                if self.cx.accepts(object, inner) {
                    // Any object fits, but not `nil`.
                    let all = if inner == ty {
                        Shape::Any
                    } else {
                        Shape::Object(self.cx.types.base(class))
                    };
                    return Some(all);
                }
                let is_possible = inner
                    .class()
                    .is_some_and(|inner| have_common(&self.cx.described, inner, class));
                if self.cx.accepts(inner, object) || is_possible {
                    return Some(Shape::Object(self.cx.types.base(class)));
                }
                let name = self.cx.described[class].name.clone();
                self.wrong_pattern(&format!("`{name}`"), ty, path.span);
                None
            }
            // `lone_name` tells about it.
            _ => None,
        }
    }

    fn wrong_pattern(&mut self, what: &str, ty: Ty, span: Span) {
        let advice = if ty == Ty::Dynamic {
            ", tell its type first: `.as(Int)`"
        } else {
            ""
        };
        let ty = self.cx.type_name(ty);
        let message = format!("the branch has {what}, but the value here is `{ty}`{advice}");
        self.type_error(span, message);
    }

    /// The class from a pattern together with its types: they come from the type of the value.
    fn shape_class(&mut self, path: &TypePath, value: Ty) -> Option<ClassId> {
        let class = self.quiet_class(path)?;
        match self.cx.types_of_value(class, value) {
            Ok(class) => Some(class),
            Err(param) => {
                let (name, param) = (path.path.join("::"), self.cx.types.param_name(param));
                let value = self.cx.type_name(value);
                let message = format!(
                    "cannot tell what `{param}` of `{name}` is: the value here is `{value}`"
                );
                self.type_error(path.span, message);
                None
            }
        }
    }

    /// The same, `shape` tells about the errors.
    fn branch_types(&self, class: ClassId, value: VarId) -> ClassId {
        let value = self.cx.without_nil(self.f.vars[value].ty);
        let unknown = || {
            let base = self.cx.base_of(Named::Class(class));
            let ty = base.map(|base| self.cx.with_unknown(base));
            ty.and_then(Ty::class).unwrap_or(class)
        };
        self.cx
            .types_of_value(class, value)
            .unwrap_or_else(|_| unknown())
    }

    /// The class from a pattern. `pattern` tells about a wrong name.
    fn quiet_class(&self, path: &TypePath) -> Option<ClassId> {
        let names: Vec<&str> = path.path.iter().map(String::as_str).collect();
        match self.cx.find_path(self.scope, &names) {
            Ok(Named::Class(id)) if id < self.cx.described.len() => Some(id),
            _ => None,
        }
    }
}

/// The number from a pattern, also with a minus.
fn number(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::Int(value) => i64::try_from(*value).ok(),
        ExprKind::Unary {
            op: Op::Minus,
            value,
        } => match value.kind {
            ExprKind::Int(value) => 0i64.checked_sub_unsigned(value),
            _ => None,
        },
        _ => None,
    }
}

/// The type of the literal, and what it takes from values of type `ty` if it fits them.
fn literal_shape(literal: &Expr, ty: Ty) -> Option<(Ty, Option<Shape>)> {
    let (value, minus) = match &literal.kind {
        ExprKind::Unary { value, .. } => (&**value, "-"),
        _ => (literal, ""),
    };
    Some(match &value.kind {
        ExprKind::Int(_) => {
            let number = number(literal)?;
            let shape = match ty {
                Ty::Int => Some(Shape::Int(number, number)),
                Ty::Float => Some(Shape::Key(number.to_string())),
                _ => None,
            };
            (Ty::Int, shape)
        }
        ExprKind::Float(number) => {
            // `1.0` and `1` are the same value.
            let text = match format!("{minus}{number}").as_str() {
                "-0" => "0".to_string(),
                text => text.to_string(),
            };
            (Ty::Float, (ty == Ty::Float).then_some(Shape::Key(text)))
        }
        ExprKind::Bool(value) => (Ty::Bool, (ty == Ty::Bool).then_some(Shape::Bool(*value))),
        ExprKind::Str(parts) => {
            let text = format!("{parts:?}");
            (Ty::Text, (ty == Ty::Text).then_some(Shape::Key(text)))
        }
        _ => return None,
    })
}
