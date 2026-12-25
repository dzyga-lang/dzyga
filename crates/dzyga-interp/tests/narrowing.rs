//! Random short programs: one that passes the type check never stops because of `nil`.

mod common;

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

const PROGRAMS: u64 = 2000;

/// `tick` ends a program that runs for too long.
const START: &str = "\
error Bad
end
def load(i : Int) : Int? raises Bad
  raise Bad if i == 1
  i == 2 ? nil : i
end
def same(value : Int?) : Int?
  value
end
";

/// Always the same numbers for the same seed.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % limit
    }

    fn pick(&mut self, from: &[&'static str]) -> &'static str {
        from[self.below(from.len() as u64) as usize]
    }
}

struct Writer {
    random: Random,
    lines: Vec<String>,
    /// Variables of the type `Int?` that are visible here.
    vars: Vec<String>,
    /// How many names have been given.
    names: usize,
    /// Whether `break` and `next` are allowed here.
    in_loop: bool,
    /// Whether `return` is allowed here.
    in_def: bool,
    /// Whether an error is caught here.
    caught: bool,
}

impl Writer {
    fn line(&mut self, depth: usize, text: &str) {
        self.lines.push(format!("{}{text}", "  ".repeat(depth)));
    }

    fn var(&mut self) -> String {
        let index = self.random.below(self.vars.len() as u64);
        self.vars[index as usize].clone()
    }

    fn lambda(&mut self) -> &'static str {
        self.random.pick(&["f", "g"])
    }

    fn value(&mut self) -> String {
        let (a, b) = (self.var(), self.var());
        match self.random.below(15) {
            0..=2 => "nil".into(),
            3 | 4 => "5".into(),
            5 => a,
            6 => format!("same({a})"),
            7 => format!("{a} ?? {b}"),
            8 => format!("{a}?.abs"),
            9 => format!("(if n > 0 then {a} = nil end) ?? {b}"),
            10 => format!("({a} ? {b} : nil)"),
            11..=13 => format!("{a} ?? (if true then {b} = 5 end)"),
            _ => format!("(if {a} == nil then 7 else {b} end)"),
        }
    }

    fn condition(&mut self, depth: usize) -> String {
        let a = self.var();
        let deep = depth < 2;
        match self.random.below(if deep { 12 } else { 6 }) {
            0 | 1 => a,
            2 => format!("{a} != nil"),
            3 => format!("{a} == nil"),
            4 => "n % 2 == 0".into(),
            5 => format!("(if n > 0 then {a} = {} end) == nil", self.value()),
            6 | 7 => format!("!({})", self.condition(depth + 1)),
            8 | 9 => {
                let left = self.condition(depth + 1);
                format!("({left}) && ({})", self.condition(depth + 1))
            }
            _ => {
                let left = self.condition(depth + 1);
                format!("({left}) || ({})", self.condition(depth + 1))
            }
        }
    }

    fn body(&mut self, depth: usize) {
        let visible = self.vars.len();
        for _ in 0..=self.random.below(2) {
            self.command(depth);
        }
        self.vars.truncate(visible);
    }

    /// `x` is checked, something happens, and then `x` is used.
    fn guarded(&mut self, depth: usize) {
        let a = self.var();
        let visible = self.vars.len();
        self.line(depth, &format!("if {a}"));
        if self.random.below(2) == 0 {
            self.command(depth + 1);
        }
        self.line(depth + 1, &format!("puts {a} + 1"));
        if self.random.below(2) == 0 {
            self.command(depth + 1);
        }
        self.vars.truncate(visible);
        self.line(depth, "end");
    }

    /// Several short commands in a loop: they meet each other on the next pass.
    fn short_loop(&mut self, depth: usize) {
        self.line(depth, "for _ in 1..4");
        for _ in 0..3 + self.random.below(3) {
            let a = self.var();
            match self.random.below(7) {
                0 => self.line(depth + 1, &format!("{a} = 5")),
                1 => self.line(depth + 1, &format!("{a} = nil if n % 2 == 0")),
                2 => self.line(depth + 1, "f?.call"),
                3 => self.line(depth + 1, "n += 1"),
                4 => {
                    self.line(depth + 1, &format!("if {a}"));
                    self.line(depth + 2, "f?.call");
                    self.line(depth + 2, &format!("puts {a} + 1"));
                    self.line(depth + 1, "end");
                }
                5 => {
                    self.line(depth + 1, &format!("if {a}"));
                    self.line(depth + 2, "f = ->() {");
                    self.line(depth + 3, &format!("puts {a} + 1"));
                    self.line(depth + 2, "}");
                    self.line(depth + 1, "end");
                }
                _ => self.short_lambda(depth + 1),
            }
        }
        self.line(depth, "end");
    }

    /// `break` runs `finally` on its way out.
    fn left_loop(&mut self, depth: usize) {
        let (a, value) = (self.var(), self.random.pick(&["5", "nil"]));
        self.line(depth, "while true");
        self.line(depth + 1, "begin");
        self.line(depth + 2, &format!("break if {a}"));
        self.line(depth + 2, &format!("{a} = 5"));
        self.line(depth + 1, "finally");
        self.line(depth + 2, &format!("{a} = {value}"));
        self.line(depth + 2, "n += 1");
        self.line(depth + 2, "exit if n > 60");
        self.line(depth + 1, "end");
        let condition = self.condition(1);
        self.line(depth + 1, &format!("break if {condition}"));
        self.line(depth, "end");
        self.line(depth, &format!("puts {a} + 1"));
    }

    /// An error leaves the code between two assignments.
    fn interrupted(&mut self, depth: usize) {
        let a = self.var();
        self.line(depth, &format!("if {a}"));
        self.line(depth + 1, "begin");
        let raises = self.random.below(3);
        for i in 0..3 {
            let value = self.random.below(4);
            let line = match self.random.below(3) {
                // Without it there is nothing to catch.
                _ if i == raises => format!("n += (try load({value})) ?? 1"),
                0 => format!("{a} = nil"),
                1 => format!("{a} = 5"),
                _ => format!("n += (try load({value})) ?? 1"),
            };
            self.line(depth + 2, &line);
        }
        self.line(depth + 1, "rescue Error");
        self.line(depth + 2, &format!("puts {a} + 1"));
        self.line(depth + 1, "end");
        self.line(depth + 1, &format!("puts {a} + 1"));
        self.line(depth, "end");
    }

    /// The right part of `??` or `&&` may not work at all.
    fn skipped(&mut self, depth: usize) {
        let (a, b) = (self.var(), self.var());
        let value = self.random.pick(&["5", "nil"]);
        let change = format!("(if true then {a} = {value} end)");
        let line = match self.random.below(3) {
            0 => format!("puts {b} ?? {change}"),
            1 => format!("puts {b} != nil && {change} == nil"),
            _ => format!("puts {b} == nil || {change} == nil"),
        };
        self.line(depth, &line);
        self.line(depth, &format!("puts {a} + 1"));
    }

    /// `finally` works after everything else.
    fn after_finally(&mut self, depth: usize) {
        let a = self.var();
        let value = self.random.pick(&["5", "nil"]);
        self.line(depth, &format!("{a} = 5"));
        self.line(depth, "begin");
        self.line(depth + 1, "n += 1");
        self.line(depth, "finally");
        self.line(depth + 1, &format!("{a} = {value} if n % 2 == 0"));
        self.line(depth, "end");
        self.line(depth, &format!("puts {a} + 1"));
    }

    /// A lambda that only reads or only writes: long ones rarely get to the end.
    fn short_lambda(&mut self, depth: usize) {
        let a = self.var();
        let (f, g) = (self.lambda(), self.lambda());
        self.line(depth, &format!("{f} = ->() {{"));
        self.line(depth + 1, "n += 1");
        self.line(depth + 1, "exit if n > 60");
        match self.random.below(4) {
            0 => self.line(depth + 1, &format!("puts {a} + 1")),
            1 | 2 => self.line(depth + 1, &format!("{a} = nil")),
            _ => {
                self.line(depth + 1, &format!("if {a}"));
                self.line(depth + 2, &format!("{g}?.call"));
                self.line(depth + 2, &format!("puts {a} + 1"));
                self.line(depth + 1, "end");
            }
        }
        self.line(depth + 1, "nil");
        self.line(depth, "}");
    }

    /// Code that runs many times or later, with its own `break`, `next` and `return`.
    fn inside(&mut self, depth: usize, in_loop: bool, in_def: bool) {
        let around = (self.in_loop, self.in_def, self.caught);
        (self.in_loop, self.in_def) = (in_loop, in_def);
        self.line(depth, "n += 1");
        self.line(depth, "exit if n > 60");
        self.body(depth);
        if in_loop && self.random.below(2) == 0 {
            self.line(depth, "break if n % 3 == 0");
        }
        (self.in_loop, self.in_def, self.caught) = around;
    }

    fn command(&mut self, depth: usize) {
        let a = self.var();
        let deep = if depth < 4 { 46 } else { 14 };
        match self.random.below(deep) {
            0..=4 => self.line(depth, &format!("puts {a} + 1")),
            5..=7 => {
                let value = self.value();
                self.line(depth, &format!("{a} = {value}"));
            }
            8 => {
                let f = self.lambda();
                self.line(depth, &format!("{f}?.call"));
            }
            9 => {
                let value = self.value();
                self.line(depth, &format!("{a} ??= {value}"));
            }
            10 => {
                let left = self.condition(1);
                let exit = if self.caught { "raise Bad" } else { "exit" };
                self.line(depth, &format!("({left}) || {exit}"));
            }
            11 if self.in_loop => {
                let word = self.random.pick(&["break", "next"]);
                let condition = self.condition(1);
                self.line(depth, &format!("{word} if {condition}"));
            }
            11 if self.in_def => {
                let condition = self.condition(1);
                self.line(depth, &format!("return if {condition}"));
            }
            11 | 12 if self.caught => {
                let value = self.random.below(4);
                self.line(depth, &format!("{a} = try load({value})"));
            }
            11..=13 => {
                self.names += 1;
                let name = format!("v{}", self.names);
                let value = self.value();
                self.line(depth, &format!("{name} : Int? = {value}"));
                self.vars.push(name);
            }
            14..=17 => {
                let condition = self.condition(0);
                self.line(depth, &format!("if {condition}"));
                self.body(depth + 1);
                if self.random.below(3) == 0 {
                    let condition = self.condition(0);
                    self.line(depth, &format!("elsif {condition}"));
                    self.body(depth + 1);
                }
                if self.random.below(2) == 0 {
                    self.line(depth, "else");
                    self.body(depth + 1);
                }
                self.line(depth, "end");
            }
            18 | 19 => {
                let condition = match self.random.below(4) {
                    0 => "true".into(),
                    _ => self.condition(0),
                };
                self.line(depth, &format!("while {condition}"));
                self.inside(depth + 1, true, self.in_def);
                self.line(depth, "end");
            }
            20 => {
                self.line(depth, "for _ in 1..3");
                self.inside(depth + 1, true, self.in_def);
                self.line(depth, "end");
            }
            21 => {
                let head = self.random.pick(&["[1, 2].each { |_|", "loop {"]);
                let head = if self.caught {
                    // An error from the block goes through the call.
                    format!("try {head}")
                } else {
                    head.into()
                };
                self.line(depth, &head);
                if self.caught {
                    self.line(depth + 1, "try load(0)");
                }
                self.inside(depth + 1, true, self.in_def);
                self.line(depth, "}");
            }
            22 | 23 => {
                self.line(depth, "f = ->() {");
                // The type of `f` does not let errors out.
                let caught = std::mem::replace(&mut self.caught, false);
                self.inside(depth + 1, false, true);
                self.caught = caught;
                self.line(depth + 1, "nil");
                self.line(depth, "}");
            }
            24 => {
                self.line(depth, &format!("case {a}"));
                self.line(depth + 1, "in nil");
                self.body(depth + 2);
                self.line(depth + 1, "in _");
                self.body(depth + 2);
                self.line(depth, "end");
            }
            25..=27 => self.guarded(depth),
            28..=30 => self.short_lambda(depth),
            31..=37 => self.short_loop(depth),
            38 => self.left_loop(depth),
            39 | 40 => self.interrupted(depth),
            41 => self.skipped(depth),
            42 => self.after_finally(depth),
            _ => {
                let caught = std::mem::replace(&mut self.caught, true);
                self.line(depth, "begin");
                self.line(depth + 1, "try load(0)");
                self.body(depth + 1);
                self.caught = caught;
                self.line(depth, "rescue Error");
                self.body(depth + 1);
                if self.random.below(2) == 0 {
                    self.line(depth, "finally");
                    // `break` and `return` there would hide an error.
                    let around = (self.in_loop, self.in_def);
                    (self.in_loop, self.in_def) = (false, false);
                    self.body(depth + 1);
                    (self.in_loop, self.in_def) = around;
                }
                self.line(depth, "end");
            }
        }
    }
}

