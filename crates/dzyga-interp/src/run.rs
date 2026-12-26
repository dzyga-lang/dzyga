use std::io::{self, Read, Write};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use dzyga_ir::parallel::PARALLEL_MAP;
use dzyga_ir::{
    Bang, BinaryOp, Block, BlockId, BlockSource, Checked, ClassId, ClassKind, ConstId, End, FuncId,
    Function, Instr, InstrKind, Known, Miss, OuterVar, Program, Region, RegionKind, Spread,
    SpreadCall, TimerSource, Ty, UPDATE, VarId, Written, Wrong, in_update, is_library,
    library_method, uses_table,
};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_runtime::{MAX_CALLS, TOO_DEEP};
use dzyga_syntax::{Error, MARK, Sources, Span, plain_names};

use crate::actors::{self, Closed, Serving, State};
use crate::assert::{Failed, Sides, wrong_result};
use crate::boundary;
use crate::branches;
use crate::by_name;
use crate::contracts::{self, Guard, Next, Outcome};
use crate::debugger::{self, Debugger};
use crate::equal;
use crate::extensions;
use crate::falls::{self, Clock, Fall, Record, Restart, Start};
use crate::fault::{Broken, Fault};
use crate::futures::{self, Answer, Future, Mail, Message, Turn};
use crate::hash;
use crate::input::{Input, NoLine, STOPPED};
use crate::json;
use crate::keyed::At;
use crate::keys;
use crate::lazy::{self, Pending};
use crate::lent;
use crate::making::Maker;
use crate::marks;
use crate::memo;
use crate::ops;
use crate::output::Output;
use crate::parallel::Isolated;
use crate::quick;
use crate::range::Range;
use crate::ready;
use crate::renew::{self, Moved, Noting, Renewer};
use crate::rust::{Given, Running, Ticket};
use crate::settings::Settings;
use crate::short;
use crate::singles;
use crate::sort;
use crate::spread;
use crate::steps::{
    Param, Steps, arrange, binary, call_method, index, join, member, plain, set_index, set_name,
    shown, text,
};
use crate::stopping::{self, Asked, Living, Stopping};
use crate::supervisors::{self, Charge, Picked, Team};
use crate::table::{Kind, Table};
use crate::tags::{self, Call};
use crate::test::run_example;
use crate::timeouts::Limit;
use crate::timers::{self, Alive, Code as TimerCode, Timer, Timers};
use crate::value::{Code, Lambda, Lock, Object, Raised, Value, Variant, Walk};

mod due;
mod park;
mod reports;

pub use due::Publish;
use due::Woken;
pub use park::{Parked, drop_parked, miss};
use park::{go_on_with, time_out};
pub use reports::{Report, Reporting, Reports};

/// What the program gets from outside and where it writes.
pub struct Env<'a> {
    /// The files of the program: `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    /// Its environment, variables and every `config`.
    pub settings: &'a Settings,
    /// The arguments of the program: `ARGS`.
    pub args: Vec<String>,
    /// The input for `gets`.
    pub input: &'a mut dyn Read,
    pub out: &'a mut dyn Write,
    /// The error stream for `dbg`.
    pub errors: &'a mut dyn Write,
}

/// Why the program stopped before the end.
#[derive(Debug)]
pub enum Stop {
    Panic(Error),
    /// An error of the program that nobody caught. The place is its first `raise`.
    Raised(Error),
    /// `exit` with this code. The place is the `exit` call itself.
    Exit {
        code: u8,
        span: Span,
    },
    /// The same as the first two, but the error is already in the error stream.
    Shown,
    /// Could not write the output.
    Output(io::Error),
}

impl From<io::Error> for Stop {
    fn from(error: io::Error) -> Self {
        Self::Output(error)
    }
}

/// The call of the code that replaces this function in the running test, if there is a `stub`.
fn stubbed(
    program: &Program,
    output: &mut Output,
    func: FuncId,
    args: &[Value],
    target: VarId,
) -> Option<Result<Frame, Fault>> {
    let code = output.example.as_mut()?.called(program, func, args)?;
    let called = code.map(|code| {
        let args = args[..program.functions[func].params].iter().cloned();
        let vars = code.cells.iter().cloned().chain(args).collect();
        let mut called = Frame::new(program, code.func, vars, target);
        called.env.clone_from(&code.env);
        called.discard = program.functions[func].result == Ty::Nil;
        called
    });
    Some(called)
}

/// What was passed to the call as a block.
#[derive(Clone)]
pub struct Passed {
    code: PassedCode,
    /// The result is replaced with `nil`: the type of the one who passed it says so.
    discard: bool,
    /// The type that ordinary code knows for it, if there is dynamic code on the other side.
    wants: Option<Ty>,
    /// Dynamic code has passed it to an ordinary function: nobody has compared its type.
    is_crossed: bool,
}

#[derive(Clone)]
enum PassedCode {
    Block {
        func: FuncId,
        /// The number of the call on the stack that the block is written in. The block does not
        /// outlive it.
        home: usize,
    },
    Lambda(Rc<Lambda>),
}

impl Passed {
    pub fn func(&self) -> FuncId {
        match &self.code {
            PassedCode::Block { func, .. } => *func,
            PassedCode::Lambda(lambda) => lambda.func,
        }
    }

    /// What to call it in the `panic` text.
    fn what(&self) -> &'static str {
        match self.code {
            PassedCode::Block { .. } => "the block",
            PassedCode::Lambda(_) => "the lambda",
        }
    }
}

/// A call of a function, a block or a lambda that is running now.
pub struct Frame {
    /// Present for a service call: the interpreter drives it, it has no code of its own.
    /// The result of each step comes to the first variable.
    steps: Option<Box<Steps>>,
    pub func: FuncId,
    pub vars: Vec<Value>,
    block: BlockId,
    /// The next instruction of the block.
    next: usize,
    /// Where the calling function will write the result.
    target: VarId,
    /// The language block that was passed to this call.
    passed: Option<Passed>,
    /// For the body of a language block: the number of the call that the block is written in.
    home: Option<usize>,
    /// The calling function gets `nil` instead of the result.
    discard: bool,
    /// Whether the code is in a dynamic file. Built-in functions and service calls take it from the
    /// call.
    pub is_dynamic: bool,
    /// What stands for `T` here.
    env: Option<Rc<Known>>,
    /// The collections that this call is iterating now.
    walks: Vec<Walk>,
    /// `None` in most calls: the smaller a frame is, the cheaper a call.
    rare: Option<Box<Rare>>,
}

/// What only a few calls have.
#[derive(Default)]
struct Rare {
    /// For a call of a block or a lambda, see `Passed`.
    wants: Option<Ty>,
    is_crossed: bool,
    /// The exits that wait for the end of their `finally`. The last one waits for the innermost.
    waiting: Vec<Exit>,
    /// Present for a call of a `lazy` expression and of a constant's function: what it computes.
    pending: Option<Pending>,
    /// Present for a call of the block of `parallel_map`.
    isolated: Option<Isolated>,
    /// Set if this only stands for the code that has sent a message with `async`: here the answer
    /// goes. The code itself is not running here.
    reply: Option<Rc<Future>>,
    /// The call of a function in Rust that has not been answered yet, when the actor was put aside.
    ticket: Option<Rc<Ticket>>,
}

impl Frame {
    fn rare_mut(&mut self) -> &mut Rare {
        self.rare.get_or_insert_default()
    }

    fn wants(&self) -> Option<Ty> {
        self.rare.as_ref()?.wants
    }

    fn is_crossed(&self) -> bool {
        self.rare.as_ref().is_some_and(|rare| rare.is_crossed)
    }

    fn pending(&self) -> Option<&Pending> {
        self.rare.as_ref()?.pending.as_ref()
    }

    fn take_pending(&mut self) -> Option<Pending> {
        self.rare.as_mut()?.pending.take()
    }

    fn isolated(&self) -> Option<&Isolated> {
        self.rare.as_ref()?.isolated.as_ref()
    }

    pub fn reply(&self) -> Option<&Rc<Future>> {
        self.rare.as_ref()?.reply.as_ref()
    }

    pub fn new(program: &Program, func: FuncId, mut args: Vec<Value>, target: VarId) -> Self {
        args.resize_with(program.functions[func].vars.len(), || Value::Nil);
        Self {
            steps: None,
            func,
            vars: args,
            block: 0,
            next: 0,
            target,
            passed: None,
            home: None,
            discard: false,
            is_dynamic: program.functions[func].is_dynamic,
            env: None,
            walks: Vec::new(),
            rare: None,
        }
    }

    pub fn with_block(mut self, passed: Option<Passed>) -> Self {
        self.passed = passed;
        self
    }

    pub fn with_pending(mut self, pending: Pending) -> Self {
        self.rare_mut().pending = Some(pending);
        self
    }

    pub fn steps(steps: Steps) -> Self {
        Self {
            steps: Some(Box::new(steps)),
            func: Program::MAIN,
            vars: vec![Value::Nil],
            block: 0,
            next: 0,
            target: 0,
            passed: None,
            home: None,
            discard: false,
            is_dynamic: false,
            env: None,
            walks: Vec::new(),
            rare: None,
        }
    }

    /// What stands under a message that this code sends: the place and the types come from it.
    fn sender(&self, reply: Rc<Future>) -> Self {
        Self {
            rare: Some(Box::new(Rare {
                reply: Some(reply),
                ..Rare::default()
            })),
            ..self.sender_place()
        }
    }

    /// The same without the place for the answer.
    fn sender_place(&self) -> Self {
        Self {
            steps: None,
            func: self.func,
            vars: Vec::new(),
            block: self.block,
            next: self.next,
            is_dynamic: self.is_dynamic,
            env: self.env.clone(),
            ..Self::steps(Steps::Finish(None))
        }
    }

    /// The functions have new bodies, and this call goes on with the old one.
    pub fn stay_in_old(&mut self, moved: &Moved) {
        if self.steps.is_none()
            && let Some(old) = moved.get(&self.func)
        {
            self.func = *old;
        }
    }

    /// While the call was waiting to start, its function could have got another body.
    fn fit(&mut self, program: &Program) {
        if self.steps.is_none() {
            let count = program.functions[self.func].vars.len();
            self.vars.resize(count, Value::Nil);
        }
    }

    /// Whether this is a call of an actor that can take messages now.
    fn is_message(&self) -> bool {
        let first = match self.steps.as_deref() {
            None => self.vars.first(),
            Some(Steps::Method { ready, .. }) => ready.first(),
            Some(_) => None,
        };
        matches!(first, Some(Value::Object(object)) if object.is_free())
    }

    /// What this call does if another actor has to work for it.
    #[inline(never)]
    fn reaches_actor(&self, program: &Program) -> Option<String> {
        let (func, args) = match self.steps.as_deref() {
            None => (self.func, &self.vars),
            Some(Steps::Method { func, ready, .. }) => (*func, ready),
            Some(Steps::Wait(_)) => return Some("waits for an actor".into()),
            Some(Steps::Post(post)) => {
                let class = &program.classes[post.actor.class];
                return Some(format!("calls {}", class.title()));
            }
            Some(_) => return None,
        };
        let Ok(None) = actors::receiver(program, func, args) else {
            let class = &program.classes[args[0].as_object().class];
            return Some(format!("calls {}", class.title()));
        };
        None
    }

    /// The actor whose earlier messages have to go before this call.
    fn is_after(&self, program: &Program, frames: &Stack) -> Option<Rc<Object>> {
        let (func, first) = match self.steps.as_deref() {
            None => (self.func, self.vars.first()),
            Some(Steps::Method { func, ready, .. }) => (*func, ready.first()),
            Some(_) => return None,
        };
        let Some(Value::Object(object)) = first else {
            return None;
        };
        let has_to_look = object.actor().is_some() && frames.has_to_look(object);
        let has_mail = object.actor().is_some_and(|actor| !actor.queue.is_empty());
        if !has_mail && !object.is_parked() && !has_to_look {
            return None;
        }
        let args = match self.steps.as_deref() {
            Some(Steps::Method { ready, .. }) => ready,
            _ => &self.vars,
        };
        match actors::receiver(program, func, args) {
            Ok(receiver) => receiver,
            // The message wakes it.
            Err(Closed::Down(actor)) if actor.is_asleep() => Some(actor),
            Err(_) => None,
        }
    }

    /// The check of an object after an instruction of this code.
    fn check(&self, guard: Guard, target: VarId) -> Self {
        Self {
            target,
            is_dynamic: self.is_dynamic,
            ..Self::guarded_by(guard)
        }
    }

    /// What drives this service call and what the last call from it gave.
    pub fn steps_and_result(&mut self) -> (Option<&mut Steps>, Value) {
        let result = std::mem::replace(&mut self.vars[0], Value::Nil);
        (self.steps.as_deref_mut(), result)
    }

    /// The code stands in the place of this call. `passed` is the block that is visible there.
    pub fn standing_in(mut self, call: &Self, passed: Option<Passed>) -> Self {
        self.env.clone_from(&call.env);
        self.passed = passed;
        self
    }

    /// After the `debugger` that is running now.
    pub fn pass_debugger(&mut self, program: &Program) {
        let function = &program.functions[self.func];
        let instr = &function.blocks[self.block].instrs[self.next - 1];
        self.write(program, instr.target, Value::Nil);
    }

    /// The name of the method without its class.
    fn func_name(&self, program: &Program) -> Rc<str> {
        let name = &program.functions[self.func].name;
        name.rsplit_once('.')
            .map_or(&**name, |(_, name)| name)
            .into()
    }

    /// Whether it is a function from a file, not a built-in one and not a service call.
    fn is_own_code(&self) -> bool {
        self.steps.is_none() && !Program::is_builtin(self.func)
    }

    /// Whether this is a `rust def`: nothing is written inside it, so errors point at its call.
    fn is_rust(&self, program: &Program) -> bool {
        let blocks = &program.functions[self.func].blocks;
        let mut instrs = blocks[0].instrs.iter();
        instrs.any(|instr| matches!(instr.kind, InstrKind::Rust { .. }))
    }

    /// Whether this service call waits for a method: the call above it is this method.
    fn is_under_method(&self) -> bool {
        match self.steps.as_deref() {
            Some(Steps::Serve(_)) => true,
            Some(Steps::Guard(guard)) => guard.is_waiting(),
            _ => false,
        }
    }

    pub fn func(&self) -> FuncId {
        self.func
    }

    pub fn as_steps(&self) -> Option<&Steps> {
        self.steps.as_deref()
    }

    pub fn stopping(stopping: Stopping) -> Self {
        Self::steps(Steps::Stopping(stopping))
    }

    pub fn as_stopping(&mut self) -> Option<&mut Stopping> {
        match self.steps.as_deref_mut() {
            Some(Steps::Stopping(stopping)) => Some(stopping),
            _ => None,
        }
    }

    /// Whether this call starts fallen actors again.
    pub fn restarts(&self) -> bool {
        matches!(self.as_steps(), Some(Steps::Restart(_)))
    }

    pub fn serving(&self) -> Option<&Serving> {
        match self.as_steps() {
            Some(Steps::Serve(serving)) => Some(serving),
            _ => None,
        }
    }

    /// Whether the instruction that is running now is about this actor itself and not about a value
    /// that has it inside.
    fn is_about(&self, program: &Program, actor: &Rc<Object>) -> bool {
        if !self.is_own_code() {
            return false;
        }
        let block = &program.functions[self.func].blocks[self.block];
        let instr = self.next.checked_sub(1).map(|at| &block.instrs[at]);
        let first = instr.and_then(|instr| instr.kind.uses().first().copied());
        first.is_some_and(|first| match self.vars[first].inner() {
            Value::Object(object) => Rc::ptr_eq(object, actor),
            _ => false,
        })
    }

    /// What has to stand under this call: the actor that gets a message with it and the check of
    /// `invariant`.
    fn below(&self, program: &Program) -> Result<(Option<Rc<Object>>, Option<Guard>), Closed> {
        let (func, args) = match self.steps.as_deref() {
            None => (self.func, &self.vars),
            Some(Steps::Method { func, ready, .. }) => (*func, ready),
            Some(_) => return Ok((None, None)),
        };
        let actor = actors::receiver(program, func, args)?;
        let guard = match &actor {
            Some(actor) => Guard::of_message(program, actor, func),
            None => Guard::of_call(program, func, args),
        };
        Ok((actor, guard))
    }

    /// Everything except `self` is replaced with copies.
    fn copy_args(&mut self) -> Result<(), Fault> {
        let mut args: Vec<&mut Value> = match self.steps.as_deref_mut() {
            Some(Steps::Method { ready, rest, .. }) => {
                let given = rest.iter_mut().filter_map(|param| match param {
                    Param::Given(value) => Some(value),
                    Param::Default(_) => None,
                });
                ready.iter_mut().skip(1).chain(given).collect()
            }
            _ => self.vars.iter_mut().skip(1).collect(),
        };
        let copies = actors::copy_all(args.iter().map(|arg| (**arg).clone()).collect())?;
        for (arg, copy) in args.iter_mut().zip(copies) {
            **arg = copy;
        }
        Ok(())
    }

    /// Whether the value or the error it gives to this caller has to be checked.
    fn is_foreign_to(&self, caller: &Self) -> bool {
        !caller.is_dynamic && (self.is_dynamic || self.is_crossed())
    }

    /// The type that ordinary code expects from this call.
    fn wanted_by(&self, program: &Program, caller: &Self) -> Ty {
        if let Some(wants) = self.wants() {
            let wants = program.types.lambda(wants);
            return wants.expect("this is a type of a lambda").result;
        }
        if caller.is_own_code() {
            let ty = program.functions[caller.func].vars[self.target].ty;
            let ty = tags::resolve(program, ty, caller.env.as_deref());
            match caller.reply() {
                Some(_) => program.types.answer(ty).map_or(ty, |answer| answer.result),
                None => ty,
            }
        } else {
            // A service call checks the results itself.
            Ty::Dynamic
        }
    }

