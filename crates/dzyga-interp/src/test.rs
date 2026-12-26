//! Running a single test.

use std::collections::HashMap;
use std::io::{self, Write};
use std::rc::Rc;

use dzyga_ir::{ClassId, FuncId, Program, Test, Ty};
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::{Error, Sources};

use crate::fault::Fault;
use crate::futures::Mail;
use crate::input::Input;
use crate::output::Output;
use crate::run::{Reports, Stop, execute, no_constants, stop_actors};
use crate::rust::Running;
use crate::settings::Settings;
use crate::stopping::Living;
use crate::supervisors::Team;
use crate::tags;
use crate::timers::Timers;
use crate::value::{Lambda, Object, Value};

/// Where a test writes. Its input and `ARGS` are always empty.
pub struct TestEnv<'a> {
    /// The files of the program: `dbg` uses them to name the place and the expression.
    pub sources: &'a Sources,
    pub settings: &'a Settings,
    pub out: &'a mut dyn Write,
    /// The error stream for `dbg`.
    pub errors: &'a mut dyn Write,
    /// Gets every failure at once: `after` may never finish after it.
    pub failed: &'a mut dyn FnMut(Error) -> io::Result<()>,
    /// The same for all tests of the process.
    pub sequences: &'a mut Sequences,
}

/// The last number that each `sequence` gave.
#[derive(Default)]
pub struct Sequences(HashMap<FuncId, i64>);

impl Sequences {
    pub fn next(&mut self, func: FuncId) -> i64 {
        let last = self.0.entry(func).or_default();
        *last += 1;
        *last
    }
}

/// The test that is running.
pub struct Example<'a> {
    test: &'a Test,
    /// The object of the group: all parts of the test share the `let` values.
    object: Option<Value>,
    /// For each `around`, whether it has already run the rest of the test.
    done: Vec<bool>,
    failed: &'a mut dyn FnMut(Error) -> io::Result<()>,
    has_failed: bool,
    /// What runs instead of these functions.
    stubs: HashMap<FuncId, Stub>,
}

struct Stub {
    code: Rc<Lambda>,
    /// The class of one call, its fields are the parameters.
    class: ClassId,
    calls: Value,
}

impl Example<'_> {
    /// From now on `code` runs instead of the function. The value shows its calls.
    pub fn stub(
        &mut self,
        program: &Program,
        func: FuncId,
        code: &Rc<Lambda>,
        (class, result): (ClassId, ClassId),
    ) -> Value {
        let calls = Value::array(Vec::new());
        if tags::are_needed(program) {
            tags::mark(program, program.classes[result].fields[0].ty, &calls, None);
        }
        let object = Object::new(program, result, Ty::Class(result));
        object.set(0, calls.clone());
        let code = code.clone();
        self.stubs.insert(func, Stub { code, class, calls });
        Value::Object(Rc::new(object))
    }

    /// The code that replaces the function. Remembers the call.
    pub fn called(
        &self,
        program: &Program,
        func: FuncId,
        args: &[Value],
    ) -> Option<Result<Rc<Lambda>, Fault>> {
        let stub = self.stubs.get(&func)?;
        let call = Object::new(program, stub.class, Ty::Class(stub.class));
        // The wrapper of a decorator does not have the names.
        let code = &program.functions[stub.code.func];
        let names = code.vars[code.cells..].iter().zip(args);
        let mut names = names.map(|(var, value)| (var.name.as_deref(), value));
        for (id, field) in program.classes[stub.class].fields.iter().enumerate() {
            let value = names.find(|(name, _)| *name == Some(&*field.name));
            let (_, value) = value.expect("the parameters are the same: this is checked");
            // A struct can change after the call.
            match value.copy() {
                Ok(value) => call.set(id, value),
                Err(reason) => return Some(Err(reason)),
            }
        }
        let Value::Array(calls) = &stub.calls else {
            unreachable!("it is always an array");
        };
        calls.items.borrow_mut().push(Value::Object(Rc::new(call)));
        Some(Ok(stub.code.clone()))
    }
}

/// Runs the test with this number from the program that `lower_tests` or
/// `lower_project_tests` gave. It passed if there were no failures. Every call starts from
/// scratch. `Err` if the output could not be written.
pub fn run_test(program: &Program, test: usize, env: TestEnv) -> io::Result<()> {
    let test = &program.tests[test];
    if !test.errors.is_empty() {
        return test.errors.iter().cloned().try_for_each(env.failed);
    }
    let nothing = &mut io::empty();
    let mut input = Input::new(nothing);
    let object = test.object.as_ref();
    let object =
        object.map(|group| Value::Object(Rc::new(Object::new(program, *group, Ty::Class(*group)))));
    let mut output = Output {
        out: env.out,
        errors: env.errors,
        sources: env.sources,
        settings: env.settings,
        newer: None,
        renewer: None,
        held: None,
        files: None,
        example: Some(Example {
            test,
            object,
            done: vec![false; test.around.len()],
            failed: env.failed,
            has_failed: false,
            stubs: HashMap::new(),
        }),
        sequences: Some(env.sequences),
        debugger: None,
        clock: None,
        fallen: None,
        mail: Mail::default(),
        reports: Reports::default(),
        team: Team::default(),
        living: Living::default(),
        rust: Running::default(),
        timers: Timers::default(),
        watch: None,
        is_whole: false,
    };
    let mut constants = no_constants(program, Vec::new(), env.settings);
    let mut run = Run {
        program,
        constants: &mut constants,
        input: &mut input,
        output: &mut output,
    };
    if run.passes(Program::MAIN)? {
        run.rest(0)?;
    }
    if !run.example().has_failed {
        run.stop_actors()?;
    }
    for record in output.mail.unanswered(program) {
        record.print(program, &mut output)?;
    }
    output.out.flush()
}

