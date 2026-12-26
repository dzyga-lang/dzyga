//! Random tests of contracts: calls a function with arguments of its types and looks for a broken
//! `ensures` or `invariant`. Everything depends only on the program and the seed.

mod code;
mod plan;
mod rng;
mod shapes;

use std::collections::{HashMap, HashSet};
use std::io;

use dzyga_ir::{
    BlockSource, ClassId, ClassKind, FuncId, Function, InstrKind, Known, Outside, Program, Ty,
    contracts, is_library,
};
use dzyga_syntax::{Error, Sources, Span, is_hidden, shown_method};

use crate::futures::Mail;
use crate::input::Input;
use crate::output::Output;
use crate::run::{Reports, Stop, execute, no_constants};
use crate::rust::Running;
use crate::settings::Settings;
use crate::stopping::Living;
use crate::supervisors::Team;
use crate::test::Sequences;
use crate::timers::Timers;
use crate::value::Value;
use code::Code;
use plan::{Chooser, Literals, Place, Plan, simpler_lists};
use rng::Rng;
use shapes::Shapes;

/// How many times to call the function.
const RUNS: usize = 100;
/// How many arguments to try for that.
const TRIES: usize = 1000;
/// With fewer calls we do not say that the function is fine.
const FEW: usize = 10;
/// How many steps one call has.
const STEPS: usize = 100_000;
/// How many steps all calls of the function have, and as many to find simpler arguments.
const ALL_STEPS: usize = 1_000_000;
/// How many small arguments to try after a broken contract, and then how many simpler ones.
const SMALL: usize = 300;
const SIMPLER: usize = 1000;

/// A function to call with random arguments.
#[derive(Clone, Debug)]
pub struct Check {
    /// `contract Account.open`
    pub name: String,
    /// The name of the function in its `def`.
    pub place: Span,
    /// Why it cannot be called.
    pub skipped: Option<String>,
    /// Whether the function has its own `ensures`. Without it nobody expects a check, so there is
    /// nothing to say if it did not work out.
    pub is_ensured: bool,
    target: Target,
}

#[derive(Clone, Debug)]
struct Target {
    func: FuncId,
    /// The type of `self` of a method.
    receiver: Option<Ty>,
    /// The class before the dot in `Stack.load` and `Stack.new`.
    class: Option<Ty>,
    is_new: bool,
    /// The types of the parameters without `self`.
    params: Vec<Ty>,
}

#[derive(Debug)]
pub enum Verdict {
    Passed,
    Broken {
        /// `cut(42)`
        call: String,
        error: Error,
    },
    /// Why nothing is known about the function.
    Skipped(String),
}

/// What the interpreter tells about one call.
pub struct Watch {
    /// How many steps are left.
    left: usize,
    /// The first contract that is broken by a method itself, even if `rescue` has caught that.
    broken: Option<Error>,
    /// The last contract that is broken by the one who called.
    refused: Option<Error>,
}

impl Watch {
    pub fn new(left: usize) -> Self {
        Self {
            left,
            broken: None,
            refused: None,
        }
    }

    pub fn is_over(&self) -> bool {
        self.left == 0
    }

    /// Called at the end of a block of code. `false` if it is time to stop.
    pub fn step(&mut self) -> bool {
        self.spend(1);
        self.left > 0
    }

    pub fn spend(&mut self, steps: usize) {
        self.left = self.left.saturating_sub(steps);
    }

    /// Whether the program has stopped because of a broken contract.
    fn is_contract(&self, error: &Error) -> bool {
        [&self.broken, &self.refused].contains(&&Some(error.clone()))
    }

    /// A contract is broken.
    pub fn note(&mut self, error: Error, is_of_method: bool) {
        if is_of_method {
            self.broken.get_or_insert(error);
        } else {
            self.refused = Some(error);
        }
    }
}