    /// Whether the instruction that is running now can give this error.
    fn may_raise(&self, program: &Program, error: &Raised) -> bool {
        let function = &program.functions[self.func];
        let target = function.blocks[self.block].instrs[self.next - 1].target;
        let mut raises = function.raises.iter();
        raises.any(|(var, raises)| *var == target && boundary::is_among(program, raises, error))
    }

    /// A call of a lambda. The number of arguments is already checked.
    fn lambda(
        program: &Program,
        lambda: &Lambda,
        mut args: Vec<Value>,
        written: &Written,
        target: VarId,
    ) -> Result<Self, Fault> {
        for (i, wanted) in &program.functions[lambda.func].wanted_params {
            let value = std::mem::replace(&mut args[*i], Value::Nil);
            args[*i] = ops::typed(program, Some(*wanted), value, written.literal(*i))?;
        }
        let vars = lambda.cells.iter().cloned().chain(args).collect();
        let mut called = Self::new(program, lambda.func, vars, target);
        called.env.clone_from(&lambda.env);
        Ok(called)
    }

    /// Puts the result of an instruction or of a call into its variable.
    fn write(&mut self, program: &Program, target: VarId, value: Value) {
        if let Value::Array(_) | Value::Hash(_) | Value::Set(_) = &value {
            self.mark(program, target, &value);
        }
        #[cfg(debug_assertions)]
        if self.steps.is_none() {
            crate::kinds::check(program, self.func, self.env.as_deref(), target, &value);
        }
        self.vars[target] = value;
    }

    /// The collection can be new, then it remembers the type of the variable.
    fn mark(&self, program: &Program, target: VarId, value: &Value) {
        if !self.is_own_code() {
            return;
        }
        let function = &program.functions[self.func];
        if self.is_dynamic {
            // Parameters are not here, so some instruction is running.
            let instr = &function.blocks[self.block].instrs[self.next - 1];
            tags::mark_part(program, as_read(&instr.kind).0, &self.vars, value);
        } else if tags::are_needed(program) {
            let ty = function.vars[target].ty;
            tags::mark(program, ty, value, self.env.as_deref());
        }
    }

    /// What the calling function will get.
    fn result(&self, value: VarId) -> Value {
        if self.discard {
            Value::Nil
        } else {
            self.vars[value].clone()
        }
    }

    /// Looks from the inner region to the outer one for a region that catches this exit, and goes
    /// into it.
    /// If there is none, gives the exit for the call below: it could have changed in `finally`.
    /// `caught` gets the actors that have fallen on the way of an exit that is over.
    fn catch(
        &mut self,
        program: &Program,
        mut exit: Exit,
        caught: &mut Vec<Rc<Object>>,
    ) -> Option<Exit> {
        // A service call has no code of its own, so it has no regions either.
        if let Some(steps) = &mut self.steps {
            return match &mut **steps {
                Steps::Assert(failed) => {
                    let fall = exit.take_fall();
                    let mut broken = broken_assert(program, failed, &exit);
                    broken.add_fall(fall);
                    Some(broken)
                }
                Steps::Debug(asking) => {
                    let fall = exit.take_fall();
                    let mut further = asking.catch(program, exit);
                    match &mut further {
                        Some(exit) => exit.add_fall(fall),
                        None => caught.extend(fall.into_actors()),
                    }
                    further
                }
                Steps::Start(start) => Some(start.catch(program, exit)),
                Steps::Restart(restart) => restart.catch(exit),
                Steps::Report(reporting) => reporting.catch(program, exit, caught),
                Steps::Serve(serving) => {
                    if serving.is_hook {
                        exit = due::no_errors(program, serving.actor(), self.func, exit);
                    }
                    Some(serving.catch(exit))
                }
                Steps::Guard(guard) => guard.catch(exit),
                Steps::Stopping(stopping) => stopping.catch(program, exit, caught),
                _ => Some(exit),
            };
        }
        let function = &program.functions[self.func];
        let mut next = function.blocks[self.block].region;
        loop {
            if let Exit::Jump(to) = exit
                && function.blocks[to].region == next
            {
                self.go(to);
                return None;
            }
            let Some(id) = next else {
                return Some(exit);
            };
            let region = &function.regions[id];
            match (region.kind, exit) {
                (RegionKind::Rescue { error, handler }, Exit::Raise(value, fall))
                    if !lets_go(program, region, &value) =>
                {
                    caught.extend(fall.into_actors());
                    self.vars[error] = value;
                    self.walks.truncate(region.walks);
                    self.go(handler);
                    return None;
                }
                (RegionKind::Bang, Exit::Raise(Value::Error(error), fall)) => {
                    // The region has only the call itself, and it is running now.
                    let span = function.blocks[self.block].instrs[self.next - 1].span;
                    let fault = Fault::new(ErrorKind::Panic, error.title(program));
                    exit = Exit::Panic(fault.at(span).told(error.is_told), fall);
                }
                (RegionKind::Rescue { error, handler }, Exit::Panic(broken, fall)) => {
                    let caught_by = region.catches.as_deref();
                    let value = broken.caught(program, caught_by);
                    match value.filter(|_| !fall.is_held()) {
                        Some(value) => {
                            caught.extend(fall.into_actors());
                            self.vars[error] = value;
                            self.walks.truncate(region.walks);
                            self.go(handler);
                            return None;
                        }
                        None => exit = Exit::Panic(broken, fall),
                    }
                }
                (RegionKind::Rescue { .. } | RegionKind::Bang, other) => exit = other,
                (RegionKind::Finally { body }, exit) => {
                    self.rare_mut().waiting.push(exit);
                    self.walks.truncate(region.walks);
                    self.go(body);
                    return None;
                }
                (RegionKind::FinallyBody, mut new) => {
                    let old = self.rare_mut().waiting.pop();
                    let mut old = old.expect("`finally` is entered only with an exit");
                    let mut fall = old.take_fall();
                    fall.add(new.take_fall());
                    if let (Exit::Panic(..), Exit::Quit { .. })
                    | (Exit::Quit { .. }, Exit::Panic(..)) = (&old, &new)
                    {
                        // `exit` wants the program to stop, no `rescue` can change that.
                        fall.add(Fall::of_program());
                    }
                    exit = match (&old, &new) {
                        // A failed check is not lost behind an error that somebody can catch.
                        (Exit::Panic(..), _) if new.is_final() && !old.is_final() => new,
                        (Exit::Panic(..), _) | (_, Exit::Resume) => old,
                        (Exit::Quit { .. }, Exit::Panic(..) | Exit::Quit { .. }) => new,
                        (Exit::Quit { .. }, _) => old,
                        _ => new,
                    };
                    match exit {
                        // `return` and `break` in `finally` cancel the error.
                        Exit::Result { .. } | Exit::Jump(_) => caught.extend(fall.into_actors()),
                        _ => exit.add_fall(fall),
                    }
                }
            }
            next = region.outer;
        }
    }

    /// Runs the next instructions while they are of the short kind, and goes along the branches: they
    /// lead only forward, so this ends. Gives the block where it has stopped.
    #[inline(always)]
    fn run_quick<'p>(&mut self, program: &'p Program) -> &'p Block {
        let blocks = &program.functions[self.func].blocks;
        let mut block = &blocks[self.block];
        loop {
            let Some(instr) = block.instrs.get(self.next) else {
                let End::Branch { condition, yes, no } = &block.end else {
                    return block;
                };
                let truth = self.vars[*condition].truth();
                self.go(if truth { *yes } else { *no });
                block = &blocks[self.block];
                continue;
            };
            let Some(value) = quick::value(&instr.kind, &self.vars) else {
                return block;
            };
            #[cfg(debug_assertions)]
            crate::kinds::check(
                program,
                self.func,
                self.env.as_deref(),
                instr.target,
                &value,
            );
            quick::put(&mut self.vars[instr.target], value);
            self.next += 1;
        }
    }

    fn go(&mut self, to: BlockId) {
        self.block = to;
        self.next = 0;
    }

    fn maker<'a>(&'a self, program: &'a Program, target: VarId) -> Maker<'a> {
        Maker {
            program,
            function: &program.functions[self.func],
            env: self.env.as_deref(),
            vars: &self.vars,
            is_dynamic: self.is_dynamic,
            target,
        }
    }

    fn all(&self, ids: &[VarId]) -> Vec<Value> {
        ids.iter().map(|id| self.vars[*id].clone()).collect()
    }
}

/// Runs the program. Flushes the output before leaving, also on `panic` and `exit`.
pub fn run(program: &Program, env: Env) -> Result<(), Stop> {
    run_with(program, env, None)
}

/// The same, and `debugger` talks at each `debugger` of the program.
pub fn run_with<'a>(
    program: &Program,
    env: Env<'a>,
    debugger: Option<&'a mut dyn Debugger>,
) -> Result<(), Stop> {
    run_at(program, env, debugger, None)
}

/// The same, and `clock` says when actors fall.
pub fn run_at<'a>(
    program: &Program,
    env: Env<'a>,
    debugger: Option<&'a mut dyn Debugger>,
    clock: Clock<'a>,
) -> Result<(), Stop> {
    run_until(program, env, debugger, clock, Arc::default())
}

/// The same, and when somebody writes a number to `signal`, the actors stop, and the program ends
/// with this code.
pub fn run_until<'a>(
    program: &Program,
    env: Env<'a>,
    debugger: Option<&'a mut dyn Debugger>,
    clock: Clock<'a>,
    signal: Arc<AtomicUsize>,
) -> Result<(), Stop> {
    run_all(program, env, debugger, clock, signal, None)
}

/// The same, and `renewer` can change the code while the program runs. Nobody asks it to stop.
pub fn run_renewed<'a>(
    program: &Program,
    env: Env<'a>,
    clock: Clock<'a>,
    renewer: &'a mut dyn Renewer,
) -> Result<(), Stop> {
    let _noting = Noting::start();
    let signal = Arc::default();
    run_all(program, env, None, clock, signal, Some(renewer))
}

fn run_all<'a>(
    program: &Program,
    env: Env<'a>,
    debugger: Option<&'a mut dyn Debugger>,
    clock: Clock<'a>,
    signal: Arc<AtomicUsize>,
    renewer: Option<&'a mut dyn Renewer>,
) -> Result<(), Stop> {
    let mut input = Input::new(env.input);
    input.end_with(signal);
    let settings = env.settings;
    let mut output = Output {
        out: env.out,
        errors: env.errors,
        sources: env.sources,
        settings: env.settings,
        newer: None,
        files: None,
        example: None,
        sequences: None,
        debugger,
        renewer,
        held: None,
        clock,
        fallen: None,
        mail: Mail::default(),
        reports: Reports::default(),
        team: Team::default(),
        living: Living::default(),
        rust: Running::default(),
        timers: Timers::default(),
        watch: None,
        is_whole: true,
    };
    let mut constants = no_constants(program, env.args, env.settings);
    let main = Program::MAIN;
    let result = execute(
        program,
        main,
        Vec::new(),
        &mut constants,
        &mut input,
        &mut output,
    )
    .map(|_| ());
    if result.is_ok() {
        for record in output.mail.unanswered(program) {
            record.print(program, &mut output)?;
        }
    }
    let result = match result {
        Err(stop) if settings.has_json_log() => Err(output.show_stop(program, stop)?),
        Err(Stop::Panic(error)) => Err(Stop::Panic(output.without_secrets(error))),
        Err(Stop::Raised(error)) => Err(Stop::Raised(output.without_secrets(error))),
        result => result,
    };
    let flushed = output.out.flush();
    // `panic` and an error are more important, and `exit 0` must not hide that the output is lost.
    if matches!(result, Ok(()) | Err(Stop::Exit { .. })) {
        flushed?;
    }
    result
}

/// The values of constants before the start: there are only `ARGS` and every `config`.
pub fn no_constants(
    program: &Program,
    args: Vec<String>,
    settings: &Settings,
) -> Vec<Option<Value>> {
    let mut constants = vec![None; program.constants.len()];
    let args = args.into_iter().map(|arg| Value::Str(arg.into()));
    let args = Value::array(args.collect());
    if tags::are_needed(program) {
        tags::mark(program, program.types.array(Ty::Text), &args, None);
    }
    constants[Program::ARGS] = Some(args);
    for (id, value) in settings.values() {
        constants[id] = Some(value);
    }
    add_shared_tables(program, &mut constants, 0);
    constants
}

/// Puts empty tables in place of the shared ones among the constants starting from `first`.
pub fn add_shared_tables(program: &Program, constants: &mut [Option<Value>], first: usize) {
    for (known, value) in program.constants.iter().zip(constants).skip(first) {
        if known.is_shared {
            let table = Table::new(Kind::Table);
            // The type is always written, so nobody has to find out whether the mark is needed.
            table.ty.set(known.ty);
            *value = Some(table.value());
        }
    }
}