fn write(seed: u64) -> Vec<String> {
    let mut writer = Writer {
        random: Random(seed),
        lines: START.lines().map(String::from).collect(),
        vars: Vec::new(),
        names: 0,
        in_loop: false,
        in_def: seed.is_multiple_of(2),
        caught: false,
    };
    let depth = usize::from(writer.in_def);
    if writer.in_def {
        writer.line(0, "def main(p : Int?)");
        writer.vars.push("p".into());
        // A parameter cannot be changed.
        writer.line(1, "x : Int? = p");
        writer.vars.clear();
    } else {
        writer.line(0, "x : Int? = 3");
    }
    writer.line(depth, "y : Int? = nil");
    writer.line(depth, "n = 0");
    writer.line(depth, "f : (() -> nil)? = nil");
    writer.line(depth, "g : (() -> nil)? = nil");
    writer.vars.extend(["x".into(), "y".into()]);
    for _ in 0..6 {
        writer.command(depth);
    }
    if writer.in_def {
        writer.line(0, "end");
        writer.line(0, "main(3)");
        writer.line(0, "main(nil)");
    }
    writer.lines
}

#[test]
fn checked_program_never_stops_because_of_nil() {
    let (mut rejected, mut accepted) = (0, 0);
    for seed in 0..PROGRAMS {
        let mut lines = write(seed);
        // Each line that the check does not let through is replaced, so all the others run.
        let program = loop {
            let source = lines.join("\n");
            let tree = parse(&source).unwrap_or_else(|e| panic!("{e:?}\n{source}"));
            let lowered = lower(&tree);
            let errors = lowered.type_errors;
            let program = lowered.program;
            let program = program.unwrap_or_else(|e| panic!("{e:?}\n{source}"));
            if errors.is_empty() {
                break program;
            }
            for error in errors {
                let line = source[..error.span.start].matches('\n').count();
                let text = lines[line].trim_start();
                assert!(text.starts_with("puts "), "{error:?}\n{source}");
                lines[line] = "puts 0".into();
                rejected += 1;
            }
        };
        accepted += lines.iter().filter(|line| line.contains(" + 1")).count();
        let source = lines.join("\n");
        let env = Env {
            sources: &Sources::one("a.dzg", &source),
            settings: &dzyga_interp::Settings::default(),
            args: Vec::new(),
            input: &mut io::empty(),
            out: &mut io::sink(),
            errors: &mut io::sink(),
        };
        match run(&program, env) {
            Ok(()) | Err(Stop::Exit { .. } | Stop::Raised(_)) => {}
            Err(Stop::Panic(error)) => {
                panic!("seed {seed}: {error:?}\n{source}")
            }
            Err(Stop::Output(error)) => panic!("{error}"),
        }
    }
    // Otherwise the test checks nothing.
    assert!(accepted > 1000 && rejected > 1000, "{accepted} {rejected}");
}