/// All functions with `ensures` and methods of classes with `invariant`, in the order of the code.
pub fn contract_checks(program: &Program) -> Vec<Check> {
    let mut checks = Vec::new();
    let mut finder = Finder::new(program);
    finder.functions(&mut checks);
    finder.methods(&mut checks);
    checks.sort_by_key(|check| check.place.start);
    let mut names: HashMap<String, usize> = HashMap::new();
    for check in &mut checks {
        let count = names.entry(check.name.clone()).or_default();
        *count += 1;
        if *count > 1 {
            check.name.push_str(&format!(" {count}"));
        }
    }
    checks
}

struct Finder<'a> {
    program: &'a Program,
    /// The places of functions that have an `ensures`.
    ensured: HashSet<usize>,
    news: HashMap<ClassId, FuncId>,
    outside: Option<Outside<'a>>,
}

impl<'a> Finder<'a> {
    fn new(program: &'a Program) -> Self {
        let own = program.functions.iter().skip(Program::FIRST_OWN);
        let ensured = own.filter(|function| function.has_ensures());
        Self {
            program,
            ensured: ensured
                .filter_map(|function| Some(function.place?.start))
                .collect(),
            news: shapes::news(program),
            outside: None,
        }
    }

    fn is_ensured(&self, function: &Function) -> bool {
        let place = function.place.filter(|place| !is_library(*place));
        place.is_some_and(|place| self.ensured.contains(&place.start))
    }

    /// Functions of files and modules and `def self.`.
    fn functions(&mut self, checks: &mut Vec<Check>) {
        let program = self.program;
        let mut seen = HashSet::new();
        for (func, function) in program.functions.iter().enumerate() {
            if func < Program::FIRST_OWN || !self.is_ensured(function) {
                continue;
            }
            let class = function
                .class
                .and_then(|id| Some((id, program.classes.get(id)?)));
            let own_name = function.name.rsplit_once(".self.").map(|(_, name)| name);
            if class.is_some() && own_name.is_none() {
                continue;
            }
            if let Some((_, class)) = class {
                let mut methods = class.class_methods.iter();
                let is_closed = methods.any(|one| one.private && Some(&*one.name) == own_name);
                if is_closed || class.group || class.mixin.is_some() {
                    continue;
                }
            }
            // The method itself goes after the function that checks its contracts.
            if !seen.insert(function.place.map(|place| place.start)) {
                continue;
            }
            let class = class.filter(|(_, class)| class.has_objects());
            let is_new = class.is_some_and(|(id, _)| self.news.get(&id) == Some(&func));
            let class =
                class.map(|(id, class)| shapes::with_ints(program, Ty::of_class(class.kind, id)));
            let params = function.vars[..function.params].iter();
            let params = params.skip(usize::from(is_new));
            let target = Target {
                func,
                receiver: None,
                class,
                is_new,
                params: params
                    .map(|var| shapes::with_ints(program, var.ty))
                    .collect(),
            };
            let name = contracts::shown_name(program, func);
            checks.extend(self.check(name, target, true));
        }
    }

