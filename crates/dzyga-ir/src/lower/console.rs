//! Console: each input is appended to the program. Numbers of the earlier functions, classes,
//! `enum`s and constants do not change, so the earlier values keep working.

use std::rc::Rc;

use dzyga_syntax::ast::{ClassKind, Expr, ExprKind};
use dzyga_syntax::{Error, ModuleMacro, Sources, Span, Tree};

use super::classes::no_text;
use super::debugger::{Point, Stopped};
use super::library::TextId;
use super::type_names::{Unfolded, has_names, unfold_input};
use super::{
    Builder, Context, Item, LocalKind, Owner, Place, bodies, extensions, internals, is_declaration,
    lower_items, with_library,
};
use crate::{ConstId, End, FuncId, InstrKind, PointId, Program, Ty};

/// Gets the program with an input and the number of its function.
pub(super) type Look<'l> = &'l mut dyn FnMut(&Context, &Program, FuncId);

pub struct Console {
    cx: Context,
    /// Whoever runs an earlier input can still hold the program as it was then.
    program: Rc<Program>,
    /// Console variables in the order an input gets their cells.
    vars: Vec<ConsoleVar>,
    /// Whether there was an input with its own `assert_raises` function: after it this is an
    /// ordinary name.
    own_check: bool,
}

#[derive(Clone)]
pub struct ConsoleVar {
    pub name: String,
    pub hint: Ty,
    pub ty: Ty,
    /// Whether some lambda changes it.
    pub loose: bool,
}

pub struct Opened {
    /// The console or all errors of the project.
    pub console: Result<Console, Vec<Error>>,
    pub warnings: Vec<Error>,
}

pub struct Added {
    /// The function of the input. Its first parameters are the cells of the console variables,
    /// earlier and new ones.
    /// Returns the text of the last value, and `nil` after a declaration.
    pub func: Result<FuncId, Vec<Error>>,
    pub warnings: Vec<Error>,
}

impl Console {
    /// A console that sees the names of the project. Commands of its files are checked but not run.
    /// `Program::MAIN` computes the constants.
    pub fn open(trees: &[Tree], sources: &Sources) -> Opened {
        let new = || Context {
            in_console: true,
            internals: internals(trees),
            ..Context::new(Rc::default())
        };
        let project = Some((sources, None));
        let (mut cx, program) = with_library(new, &bodies(trees), None, project, true);
        let program = program.and_then(|program| cx.check_types().map(|()| program));
        let warnings = std::mem::take(&mut cx.warnings);
        let console = program.map(|program| Self::of(cx, program));
        Opened { console, warnings }
    }

    /// Continues this program.
    pub(super) fn of(mut cx: Context, program: Program) -> Self {
        // Test groups have class numbers too.
        let groups = cx.classes.len();
        let no_text = || Rc::new(no_text(ClassKind::Class));
        cx.old_classes.resize_with(groups, no_text);
        Self {
            cx,
            program: Rc::new(program),
            vars: Vec::new(),
            own_check: false,
        }
    }

    pub fn program(&self) -> &Rc<Program> {
        &self.program
    }

    /// Names of the variables: the next input is parsed with them.
    pub fn vars(&self) -> Vec<String> {
        self.vars.iter().map(|var| var.name.clone()).collect()
    }

    /// Appends an input. If it has errors, everything stays as it was.
    pub fn add(&mut self, tree: &Tree) -> Added {
        self.add_at(tree, None, None)
    }

    /// The console has new macros in modules: errors advise them.
    pub fn know_macros(&mut self, macros: &[ModuleMacro]) {
        self.cx.macros = macros.to_vec();
    }

    /// Shows what the program would be with this input, if the input has no errors. Everything
    /// stays as it was.
    pub(super) fn look(&mut self, tree: &Tree, stopped: Option<&mut Stopped>, look: Look) {
        self.add_at(tree, stopped, Some(look));
    }

    pub(super) fn context(&self) -> &Context {
        &self.cx
    }

    /// Whether the program has a `debugger`.
    pub fn can_stop(&self) -> bool {
        !self.cx.points.is_empty()
    }