/// Runs the function with these arguments and everything it calls. Gives its result.
pub fn execute(
    program: &Program,
    func: FuncId,
    args: Vec<Value>,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<Value, Stop> {
    let first = Frame::new(program, func, args, 0);
    go(program, first, constants, input, output)
}

/// Starts these actors again after an input of the console.
pub fn start_again(
    program: &Program,
    fallen: Vec<Rc<Object>>,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<(), Stop> {
    let first = Frame::steps(Steps::Restart(Restart::new(fallen, None)));
    go(program, first, constants, input, output).map(|_| ())
}

/// Stops the actors after a test or at the end of the console.
pub fn stop_actors(
    program: &Program,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<(), Stop> {
    if !output.living.have_on_stop(program) {
        return Ok(());
    }
    let first = Frame::stopping(Stopping::new(Value::Nil, None));
    go(program, first, constants, input, output).map(|_| ())
}

/// Goes on until this call ends.
fn go(
    program: &Program,
    first: Frame,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<Value, Stop> {
    let mut frames = Stack::new(first, output);
    let result = go_to_end(program, &mut frames, constants, input, output);
    output.mail = std::mem::take(&mut frames.mail);
    output.reports = std::mem::take(&mut frames.reports);
    if let Some(watch) = &mut output.watch {
        // Endless recursion never comes to the end of a block. The list does not get smaller.
        watch.spend(frames.frames.capacity());
    }
    result
}

fn go_to_end(
    program: &Program,
    frames: &mut Stack,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<Value, Stop> {
    // A new version of the code can come. Code typed at a `debugger` adds functions, and values with
    // them can stay in the program.
    let mut newer: Option<Rc<Program>> = None;
    // Why the program has already stopped: only `on_error` works now.
    let mut ending: Option<Stop> = None;
    loop {
        let program = newer.as_deref().unwrap_or(program);
        let halt = go_on(program, frames, constants, input, output);
        if halt.is_err() {
            frames.note_lost(program, true);
            frames.print_records(program, output)?;
            if let Some(fallen) = &mut output.fallen {
                fallen.append(&mut frames.fallen);
            }
        }
        let is_whole = output.is_whole;
        let halt = match halt {
            Err(Stop::Exit { code, span }) if is_whole && frames.needs_stopping(program) => {
                frames.stop_actors(program, Value::Nil, Some((code, span)));
                continue;
            }
            Err(stop) => {
                if let Some(first) = ending {
                    frames.skip_reports(output)?;
                    return Err(first);
                }
                let stop = frames.report_stop(program, output, stop)?;
                // The console starts the fallen actors first.
                if !frames.has_reports(is_whole) || output.fallen.is_some() {
                    return Err(stop);
                }
                frames.start_ending(program, is_whole);
                ending = Some(stop);
                continue;
            }
            Ok(Halt::Done(_) | Halt::Late) if ending.is_some() => {
                if is_whole {
                    frames.note_unanswered(program);
                }
                frames.print_records(program, output)?;
                frames.skip_reports(output)?;
                return Err(ending.expect("this is checked"));
            }
            Ok(halt) => halt,
        };
        match halt {
            Halt::Done(value) => {
                if is_whole || !std::mem::replace(&mut frames.has_ended, true) {
                    frames.note_due(program);
                }
                let mut woken = Woken::Due;
                if frames.mail.is_over() {
                    if !is_whole || frames.is_stopping {
                        return Ok(value);
                    }
                    woken = due::wait(program, frames, input, output)?;
                }
                if matches!(woken, Woken::Never) {
                    if !frames.needs_stopping(program) {
                        return Ok(value);
                    }
                    frames.stop_actors(program, value, None);
                    continue;
                }
                frames.push(Frame::steps(Steps::Finish(Some(value))));
                if matches!(woken, Woken::Renews) {
                    let version = renew::renew(frames, output);
                    newer = version.or(newer);
                }
            }
            Halt::Asks => {
                let start = frames.now();
                let added = debugger::ask(program, frames, input, output)?;
                frames.timers.pause(frames.now().saturating_sub(start));
                newer = added.or(newer);
            }
            Halt::Late => {
                frames.give_up_stopping(program);
                frames.print_records(program, output)?;
                frames.skip_reports(output)?;
                let span = Span { start: 0, end: 0 };
                return Err(Stop::Exit { code: 1, span });
            }
            Halt::Renews => {
                let version = renew::renew(frames, output);
                newer = version.or(newer);
            }
        }
    }
}

/// Why the interpreter has stopped going through the instructions.
enum Halt {
    /// The first call has ended with this value.
    Done(Value),
    /// On the top there is `Steps::Debug`: the next thing to run comes from a person.
    Asks,
    /// The time to stop the actors is over.
    Late,
    /// There is a new version of the code.
    Renews,
}

/// What a call of a function in Rust has ended with.
enum FromRust {
    Value(Value),
    Exit(Exit),
    /// The code below does not wait any more, the call with this number was the one that waited.
    /// When the actor goes on, the same instruction will run again.
    Aside(usize),
    /// See `Halt::Late`.
    Late,
    /// The time of `on_error` is over.
    ReportLate,
}

#[inline(never)]
fn call_rust(
    program: &Program,
    frames: &mut Stack,
    input: &mut Input,
    output: &mut Output,
    instr: &Instr,
) -> Result<FromRust, Stop> {
    let InstrKind::Rust {
        function,
        args,
        ty,
        error,
    } = &instr.kind
    else {
        unreachable!("this is a call of Rust");
    };
    let crates = output.settings.rust();
    let top = frames.len() - 1;
    let frame = &mut frames[top];
    let ticket = frame.rare.as_mut().and_then(|rare| rare.ticket.take());
    let ticket = match ticket {
        Some(ticket) => ticket,
        None => {
            // Rust prints right to the terminal or to the file.
            output.out.flush()?;
            let args: Vec<&Value> = args.iter().map(|arg| &frame.vars[*arg]).collect();
            match Ticket::new(crates, function, &args) {
                Ok(ticket) => ticket,
                Err(reason) => return Ok(FromRust::Exit(panic(program, frames, reason))),
            }
        }
    };
    let stop = input.stop_flag();
    let answer = loop {
        if let Some(answer) = output.rust.wait(crates, &ticket, output.out)? {
            break answer;
        }
        if stop.swap(false, Ordering::Relaxed) {
            output.rust.stop(&ticket);
            return Ok(FromRust::Exit(panic_on_stop(program, frames)));
        }
        if let Some(code) = input.signal()
            && !frames.asked.is_noted()
        {
            frames.note_signal(code);
        }
        if let Some(exit) = frames.interrupted() {
            output.rust.stop(&ticket);
            return Ok(FromRust::Exit(exit));
        }
        if frames.is_late() {
            return Ok(FromRust::Late);
        }
        if frames.is_report_late() {
            output.rust.stop(&ticket);
            return Ok(FromRust::ReportLate);
        }
        if frames.has_limits()
            && let Some(call) = frames.expired()
        {
            let frame = &mut frames[top];
            frame.next -= 1;
            frame.rare_mut().ticket = Some(ticket);
            return Ok(FromRust::Aside(call));
        }
    };
    let given = output.rust.read(program, &ticket, function, *ty, answer);
    Ok(match given {
        Ok(Given::Value(value)) => FromRust::Value(value),
        Ok(Given::Error(message)) => {
            let class = error.expect("only a function with `raises` gives an error");
            let object = json::error(program, class, message);
            let place = place(program, frames);
            FromRust::Exit(Exit::raise(Raised::value(object, Some(place))))
        }
        Err(reason) => FromRust::Exit(panic(program, frames, reason)),
    })
}

fn go_on(
    program: &Program,
    frames: &mut Stack,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> Result<Halt, Stop> {
    let stop = input.stop_flag();
    let renews = output.renewer.as_ref().map(|renewer| renewer.flag());
    let renews = || (renews.as_ref()).is_some_and(|flag| flag.load(Ordering::Relaxed));
    let mut methods = short::Methods::default();
    let has_short_calls = short::are_possible(program) && output.example.is_none();
    loop {
        if let Some(exit) = frames.interrupted() {
            leave(program, frames, exit)?;
            continue;
        }
        let top = frames.len() - 1;
        let frame = &mut frames[top];
        if let Some(steps) = &mut frame.steps {
            if matches!(**steps, Steps::Debug(_)) {
                return Ok(Halt::Asks);
            }
            if matches!(**steps, Steps::Restart(_)) {
                frames.print_records(program, output)?;
                restart(program, frames)?;
                if frames.is_empty() {
                    return Ok(Halt::Done(Value::Nil));
                }
                continue;
            }
            if matches!(**steps, Steps::Report(_)) {
                reports::go_on(program, frames, output)?;
                if frames.is_empty() {
                    return Ok(Halt::Done(Value::Nil));
                }
                continue;
            }
            if matches!(**steps, Steps::Stopping(_)) {
                let is_end = frames.is_stopping;
                frames.note_lost(program, is_end);
                frames.note_stopped();
                if let Some(code) = input.signal().filter(|_| !frames.asked.is_noted()) {
                    frames.note_signal(code);
                }
                if frames.is_late() {
                    return Ok(Halt::Late);
                }
                frames.print_records(program, output)?;
                if frames.report() {
                    continue;
                }
                let next = frames.next_to_stop(program);
                frames.print_records(program, output)?;
                match next {
                    stopping::Next::Take(actor) => {
                        take_message(program, frames, &actor)?;
                    }
                    stopping::Next::Stop(actor, called) => {
                        serve(frames, actor, false);
                        push(program, frames, called)?;
                    }
                    stopping::Next::Slept => {
                        frames.pop();
                    }
                    stopping::Next::End(value, None) => return Ok(Halt::Done(value)),
                    stopping::Next::End(_, Some((code, span))) => {
                        return Err(Stop::Exit { code, span });
                    }
                }
                continue;
            }
            if matches!(
                **steps,
                Steps::Post(_)
                    | Steps::Publish(_)
                    | Steps::Wait(_)
                    | Steps::Limited(_)
                    | Steps::Turn(_)
                    | Steps::Finish(_)
            ) {
                frames.note_lost(program, false);
                frames.print_records(program, output)?;
                if frames.report() {
                    continue;
                }
                if frames.looks_after_idle(program) {
                    continue;
                }
                match take_turn(program, frames)? {
                    Some(value) => return Ok(Halt::Done(value)),
                    None => continue,
                }
            }
            if matches!(**steps, Steps::Serve(_))
                && frames.has_limits()
                && let Some(call) = frames.expired()
            {
                time_out(program, frames, call)?;
                continue;
            }
            let frame = &mut frames[top];
            let Some(steps) = &mut frame.steps else {
                unreachable!("this is a service call");
            };
            let result = std::mem::replace(&mut frame.vars[0], Value::Nil);
            let target = frame.target;
            if let Steps::Serve(serving) = &mut **steps {
                let answer = serving.answer(result);
                let actor = serving.actor().clone();
                let is_timer = serving.is_timer;
                frames.note_end(program, &actor, is_timer);
                answer_message(program, frames, answer)?;
                // The version could have been waiting for this very actor.
                if renews() {
                    return Ok(Halt::Renews);
                }
                continue;
            }
            if let Steps::Guard(guard) = &mut **steps {
                match guard.next(program, result) {
                    Next::Check(func, object) => {
                        push(program, frames, Frame::new(program, func, vec![object], 0))?;
                    }
                    Next::Give(Outcome::Value(value)) => {
                        answer_message(program, frames, Ok(value))?
                    }
                    Next::Give(Outcome::Exit(exit)) => leave(program, frames, exit)?,
                }
                continue;
            }
            match steps.next(program, result) {
                Ok(Step::Call(called)) => push(program, frames, *called)?,
                Ok(Step::Block(arg)) => {
                    start_update(program, frames, *arg)?;
                }
                Ok(Step::Last(mut called)) => {
                    frames.pop();
                    match stubbed(program, output, called.func, &called.vars, target) {
                        None => called.target = target,
                        Some(Ok(new)) => *called = new.with_block(called.passed.take()),
                        Some(Err(reason)) => {
                            let exit = panic(program, frames, reason);
                            leave(program, frames, exit)?;
                            continue;
                        }
                    }
                    push(program, frames, *called)?;
                }
                Ok(Step::Done(value)) => {
                    let ended = frames.pop().expect("it is running now");
                    if let (Some(Steps::Start(_)), Value::Object(actor)) =
                        (ended.as_steps(), &value)
                    {
                        frames.listen(program, actor);
                    }
                    let caller = frames
                        .last_mut()
                        .expect("a service call is not the first one");
                    caller.write(program, target, value);
                }
                Ok(Step::Fail(error)) => {
                    frames.pop();
                    leave(program, frames, Exit::panic(Broken::last(error)))?;
                }
                Err(reason) => {
                    let exit = panic(program, frames, reason);
                    leave(program, frames, exit)?;
                }
            }
            continue;
        }
        let block = frame.run_quick(program);
        let Some(instr) = block.instrs.get(frame.next) else {
            // Code cannot run for long without coming to the end of some block. A branch is not here,
            // `run_quick` goes along it: it leads only forward, and a loop needs the check once.
            if stop.load(Ordering::Relaxed) {
                stop.store(false, Ordering::Relaxed);
                let exit = panic_on_stop(program, frames);
                leave(program, frames, exit)?;
                continue;
            }
            if let Some(watch) = &mut output.watch
                && !watch.step()
            {
                let span = near(&program.functions[frame.func], frame.block);
                let span = span.unwrap_or(Span { start: 0, end: 0 });
                return Err(Stop::Exit { code: 1, span });
            }
            if renews() && !std::mem::take(&mut frames.has_asked) {
                frames.has_asked = true;
                return Ok(Halt::Renews);
            }
            if let Some(code) = input.signal()
                && !frames.asked.is_noted()
            {
                frames.note_signal(code);
                continue;
            }
            if frames.looks_at_clock() {
                if frames.is_late() {
                    return Ok(Halt::Late);
                }
                if frames.is_report_late() {
                    if frames.give_up_report(program) {
                        continue;
                    }
                    return Ok(Halt::Late);
                }
                if let Some(call) = frames.expired() {
                    time_out(program, frames, call)?;
                    continue;
                }
            }
            let frame = &mut frames[top];
            match &block.end {
                End::Jump(to) => frame.go(*to),
                End::Branch { .. } => unreachable!("`run_quick` goes along the branches"),
                End::Return(value) => {
                    let (target, value) = (frame.target, frame.result(*value));
                    if tags::are_needed(program) && top > 0 {
                        give_back(program, frames, value)?;
                        continue;
                    }
                    let pending = frame.take_pending();
                    let ended = frames.pop().expect("it is running now");
                    frames.keep(ended.vars);
                    let Some(caller) = frames.last_mut() else {
                        return Ok(Halt::Done(value));
                    };
                    if let Some(pending) = pending {
                        pending.store(value);
                        // The value is already there: repeat the same read.
                        caller.next -= 1;
                    } else {
                        caller.write(program, target, value);
                    }
                }
                End::JumpOut(to) => leave(program, frames, Exit::Jump(*to))?,
                End::ReturnOut(value) => {
                    let (last, value) = (top, frame.vars[*value].clone());
                    leave(program, frames, Exit::Result { last, value })?;
                }
                End::Resume => leave(program, frames, Exit::Resume)?,
                End::Break(value) => {
                    let value = frame.vars[*value].clone();
                    let home = frame.home.expect("`break` is only in a block");
                    // Right above the call where the block is written is the call it was passed to.
                    let last = home + 1;
                    leave(program, frames, Exit::Result { last, value })?;
                }
                End::ReturnOuter(value) => {
                    let value = frame.vars[*value].clone();
                    let mut last = top;
                    while let Some(home) = frames[last].home {
                        last = home;
                    }
                    leave(program, frames, Exit::Result { last, value })?;
                }
                End::Raise(error) => {
                    let error = frame.vars[*error].clone();
                    let exit = Exit::raised(program, frames, error);
                    leave(program, frames, exit)?;
                }
            }
            continue;
        };
        frame.next += 1;

        if has_short_calls
            && short::is_call(&instr.kind)
            && short::call(program, frames, &mut methods, instr)
        {
            continue;
        }
        let frame = &frames[top];
        let vars = &frame.vars;
        let (kind, place) = as_read(&instr.kind);
        let value = match kind {
            InstrKind::Nil => Ok(Value::Nil),
            InstrKind::Bool(value) => Ok(Value::Bool(*value)),
            InstrKind::Int(value) => Ok(Value::Int(*value)),
            InstrKind::Float(value) => Ok(Value::Float(*value)),
            InstrKind::Symbol(name) => Ok(Value::Symbol(name.clone())),
            InstrKind::Str(text) => Ok(Value::Str(text.clone())),
            InstrKind::Copy(from) => read(vars[*from].clone(), place, None),
            // Only `Move` writes into a variable that already has a value.
            InstrKind::Move(from) => Ok(match &vars[*from] {
                value @ Value::Struct(_) if is_variable(program, frame.func, instr.target) => {
                    vars[instr.target].replaced(value.clone())
                }
                value => value.clone(),
            }),
            InstrKind::Outer(from) => read(outer(frames, top, *from).clone(), place, None),
            InstrKind::SetOuter(to, value) => {
                let value = vars[*value].clone();
                let owner = home(frames, top, to.level);
                let place = &mut frames[owner].vars[to.var];
                *place = place.replaced(value.clone());
                Ok(value)
            }
            InstrKind::Message(value) => actors::copy(&vars[*value]),
            InstrKind::NewCell(value) => Ok(Value::cell(vars[*value].clone())),
            InstrKind::HasSlot { object, slot } => {
                Ok(Value::Bool(vars[*object].as_object().slot(*slot).is_some()))
            }
            InstrKind::Slot { object, slot } => {
                let cell = vars[*object].as_object().slot(*slot);
                Ok(cell.expect("`HasSlot` has checked it"))
            }
            InstrKind::SetSlot { object, slot, cell } => {
                let cell = vars[*cell].clone();
                vars[*object].as_object().set_slot(*slot, cell);
                Ok(Value::Nil)
            }
            InstrKind::Load(cell) => read(vars[*cell].as_cell().get(), place, None),
            InstrKind::Store { cell, value } => {
                let value = vars[*value].clone();
                vars[*cell].as_cell().set(value.clone());
                Ok(value)
            }
            InstrKind::Lambda { func, cells } => {
                let (func, cells) = (*func, frame.all(cells));
                let env = frame.env.clone();
                Ok(Value::Lambda(Rc::new(Lambda { func, cells, env })))
            }
            InstrKind::Cast { value, ty, copy } => {
                boundary::cast(program, *ty, &vars[*value], *copy)
            }
            InstrKind::Snapshot(value) => {
                vars[*value].copy().map(|copy| copy.at(Some(Lock::Lambda)))
            }
            InstrKind::Const(id) => match &constants[*id] {
                Some(value) => {
                    if frames.is_updating() && program.constants[*id].is_shared {
                        ban(program, frames, no_table(program, *id))?;
                        continue;
                    }
                    read(value.clone(), place, Some(Lock::Constant(*id)))
                }
                None => match start_constant(program, frames, output.sources(), *id, instr.span) {
                    Ok(called) => {
                        push(program, frames, called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                },
            },
            InstrKind::SetConst(id, value) => match vars[*value].object_inside() {
                None => {
                    constants[*id] = Some(vars[*value].clone());
                    Ok(vars[*value].clone())
                }
                Some(class) => {
                    let name = &program.constants[*id].name;
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("constant `{name}` cannot hold an object of class `{class}`"),
                    ))
                }
            },
            InstrKind::Sum(items) => ops::float_sum(&vars[*items]),
            InstrKind::Unary(op, value) => ops::unary(*op, &vars[*value]),
            InstrKind::WithInt { op, left, right } => {
                ops::binary(*op, &vars[*left], &Value::Int(*right))
            }
            InstrKind::Concat(parts) => {
                let text: String = parts.iter().map(|id| vars[*id].as_str()).collect();
                Ok(Value::Str(text.into()))
            }
            InstrKind::Bound(value) => ops::bound(&vars[*value]),
            InstrKind::Range {
                start,
                end,
                exclusive,
            } => {
                let bound = |id: &Option<VarId>| id.map(|id| &vars[id]);
                Ok(Range::value(bound(start), bound(end), *exclusive))
            }
            InstrKind::Array(items) => Ok(Value::array(frame.all(items))),
            InstrKind::Tuple(parts) => Ok(Value::tuple(frame.all(parts))),
            InstrKind::Quote { id, values } => {
                let values = frame.all(values);
                Ok(Value::Code(Rc::new(Code::Quote { id: *id, values })))
            }
            InstrKind::Splat(value) => spread::splat(&vars[*value]),
            InstrKind::Elements(value) => spread::elements(&vars[*value]),
            InstrKind::Join(arrays) => spread::join(vars, arrays),
            InstrKind::CheckWith(value) => match vars[*value].inner() {
                Value::Struct(_) => Err(Fault::new(
                    ErrorKind::Call,
                    "`with` cannot have `*`, write the fields: `name: value`",
                )),
                _ => Ok(Value::Nil),
            },
            InstrKind::CheckTuple {
                value,
                count,
                places,
            } => ops::check_tuple(&vars[*value], *count, places.as_deref()),
            InstrKind::CheckParts { value, count } => spread::check_parts(&vars[*value], *count),
            InstrKind::Part {
                value,
                index,
                from_end,
            } => spread::part(&vars[*value], *index, *from_end),
            InstrKind::Rest {
                value,
                before,
                after,
            } => spread::rest(&vars[*value], *before, *after),
            InstrKind::Walk { items, pair } => match ops::walk(&vars[*items], pair.as_deref()) {
                Ok(walk) => {
                    let size = walk.size();
                    frames[top].walks.push(walk);
                    Ok(size)
                }
                Err(reason) => Err(reason),
            },
            InstrKind::Item { items, index, part } => {
                let item = ops::item(&vars[*items], &vars[*index], *part);
                item.and_then(|item| item.copy())
            }
            InstrKind::EndWalk => {
                frames[top].walks.pop();
                Ok(Value::Nil)
            }
            InstrKind::Variant { of, variant, data } => {
                let data = frame.all(data);
                let ty = if program.enums[*of].params.is_empty() {
                    Ty::Enum(*of)
                } else {
                    let function = &program.functions[frame.func];
                    let ty = tags::made(program, function, instr.target, frame.env.as_deref());
                    ty.unwrap_or(Ty::Never)
                };
                let checked = if program.has_boundary && frame.is_dynamic {
                    boundary::check_data(program, (*of, ty), *variant, &data)
                } else {
                    Ok(())
                };
                checked.map(|()| Variant::value(program, (*of, ty), *variant, data))
            }
            InstrKind::IsLiteral { value, literal } => {
                branches::is_literal(program, &vars[*value], &vars[*literal])
            }
            InstrKind::InRange { value, range } => branches::in_range(&vars[*value], &vars[*range]),
            InstrKind::IsVariant { value, name, count } => {
                branches::is_variant(program, &vars[*value], name, *count)
            }
            InstrKind::IsClass { value, class } => {
                branches::is_class(program, &vars[*value], *class)
            }
            InstrKind::IsError { value, class } => {
                let got = vars[*value].as_object().class;
                Ok(Value::Bool(program.inherits(got, *class)))
            }
            InstrKind::Data { value, index, .. } => match &vars[*value] {
                Value::Variant(variant) => variant.data[*index].copy(),
                _ => unreachable!("this is a variant: the branch has already checked it"),
            },
            InstrKind::NoBranch { def, values } => Err(branches::no_branch(
                program,
                def.as_deref(),
                &frame.all(values),
            )),
            InstrKind::New(class) => {
                let function = &program.functions[frame.func];
                let env = frame.env.as_deref();
                let ty = tags::of_new(program, function, instr.target, *class, env);
                let object = renew::note(Object::new(program, *class, ty));
                Ok(match program.classes[*class].kind {
                    // Until `new` has finished, the struct is changed in place, also by setters.
                    ClassKind::Struct => Value::Struct(object).at(None),
                    ClassKind::Error => Raised::draft(object),
                    ClassKind::Class | ClassKind::Mixin | ClassKind::Actor => Value::Object(object),
                })
            }
            InstrKind::Ready(object) => {
                let value = vars[*object].inner();
                let ready = value.as_object().check_ready(program);
                if ready.is_ok()
                    && let Some(guard) = Guard::of_new(program, value)
                {
                    push(program, frames, frame.check(guard, instr.target))?;
                    continue;
                }
                ready.map(|()| value.clone())
            }
            InstrKind::Spawn {
                class,
                values,
                under_root,
            } => {
                if frames.is_updating() {
                    ban(program, frames, no_actor(program, "starts", *class))?;
                    continue;
                }
                let maker = frame.maker(program, instr.target);
                match maker.spawn(*class, values) {
                    Ok((actor, values)) if program.classes[*class].keyed.is_some() => {
                        if frames.puts_to_sleep(program, None) {
                            // The same instruction will run again after it.
                            frames[top].next -= 1;
                            continue;
                        }
                        match frames.living.by_key().at(program, actor, values) {
                            Err(message) => Err(message),
                            Ok(At::Known(actor)) => {
                                // In the code of an actor only this one could sleep.
                                if frames.puts_to_sleep(program, Some(&actor)) {
                                    frames[top].next -= 1;
                                    continue;
                                }
                                frames.touch(program, &actor);
                                Ok(Value::Object(actor))
                            }
                            Ok(At::Start(actor, values)) => {
                                actor.note_spawn(&values, None, instr.span);
                                actor.note_root(Charge::Keyed);
                                start(program, frames, (actor, values), Some(instr.target))?;
                                continue;
                            }
                        }
                    }
                    Ok((actor, values)) => {
                        let owner = frames.server().filter(|_| !under_root);
                        actor.note_spawn(&values, owner, instr.span);
                        if *under_root {
                            actor.note_root(Charge::Spawned);
                        }
                        start(program, frames, (actor, values), Some(instr.target))?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
            InstrKind::Single(class) => match singles::known(program, *class, constants) {
                Some(actor) => Ok(actor),
                None => {
                    if frames.is_updating() {
                        ban(program, frames, no_actor(program, "starts", *class))?;
                        continue;
                    }
                    let new = singles::add(program, *class, constants, &frames.team);
                    start(program, frames, new, Some(instr.target))?;
                    continue;
                }
            },
            InstrKind::Pool(class) => {
                if frames.is_updating() {
                    ban(program, frames, no_actor(program, "calls", *class))?;
                    continue;
                }
                match supervisors::pick(program, *class, constants, &frames.team, instr.span) {
                    Ok(Picked::Actor(actor)) => Ok(actor),
                    Ok(Picked::New(actor, values)) => {
                        start(program, frames, (actor, values), Some(instr.target))?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
            InstrKind::StartPool(class) => {
                match supervisors::fill(program, *class, constants, &frames.team, instr.span) {
                    Picked::Actor(actor) => Ok(actor),
                    Picked::New(actor, values) => {
                        // The same instruction will run again after it.
                        frames[top].next -= 1;
                        start(program, frames, (actor, values), Some(instr.target))?;
                        continue;
                    }
                }
            }
            InstrKind::Seed {
                class,
                from,
                values,
            } => frame
                .maker(program, instr.target)
                .seed(*class, *from, values),
            InstrKind::Build {
                class,
                seed,
                values,
            } => match frame
                .maker(program, instr.target)
                .build(*class, *seed, values)
            {
                Ok(Called::Value(value)) => Ok(value),
                Ok(Called::Frame(mut called)) => {
                    called.target = instr.target;
                    push(program, frames, *called)?;
                    continue;
                }
                Err(reason) => Err(reason),
            },
            InstrKind::Type(ty) => {
                let ty = tags::resolve(program, *ty, frame.env.as_deref());
                Ok(Value::Type(ty))
            }
            InstrKind::Marks { object, ty } => {
                marks::lambdas(program, &vars[*object], marks::wanted(&vars[*ty]))
            }
            InstrKind::OnlyMarks { marks, ty } => Ok(marks::only(
                program,
                &vars[*marks],
                marks::wanted(&vars[*ty]),
            )),
            InstrKind::ToJson(value) => json::write(program, &vars[*value]),
            InstrKind::Rust { .. } => match call_rust(program, frames, input, output, instr)? {
                FromRust::Value(value) => Ok(value),
                FromRust::Exit(exit) => {
                    leave(program, frames, exit)?;
                    continue;
                }
                FromRust::Aside(call) => {
                    time_out(program, frames, call)?;
                    continue;
                }
                FromRust::Late => return Ok(Halt::Late),
                FromRust::ReportLate => {
                    if frames.give_up_report(program) {
                        continue;
                    }
                    return Ok(Halt::Late);
                }
            },
            InstrKind::ParseJson { text, ty, error } => {
                let built = match vars[*text].inner() {
                    Value::Str(text) => {
                        let ty = tags::resolve(program, *ty, frame.env.as_deref());
                        match json::run(program, text, ty, *error, instr.span) {
                            Ok(building) => building.start(program),
                            Err(error) => {
                                leave(program, frames, Exit::raise(error))?;
                                continue;
                            }
                        }
                    }
                    other => {
                        let ty = other.type_name();
                        Err(Fault::new(
                            ErrorKind::Type,
                            format!("expected `String` as the text of `JSON.parse`, found `{ty}`"),
                        ))
                    }
                };
                match built {
                    Ok(Called::Value(value)) => Ok(value),
                    Ok(Called::Frame(mut called)) => {
                        called.target = instr.target;
                        push(program, frames, *called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
            InstrKind::Field { object, field, .. } => {
                let target = &vars[*object];
                let object = target.as_object();
                match object.value(*field) {
                    Some(value) => read(value, place, target.lock()),
                    None => match lazy::start(program, object, *field) {
                        Ok(called) => {
                            push(program, frames, called)?;
                            continue;
                        }
                        Err(reason) => Err(reason),
                    },
                }
            }
            InstrKind::ParentPlace { object, field, .. } => {
                let object = vars[*object].as_object();
                let class = &program.classes[object.class];
                let name = &class.fields[*field].name;
                let setter = class.setter(name);
                let lock = setter.map(|_| Lock::Setter(format!("self.{name}").into()));
                match object.value(*field) {
                    Some(value) => Ok(value.at(lock)),
                    None => match lazy::start(program, object, *field) {
                        Ok(called) => {
                            push(program, frames, called)?;
                            continue;
                        }
                        Err(reason) => Err(reason),
                    },
                }
            }
            InstrKind::SetField {
                object,
                field,
                value,
                ..
            } => {
                let value = vars[*value].clone();
                let (place, object) = (&vars[*object], vars[*object].as_object());
                let checked = match place.lock() {
                    Some(lock) => Err(Fault::new(
                        ErrorKind::ReadOnly,
                        lock.message(program, object.class, *field),
                    )),
                    None if program.has_boundary && frame.is_dynamic => {
                        boundary::check_field(program, object, *field, &value)
                    }
                    None => Ok(()),
                };
                if checked.is_ok() {
                    object.set(*field, value.clone());
                    if let Some(guard) = Guard::of_write(program, place, &value) {
                        push(program, frames, frame.check(guard, instr.target))?;
                        continue;
                    }
                }
                checked.map(|()| value)
            }
            InstrKind::NotNil {
                value,
                name,
                receiver,
            } => match (&vars[*value], receiver) {
                (Value::Nil, Some(object)) if let Value::Future(future) = &vars[*object] => {
                    if future.bang.keeps_nil() {
                        Ok(Value::Nil)
                    } else {
                        Err(Fault::new(
                            ErrorKind::Panic,
                            format!("`{}!` got `nil` instead of a value", future.name),
                        ))
                    }
                }
                (Value::Nil, Some(object)) if keeps_nil(program, frame, &vars[*object], name) => {
                    Ok(Value::Nil)
                }
                (Value::Nil, receiver) => {
                    let name = name.strip_suffix('!').unwrap_or(name);
                    Err(Fault::got_nil(name, receiver.is_some()))
                }
                (value, _) => Ok(value.clone()),
            },
            InstrKind::Puts(text) => {
                writeln!(output.out, "{}", text.map_or("", |id| vars[id].as_str()))?;
                Ok(Value::Nil)
            }
            InstrKind::Dbg { expr, text } => {
                output.dbg(instr.span, *expr, vars[*text].as_str())?;
                Ok(Value::Nil)
            }
            InstrKind::Debugger { point, cells } => {
                let cells = frame.all(cells);
                match debugger::stop(*point, instr.span, cells, input, output)? {
                    Some(asking) => {
                        frames.push(Frame::steps(Steps::Debug(asking)));
                        continue;
                    }
                    None => Err(Fault::new(ErrorKind::Call, debugger::NOT_HERE)),
                }
            }
            InstrKind::Log {
                level,
                text,
                values,
            } => match vars[*text].inner() {
                Value::Str(text) => {
                    let values = values.iter();
                    let values = values.map(|one| {
                        let shown = vars[one.shown].as_str();
                        (&*one.name, vars[one.value].inner(), shown)
                    });
                    output.log(level.name(), text, values)?;
                    Ok(Value::Nil)
                }
                other => {
                    let (level, ty) = (level.name(), other.type_name());
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("the text of `Log.{level}` must be `String`, not `{ty}`"),
                    ))
                }
            },
            InstrKind::Sequence(func) => {
                let sequences = output.sequences.as_mut();
                let sequences = sequences.expect("`sequence` is only in tests");
                Ok(Value::Int(sequences.next(*func)))
            }
            InstrKind::Timer {
                actor,
                word,
                time,
                code,
            } => timers::time(program, *word, &vars[*time]).map(|time| {
                let code = match code {
                    TimerSource::Method(name) => TimerCode::Method(name.clone()),
                    TimerSource::Lambda(code) => match vars[*code].inner() {
                        Value::Lambda(lambda) => TimerCode::Lambda(lambda.clone()),
                        _ => unreachable!("the code of a timer is always a lambda"),
                    },
                };
                let timer = Timer {
                    of: Alive::new(vars[*actor].as_object()),
                    word: *word,
                    code,
                    setter: frame.sender_place(),
                    target: instr.target,
                };
                frames.timers.set(frames.now(), time, timer);
                Value::Nil
            }),
            InstrKind::Publish(event) => {
                if frames.is_updating() {
                    ban(program, frames, not_in_update("publishes an event"))?;
                    continue;
                }
                let event = vars[*event].clone();
                frames.note_due(program);
                match due::publish(program, frames, &event, instr.target) {
                    Ok(Some(())) => continue,
                    sent => sent.map(|_| Value::Nil),
                }
            }
            InstrKind::Gets { error } => {
                // The messages that are already sent would go first.
                if frames.is_updating() {
                    ban(program, frames, not_in_update("calls `gets`"))?;
                    continue;
                }
                // The messages that are already sent go before the question.
                let is_outside = frames.server().is_none();
                // Their code can set new timers again and again, so this happens once.
                if is_outside && !std::mem::take(&mut frames.has_looked) {
                    frames.note_due(program);
                }
                if is_outside && frames.mail.next().is_some() {
                    frames.has_looked = true;
                    // The same instruction will run again after them.
                    frames[top].next -= 1;
                    frames.push(Frame::steps(Steps::Finish(None)));
                    continue;
                }
                if frames.puts_to_sleep(program, None) {
                    frames[top].next -= 1;
                    continue;
                }
                // Otherwise the question would appear after the answer. Flushing on every line is
                // expensive.
                if input.may_wait() {
                    output.out.flush()?;
                }
                let line = input.line();
                if let Some(code) = input.signal()
                    && !frames.asked.is_noted()
                {
                    // The code of the file gets no answer.
                    frames.note_signal(code);
                    if let Some(exit) = frames.interrupted() {
                        leave(program, frames, exit)?;
                        continue;
                    }
                }
                match line {
                    Err(NoLine::Stopped) => {
                        let exit = panic_on_stop(program, frames);
                        leave(program, frames, exit)?;
                        continue;
                    }
                    Err(NoLine::Failed(message)) => {
                        let error = json::error(program, *error, message);
                        let exit = Exit::raise(Raised::value(error, Some(instr.span)));
                        leave(program, frames, exit)?;
                        continue;
                    }
                    // The next command already sees the new version.
                    Ok(line) if renews() => {
                        frames[top].write(program, instr.target, line);
                        return Ok(Halt::Renews);
                    }
                    Ok(line) => Ok(line),
                }
            }
            InstrKind::EnvVar(name) => match vars[*name].inner() {
                Value::Str(name) => {
                    let value = output.settings.variable(name);
                    value.map_err(Fault::of(ErrorKind::Parse))
                }
                other => {
                    let ty = other.type_name();
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("the name in `ENV[...]` must be `String`, not `{ty}`"),
                    ))
                }
            },
            InstrKind::Environment => Ok(Value::Symbol(output.settings.environment().into())),
            InstrKind::Stub {
                func,
                code,
                call,
                result,
            } => {
                let Value::Lambda(code) = vars[*code].inner() else {
                    unreachable!("`stub` always makes a lambda");
                };
                let example = output.example.as_mut();
                let example = example.expect("`stub` is only in a test");
                Ok(example.stub(program, *func, code, (*call, *result)))
            }
            InstrKind::RunExample(around) => {
                output.mail = std::mem::take(&mut frames.mail);
                output.reports = std::mem::take(&mut frames.reports);
                let ran = run_example(program, *around, constants, input, output);
                frames.mail = std::mem::take(&mut output.mail);
                frames.reports = std::mem::take(&mut output.reports);
                ran?
            }
            InstrKind::ReadFile(path) => match vars[*path].inner() {
                Value::Str(path) => {
                    let read = output.files.expect("only a macro reads files");
                    let text = read(path).map(|text| Value::Str(text.into()));
                    text.map_err(|reason| Fault::last(format!("{MARK}{reason}")))
                }
                path => {
                    let ty = path.type_name();
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("the path of a file must be `String`, not `{ty}`"),
                    ))
                }
            },
            InstrKind::Raised(value) => match vars[*value].inner() {
                Value::Error(error) if error.place.is_none() => {
                    Ok(Raised::value(error.object.clone(), Some(instr.span)))
                }
                Value::Error(error) => Ok(Value::Error(error.clone())),
                other => {
                    let ty = other.type_name();
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("expected an error after `raise`, found `{ty}`"),
                    ))
                }
            },
            InstrKind::Assert {
                value,
                compared: Checked::Match,
            } => match &vars[*value] {
                Value::Bool(_) => Ok(Value::Nil),
                other => {
                    let ty = other.type_name();
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("the last line of `match` must give `Bool`, and this is `{ty}`"),
                    ))
                }
            },
            InstrKind::Assert { value, .. } if vars[*value].truth() => Ok(Value::Nil),
            InstrKind::Assert { value, compared } => {
                let (sides, values) = match *compared {
                    Checked::Sides(op, left, right) => (Sides::Two(op), vec![left, right]),
                    Checked::Subject(subject) => (Sides::Subject, vec![subject]),
                    Checked::One | Checked::Match => (Sides::One, vec![*value]),
                };
                let failed = Failed::new(instr.span, sides, frame.all(&values));
                // There is always room for it: otherwise we would report recursion, not `assert`.
                frames.push(Frame::steps(Steps::Assert(failed)));
                continue;
            }
            InstrKind::Unexpected {
                what,
                expected,
                got,
            } => {
                let got = got.map(|got| &vars[got]);
                let message =
                    wrong_result(program, output.sources(), instr.span, (what, expected), got);
                let span = instr.span;
                let broken = Broken::last(Error { span, message });
                leave(program, frames, Exit::panic(broken))?;
                continue;
            }
            InstrKind::Broken(kind) => {
                let sources = output.sources();
                let exit = contracts::broken(program, frames, *kind, instr.span, sources);
                if let Some(watch) = &mut output.watch
                    && let Exit::Panic(broken, _) = &exit
                {
                    let is_of_method = contracts::is_of_method(frames, *kind);
                    watch.note(broken.error(program), is_of_method);
                }
                leave(program, frames, exit)?;
                continue;
            }
            InstrKind::Inline(_) | InstrKind::Object(_) => {
                unreachable!("only `dzyga build` makes such code")
            }
            InstrKind::Accept => {
                let mut below = frames[..top].iter_mut().rev();
                let served = below.find(|frame| frame.guard().is_none());
                if let Some(Steps::Serve(serving)) = served.and_then(|f| f.steps.as_deref_mut()) {
                    serving.is_refused = false;
                }
                Ok(Value::Nil)
            }
            InstrKind::Old(value) => contracts::old(&vars[*value]),
            InstrKind::Wrong(text, wrong) => {
                let kind = match wrong {
                    Wrong::Call => ErrorKind::Call,
                    Wrong::Method => ErrorKind::NoMethod,
                    Wrong::Type => ErrorKind::Type,
                };
                Err(Fault::new(kind, vars[*text].as_str()))
            }
            InstrKind::Panic(text) => Err(match vars[*text].as_str() {
                // See `compile_error`.
                text if text.starts_with(MARK) => Fault::last(text),
                text => Fault::new(ErrorKind::Panic, text),
            }),
            InstrKind::Exit(code) => match vars[*code].inner() {
                Value::Int(code) => {
                    // The system keeps only the lower 8 bits.
                    let exit = Exit::Quit {
                        code: *code as u8,
                        span: instr.span,
                    };
                    leave(program, frames, exit)?;
                    continue;
                }
                other => {
                    let ty = other.type_name();
                    Err(Fault::new(
                        ErrorKind::Type,
                        format!("expected `Int` as the code in `exit`, found `{ty}`"),
                    ))
                }
            },
            InstrKind::Place(_) => unreachable!("inside `Place` there is an ordinary read"),
            InstrKind::Text(_)
            | InstrKind::Shown(_)
            | InstrKind::Plain(_)
            | InstrKind::Hash(_)
            | InstrKind::PlainHash(_)
            | InstrKind::Recall(_)
            | InstrKind::Remember { .. }
            | InstrKind::Same(..)
            | InstrKind::NewHash(_)
            | InstrKind::NewSet(_)
            | InstrKind::SetFrom(_)
            | InstrKind::Binary { .. }
            | InstrKind::Index { .. }
            | InstrKind::SetIndex { .. }
            | InstrKind::SetName { .. }
            | InstrKind::Member { .. }
            | InstrKind::Spread(_)
            | InstrKind::Method { .. } => match written(program, frame, kind)
                .and_then(|()| call(program, frames, kind, place))
            {
                Ok(Called::Value(value))
                    if let InstrKind::SetName { object, .. } = kind
                        && let Some(guard) = Guard::of_write(program, &vars[*object], &value) =>
                {
                    push(program, frames, frame.check(guard, instr.target))?;
                    continue;
                }
                Ok(Called::Value(value)) if program.has_boundary => {
                    check_message(program, frame, kind, value)
                }
                Ok(Called::Value(value)) => Ok(value),
                Ok(Called::Frame(mut called)) => {
                    called.target = instr.target;
                    push(program, frames, *called)?;
                    continue;
                }
                Err(reason) => Err(reason),
            },
            InstrKind::Call { func, args, block } => {
                // Room for the other variables of the function at once.
                let mut vars = Vec::with_capacity(program.functions[*func].vars.len());
                vars.extend(args.iter().map(|id| frame.vars[*id].clone()));
                let args = vars;
                let stubbed = stubbed(program, output, *func, &args, instr.target);
                let called = stubbed.transpose();
                let called = called.map(|called| {
                    called.unwrap_or_else(|| Frame::new(program, *func, args, instr.target))
                });
                let block = block
                    .as_ref()
                    .map(|block| passed(program, frames, top, block));
                let block = block.transpose().and_then(|b| accept(program, *func, b));
                match called.and_then(|called| Ok((called, block?))) {
                    Ok((mut called, block)) => {
                        called.passed = block;
                        push(program, frames, called)?;
                        continue;
                    }
                    Err(reason) => Err(reason),
                }
            }
            InstrKind::CallBlock {
                level,
                args,
                written,
            } => match call_block(program, frames, *level, frame.all(args), written) {
                Ok(mut called) => {
                    called.target = instr.target;
                    push(program, frames, called)?;
                    continue;
                }
                Err(reason) => Err(reason),
            },
        };
        match value {
            Ok(value) => frames[top].write(program, instr.target, value),
            Err(reason) => {
                let exit = panic(program, frames, reason);
                leave(program, frames, exit)?;
            }
        }
    }
}

/// Checks what dynamic code puts into a collection.
fn written(program: &Program, frame: &Frame, kind: &InstrKind) -> Result<(), Fault> {
    if !frame.is_dynamic {
        return Ok(());
    }
    match kind {
        InstrKind::Binary {
            op: BinaryOp::Push,
            left,
            right,
            ..
        } => boundary::check_write(program, &frame.vars[*left], None, &frame.vars[*right]),
        InstrKind::SetIndex { target, args, .. } => match &args[..] {
            [key, value] => {
                let (key, value) = (&frame.vars[*key], &frame.vars[*value]);
                boundary::check_write(program, &frame.vars[*target], Some(key), value)
            }
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

/// An exit that interrupts calls or goes through `finally`.
pub enum Exit {
    /// A jump to a block of the same call.
    Jump(BlockId),
    /// The end of the `finally` body: the exit that was waiting goes on.
    Resume,
    /// `break` and `return` from a language block, `return` through `finally`: `value` becomes
    /// the result of the call with the number `last`, which is interrupted last.
    Result { last: usize, value: Value },
    /// An error of the program.
    Raise(Value, Fall),
    /// An error in the code: nobody has to name it.
    Panic(Broken, Fall),
    /// `exit` with this code.
    Quit { code: u8, span: Span },
}

impl Exit {
    pub fn panic(broken: Broken) -> Self {
        Self::Panic(broken, Fall::default())
    }

    fn raise(error: Value) -> Self {
        Self::Raise(error, Fall::default())
    }

    /// `raise` of the program. An error about an actor can be raised again where `raises` says nothing
    /// about it: then it goes up like the first time.
    fn raised(program: &Program, frames: &Stack, error: Value) -> Self {
        let class = error.as_object().class;
        let is_unnamed = || {
            let miss = program.miss_of(class);
            miss.is_some_and(|miss| !frames.takes_here(program, class, miss, frames.len()))
        };
        if program.is_code_error(class) || is_unnamed() {
            Self::panic(Broken::raised(program, error))
        } else {
            Self::raise(error)
        }
    }

    /// See `Broken::is_final`.
    fn is_final(&self) -> bool {
        matches!(self, Self::Panic(broken, _) if broken.is_final())
    }

    pub fn take_fall(&mut self) -> Fall {
        match self {
            Self::Raise(_, fall) | Self::Panic(_, fall) => std::mem::take(fall),
            _ => Fall::default(),
        }
    }

    pub fn add_fall(&mut self, other: Fall) {
        if let Self::Raise(_, fall) | Self::Panic(_, fall) = self {
            fall.add(other);
        }
    }
}

/// The calls that are running now, the first one is at the bottom.
pub struct Stack<'a> {
    frames: Vec<Frame>,
    pub clock: Clock<'a>,
    /// Falls that are not in the log yet.
    pub records: Vec<Record>,
    /// The actors that have fallen together with the first call.
    fallen: Vec<Rc<Object>>,
    pub mail: Mail,
    reports: Reports,
    /// The error that has stopped the program, if `on_error` does not know it.
    broken: Option<Broken>,
    /// The end of this block has already asked for a new version.
    has_asked: bool,
    /// The code has ended, and the timers whose time had come are already in the queues.
    has_ended: bool,
    /// The same before the `gets` that is running now.
    has_looked: bool,
    pub team: Team,
    pub timers: Timers,
    /// The calls that wait not longer than to this moment, from the lowest one. Some of them can
    /// already be over.
    limits: Vec<(usize, Duration)>,
    /// How many times we could have looked at the clock.
    passes: u32,
    pub living: Living,
    /// Set if a signal has come.
    pub asked: Asked,
    /// The program has ended, and its actors stop.
    pub is_stopping: bool,
    /// The program has stopped, only `on_error` and its messages are left.
    is_ending: bool,
    /// When the time to stop is over.
    pub stop_until: Option<Duration>,
    /// The number of the last call of `update` that has started its block. It can already be over,
    /// so an exit from the block has nothing to clean up. See `is_updating`.
    updating: Option<usize>,
    /// Empty lists that were the variables of calls: the next calls take them and not new memory.
    spare: Vec<Vec<Value>>,
}

impl Deref for Stack<'_> {
    type Target = Vec<Frame>;

    fn deref(&self) -> &Vec<Frame> {
        &self.frames
    }
}

impl DerefMut for Stack<'_> {
    fn deref_mut(&mut self) -> &mut Vec<Frame> {
        &mut self.frames
    }
}

/// How many empty lists of variables we keep. A longer one than this stays only if it is needed.
const SPARE: usize = 64;
const SPARE_VARS: usize = 256;

impl<'a> Stack<'a> {
    /// Leaves the memory of the variables for the next calls.
    fn keep(&mut self, mut vars: Vec<Value>) {
        vars.clear();
        if self.spare.len() < SPARE && vars.capacity() <= SPARE_VARS {
            self.spare.push(vars);
        }
    }

    /// An empty list for the variables of a call.
    pub fn spare_vars(&mut self) -> Vec<Value> {
        self.spare.pop().unwrap_or_default()
    }

    /// Whether one more call fits. If it does not, this is a `RecursionError`.
    pub fn has_room(&self) -> bool {
        self.frames.len() <= MAX_CALLS
    }

    fn new(first: Frame, output: &mut Output<'a>) -> Self {
        Self {
            // Our own stack instead of the Rust stack: deep recursion does not crash the process.
            frames: vec![first],
            clock: output.clock,
            records: Vec::new(),
            fallen: Vec::new(),
            mail: std::mem::take(&mut output.mail),
            reports: std::mem::take(&mut output.reports),
            broken: None,
            has_asked: false,
            has_ended: false,
            has_looked: false,
            team: output.team.clone(),
            timers: output.timers.clone(),
            limits: Vec::new(),
            passes: 0,
            living: output.living.clone(),
            asked: Asked::default(),
            is_stopping: false,
            is_ending: false,
            spare: Vec::new(),
            stop_until: None,
            updating: None,
        }
    }

    /// Whether the block of `update` of a shared table is running now.
    #[inline(always)]
    fn is_updating(&self) -> bool {
        self.updating
            .is_some_and(|place| self.is_updating_at(place))
    }

    #[inline(never)]
    fn is_updating_at(&self, place: usize) -> bool {
        let frame = self.get(place);
        matches!(frame.and_then(Frame::as_steps), Some(Steps::Keys(keys)) if keys.is_updating())
    }

    /// Records about the answers with an error that nobody will ask for.
    fn note_lost(&mut self, program: &Program, all: bool) {
        self.records.extend(self.mail.records(program, all));
    }

    /// Whether `await` of this very answer is on the top.
    fn awaits(&self, future: &Rc<Future>) -> bool {
        let steps = self.last().and_then(Frame::as_steps);
        matches!(steps, Some(Steps::Wait(wait)) if Rc::ptr_eq(&wait.future, future))
    }

    /// The exit is over. Before the next command the log gets the falls, and the actors start again.
    fn start_caught(&mut self, caught: Vec<Rc<Object>>) {
        if !caught.is_empty() || !self.records.is_empty() || self.reports.are_waiting() {
            let restart = Restart::new(caught, None);
            self.push(Frame::steps(Steps::Restart(restart)));
        }
    }

    /// The actor whose code is running now.
    pub fn server(&self) -> Option<Rc<Object>> {
        // `on_error` does not belong to the actor that waits for its end.
        let own = self.iter().rev().take_while(|frame| !frame.is_reporting());
        let mut servings = own.filter_map(Frame::serving);
        servings.next().map(|serving| serving.actor().clone())
    }

    /// The number of the call that serves this actor.
    pub fn server_of(&self, actor: &Rc<Object>) -> Option<usize> {
        self.iter().rposition(|frame| {
            let serving = frame.serving();
            serving.is_some_and(|serving| Rc::ptr_eq(serving.actor(), actor))
        })
    }

    /// Whether the code that has called this actor gets an error if there is no answer: it has a
    /// `rescue` for that or `raises`.
    pub fn takes(&self, program: &Program, actor: &Rc<Object>, miss: Miss) -> bool {
        let Some(class) = program.miss_class(miss) else {
            return false;
        };
        // `"#{calc}"`, `a == b` and others call the method from a service call.
        let through = self.iter().rev().take_while(|frame| {
            matches!(
                frame.as_steps(),
                Some(
                    Steps::Text { .. }
                        | Steps::Equal(_)
                        | Steps::Hash(_)
                        | Steps::Order { .. }
                        | Steps::Bang { .. }
                )
            )
        });
        let through = through.count();
        let place = self.len() - through;
        if through > 0 {
            let caller = place.checked_sub(1).map(|caller| &self[caller]);
            if !caller.is_some_and(|caller| caller.is_about(program, actor)) {
                return false;
            }
        }
        self.takes_here(program, class, miss, place)
    }

    /// The same for the code of the call before `place`.
    fn takes_here(&self, program: &Program, class: ClassId, miss: Miss, mut place: usize) -> bool {
        // Where the block that we are in is written.
        let mut home = None;
        while place > 0 {
            place -= 1;
            let frame = &self[place];
            if frame.reply().is_some() {
                return false;
            }
            match frame.as_steps() {
                Some(
                    Steps::Serve(_)
                    | Steps::Start(_)
                    | Steps::Restart(_)
                    | Steps::Report(_)
                    | Steps::Debug(_)
                    | Steps::Assert(_)
                    | Steps::Bang { .. },
                ) => return false,
                Some(_) => continue,
                None => {}
            }
            let function = &program.functions[frame.func];
            let mut next = function.blocks[frame.block].region;
            while let Some(id) = next {
                let region = &function.regions[id];
                let caught = region.catches.as_deref();
                match region.kind {
                    RegionKind::Bang => return false,
                    RegionKind::Rescue { .. } if program.catches(caught, class) => return true,
                    _ => next = region.outer,
                }
            }
            // An error from a block goes through the function that has called it.
            home = frame.home.or(home.filter(|home| *home < place));
            if home.is_none() {
                return function.passes.has(miss);
            }
        }
        false
    }
}

/// Whether this `rescue` lets this error go: it does not catch errors about actors, and this is one.
fn lets_go(program: &Program, region: &Region, error: &Value) -> bool {
    let Value::Error(error) = error else {
        return false;
    };
    let miss = program.miss_of(error.object.class);
    miss.is_some() && !program.catches(region.catches.as_deref(), error.object.class)
}

/// Program code interrupted showing the values: the check has failed anyway.
fn broken_assert(program: &Program, failed: &Failed, exit: &Exit) -> Exit {
    let reason = match exit {
        Exit::Panic(broken, _) => broken.title(program),
        Exit::Quit { code, .. } => format!("`exit {code}` was called"),
        Exit::Raise(Value::Error(error), _) => error.title(program),
        Exit::Raise(..) | Exit::Result { .. } | Exit::Jump(_) | Exit::Resume => {
            unreachable!("only `panic`, `exit` and an error leave their own call")
        }
    };
    Exit::panic(Broken::last(failed.broken(&reason)))
}

/// Removes calls one by one until the exit reaches its place or a region catches it.
/// After that the program goes on from the top call. `Err` is the end of the program.
fn leave(program: &Program, frames: &mut Stack, mut exit: Exit) -> Result<(), Stop> {
    // The function from a dynamic file that has given the error to ordinary code.
    let mut foreign = None;
    let mut caught = Vec::new();
    while let Some(frame) = frames.last_mut() {
        if let Exit::Raise(Value::Error(error), fall) = &mut exit
            && let Some(func) = foreign
            && frame.is_own_code()
        {
            foreign = None;
            if !frame.may_raise(program, error) {
                let fall = std::mem::take(fall);
                exit = unexpected(program, frames, func, error);
                exit.add_fall(fall);
                continue;
            }
        }
        if let Some(future) = frame.reply().cloned() {
            frames.pop();
            match reply_with(frames, future, exit, &mut caught) {
                Some(further) => {
                    exit = further;
                    continue;
                }
                None => {
                    frames.start_caught(caught);
                    return Ok(());
                }
            }
        }
        let Some(further) = frame.catch(program, exit, &mut caught) else {
            frames.start_caught(caught);
            return Ok(());
        };
        exit = match (further, frame.pending()) {
            (Exit::Raise(error, fall), Some(pending)) => {
                Exit::Panic(pending.escaped(program, error), fall)
            }
            (further, _) => further,
        };
        // The call's iterations, key lookup and `lazy` computation end together with it.
        let frame = frames.pop().expect("it is the one that was interrupted");
        if frame.is_reporting() {
            frames.stop_report_clock();
        }
        if let Some(steps) = &frame.steps
            && let Some(reason) = by_name::stopped(program, steps, &exit, frames.len())
        {
            let fall = exit.take_fall();
            exit = panic(program, frames, reason);
            exit.add_fall(fall);
        }
        if let Some(serving) = frame.serving().filter(|serving| !serving.is_timer) {
            frames.touch(program, serving.actor());
        }
        if let Some(serving) = frame.serving().filter(|serving| serving.has_fallen)
            && let Exit::Panic(error, mut fall) = exit
        {
            let idle;
            if let Some(future) = frames.last().and_then(|sender| sender.reply().cloned()) {
                fall.reach(frames.len());
                frames.pop();
                let is_awaited = frames.awaits(&future);
                if is_awaited {
                    future.mark_seen();
                    frames.pop();
                }
                let is_quiet = future.is_quiet.get();
                (exit, idle) = falls::fell(program, frames, serving, error.clone(), fall, is_quiet);
                let broken = falls::down(&error, falls::why_down(program, &future.actor));
                future.set(Answer::Miss(Miss::Down, broken));
                let mut fall = exit.take_fall();
                if !is_awaited && !fall.is_held() {
                    // Nobody waits for it, so it is like a fall that somebody has caught.
                    caught.extend(std::mem::take(&mut fall).into_actors());
                    caught.extend(idle);
                    frames.start_caught(caught);
                    return Ok(());
                }
                exit.add_fall(fall);
            } else {
                let is_quiet = frames.is_quiet();
                (exit, idle) = falls::fell(program, frames, serving, error, fall, is_quiet);
            }
            if !idle.is_empty() {
                caught.extend(idle);
                let restart = Restart::new(caught, Some(exit));
                frames.push(Frame::steps(Steps::Restart(restart)));
                return Ok(());
            }
            continue;
        }
        if let Exit::Raise(Value::Error(error), fall) = &mut exit
            && program.has_boundary
            && let Some(caller) = frames.last()
            && frame.is_foreign_to(caller)
        {
            match frame.wants() {
                // Errors of a language block are not in the signature, they must go through.
                _ if frame.home.is_some() => {}
                Some(ty) => {
                    let ty = program
                        .types
                        .lambda(ty)
                        .expect("this is a type of a lambda");
                    if !boundary::is_among(program, &ty.raises, error) {
                        let fall = std::mem::take(fall);
                        exit = unexpected(program, frames, frame.func, error);
                        exit.add_fall(fall);
                    }
                }
                None => foreign = Some(frame.func),
            }
        }
        if let Exit::Result { last, value } = &exit
            && *last == frames.len()
        {
            let caller = frames.last_mut();
            let caller = caller.expect("the block is written inside a call that somebody called");
            let value = if frame.discard {
                Value::Nil
            } else {
                value.clone()
            };
            let value = if program.has_boundary && frame.is_foreign_to(caller) {
                accept_result(program, &frame, caller, value)
            } else {
                Ok(value)
            };
            match value {
                Ok(value) => {
                    caller.write(program, frame.target, value);
                    frames.start_caught(caught);
                    return Ok(());
                }
                Err(reason) => exit = panic(program, frames, reason),
            }
        }
    }
    caught.extend(exit.take_fall().into_actors());
    frames.fallen = caught;
    let broken = match &exit {
        Exit::Panic(broken, _) => Some(broken.clone()),
        Exit::Raise(error, _) => Some(Broken::raised(program, error.clone())),
        _ => None,
    };
    frames.broken = broken.filter(|broken| !broken.is_told && !broken.is_final());
    Err(match exit {
        Exit::Panic(broken, _) => Stop::Panic(broken.error(program)),
        Exit::Quit { code, span } => Stop::Exit { code, span },
        Exit::Raise(Value::Error(error), _) => Stop::Raised(Error {
            span: error.place.expect("`raise` has recorded the place"),
            message: error.title(program),
        }),
        Exit::Raise(..) => unreachable!("only an error is raised: `Raised` has already checked"),
        Exit::Result { .. } => unreachable!("the call being interrupted is on the stack"),
        Exit::Jump(_) | Exit::Resume => unreachable!("they do not leave their own call"),
    })
}

/// The end of a call in a program that has dynamic files: the result can go from one to an ordinary
/// file.
#[inline(never)]
fn give_back(program: &Program, frames: &mut Stack, value: Value) -> Result<(), Stop> {
    let mut called = frames.pop().expect("it is running now");
    let caller = frames.last_mut().expect("somebody has called it");
    let result = if let Some(pending) = called.take_pending() {
        let reason = called.is_dynamic.then(|| pending.misfit(program, &value));
        match reason.flatten() {
            Some(reason) => Err(reason),
            None => {
                pending.store(value);
                // The value is already there: repeat the same read.
                caller.next -= 1;
                Ok(())
            }
        }
    } else if called.is_foreign_to(caller) {
        accept_result(program, &called, caller, value)
            .map(|value| caller.write(program, called.target, value))
    } else {
        // Only collections inside a new collection are left here, `write` does the rest.
        if caller.is_own_code() && !caller.is_dynamic && called.steps.is_none() {
            let want = called.wanted_by(program, caller);
            let claimed = ready::claim(program, called.func, want, &value, false);
            claimed.expect("nothing is checked here");
        }
        caller.write(program, called.target, value);
        Ok(())
    };
    result.or_else(|reason| {
        let exit = panic(program, frames, reason);
        leave(program, frames, exit)
    })
}

/// The end of a message to an actor. What the sender gets goes through the same checks as the result
/// of an ordinary call.
#[inline(never)]
fn answer_message(
    program: &Program,
    frames: &mut Stack,
    answer: Result<Value, Fault>,
) -> Result<(), Stop> {
    let sender = frames.len().checked_sub(2).map(|sender| &frames[sender]);
    if let Some(future) = sender.and_then(|sender| sender.reply().cloned()) {
        return reply(program, frames, &future, answer);
    }
    match answer {
        Ok(value) if tags::are_needed(program) => give_back(program, frames, value),
        Ok(value) => {
            let served = frames.pop().expect("it is running now");
            let sender = frames.last_mut().expect("somebody has sent the message");
            sender.write(program, served.target, value);
            Ok(())
        }
        Err(reason) => {
            let exit = panic(program, frames, reason);
            leave(program, frames, exit)
        }
    }
}

/// The end of a message that was sent with `async`: the answer goes to its `Future`.
fn reply(
    program: &Program,
    frames: &mut Stack,
    future: &Future,
    answer: Result<Value, Fault>,
) -> Result<(), Stop> {
    let served = frames.pop().expect("it is running now");
    let sender = frames.last().expect("the sender is under its message");
    let answer = match answer {
        Ok(value) if program.has_boundary && served.is_foreign_to(sender) => {
            accept_result(program, &served, sender, value)
        }
        answer => answer,
    };
    match answer {
        Ok(value) => {
            frames.pop();
            future.set(Answer::Value(value));
            frames.end_hook(future);
            Ok(())
        }
        Err(reason) => {
            let exit = panic(program, frames, reason);
            leave(program, frames, exit)
        }
    }
}

/// The message has ended with this exit, but its actor has not fallen. Gives the exit for the code
/// below, `None` if nobody waits for this answer now.
fn reply_with(
    frames: &mut Stack,
    future: Rc<Future>,
    mut exit: Exit,
    caught: &mut Vec<Rc<Object>>,
) -> Option<Exit> {
    let Some(answer) = futures::answer_of(&exit) else {
        return Some(exit);
    };
    future.set(answer);
    if frames.awaits(&future) {
        future.mark_seen();
        frames.pop();
        return Some(exit);
    }
    let fall = exit.take_fall();
    if fall.is_held() || exit.is_final() {
        exit.add_fall(fall);
        return Some(exit);
    }
    caught.extend(fall.into_actors());
    frames.mail.note_failed(future);
    None
}

/// The top call sends a message or waits for an actor. Gives the value of the whole code if it has
/// ended.
#[inline(never)]
fn take_turn(program: &Program, frames: &mut Stack) -> Result<Option<Value>, Stop> {
    let waits = match frames.last().and_then(Frame::as_steps) {
        Some(Steps::Wait(wait)) => !wait.future.is_ready(),
        Some(Steps::Post(post)) => {
            let is_full = futures::queue(&post.actor).is_full();
            // They go before this message.
            frames.note_due(program);
            is_full
        }
        Some(Steps::Publish(publish)) => {
            let next = publish.next();
            next.is_some_and(|actor| futures::queue(actor).is_full())
        }
        Some(Steps::Turn(turn)) => turn.waits(),
        _ => false,
    };
    if waits {
        frames.start_waiting();
        if let Some(call) = frames.expired() {
            return time_out(program, frames, call).map(|()| None);
        }
    }
    let frame = frames.last_mut().expect("it is running now");
    let target = frame.target;
    match frame.steps.as_deref_mut() {
        Some(Steps::Post(post)) => {
            let actor = post.actor.clone();
            if has_room(program, frames, &actor)? {
                send_later(program, frames)?;
            }
        }
        Some(Steps::Publish(publish)) => {
            let actor = publish.next().cloned();
            let is_ready = match actor {
                Some(actor) => has_room(program, frames, &actor)?,
                None => true,
            };
            if is_ready {
                due::publish_next(program, frames);
            }
        }
        Some(Steps::Wait(wait)) => {
            let future = wait.future.clone();
            if let Some(answer) = future.see() {
                frames.pop();
                receive(program, frames, (&future, target), answer)?;
                return Ok(None);
            }
            let actor = &future.actor;
            if actor.is_stopped() || actor.is_free() {
                return take_message(program, frames, actor);
            }
            let exit = if actor.state() == Some(State::Down) {
                frames.pop();
                falls::closed(program, frames, actor, place(program, frames))
            } else {
                let busy = actors::busy(program, actor);
                panic(program, frames, Fault::new(ErrorKind::Deadlock, busy))
            };
            leave(program, frames, exit)?;
        }
        Some(Steps::Turn(turn)) if turn.waits() => {
            let actor = turn.actor.clone();
            return take_message(program, frames, &actor);
        }
        Some(Steps::Turn(turn)) => {
            let called = turn.called.take().expect("it is called once");
            let limit = turn.limit;
            frames.pop();
            push_now(program, frames, *called, limit)?;
        }
        Some(Steps::Limited(limited)) => {
            let mut called = limited.called.take().expect("it is called once");
            let limit = limited.limit;
            called.target = target;
            frames.pop();
            push_limited(program, frames, *called, limit)?;
        }
        Some(Steps::Finish(value)) => {
            let value = value.take();
            if let Some(actor) = frames.mail.next() {
                let frame = frames.last_mut().expect("it is still there");
                if let Some(Steps::Finish(place)) = frame.steps.as_deref_mut() {
                    *place = value;
                }
                return take_message(program, frames, &actor);
            }
            frames.pop();
            if value.is_some() {
                frames.note_lost(program, true);
                // The records are printed before the next turn.
                if !frames.records.is_empty() {
                    frames.push(Frame::steps(Steps::Finish(value)));
                    return Ok(None);
                }
            }
            return Ok(value);
        }
        _ => unreachable!("only these calls look at the queues"),
    }
    Ok(None)
}

/// Whether one more message can be put into the queue of this actor. If not, it takes the first one,
/// or this is an error.
fn has_room(program: &Program, frames: &mut Stack, actor: &Rc<Object>) -> Result<bool, Stop> {
    if !futures::queue(actor).is_full() || actor.is_stopped() {
        return Ok(true);
    }
    match actor.state() {
        Some(State::Idle | State::Parked) => {
            take_message(program, frames, actor)?;
            Ok(false)
        }
        Some(State::Running | State::Waiting) => {
            let reason = format!(
                "the queue of {} is full, there are {} messages in it, and it waits for this very \
                 call",
                program.classes[actor.class].title(),
                futures::LIMIT
            );
            let exit = panic(program, frames, Fault::new(ErrorKind::Deadlock, reason));
            leave(program, frames, exit).map(|()| false)
        }
        // It will start again and take them.
        Some(State::Down) | None => Ok(true),
    }
}

/// The actor starts to process the first message of its queue.
fn take_message(
    program: &Program,
    frames: &mut Stack,
    actor: &Rc<Object>,
) -> Result<Option<Value>, Stop> {
    if go_on_with(program, frames, actor)? {
        return Ok(None);
    }
    let Some(Message { called, sender }) = futures::queue(actor).take() else {
        return Ok(None);
    };
    let future = sender.reply();
    if future.is_some_and(|future| future.is_outdated()) {
        future.expect("it is there").set(Answer::Value(Value::Nil));
        return Ok(None);
    }
    if actor.is_stopped() {
        let future = sender
            .reply()
            .cloned()
            .expect("it has the place for the answer");
        future.set(futures::stopped(program, &future));
        frames.mail.note_failed(future);
        return Ok(None);
    }
    frames.push(sender);
    if called.steps.is_none() && program.functions[called.func].lambda.is_some() {
        return due::push_code(program, frames, actor, called).map(|()| None);
    }
    push_now(program, frames, called, Limit::default())?;
    Ok(None)
}

/// The top call is `Steps::Post`: puts its message into the queue, and the sender gets a `Future`.
fn send_later(program: &Program, frames: &mut Stack) -> Result<(), Stop> {
    let mut frame = frames.pop().expect("it is running now");
    let Some(Steps::Post(post)) = frame.steps.as_deref_mut() else {
        unreachable!("this is the call that sends a message");
    };
    let mut called = post.called.take().expect("it is sent once");
    called.target = frame.target;
    if let Err(reason) = called.copy_args() {
        let exit = panic(program, frames, reason);
        return leave(program, frames, exit);
    }
    let future = Future::new(post, place(program, frames));
    future.is_quiet.set(frames.is_quiet());
    let caller = frames.last_mut().expect("somebody sends the message");
    let message = Message {
        called: *called,
        sender: caller.sender(future.clone()),
    };
    caller.write(program, frame.target, Value::Future(future.clone()));
    // Otherwise an actor that always sends itself the next message would never stop.
    if frames.asked.is_noted()
        && frames
            .server()
            .is_some_and(|server| Rc::ptr_eq(&server, &post.actor))
    {
        future.set(futures::missed(&future, "the program is stopping".into()));
        future.is_quiet.set(true);
        frames.mail.note_failed(future);
        return Ok(());
    }
    futures::queue(&post.actor).add(message);
    frames.mail.add(&future);
    Ok(())
}

/// The code on the top gets the answer from `await`.
fn receive(
    program: &Program,
    frames: &mut Stack,
    (future, target): (&Future, VarId),
    answer: Answer,
) -> Result<(), Stop> {
    let exit = match answer {
        Answer::Value(value) => {
            let caller = frames.last_mut().expect("somebody waits for it");
            let value = actors::copy(&value).expect("the actor has already copied it once");
            // The type of a `Future` from a dynamic file is not known.
            let reason = if program.has_boundary && caller.is_own_code() && !caller.is_dynamic {
                let ty = program.functions[caller.func].vars[target].ty;
                let ty = tags::resolve(program, ty, caller.env.as_deref());
                boundary::misfit(program, ty, &value)
            } else {
                None
            };
            match reason {
                None => {
                    caller.write(program, target, value);
                    return Ok(());
                }
                Some(reason) => {
                    let reason = format!("the result of `{}`: {reason}", future.name);
                    panic(program, frames, Fault::new(ErrorKind::Type, reason))
                }
            }
        }
        Answer::Raise(error) => {
            let error = actors::copy(&error).expect("the actor has already copied it once");
            Exit::raise(error)
        }
        Answer::Panic(broken) => Exit::panic(broken.copied()),
        Answer::Miss(kind, broken) => miss(program, frames, &future.actor, kind, broken),
    };
    leave(program, frames, exit)
}

/// What ordinary code gets from a call of dynamic code.
fn accept_result(
    program: &Program,
    called: &Frame,
    caller: &Frame,
    value: Value,
) -> Result<Value, Fault> {
    let title = |fault: Fault| {
        let what = boundary::title(program, called.func);
        fault.told(|text| format!("the result of {what}: {text}"))
    };
    let want = called.wanted_by(program, caller);
    if called.steps.is_none()
        && ready::claim(program, called.func, want, &value, true).map_err(title)?
    {
        return Ok(value);
    }
    match want {
        Ty::Nil => Ok(Value::Nil),
        want => match boundary::misfit(program, want, &value) {
            None => Ok(value),
            Some(reason) => Err(title(Fault::new(ErrorKind::Type, reason))),
        },
    }
}

/// An error from dynamic code that ordinary code does not know about.
#[cold]
fn unexpected(program: &Program, frames: &[Frame], func: FuncId, error: &Raised) -> Exit {
    let (what, error) = (boundary::title(program, func), error.title(program));
    let reason = format!("{what} raised error `{error}`, but by its type it cannot");
    panic(program, frames, Fault::new(ErrorKind::Type, reason))
}

/// Any error has `message : String`, but a dynamic file can put anything there.
fn check_message(program: &Program, frame: &Frame, kind: &InstrKind, value: Value) -> ops::Outcome {
    if let InstrKind::Method { receiver, name, .. }
    | InstrKind::Member {
        object: receiver,
        name,
        ..
    } = kind
        && !frame.is_dynamic
        && &**name == "message"
        && let Value::Error(error) = frame.vars[*receiver].inner()
        && let Some(reason) = boundary::misfit(program, Ty::Text, &value)
    {
        let class = program.classes[error.object.class].title();
        let text = format!("field `message` of {class}: {reason}");
        return Err(Fault::new(ErrorKind::Type, text));
    }
    Ok(value)
}

/// The call that will give the constant a value, or an error.
#[cold]
fn start_constant(
    program: &Program,
    frames: &[Frame],
    sources: &Sources,
    id: ConstId,
    span: Span,
) -> Result<Frame, Fault> {
    let computing = frames.iter().filter_map(|frame| match frame.pending() {
        Some(pending) => match *pending {
            Pending::Constant(id) => Some(id),
            Pending::Field(_) => None,
        },
        None => None,
    });
    lazy::start_constant(program, sources, id, span, computing)
}

/// Whether this is a variable from the program and not an intermediate value.
fn is_variable(program: &Program, func: FuncId, var: VarId) -> bool {
    program.functions[func].vars[var].name.is_some()
}

/// The read itself and whether it needs a place and not a value.
fn as_read(kind: &InstrKind) -> (&InstrKind, bool) {
    match kind {
        InstrKind::Place(read) => (read, true),
        _ => (kind, false),
    }
}

/// What was read: a copy for a new place or the place itself.
pub fn read(value: Value, place: bool, lock: Option<Lock>) -> ops::Outcome {
    if place {
        Ok(value.at(lock))
    } else {
        value.copy()
    }
}

/// The instructions that may need program code.
fn call(
    program: &Program,
    frames: &[Frame],
    kind: &InstrKind,
    place: bool,
) -> Result<Called, Fault> {
    let top = frames.len() - 1;
    let frame = &frames[top];
    let class = program.functions[frame.func].class;
    match kind {
        InstrKind::Text(value) => text(program, &frame.vars[*value]),
        InstrKind::Shown(value) => shown(program, &frame.vars[*value]),
        InstrKind::Plain(value) => plain(program, &frame.vars[*value]),
        InstrKind::Hash(value) => hash::hash(program, &frame.vars[*value]),
        InstrKind::PlainHash(value) => hash::plain(program, &frame.vars[*value]),
        InstrKind::Same(left, right) => {
            equal::plain(program, &frame.vars[*left], &frame.vars[*right])
        }
        InstrKind::Recall(recall) => memo::recall(program, &frame.vars, recall),
        InstrKind::Remember {
            object,
            slot,
            args,
            value,
        } => {
            let object = frame.vars[*object].as_object();
            let value = frame.vars[*value].clone();
            memo::remember(program, object, *slot, frame.all(args), value)
        }
        InstrKind::NewHash(pairs) => {
            let pairs = pairs.iter().map(|(key, value)| {
                let (key, value) = (&frame.vars[*key], &frame.vars[*value]);
                (key.clone(), value.clone())
            });
            keys::build(program, Kind::Hash, pairs.collect())
        }
        InstrKind::NewSet(items) => new_set(program, frame.all(items)),
        InstrKind::SetFrom(array) => match &frame.vars[*array] {
            Value::Array(array) => new_set(program, array.items.take()),
            _ => unreachable!("the elements for `Set` are already collected into an array"),
        },
        InstrKind::Binary {
            op,
            left,
            right,
            literal,
        } => {
            let left = &frame.vars[*left];
            let name = if op.is_order() { "<=>" } else { op.text() };
            let lent = lent::lend_one(program, frame, (left, name), *right);
            let right = lent.as_ref().unwrap_or(&frame.vars[*right]);
            binary(program, *op, left, right, *literal)
        }
        InstrKind::Index {
            target,
            args,
            written,
        } => {
            let target = &frame.vars[*target];
            let mut values = frame.all(args);
            if frame.is_dynamic {
                lent::lend(program, frame, (target, "[]"), args, written, &mut values);
            }
            index(program, target, values, written, place)
        }
        InstrKind::SetIndex {
            target,
            args,
            written,
        } => {
            let target = &frame.vars[*target];
            let mut values = frame.all(args);
            if frame.is_dynamic {
                lent::lend(program, frame, (target, "[]="), args, written, &mut values);
            }
            set_index(program, target, values, written)
        }
        InstrKind::Member { object, name, path } => {
            let from = (&program.functions[frame.func], frame.is_dynamic);
            member(program, &frame.vars[*object], name, path, from)
        }
        InstrKind::SetName {
            object,
            name,
            value,
            literal,
        } => {
            let object = &frame.vars[*object];
            let is_struct = matches!(frame.vars[*value], Value::Struct(_));
            let lent = if frame.is_dynamic && is_struct {
                lent::lend_one(program, frame, (object, &format!("{name}=")), *value)
            } else {
                None
            };
            let value = lent.as_ref().unwrap_or(&frame.vars[*value]);
            let package = &program.functions[frame.func].package;
            let from = (class, package, frame.is_dynamic);
            set_name(program, object, name, value, *literal, from)
        }
        InstrKind::Method {
            receiver,
            name,
            bang,
            args,
            written,
            block,
        } => {
            let block = block
                .as_ref()
                .map(|block| passed(program, frames, top, block));
            let receiver = &frame.vars[*receiver];
            let mut values = frame.all(args);
            if frame.is_dynamic {
                lent::lend(program, frame, (receiver, name), args, written, &mut values);
            }
            let method = MethodCall {
                receiver,
                name,
                bang: *bang,
                is_dynamic: frame.is_dynamic,
                args: values,
                written,
                block: block.transpose()?,
                class,
                file: program.functions[frame.func].file,
                package: &program.functions[frame.func].package,
            };
            method.call(program)
        }
        InstrKind::Spread(spread) => spread_call(program, frames, spread),
        _ => unreachable!("the other instructions are run by `execute`"),
    }
}

/// The error about something that the block of `update` has come to. `does` is "calls `gets`".
#[cold]
fn not_in_update(does: &str) -> Fault {
    Fault::new(ErrorKind::Call, in_update(&format!("it {does}")))
}

/// Stops the block of `update`: it has come to something that it cannot do.
#[cold]
fn ban(program: &Program, frames: &mut Stack, reason: Fault) -> Result<(), Stop> {
    let exit = panic(program, frames, reason);
    leave(program, frames, exit)
}

#[cold]
fn no_table(program: &Program, table: ConstId) -> Fault {
    not_in_update(&uses_table(&program.constants[table].name))
}

#[cold]
fn no_actor(program: &Program, does: &str, class: ClassId) -> Fault {
    not_in_update(&format!("{does} {}", program.classes[class].title()))
}

/// Calls the block of `update` with the old value. The top frame is the service call of `update`.
#[inline(never)]
fn start_update(program: &Program, frames: &mut Stack, old: Value) -> Result<(), Stop> {
    frames.updating = Some(frames.len() - 1);
    match call_block(program, frames, 0, vec![old], &Written::default()) {
        Ok(called) => push(program, frames, called),
        Err(reason) => {
            let exit = panic(program, frames, reason);
            leave(program, frames, exit)
        }
    }
}

/// `block.call(...)`: the block passed to the function `level` language blocks above.
fn call_block(
    program: &Program,
    frames: &[Frame],
    level: usize,
    args: Vec<Value>,
    written: &Written,
) -> Result<Frame, Fault> {
    let owner = home(frames, frames.len() - 1, level);
    let passed = frames[owner].passed.as_ref();
    let passed = passed.expect("the block was passed: this is checked");
    if let Err(reason) = check_count(program, passed.func(), passed.what(), args.len()) {
        let hint = unpack_hint(program, passed, &args);
        return Err(reason.told(|text| format!("{text}{hint}")));
    }
    let mut called = match &passed.code {
        PassedCode::Block { func, home } => {
            let mut called = Frame::new(program, *func, args, 0);
            called.home = Some(*home);
            called.env.clone_from(&frames[*home].env);
            called
        }
        PassedCode::Lambda(lambda) => Frame::lambda(program, lambda, args, written, 0)?,
    };
    if frames[owner].func == Program::PARALLEL_MAP {
        isolate(program, frames, &mut called)?;
    }
    called.discard = passed.discard;
    if passed.wants.is_some() || passed.is_crossed {
        let rare = called.rare_mut();
        rare.wants = passed.wants;
        rare.is_crossed = passed.is_crossed;
    }
    Ok(called)
}

/// The call of the block of `parallel_map` gets copies of everything it can see.
#[inline(never)]
fn isolate(program: &Program, frames: &[Frame], called: &mut Frame) -> Result<(), Fault> {
    let function = &program.functions[called.func];
    let given = &mut called.vars[..function.cells + function.params];
    let seen = called.home.map_or(Vec::new(), |home| {
        let reads = dzyga_ir::parallel::reads(program, called.func).into_iter();
        let value = |from: OuterVar| {
            let around = OuterVar {
                level: from.level - 1,
                ..from
            };
            (from, outer(frames, home, around).clone())
        };
        reads.map(value).collect()
    });
    let actor = frames.iter().rev().find_map(|frame| match &frame.steps {
        Some(steps) => match &**steps {
            Steps::Serve(serving) => Some(serving.actor().clone()),
            _ => None,
        },
        None => None,
    });
    let isolated = Isolated::new(program, called.func, given, seen, actor)?;
    called.rare_mut().isolated = Some(isolated);
    Ok(())
}

/// A call that has `*items`.
fn spread_call(program: &Program, frames: &[Frame], spread: &Spread) -> Result<Called, Fault> {
    let top = frames.len() - 1;
    let frame = &frames[top];
    let (args, written) = spread::unfold(&frame.vars, spread)?;
    let block = spread.block.as_ref();
    let block = block.map(|block| passed(program, frames, top, block));
    let block = block.transpose()?;
    match &spread.call {
        SpreadCall::Function {
            func,
            name,
            object,
            params,
        } => {
            let rest = arrange(program, params, &format!("`{name}`"), args, &written)?;
            let steps = Steps::Method {
                func: *func,
                ready: object.iter().map(|id| frame.vars[*id].clone()).collect(),
                rest,
                passed: accept(program, *func, block)?,
                waits: false,
            };
            Ok(Called::Frame(Box::new(Frame::steps(steps))))
        }
        SpreadCall::Method {
            receiver,
            name,
            bang,
        } => {
            let method = MethodCall {
                receiver: &frame.vars[*receiver],
                name,
                bang: *bang,
                is_dynamic: frame.is_dynamic,
                args,
                written: &written,
                block,
                class: program.functions[frame.func].class,
                file: program.functions[frame.func].file,
                package: &program.functions[frame.func].package,
            };
            method.call(program)
        }
        SpreadCall::Block { level } => {
            let called = call_block(program, frames, *level, args, &written)?;
            Ok(Called::Frame(Box::new(called)))
        }
        SpreadCall::Array => Ok(Called::Value(Value::array(args))),
    }
}

/// A method call where everything is already computed.
pub struct MethodCall<'a> {
    pub receiver: &'a Value,
    /// Without `!`.
    pub name: &'a str,
    /// Whether there is `!` after the name.
    pub bang: bool,
    /// Whether the call is in a dynamic file.
    pub is_dynamic: bool,
    pub args: Vec<Value>,
    pub written: &'a Written,
    pub block: Option<Passed>,
    /// The class whose text contains the call.
    pub class: Option<ClassId>,
    /// The file with the call, see `Function::file`.
    pub file: usize,
    /// Whose code the call is.
    pub package: &'a dzyga_ir::Package,
}

/// An instruction either gives a result at once or needs to run program code.
pub enum Called {
    Value(Value),
    /// The caller decides where to write the result.
    Frame(Box<Frame>),
}

/// What the service call should do next.
pub enum Step {
    /// Run this call and come back.
    Call(Box<Frame>),
    /// Call the block that was passed to this service call, with this argument. In a
    /// box, or every step would be bigger.
    Block(Box<Value>),
    /// Run this call instead of itself.
    Last(Box<Frame>),
    Done(Value),
    /// Stop the program: only `assert` does this.
    Fail(Error),
}

impl MethodCall<'_> {
    /// `acc.async` takes nothing.
    pub fn check_async(&self, program: &Program) -> Result<(), Fault> {
        self.check_bang(Bang::Useless, program)?;
        if !self.args.is_empty() || self.block.is_some() {
            return Err(Fault::new(
                ErrorKind::Call,
                "`async` takes nothing: `acc.async.name(...)`",
            ));
        }
        Ok(())
    }

    /// `Hits.update(key) { |old| ... }`: the code before the run has checked that there is one key.
    fn update(self, program: &Program, table: &Rc<Table>) -> Result<Called, Fault> {
        let [key] = <[Value; 1]>::try_from(self.args).expect("this is checked");
        let block = self.block.expect("this is checked");
        let given = program.functions[block.func()].params;
        if given != 1 {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("the block for `{UPDATE}` must have parameters: 1, got: {given}"),
            ));
        }
        let steps = Steps::Keys(keys::update(program, table, key)?);
        let called = Frame::steps(steps).with_block(Some(block));
        Ok(Called::Frame(Box::new(called)))
    }

    pub fn call(self, program: &Program) -> Result<Called, Fault> {
        let name = self.name;
        match self.receiver.inner() {
            Value::Post(address) => return futures::post(program, &address.clone(), self),
            Value::Future(future) => return futures::on_future(program, &future.clone(), self),
            _ => {}
        }
        if self.is_dynamic && by_name::is_call(program, self.receiver, name) {
            return by_name::call(program, self);
        }
        if let Some(object) = self.receiver.object() {
            return call_method(program, object, self);
        }
        let receiver = self.receiver.inner();
        if let Value::Code(code) = receiver {
            return code.method(name, self.args.len()).map(Called::Value);
        }
        if self.bang {
            check_bang(receiver, name, self.args.len())?;
        }
        if let (Value::Lambda(lambda), "call") = (receiver, name) {
            if !self.written.labels.is_empty() {
                return Err(Fault::new(
                    ErrorKind::Call,
                    "`call` cannot have named arguments",
                ));
            }
            if self.block.is_some() {
                return Err(Fault::new(ErrorKind::Call, no_block(name)));
            }
            check_count(program, lambda.func, "the lambda", self.args.len())?;
            let called = Frame::lambda(program, lambda, self.args, self.written, 0)?;
            return Ok(Called::Frame(Box::new(called)));
        }
        if let (Value::Hash(table), UPDATE) = (receiver, name)
            && table.kind == Kind::Table
        {
            return self.update(program, table);
        }
        if let Some(called) = ready::from_rust(program, &self) {
            return called;
        }
        if !self.written.labels.is_empty() && is_builtin(receiver, name) && name != PARALLEL_MAP {
            return Err(Fault::new(
                ErrorKind::Call,
                format!("`{name}` cannot have named arguments"),
            ));
        }
        if let Some(func) = block_function(receiver, name) {
            if !self.args.is_empty() {
                return Err(Fault::new(ErrorKind::Call, no_args(name)));
            }
            let Some(block) = self.block else {
                return Err(Fault::new(ErrorKind::Call, needs_block(name)));
            };
            let hint = items_hint(program, &block, receiver);
            let block = accept(program, func, Some(block))
                .map_err(|fault| fault.told(|text| format!("{text}{hint}")))?;
            let called = Frame::new(program, func, vec![receiver.clone()], 0).with_block(block);
            return Ok(Called::Frame(Box::new(called)));
        }
        if name == "to_s" {
            return self.into_text(program);
        }
        if name == "hash" {
            return self.into_hash(program);
        }
        if name == "to_json" && json::has_method(receiver) {
            self.check_empty()?;
            return json::write(program, receiver).map(Called::Value);
        }
        if let (Value::Array(array), "include?", [wanted]) = (receiver, name, &self.args[..]) {
            if self.block.is_some() {
                return Err(Fault::new(ErrorKind::Call, no_block(name)));
            }
            return equal::include(program, array, wanted);
        }
        if let Value::Array(array) = receiver
            && sort::METHODS.contains(&name)
        {
            self.check_empty()?;
            return sort::start(program, array, name);
        }
        if let (Value::Array(array), "join") = (receiver, name) {
            if self.block.is_some() {
                return Err(Fault::new(ErrorKind::Call, no_block(name)));
            }
            return join(program, array, &self.args);
        }
        if let (Value::Hash(table) | Value::Set(table), [key]) = (receiver, &self.args[..])
            && let Some(action) = keys::method(table.kind, name)
        {
            if self.block.is_some() {
                return Err(Fault::new(ErrorKind::Call, no_block(name)));
            }
            return keys::start(program, table, key.clone(), action);
        }
        let is_native = ops::methods(receiver).contains(&name);
        if (!is_native || name == "first" && !self.args.is_empty())
            && let Some(ready) = ready::find(program, receiver, name, self.args.len())
        {
            return ready::call(program, &ready, self);
        }
        if !is_native {
            if let Some(method) = extensions::find(program, receiver, name, self.place()) {
                return extensions::call(program, method, self);
            }
            if let Some(reason) = extensions::closed(program, &self) {
                return Err(Fault::new(ErrorKind::NoMethod, reason));
            }
        }
        let value = ops::method(receiver, name, &self.args)?;
        if self.block.is_some() {
            return Err(Fault::new(ErrorKind::Call, no_block(name)));
        }
        Ok(Called::Value(value))
    }

    /// Where the call is written: this tells which extensions it sees.
    pub fn place(&self) -> (Option<ClassId>, usize, &dzyga_ir::Package) {
        (self.class, self.file, self.package)
    }

    /// `bang` is what `!` can do for the method or field that was found.
    /// Calls in an ordinary file are already checked, and a subclass from a dynamic file may have
    /// another signature.
    pub fn check_bang(&self, bang: Bang, program: &Program) -> Result<(), Fault> {
        if self.bang && (self.is_dynamic || !program.has_boundary) {
            bang.check(self.name).map_err(Fault::of(ErrorKind::Call))?;
        }
        Ok(())
    }

    pub fn into_text(self, program: &Program) -> Result<Called, Fault> {
        self.check_empty()?;
        text(program, self.receiver)
    }

    pub fn into_hash(self, program: &Program) -> Result<Called, Fault> {
        self.check_empty()?;
        hash::hash(program, self.receiver)
    }

    /// The method has neither arguments nor a block.
    fn check_empty(&self) -> Result<(), Fault> {
        if !self.args.is_empty() {
            return Err(Fault::new(ErrorKind::Call, no_args(self.name)));
        }
        if self.block.is_some() {
            return Err(Fault::new(ErrorKind::Call, no_block(self.name)));
        }
        Ok(())
    }
}

/// Whether `!` changes anything for a built-in method. The call itself reports a missing method.
fn check_bang(receiver: &Value, name: &str, args: usize) -> Result<(), Fault> {
    if let (Value::Lambda(_), "call") = (receiver, name) {
        return Err(Fault::new(ErrorKind::Call, Bang::after_call("f.call(...)")));
    }
    if is_builtin(receiver, name) {
        let bang = usual_bang(receiver, name, args);
        bang.check(name).map_err(Fault::of(ErrorKind::Call))
    } else {
        Ok(())
    }
}

/// What `!` does after a built-in method.
pub fn usual_bang(receiver: &Value, name: &str, args: usize) -> Bang {
    match (receiver, name) {
        (Value::Array(_), "last")
        | (Value::Str(_), "to_i" | "to_f" | "index")
        | (Value::Hash(_), "delete") => Bang::Optional,
        _ if ready::has_methods(receiver) => ready::bang(name, args),
        _ => Bang::Useless,
    }
}

/// Whether the value has a built-in method with this name.
pub fn is_builtin(receiver: &Value, name: &str) -> bool {
    matches!(name, "to_s" | "hash")
        || name == "to_json" && json::has_method(receiver)
        || block_function(receiver, name).is_some()
        || ops::methods(receiver).contains(&name)
        || ready::has_methods(receiver) && library_method(name, 0).is_some()
}

/// Whether a method of an object, called as `written`, can return `nil` even with `!`.
fn keeps_nil(program: &Program, frame: &Frame, receiver: &Value, written: &str) -> bool {
    let name = written
        .strip_suffix('!')
        .expect("only calls with `!` are here");
    let class = receiver
        .object()
        .map(|object| &program.classes[object.class]);
    let method = class.and_then(|class| class.method(name));
    let method = method.or_else(|| {
        let function = &program.functions[frame.func];
        let is_own = match class {
            Some(class) => class.field(name).is_some(),
            None => is_builtin(receiver.inner(), name),
        };
        let place = (function.class, function.file, &function.package);
        extensions::find(program, receiver, name, place).filter(|_| !is_own)
    });
    method.is_some_and(|method| {
        // An ordinary file knows nothing about what this method can give.
        let is_foreign = !frame.is_dynamic && program.functions[method.func].is_dynamic;
        method.bang.keeps_nil() && !is_foreign
    })
}

pub fn no_args(name: &str) -> String {
    format!("method `{name}` takes no arguments")
}

pub fn needs_block(name: &str) -> String {
    format!("method `{name}` needs a block")
}

pub fn no_block(name: &str) -> String {
    format!("method `{name}` does not take a block")
}

/// The block or the lambda that is passed from the call `top`.
fn passed(
    program: &Program,
    frames: &[Frame],
    top: usize,
    block: &BlockSource,
) -> Result<Passed, Fault> {
    match block {
        BlockSource::Code(func) => {
            let (func, home) = (*func, top);
            let code = PassedCode::Block { func, home };
            let discard = false;
            Ok(Passed {
                code,
                discard,
                wants: None,
                is_crossed: false,
            })
        }
        BlockSource::Value { value, discard } => match &frames[top].vars[*value] {
            Value::Lambda(lambda) => Ok(Passed {
                code: PassedCode::Lambda(lambda.clone()),
                discard: *discard,
                wants: known_type(program, &frames[top], *value),
                is_crossed: false,
            }),
            other => {
                let ty = other.type_name();
                Err(Fault::new(
                    ErrorKind::Type,
                    format!("expected a lambda after `&`, found `{ty}`"),
                ))
            }
        },
        // The place where the block is written does not change, so `break` interrupts the first
        // function.
        BlockSource::Own { level, discard } => {
            let own = frames[home(frames, top, *level)].passed.clone();
            let mut own = own.expect("the block was passed: this is checked");
            own.discard |= discard;
            Ok(own)
        }
    }
}

/// The type of the lambda in this variable, if ordinary code knows it.
fn known_type(program: &Program, frame: &Frame, value: VarId) -> Option<Ty> {
    if !program.has_boundary || frame.is_dynamic {
        return None;
    }
    let ty = program.functions[frame.func].vars[value].ty;
    program.types.lambda(ty)?;
    Some(tags::resolve(program, ty, frame.env.as_deref()))
}

/// Whether the block fits the function `func` by the number of parameters.
pub fn accept(
    program: &Program,
    func: FuncId,
    block: Option<Passed>,
) -> Result<Option<Passed>, Fault> {
    let function = &program.functions[func];
    if let (Some(block), Some(need)) = (&block, function.block_params) {
        let given = program.functions[block.func()].params;
        if need != given {
            let (what, name) = (block.what(), plain_names(&function.name));
            let need = match need {
                0 => "must have no parameters".into(),
                1 => "must have one parameter".into(),
                _ => format!("must have parameters: {need}"),
            };
            return Err(Fault::new(
                ErrorKind::Call,
                format!("{what} for `{name}` {need}, got: {given}"),
            ));
        }
    }
    Ok(block)
}

/// Checks the number of arguments in a call of a block or a lambda.
fn check_count(program: &Program, func: FuncId, what: &str, given: usize) -> Result<(), Fault> {
    let need = program.functions[func].params;
    if need == given {
        return Ok(());
    }
    Err(Fault::new(
        ErrorKind::Call,
        format!("{what} expects arguments: {need}, got: {given}"),
    ))
}

/// The advice when a block got one tuple and has as many parameters as the tuple has parts.
fn unpack_hint(program: &Program, passed: &Passed, args: &[Value]) -> String {
    let function = &program.functions[passed.func()];
    match (&passed.code, args) {
        (PassedCode::Block { .. }, [Value::Tuple(tuple)])
            if tuple.parts.len() == function.params =>
        {
            let params = function.vars[..function.params].iter();
            let names: Vec<&str> = params
                .map(|var| var.name.as_deref().unwrap_or("_"))
                .collect();
            format!(
                ". Unpack a tuple in parentheses: `|({})|`",
                names.join(", ")
            )
        }
        _ => String::new(),
    }
}

/// The advice for a block that gets the elements of this collection. The first element tells
/// whether there are tuples in it.
pub fn items_hint(program: &Program, passed: &Passed, items: &Value) -> String {
    let first = match items {
        Value::Array(array) => array.items.borrow().first().cloned(),
        Value::Set(table) => table.sample(),
        Value::Hash(_) => return ". `Hash` gives a key and a value: `|key, value|`".into(),
        _ => None,
    };
    first.map_or(String::new(), |first| {
        unpack_hint(program, passed, &[first])
    })
}

fn new_set(program: &Program, items: Vec<Value>) -> Result<Called, Fault> {
    let pairs = items.into_iter().map(|item| (item, Value::Nil));
    keys::build(program, Kind::Set, pairs.collect())
}

/// The built-in function for a collection method with a block.
pub fn block_function(receiver: &Value, name: &str) -> Option<FuncId> {
    match (receiver, name) {
        (Value::Array(_) | Value::Set(_) | Value::Range(_), "each") => Some(Program::EACH),
        (Value::Hash(_), "each") => Some(Program::EACH_PAIR),
        (Value::Array(_) | Value::Range(_), "map") => Some(Program::MAP),
        (Value::Array(_) | Value::Range(_), "select") => Some(Program::SELECT),
        _ => None,
    }
}

/// The block that was passed to the function whose code is on the top, also when it is code of its
/// own block.
pub fn passed_around(frames: &[Frame]) -> Option<Passed> {
    let mut place = frames.len() - 1;
    while let Some(home) = frames[place].home {
        place = home;
    }
    frames[place].passed.clone()
}

/// The variable around the language block of the call `top`. A block of `parallel_map` sees copies.
fn outer(frames: &[Frame], top: usize, from: OuterVar) -> &Value {
    let mut place = top;
    for level in (1..=from.level).rev() {
        if let Some(isolated) = frames[place].isolated() {
            return isolated.get(OuterVar { level, ..from });
        }
        place = home(frames, place, 1);
    }
    &frames[place].vars[from.var]
}

/// The number of the call `level` language blocks above.
fn home(frames: &[Frame], from: usize, level: usize) -> usize {
    (0..level).fold(from, |frame, _| {
        frames[frame]
            .home
            .expect("there is a function above a language block")
    })
}

/// Starts a call. A message to an actor goes after those that are already in its queue.
fn push(program: &Program, frames: &mut Stack, called: Frame) -> Result<(), Stop> {
    push_limited(program, frames, called, Limit::default())
}

/// The same, and an answer of an actor has to come in this time.
fn push_limited(
    program: &Program,
    frames: &mut Stack,
    called: Frame,
    limit: Limit,
) -> Result<(), Stop> {
    if frames.is_updating()
        && let Some(does) = called.reaches_actor(program)
    {
        let exit = panic(program, frames, not_in_update(&does));
        return leave(program, frames, exit);
    }
    if !frames.timers.is_empty() && called.is_message() {
        frames.note_due(program);
    }
    if let Some(actor) = called.is_after(program, frames) {
        frames.push(Frame::steps(Steps::Turn(Turn::new(actor, called, limit))));
        return Ok(());
    }
    push_now(program, frames, called, limit)
}

/// Starts a call. If there is no room for it, this is a `panic`.
fn push_now(
    program: &Program,
    frames: &mut Stack,
    mut called: Frame,
    limit: Limit,
) -> Result<(), Stop> {
    if frames.len() > MAX_CALLS {
        let exit = panic(program, frames, Fault::new(ErrorKind::Recursion, TOO_DEEP));
        return leave(program, frames, exit);
    }
    called.fit(program);
    let (receiver, guard) = match called.below(program) {
        Ok(below) => below,
        Err(Closed::Busy(reason)) => {
            let exit = panic(program, frames, Fault::new(ErrorKind::Deadlock, reason));
            return leave(program, frames, exit);
        }
        Err(Closed::Down(actor)) => {
            let exit = falls::closed(program, frames, &actor, place(program, frames));
            return leave(program, frames, exit);
        }
    };
    // The method of an actor or of an object with `invariant` right after the default values of its
    // parameters. So many service calls wait for it.
    let around = frames.iter().rev().take_while(|f| f.is_under_method());
    let around = if called.is_own_code() {
        around.count()
    } else {
        0
    };
    let first = frames.len() - around;
    let is_served = around > 0;
    if tags::are_needed(program) {
        // Types are known to the one who has sent the message.
        let caller = &frames[first - 1];
        if is_served {
            called.target = frames[first].target;
        }
        // A block of the library works like the method that it is written in.
        let home = called.home.filter(|_| !called.is_own_code());
        let is_dynamic = home.map_or(caller, |home| &frames[home]).is_dynamic;
        if let Err(reason) = enter(program, caller, &mut called, is_dynamic) {
            refuse(frames);
            let exit = panic(program, frames, reason);
            return leave(program, frames, exit);
        }
    }
    if called.is_own_code()
        && let Err(reason) = lent::check_shared(program, called.func, &called.vars)
    {
        refuse(frames);
        let exit = panic(program, frames, reason);
        return leave(program, frames, exit);
    }
    if is_served {
        called.target = 0;
        for waiting in &mut frames[first..] {
            waiting.func = called.func;
            waiting.is_dynamic = called.is_dynamic;
        }
    }
    if let Some(actor) = receiver
        && let Err(reason) = send(frames, actor, &mut called, limit)
    {
        let exit = panic(program, frames, reason);
        return leave(program, frames, exit);
    }
    if let Some(guard) = guard {
        let mut guard = called.check(guard, called.target);
        guard.func = called.func;
        called.target = 0;
        frames.push(guard);
    }
    if called.is_own_code() && program.functions[called.func].refuses {
        // Until `Accept`.
        refuse(frames);
    }
    frames.push(called);
    Ok(())
}

/// The arguments do not fit, so the actor stays as it was. The code of a default value sees them
/// before the method itself.
#[inline(never)]
fn refuse(frames: &mut [Frame]) {
    for frame in frames.iter_mut().rev() {
        match frame.steps.as_deref_mut() {
            Some(Steps::Serve(serving)) => {
                serving.is_refused = true;
                return;
            }
            Some(Steps::Method { .. }) => {}
            Some(Steps::Guard(guard)) if guard.is_waiting() => {}
            _ => return,
        }
    }
}

/// Puts a message under the call of a method of this actor.
#[inline(never)]
fn send(
    frames: &mut Stack,
    actor: Rc<Object>,
    called: &mut Frame,
    limit: Limit,
) -> Result<(), Fault> {
    let is_direct = frames.last().is_none_or(|sender| sender.reply().is_none());
    if is_direct {
        called.copy_args()?;
    }
    let mut serving = Serving::new(actor, frames.server(), false);
    serving.limit = is_direct.then_some(limit);
    let reply = frames.last().and_then(|sender| sender.reply());
    let hook = reply.and_then(|reply| reply.hook.as_ref());
    serving.is_hook = hook.is_some();
    serving.is_timer = hook.is_some_and(|hook| hook.timer.is_some());
    let mut serving = Frame::steps(Steps::Serve(serving));
    serving.target = std::mem::replace(&mut called.target, 0);
    serving.func = called.func;
    serving.is_dynamic = called.is_dynamic;
    frames.push(serving);
    if is_direct {
        frames.start_waiting();
    }
    Ok(())
}

/// Starts an actor with these values of its fields. `target` is for the result of `spawn`, `None`
/// if the actor starts again.
#[inline(never)]
fn start(
    program: &Program,
    frames: &mut Stack,
    (actor, values): (Rc<Object>, Vec<Option<Value>>),
    target: Option<VarId>,
) -> Result<(), Stop> {
    if frames.is_updating() {
        let exit = panic(program, frames, no_actor(program, "starts", actor.class));
        return leave(program, frames, exit);
    }
    let is_new = target.is_some();
    let serving = serve(frames, actor.clone(), is_new);
    serving.target = target.unwrap_or(0);
    let start = Start::new(program, actor, values, is_new);
    push(program, frames, Frame::steps(Steps::Start(start)))
}

/// Puts under the next call that this actor runs its own code.
fn serve<'f>(frames: &'f mut Stack, actor: Rc<Object>, is_new: bool) -> &'f mut Frame {
    let is_dynamic = frames.last().is_some_and(|caller| caller.is_dynamic);
    let serving = Serving::new(actor, frames.server(), is_new);
    let mut serving = Frame::steps(Steps::Serve(serving));
    serving.is_dynamic = is_dynamic;
    frames.push(serving);
    frames.last_mut().expect("it was just added")
}