    /// Methods of classes, structs and `extend`.
    fn methods(&mut self, checks: &mut Vec<Check>) {
        let program = self.program;
        for (id, class) in program.classes.iter().enumerate() {
            let extension = class.extension.as_ref();
            let is_extension = extension.is_some_and(|extension| !extension.is_library);
            let is_ordinary = matches!(
                class.kind,
                ClassKind::Class | ClassKind::Struct | ClassKind::Actor
            );
            let has_objects = class.has_objects() && is_ordinary;
            if !(has_objects || is_extension) || class.group || class.is_config {
                continue;
            }
            let receiver = extension.map_or(Ty::of_class(class.kind, id), |one| one.ty);
            let receiver = shapes::with_ints(program, receiver);
            let real = |id: &ClassId| program.classes[*id].has_objects();
            let mut above = std::iter::successors(class.parent, |id| program.classes[*id].parent);
            let parent = above.find(real).map(|id| &program.classes[id]);
            // With types instead of its parameters.
            let made = match receiver {
                Ty::Class(id) | Ty::Struct(id) if !is_extension => &program.classes[id],
                _ => class,
            };
            for method in &made.methods {
                let function = &program.functions[method.func];
                let is_own = function.place.is_some_and(|place| !is_library(place));
                if method.private || is_hidden(&method.name) || !is_own {
                    continue;
                }
                let is_ensured = self.is_ensured(function);
                let is_guarded = !class.invariants.is_empty() && class.kind == ClassKind::Class;
                if !is_ensured && !is_guarded {
                    continue;
                }
                let same = parent.filter(|parent| {
                    let inherited = parent.method(&method.name);
                    inherited.is_some_and(|inherited| inherited.func == method.func)
                });
                if same.is_some_and(|one| one.invariants.len() == class.invariants.len()) {
                    continue;
                }
                let name = format!("{}.{}", class.name, shown_method(&method.name));
                if class.is_actor() {
                    let target = Target {
                        func: method.func,
                        receiver: None,
                        class: None,
                        is_new: false,
                        params: Vec::new(),
                    };
                    if is_ensured {
                        checks.extend(function.place.map(|place| Check {
                            name: format!("contract {name}"),
                            place,
                            skipped: Some("it is a method of an actor".into()),
                            is_ensured,
                            target,
                        }));
                    }
                    continue;
                }
                let params = method.params.iter().map(|param| {
                    let ty = shapes::with_ints(program, param.ty);
                    // The type of `*parts` is the type of one of them.
                    if param.rest {
                        program.types.array(ty)
                    } else {
                        ty
                    }
                });
                let target = Target {
                    func: method.func,
                    receiver: Some(receiver),
                    class: None,
                    is_new: false,
                    params: params.collect(),
                };
                checks.extend(self.check(name, target, is_ensured));
            }
        }
    }

    /// `None` if it cannot be called and nobody has to know about it.
    fn check(&mut self, name: String, target: Target, is_ensured: bool) -> Option<Check> {
        let skipped = self.obstacle(&target);
        if skipped.is_some() && !is_ensured {
            return None;
        }
        Some(Check {
            name: format!("contract {name}"),
            place: self.program.functions[target.func].place?,
            skipped,
            is_ensured,
            target,
        })
    }

    /// Why the function cannot be called.
    fn obstacle(&mut self, target: &Target) -> Option<String> {
        let program = self.program;
        let function = &program.functions[target.func];
        let takes_block = |kind: &InstrKind| {
            matches!(kind, InstrKind::CallBlock { .. })
                || matches!(kind.block(), Some(BlockSource::Own { .. }))
        };
        if function.block.is_some() || function.instrs().any(|instr| takes_block(&instr.kind)) {
            return Some("it takes a block".into());
        }
        let types = target.types();
        let shapes = Shapes::new(program, &self.news, &types);
        let outside = self.outside.get_or_insert_with(|| Outside::new(program));
        let first = std::iter::once(target.func).chain(shapes.runs.iter().copied());
        if let Some(does) = outside.find(first) {
            return Some(does.into());
        }
        let ty = types.iter().find_map(|ty| shapes.obstacle(program, *ty))?;
        if matches!(ty, Ty::Unknown | Ty::Dynamic) {
            return Some("the types of its arguments are not known".into());
        }
        let name = shapes::name(program, ty);
        Some(format!("there is no way to make a value of type `{name}`"))
    }
}

impl Target {
    /// The types of what has to be chosen: `self` goes first.
    fn types(&self) -> Vec<Ty> {
        self.receiver.iter().chain(&self.params).copied().collect()
    }