    /// What is visible at the `debugger` with this number.
    pub fn stop(&self, point: PointId) -> Stopped {
        Stopped::new(self.cx.points[point].clone(), &self.program)
    }

    /// The same as `add`, but as if the input stood at the `debugger`.
    pub fn add_stopped(&mut self, tree: &Tree, stopped: &mut Stopped) -> Added {
        self.add_at(tree, Some(stopped), None)
    }

    fn add_at(
        &mut self,
        tree: &Tree,
        mut stopped: Option<&mut Stopped>,
        mut look: Option<Look>,
    ) -> Added {
        let mut library = Vec::new();
        loop {
            let look = look.as_mut().map(|look| &mut **look as Look);
            match self.add_with(tree, &library, stopped.as_deref_mut(), look) {
                Ok(added) => return added,
                Err(wanted) => library.extend(wanted),
            }
        }
    }

    /// Or the texts of the library this input needs, then everything stays as it was.
    fn add_with(
        &mut self,
        tree: &Tree,
        library: &[TextId],
        stopped: Option<&mut Stopped>,
        look: Option<Look>,
    ) -> Result<Added, Vec<TextId>> {
        let mut cx = self.cx.for_input(tree.start);
        cx.internals.extend(&tree.internals);
        if let Some(stopped) = &stopped {
            // The input is a part of the file that has the `debugger`.
            cx.same_files
                .insert(cx.files.len(), stopped.point.file_number);
        }
        let merged = extensions::merge(&[&tree.body]).unwrap_or_default();
        let body = merged.files.first().map_or(&tree.body, |body| body);
        cx.outside_text.extend(merged.outside);
        let unfolded = self.unfolded(tree, body, library)?;
        let body = unfolded.files.first().map_or(body, |body| body);
        cx.wrong_names = unfolded.wrong;
        cx.errors.extend(unfolded.errors);
        let first = self.program.functions.len();
        let mut items = Vec::new();
        let mut next_id = first + 1;
        cx.collect_main(body, &mut items, &mut next_id);
        cx.collect_library(library, &mut items, &mut next_id);
        cx.finish_collect(&items, next_id);
        let span = Span {
            start: tree.start,
            end: tree.start,
        };
        cx.check_exposed(&items);
        let own_check = self.own_check || cx.has_own_check(span);
        if own_check && stopped.is_none() {
            let file = cx.file(span);
            cx.own_checks.insert(file);
        }
        cx.check_no_tests(body);
        items.retain(|item| !matches!(item, Item::Test(..) | Item::Group(..) | Item::Setup(_)));

        let old = stopped.as_ref().map_or(&self.vars, |stopped| &stopped.vars);
        let (known, visible) = match &stopped {
            Some(stopped) => (old.len(), stopped.names().len()),
            None => (old.len(), old.len()),
        };
        let new = tree.locals[visible..].iter();
        let new = new.map(|name| ConsoleVar {
            name: name.clone(),
            hint: Ty::Unknown,
            ty: Ty::Never,
            loose: false,
        });
        let mut vars: Vec<_> = old.iter().cloned().chain(new).collect();
        let point = stopped.as_ref().map(|stopped| stopped.point.clone());
        let input = Builder::input(&mut cx, body, first, &mut vars, (known, point.as_deref()));
        let functions = &mut Rc::make_mut(&mut self.program).functions;
        functions.push(input);
        lower_items(&mut cx, items, functions, &mut Vec::new());
        cx.check_exposed_constants();
        let mut checked = cx.check();
        let warnings = std::mem::take(&mut cx.warnings);

        let program = Rc::make_mut(&mut self.program);
        let known = (
            program.classes.len(),
            program.enums.len(),
            program.constants.len(),
        );
        let classes: Vec<_> = cx.describe_classes(program.classes.len()).collect();
        program.classes.own_mut().extend(classes);
        let enums = cx.enums.iter().skip(program.enums.len());
        let enums: Vec<_> = enums.map(|info| info.about.clone()).collect();
        program.enums.own_mut().extend(enums);
        let types = std::mem::replace(&mut program.types, cx.types.clone());
        program.classes.set_types(cx.types.clone());
        program.enums.set_types(cx.types.clone());
        let constants = &cx.constants[program.constants.len()..];
        program.constants.extend_from_slice(constants);
        program.misses = cx.miss_classes();
        program.code_errors = cx.code_errors();
        program.duration = cx.known_library_class(super::library::DURATION);
        let root = std::mem::replace(&mut program.root, cx.root());
        let on_error = cx.on_error.map(|known| known.func);
        let on_error = std::mem::replace(&mut program.on_error, on_error);
        if checked.is_ok() {
            cx.check_changes(program, first);
            checked = cx.check_types();
            #[cfg(debug_assertions)]
            if checked.is_ok() {
                cx.no_unknown_types(&program.functions[first..], first);
            }
        }
        let wanted = cx.wanted.take();
        if !wanted.is_empty() {
            checked = Err(Vec::new());
        }
        if let (Ok(()), Some(look)) = (&checked, look) {
            look(&cx, program, first);
            checked = Err(Vec::new());
        }
        if let Err(errors) = checked {
            program.functions.truncate(first);
            program.classes.own_mut().truncate(known.0);
            program.enums.own_mut().truncate(known.1);
            program.classes.set_types(types.clone());
            program.enums.set_types(types.clone());
            program.types = types;
            program.constants.truncate(known.2);
            program.root = root;
            program.on_error = on_error;
            if !wanted.is_empty() {
                return Err(wanted);
            }
            let func = Err(errors);
            return Ok(Added { func, warnings });
        }
        for id in cx.extensions.iter().filter(|id| **id < known.0) {
            let about = cx.extension(*id).map(|known| known.about.clone());
            program.classes.own_mut()[*id].extension = about;
        }
        self.cx = cx;
        if let Some(stopped) = stopped {
            stopped.vars = vars;
        } else {
            self.vars = vars;
            self.own_check = own_check;
        }
        Ok(Added {
            func: Ok(first),
            warnings,
        })
    }