/// Runs `before_worker` in the process with this number until the first failure.
pub fn run_before_worker(program: &Program, number: i64, env: TestEnv) -> io::Result<()> {
    let nothing = &mut io::empty();
    let mut input = Input::new(nothing);
    let mut output = Output {
        out: env.out,
        errors: env.errors,
        sources: env.sources,
        settings: env.settings,
        newer: None,
        renewer: None,
        held: None,
        files: None,
        example: None,
        sequences: Some(env.sequences),
        debugger: None,
        clock: None,
        fallen: None,
        mail: Mail::default(),
        reports: Reports::default(),
        team: Team::default(),
        living: Living::default(),
        rust: Running::default(),
        timers: Timers::default(),
        watch: None,
        is_whole: false,
    };
    let mut constants = no_constants(program, Vec::new(), env.settings);
    let workers = program.before_worker.iter().map(|(func, _)| *func);
    for func in std::iter::once(Program::MAIN).chain(workers) {
        let args = vec![Value::Int(number); program.functions[func].params];
        let result = execute(program, func, args, &mut constants, &mut input, &mut output);
        if let Err(stop) = result {
            (env.failed)(failure(stop, "before_worker")?)?;
            return output.out.flush();
        }
    }
    match stop_actors(program, &mut constants, &mut input, &mut output) {
        Ok(()) | Err(Stop::Exit { .. }) => {}
        Err(stop) => (env.failed)(failure(stop, "before_worker")?)?,
    }
    output.out.flush()
}

/// `example.run` in this `around`. A failure inside does not stop the `around`.
pub fn run_example(
    program: &Program,
    around: FuncId,
    constants: &mut [Option<Value>],
    input: &mut Input,
    output: &mut Output,
) -> io::Result<Result<Value, Fault>> {
    let mut run = Run {
        program,
        constants,
        input,
        output,
    };
    let example = run.example();
    let mut wraps = example.test.around.iter();
    let level = wraps.position(|(func, _)| *func == around);
    let level = level.expect("only the `around` of this test is running");
    if std::mem::replace(&mut example.done[level], true) {
        let text = "the test has already run: `example.run` is allowed only once in one `around`";
        return Ok(Err(Fault::new(ErrorKind::Call, text)));
    }
    run.rest(level + 1)?;
    Ok(Ok(Value::Nil))
}

/// Runs parts of one test. They share the constants.
struct Run<'a, 'b, 'c, 'd, 'e> {
    program: &'a Program,
    constants: &'b mut [Option<Value>],
    input: &'b mut Input<'c>,
    output: &'d mut Output<'e>,
}

impl<'e> Run<'_, '_, '_, '_, 'e> {
    fn example(&mut self) -> &mut Example<'e> {
        let example = self.output.example.as_mut();
        example.expect("a test is running")
    }

    /// The test without the first `level` of its `around`.
    fn rest(&mut self, level: usize) -> io::Result<()> {
        let test = self.example().test;
        if let Some((func, word)) = test.around.get(level) {
            let passed = self.passes(*func)?;
            if !std::mem::replace(&mut self.example().done[level], true) && passed {
                let message = "this `around` has not run the test, `example.run` is needed in it";
                return self.fail(Error {
                    span: *word,
                    message: message.into(),
                });
            }
            return Ok(());
        }
        let mut ready = true;
        for before in &test.before {
            ready = ready && self.passes(*before)?;
        }
        if ready {
            self.passes(test.func)?;
        }
        for after in &test.after {
            self.passes(*after)?;
        }
        Ok(())
    }

    /// Whether this part has reached its end. A failure ends only its own part.
    fn passes(&mut self, func: FuncId) -> io::Result<bool> {
        // What is outside groups has no object.
        let has_object = self.program.functions[func].params > 0;
        let object = self.example().object.clone().filter(|_| has_object);
        let args = Vec::from_iter(object);
        let (constants, input) = (&mut *self.constants, &mut *self.input);
        match execute(self.program, func, args, constants, input, self.output) {
            Ok(_) => Ok(true),
            Err(stop) => {
                self.fail(failure(stop, "test")?)?;
                Ok(false)
            }
        }
    }

    /// A fall in `on_stop` is only in the log, but a stop of the whole program fails the test.
    fn stop_actors(&mut self) -> io::Result<()> {
        match stop_actors(self.program, self.constants, self.input, self.output) {
            Ok(()) | Err(Stop::Exit { .. }) => Ok(()),
            Err(stop) => {
                let error = failure(stop, "test")?;
                self.fail(error)
            }
        }
    }

    fn fail(&mut self, error: Error) -> io::Result<()> {
        let example = self.example();
        example.has_failed = true;
        (example.failed)(error)
    }
}

/// What to show about a part of a test that stopped before the end.
fn failure(stop: Stop, part: &str) -> io::Result<Error> {
    match stop {
        Stop::Panic(error) | Stop::Raised(error) => Ok(error),
        Stop::Exit { code, span } => Ok(Error {
            span,
            message: format!("{part} called exit {code}"),
        }),
        Stop::Shown => unreachable!("only a whole program shows its error itself"),
        Stop::Output(error) => Err(error),
    }
}