    /// The call as it is written in a program.
    fn code(&self, plans: &[Plan], at: &Place) -> String {
        let function = &at.program.functions[self.func];
        let (receiver, args) = plans.split_at(usize::from(self.receiver.is_some()));
        // `self` or the hidden parameter of `new`.
        let hidden = function.params - self.params.len();
        let mut codes = Vec::new();
        for (i, (plan, ty)) in args.iter().zip(&self.params).enumerate() {
            let var = hidden + i;
            match (function.rest, plan) {
                (Some(rest), Plan::Items(items)) if rest == var => {
                    let inside = at.program.types.inside(*ty)[0];
                    codes.extend(items.iter().map(|item| item.code(inside, at)));
                }
                (Some(rest), plan) if rest < var => {
                    let name = function.vars[var].name.as_deref().unwrap_or_default();
                    codes.push(format!("{name}: {}", plan.code(*ty, at)));
                }
                _ => codes.push(plan.code(*ty, at)),
            }
        }
        let mut name = contracts::shown_name(at.program, self.func);
        // `Stack(Int).load`
        if let Some(class) = self.class
            && let Some((_, method)) = name.rsplit_once('.')
        {
            name = format!("{}.{method}", shapes::name(at.program, class));
        }
        let call = |name: &str| match codes.is_empty() {
            true => name.to_string(),
            false => format!("{name}({})", codes.join(", ")),
        };
        let (Some(plan), Some(ty)) = (receiver.first(), self.receiver) else {
            return call(&name);
        };
        let object = plan.code_before_dot(ty, at);
        let name = name.rsplit_once('.').map_or(&*name, |(_, name)| name);
        match (name, &codes[..]) {
            ("[]", _) => format!("{object}[{}]", codes.join(", ")),
            ("[]=", [index @ .., value]) => format!("{object}[{}] = {value}", index.join(", ")),
            (name, [value]) if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') => {
                format!("{object} {name} {value}")
            }
            (name, [value]) if name.ends_with('=') => {
                format!("{object}.{} = {value}", &name[..name.len() - 1])
            }
            (name, _) => format!("{object}.{}", call(name)),
        }
    }
}

/// How one call has ended.
enum Outcome {
    /// The method has given a value or its own error.
    Fine,
    Broken(Error),
    /// The arguments do not fit a contract.
    Refused,
    /// Another error in the code.
    Failed,
    Slow,
}

/// Calls the function of the check many times. `seed` is what stands after `--seed`.
pub fn check_contract(
    program: &mut Program,
    check: &Check,
    seed: Option<u64>,
    sources: &Sources,
    settings: &Settings,
) -> Verdict {
    if let Some(reason) = &check.skipped {
        return Verdict::Skipped(reason.clone());
    }
    let types = check.target.types();
    let shapes = Shapes::new(program, &shapes::news(program), &types);
    let literals = literals(program, &check.target);
    let names: Vec<String> = types.iter().map(|ty| shapes::name(program, *ty)).collect();
    let mut text = format!("{}({})", check.name, names.join(", "));
    if let Some(seed) = seed {
        text.push_str(&format!("#{seed}"));
    }
    let mut rng = Rng::new(rng::hash(&text));
    let mut runner = Runner {
        program,
        check,
        types,
        shapes,
        sources,
        settings,
        rust: Running::default(),
        left: ALL_STEPS,
        constants: 0,
    };
    // Without arguments all calls are the same.
    let (runs, tries, few) = if runner.types.is_empty() {
        (1, 1, 1)
    } else {
        (RUNS, TRIES, FEW)
    };
    let (mut fine, mut refused, mut failed) = (0, 0, 0);
    let mut is_slow = false;
    for number in 0..tries {
        if fine == runs {
            break;
        }
        if runner.left == 0 {
            is_slow = true;
            break;
        }
        let plans = runner.choose(&literals, &mut rng, 1 + number / 5);
        match runner.run(&plans) {
            Outcome::Fine => fine += 1,
            Outcome::Refused => refused += 1,
            Outcome::Failed => failed += 1,
            Outcome::Slow => is_slow = true,
            Outcome::Broken(error) => return runner.simplest(plans, error, &literals, &mut rng),
        }
        if runner.constants * few > ALL_STEPS {
            return Verdict::Skipped("the constants of the program take too long".into());
        }
    }
    if fine >= few {
        return Verdict::Passed;
    }
    let reason = if is_slow && (runner.left == 0 || runner.types.is_empty()) {
        "it runs too long"
    } else if failed > refused {
        "almost every call ends with an error"
    } else {
        "almost no arguments fit the contracts"
    };
    Verdict::Skipped(reason.into())
}