    /// The input with full types in place of second names. There are no files if nothing changes.
    fn unfolded(
        &self,
        tree: &Tree,
        body: &[Expr],
        library: &[TextId],
    ) -> Result<Unfolded, Vec<TextId>> {
        if self.cx.type_names.is_empty() && !has_names(body) {
            return Ok(Unfolded::default());
        }
        let mut cx = self.cx.for_input(tree.start);
        cx.internals.extend(&tree.internals);
        let (mut items, mut next_id) = (Vec::new(), self.program.functions.len() + 1);
        cx.collect_main(body, &mut items, &mut next_id);
        cx.collect_library(library, &mut items, &mut next_id);
        let unfolded = unfold_input(&mut cx, &items, body);
        let wanted = cx.wanted.take();
        if wanted.is_empty() {
            Ok(unfolded)
        } else {
            Err(wanted)
        }
    }

    /// After an input has run, keeps what the run got to. `vars` says for each variable in order
    /// whether it has a value, `has_value` says the same about a constant.
    pub fn keep(&mut self, vars: &[bool], has_value: impl Fn(ConstId) -> bool) {
        let mut kept = vars.iter();
        self.vars.retain(|_| kept.next() == Some(&true));
        // The place is for the advice to wait until the run gets to the constant, here it will not.
        for (id, constant) in Rc::make_mut(&mut self.program)
            .constants
            .iter_mut()
            .enumerate()
        {
            if constant.span.is_some() && !has_value(id) {
                constant.span = None;
            }
        }
    }
}