/// The top call is `Steps::Restart`: starts its next actor, or goes on with what was before.
fn restart(program: &Program, frames: &mut Stack) -> Result<(), Stop> {
    let frame = frames.last_mut().expect("it is running now");
    let Some(Steps::Restart(restart)) = frame.steps.as_deref_mut() else {
        unreachable!("this is the call that starts actors again");
    };
    if let Some(next) = restart.next(program) {
        return start(program, frames, next, None);
    }
    let then = restart.then.take();
    frames.pop();
    match then {
        Some(exit) => leave(program, frames, exit),
        None => {
            // The fallen actors already work again, and the next command has not started yet.
            frames.report();
            Ok(())
        }
    }
}

/// Checks what comes to an ordinary function from dynamic code.
#[inline(never)]
fn enter(
    program: &Program,
    caller: &Frame,
    called: &mut Frame,
    is_dynamic: bool,
) -> Result<(), Fault> {
    let caller_env = caller.env.as_ref();
    let is_code = caller.steps.is_none();
    let call = Call {
        func: &program.functions[called.func],
        args: &called.vars,
        target: called.target,
        caller: is_code.then(|| &program.functions[caller.func]),
        caller_env,
    };
    if !called.is_own_code() {
        called.is_dynamic = is_dynamic
            || called.steps.is_none() && ready::is_dynamic(program, called.func, &called.vars);
        if called.steps.is_some() {
            called.env = call.given(program);
        }
        return Ok(());
    }
    if called.is_dynamic {
        return Ok(());
    }
    // A block and a lambda already have the types of the code around.
    if called.home.is_none() && call.func.lambda.is_none() {
        called.env = call.env(program);
    }
    let env = called.env.as_deref();
    let is_foreign = caller.is_dynamic || called.is_crossed();
    if caller.steps.is_none() && Program::is_builtin(caller.func) {
        let args = &called.vars;
        ready::claim_part(
            program,
            caller.func,
            called.func,
            args,
            env,
            caller.is_dynamic,
        )?;
    }
    if is_foreign {
        boundary::check_args(program, called.func, &called.vars, env)?;
    }
    let function = &program.functions[called.func];
    if let Some(rest) = function.rest {
        tags::mark(program, function.vars[rest].ty, &called.vars[rest], env);
    }
    if !is_foreign {
        return Ok(());
    }
    if let Some(passed) = &mut called.passed
        && caller.is_dynamic
    {
        let block = function.block;
        passed.wants = block.map(|ty| tags::resolve(program, ty, called.env.as_deref()));
        passed.is_crossed = true;
    }
    Ok(())
}