/// What is written in the function, in its contracts and in the invariants of its class.
fn literals(program: &Program, target: &Target) -> Literals {
    let place = program.functions[target.func].place;
    let class = target.receiver.or(target.class).and_then(Ty::class);
    let invariants = class.map(|id| &program.classes[id].invariants[..]);
    let mut own = HashSet::new();
    let mut literals = Literals::default();
    for (func, function) in program.functions.iter().enumerate() {
        // Blocks and lambdas go after the function around them.
        let is_own = function.place == place
            || invariants.is_some_and(|all| all.contains(&func))
            || function.outer.is_some_and(|outer| own.contains(&outer));
        if is_own {
            own.insert(func);
            literals.add(function);
        }
    }
    literals
}

struct Runner<'a> {
    program: &'a mut Program,
    check: &'a Check,
    types: Vec<Ty>,
    shapes: Shapes,
    sources: &'a Sources,
    settings: &'a Settings,
    /// Constants can call Rust, and they are computed for every call.
    rust: Running,
    /// How many steps are left for all calls.
    left: usize,
    /// How many of them the constants of the program took.
    constants: usize,
}

impl Runner<'_> {
    fn choose(&self, literals: &Literals, rng: &mut Rng, size: usize) -> Vec<Plan> {
        let mut chooser = Chooser {
            program: self.program,
            shapes: &self.shapes,
            literals,
            rng,
            size,
            used: Vec::new(),
        };
        chooser.all(&self.types)
    }

    fn place(&self) -> Place<'_> {
        Place {
            program: self.program,
            shapes: &self.shapes,
        }
    }

    /// Looks for simpler arguments that break the same contract.
    fn simplest(
        &mut self,
        mut plans: Vec<Plan>,
        mut error: Error,
        literals: &Literals,
        rng: &mut Rng,
    ) -> Verdict {
        self.left = ALL_STEPS;
        let weight = |plans: &[Plan]| plans.iter().map(Plan::weight).sum::<u64>();
        for _ in 0..SMALL {
            let small = self.choose(literals, rng, 0);
            if weight(&small) < weight(&plans)
                && let Some(same) = self.breaks(&small, error.span)
            {
                (plans, error) = (small, same);
            }
        }
        let mut tries = SIMPLER;
        'simpler: loop {
            let all = simpler_lists(&plans, &self.types, &self.place());
            for simpler in all {
                if tries == 0 || self.left == 0 {
                    break 'simpler;
                }
                tries -= 1;
                if let Some(same) = self.breaks(&simpler, error.span) {
                    (plans, error) = (simpler, same);
                    continue 'simpler;
                }
            }
            break;
        }
        let call = self.check.target.code(&plans, &self.place());
        Verdict::Broken { call, error }
    }

    fn breaks(&mut self, plans: &[Plan], contract: Span) -> Option<Error> {
        match self.run(plans) {
            Outcome::Broken(error) if error.span == contract => Some(error),
            _ => None,
        }
    }

    /// Runs the program from scratch: constants, the arguments and then the function.
    fn run(&mut self, plans: &[Plan]) -> Outcome {
        let target = &self.check.target;
        let file = self.program.functions[target.func].file;
        let place = self.check.place;
        let args = {
            let mut code = Code::new(self.program, &self.shapes, place, &[]);
            let args = code.list(plans, &self.types);
            code.emit(InstrKind::Array(args), Ty::Dynamic);
            code.finish(0, file)
        };
        let call = {
            let mut code = Code::new(self.program, &self.shapes, place, &self.types);
            let mut vars: Vec<usize> = (0..self.types.len()).collect();
            if target.is_new {
                vars.insert(0, code.emit(InstrKind::Nil, Ty::Nil));
            }
            let function = &self.program.functions[target.func];
            let hidden = function.params - target.params.len();
            // The method changes the struct itself and not a copy.
            for (param, var) in vars.iter_mut().enumerate() {
                let is_self = target.receiver.is_some() && param < hidden;
                let is_lent = || function.borrows.iter().any(|(lent, _)| *lent == param);
                let ty = self.types.get(*var).copied().unwrap_or_default();
                if matches!(ty, Ty::Struct(_)) && (is_self || is_lent()) {
                    let read = InstrKind::Place(Box::new(InstrKind::Copy(*var)));
                    *var = code.emit(read, ty);
                }
            }
            let forall = &function.forall;
            let known = Known {
                of: target.class.and_then(Ty::class),
                class: None,
                forall: (!forall.is_empty())
                    .then(|| (forall.clone(), vec![Ty::Int; forall.len()].into())),
            };
            let ty = target.class.filter(|_| target.is_new);
            let result = code.call(target.func, vars, ty.unwrap_or(Ty::Dynamic), Some(known));
            if let Some(ty) = ty {
                code.emit(InstrKind::Ready(result), ty);
            }
            code.finish(self.types.len(), file)
        };
        let first = self.program.functions.len();
        self.program.functions.extend([args, call]);
        let outcome = self.execute(first);
        self.program.functions.truncate(first);
        outcome
    }

    /// `first` is the function that makes the arguments, the call goes after it.
    fn execute(&mut self, first: FuncId) -> Outcome {
        let program = &*self.program;
        let nothing = &mut io::empty();
        let mut input = Input::new(nothing);
        let mut output = Output {
            out: &mut io::sink(),
            errors: &mut io::sink(),
            sources: self.sources,
            settings: self.settings,
            newer: None,
            renewer: None,
            held: None,
            files: None,
            example: None,
            sequences: Some(&mut Sequences::default()),
            debugger: None,
            clock: None,
            fallen: None,
            mail: Mail::default(),
            reports: Reports::default(),
            team: Team::default(),
            living: Living::default(),
            rust: self.rust.clone(),
            timers: Timers::default(),
            watch: None,
            is_whole: false,
        };
        let mut constants = no_constants(program, Vec::new(), self.settings);
        let mut args = Vec::new();
        // Constants can be long, but they have to fit into all steps too.
        let mut own = STEPS;
        for func in [Program::MAIN, first, first + 1] {
            let limit = match func {
                Program::MAIN => self.left,
                _ => own.min(self.left),
            };
            output.watch = Some(Watch::new(limit));
            let args_now = std::mem::take(&mut args);
            let result = execute(
                program,
                func,
                args_now,
                &mut constants,
                &mut input,
                &mut output,
            );
            let watch = output.watch.take().expect("nobody else takes it");
            let spent = limit - watch.left;
            self.left -= spent;
            if func == Program::MAIN {
                self.constants = spent;
            } else {
                own -= spent;
            }
            let is_last = func > first;
            if is_last && let Some(error) = watch.broken {
                return Outcome::Broken(error);
            }
            match result {
                Ok(Value::Array(items)) if func == first => args = items.items.take(),
                Ok(_) => {}
                Err(_) if watch.left == 0 => return Outcome::Slow,
                // The error is in its `raises`.
                Err(Stop::Raised(_)) if is_last => return Outcome::Fine,
                Err(Stop::Panic(error)) if watch.is_contract(&error) => return Outcome::Refused,
                Err(_) => return Outcome::Failed,
            }
        }
        Outcome::Fine
    }
}