impl Context {
    /// The same names, and everything else is for the input that starts at `start`.
    fn for_input(&self, start: usize) -> Self {
        let mut files = self.files.clone();
        files.push(start);
        // If the input has errors, its types go away together with it.
        let types = Rc::new((*self.types).clone());
        let (mut classes, mut enums) = (self.classes.clone(), self.enums.clone());
        classes.set_types(types.clone());
        enums.set_types(types.clone());
        Self {
            scopes: self.scopes.clone(),
            classes,
            enums,
            constants: self.constants.clone(),
            type_names: self.type_names.clone(),
            root: self.root.clone(),
            on_error: self.on_error,
            key_params: self.key_params.clone(),
            typed_params: self.typed_params.clone(),
            json_params: self.json_params.clone(),
            results: self.results.clone(),
            raises: self.raises.clone(),
            dynamic_classes: self.dynamic_classes.clone(),
            dynamic: self.dynamic.clone(),
            in_console: true,
            in_main: true,
            input: start,
            old_classes: self.old_classes.clone(),
            mixins: self.mixins.clone(),
            library: self.library.clone(),
            decorators: self.decorators.clone(),
            extensions: self.extensions.clone(),
            extends_at: self.extends_at.clone(),
            uses: self.uses.clone(),
            outside_text: self.outside_text.clone(),
            originals: self.originals.clone(),
            first_input: self.first_input.or(Some(start)),
            points: self.points.clone(),
            same_files: self.same_files.clone(),
            own_checks: self.own_checks.clone(),
            files,
            file_spins: self.file_spins.clone(),
            spins: self.spins.clone(),
            spin_uses: self.spin_uses.clone(),
            macros: self.macros.clone(),
            spin_scopes: self.spin_scopes.clone(),
            closed: self.closed.clone(),
            ..Self::new(types)
        }
    }

    fn check_types(&mut self) -> Result<(), Vec<Error>> {
        self.unsupported.clear();
        let errors = self.take_type_errors();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn check_no_tests(&mut self, body: &[Expr]) {
        for statement in body {
            if let ExprKind::Config(config) = &statement.kind {
                let message = "settings are gathered at the start, the console cannot add them. \
                               Write `config` to a file of the project";
                self.error(config.class.name_span, message);
            }
            if matches!(
                statement.kind,
                ExprKind::Test(_)
                    | ExprKind::TestSetup(_)
                    | ExprKind::Group(_)
                    | ExprKind::Shared(_)
                    | ExprKind::Matcher(_)
                    | ExprKind::Factory(_)
            ) {
                let message = "the console does not run tests. Write them to a file and run: \
                               `dzyga test file.dzg`";
                self.error(statement.span, message);
            }
        }
    }
}

impl Builder<'_> {
    /// The function of an input. The first `known` of `vars` already existed, the input gives
    /// values to the others and also gets here what is known from their types. `point` is where the
    /// program is stopped, if it is.
    fn input(
        cx: &mut Context,
        body: &[Expr],
        id: FuncId,
        vars: &mut [ConsoleVar],
        (known, point): (usize, Option<&Point>),
    ) -> crate::Function {
        let owner = point.map_or(Owner::FILE, Point::owner);
        let mut input = Builder::new(cx, Place::File, owner, id, body);
        input.changes.in_console = true;
        for (i, var) in vars.iter().enumerate() {
            let ConsoleVar { name, hint, ty, .. } = var;
            let cell = input.var(Some(name.clone()));
            input.f.vars[cell].ty = *ty;
            if var.loose {
                input.changes.loose.insert((id, cell));
            }
            if i < known {
                input.f.see_cell(name, cell, *hint);
            } else {
                input.f.given.insert(name.clone(), cell);
            }
        }
        if let Some(point) = point {
            input.stand_at(point);
        }
        let (last, before) = body.split_last().expect("an empty input is not run");
        for statement in before {
            input.statement(statement);
        }
        let is_constant = matches!(last.kind, ExprKind::Assign { .. });
        let result = if is_declaration(last) && !is_constant {
            input.statement(last);
            input.emit(InstrKind::Nil, last.span)
        } else {
            let value = input.value(last);
            input.emit(InstrKind::Shown(value), last.span)
        };
        input.end(End::Return(result));
        if let Some(point) = point {
            input.check_stopped(point, vars, body);
        }
        for (i, var) in vars.iter_mut().enumerate() {
            if let Some((_, LocalKind::Var { hint, .. })) = input.local(&var.name) {
                var.hint = *hint;
            }
            // The cells are the first variables.
            var.ty = input.f.vars[i].ty;
            var.loose = input.changes.loose.contains(&(id, i));
        }
        input.cx.visible.clear();
        let mut function = input.finish("<console>".into(), 0);
        function.cells = vars.len();
        function
    }
}