/// Ctrl+C is for the whole program, so no `rescue` around an actor catches it.
#[cold]
fn panic_on_stop(program: &Program, frames: &[Frame]) -> Exit {
    let error = Error {
        span: place(program, frames),
        message: STOPPED.into(),
    };
    Exit::Panic(Broken::last(error), Fall::of_program())
}

/// The place of a block without instructions, like the body of `loop { }`: the closest code before
/// it, or after it if there is none.
#[cold]
fn near(function: &Function, block: BlockId) -> Option<Span> {
    let (before, after) = function.blocks.split_at(block);
    let blocks = before.iter().rev().chain(after);
    let mut spans = blocks.filter_map(|block| block.instrs.last());
    spans.next().map(|instr| instr.span)
}

/// The place of the error is the instruction that is running now. Built-in functions have no place
/// in a file, so for them we take the place of the call. The same for service calls.
#[cold]
pub fn panic(program: &Program, frames: &[Frame], fault: Fault) -> Exit {
    Exit::panic(fault.at(place(program, frames)))
}

/// Where the instruction that is running now is written.
fn place(program: &Program, frames: &[Frame]) -> Span {
    let mut place = frames.len() - 1;
    let span = |place: usize| {
        let frame = &frames[place];
        let function = &program.functions[frame.func];
        match frame.next.checked_sub(1) {
            Some(last) => Some(function.blocks[frame.block].instrs[last].span),
            None => near(function, frame.block),
        }
    };
    while !frames[place].is_own_code()
        || span(place).is_none_or(is_library)
        || place > 0 && frames[place].is_rust(program)
    {
        // Nobody has called an actor that starts again, so the place is its `spawn`.
        if let Some(
            Steps::Restart(Restart {
                place: Some(span), ..
            })
            | Steps::Stopping(Stopping {
                place: Some(span), ..
            })
            | Steps::Report(Reporting {
                place: Some(span), ..
            }),
        ) = frames[place].as_steps()
        {
            return *span;
        }
        // A block of the library can be called from another `each`, and the place of its method is
        // what the program knows about.
        let home = frames[place].home.filter(|_| frames[place].steps.is_none());
        let below = home.unwrap_or(place).checked_sub(1);
        place = below.expect("the first call is code from a file");
    }
    span(place).expect("this is checked")
}
