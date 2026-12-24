//! Random programs with errors: what the check lets through never surprises, and what it calls
//! useless never works.

mod common;

use std::collections::BTreeSet;

use dzyga_interp::Stop;
use dzyga_ir::{Program, lower, lower_files};
use dzyga_syntax::{Error, Sources, parse, parse_one};

const PROGRAMS: u64 = 2000;
const THREADS: u64 = 4;
const ERRORS: [&str; 3] = ["A", "B", "C"];

const START: &str = "\
error A
  code : Int = 1
  message : String = \"A\"
end
error B
  code : Int = 2
  message : String = \"B\"
end
error C
  code : Int = 3
  message : String = \"C\"
end
def mark(n : Int) : Int
  puts \"mark #{n}\"
  n
end
def any(n : Int) : Int raises Error
  raise A if n % 3 == 0
  raise B if n % 3 == 1
  n
end
def twice(n : Int, &block : Int -> Int) : Int
  (try block.call(n)) + (try block.call(n + 1))
end
def careful(n : Int, &block : Int -> Int) : Int
  try block.call(n)
rescue A
  n
end
def only_b(n : Int, &block : Int -> Int raises B) : Int raises B
  try block.call(n)
end
class Parent
  def go(n : Int) : Int raises A, C
    raise A if n % 2 == 0
    n
  end
end
class Child < Parent
  def go(n : Int) : Int raises C
    raise C if n % 3 == 0
    n
  end
end
def pick(n : Int) : Parent
  n > 1 ? Child.new : Parent.new
end
";

/// Always the same numbers for the same seed.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut x = self.0;
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    }

    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    fn error(&mut self) -> &'static str {
        ERRORS[usize::try_from(self.below(3)).unwrap()]
    }
}

struct Writer {
    random: Random,
    text: String,
    /// The function being written: it calls only the ones above.
    function: u64,
    /// Numbers for `mark` and for names of variables.
    count: u64,
    /// The number in scope: a parameter of the function, of a block or of a lambda.
    n: String,
    /// The sum that the code collects.
    sum: String,
    /// The caught error.
    error: Option<String>,
}

impl Writer {
    fn line(&mut self, depth: usize, text: &str) {
        self.text.push_str(&"  ".repeat(depth));
        self.text.push_str(text);
        self.text.push('\n');
    }

    fn number(&mut self) -> u64 {
        self.count += 1;
        self.count
    }

    /// Something that can raise, without `try`.
    fn call(&mut self) -> String {
        let n = format!("{} + {}", self.n, self.random.below(4));
        match self.random.below(24) {
            0 => format!("any({n})"),
            1..=4 => format!("pick({n}).go({n})"),
            _ if self.function == 0 => format!("Child.new.go({n})"),
            _ => format!("f{}({n})", self.random.below(self.function)),
        }
    }

    fn body(&mut self, depth: usize) {
        for _ in 0..=self.random.below(2) {
            self.command(depth);
        }
    }

    /// The body of a block or of a lambda with a parameter of its own.
    fn inner(&mut self, depth: usize) {
        let i = format!("i{}", self.number());
        let around = std::mem::replace(&mut self.n, i.clone());
        self.text.truncate(self.text.trim_end().len());
        self.text.push_str(&format!(" |{i}|\n"));
        self.body(depth + 1);
        self.line(depth + 1, &i);
        self.line(depth, "end");
        self.n = around;
    }

    fn command(&mut self, depth: usize) {
        let (n, sum) = (self.n.clone(), self.sum.clone());
        let (divider, rest) = (self.random.below(3) + 2, self.random.below(2));
        let sometimes = format!("if {n} % {divider} == {rest}");
        let kinds = if depth < 3 { 17 } else { 8 };
        match self.random.below(kinds) {
            0 | 1 => {
                let error = self.random.error();
                self.line(depth, &format!("raise {error} {sometimes}"));
            }
            2..=4 => {
                let call = self.call();
                self.line(depth, &format!("{sum} += try {call}"));
            }
            5 => {
                let (call, mark) = (self.call(), self.number());
                let word = if rest == 0 { "" } else { "try " };
                self.line(
                    depth,
                    &format!("{sum} += ({word}{call} rescue mark({mark}))"),
                );
            }
            6 | 7 => match self.error.clone() {
                Some(e) => self.line(depth, &format!("raise {e} {sometimes}")),
                None => self.line(depth, &format!("{sum} += 1")),
            },
            8 => {
                self.line(depth, &sometimes);
                self.body(depth + 1);
                self.line(depth, "else");
                self.body(depth + 1);
                self.line(depth, "end");
            }
            9 | 10 => {
                let head = [
                    "[1, 2].map do",
                    "twice(1) do",
                    "careful(2) do",
                    "only_b(3) do",
                ];
                let head = head[usize::try_from(self.random.below(4)).unwrap()];
                self.line(depth, &format!("try {head}"));
                self.inner(depth);
            }
            11 => {
                let (f, y) = (self.number(), self.number());
                let i = format!("i{}", self.number());
                self.line(depth, &format!("g{f} = ->({i} : Int) {{"));
                self.line(depth + 1, &format!("y{y} = 0"));
                let around = (
                    std::mem::replace(&mut self.n, i),
                    std::mem::replace(&mut self.sum, format!("y{y}")),
                );
                self.body(depth + 1);
                (self.n, self.sum) = around;
                self.line(depth + 1, &format!("y{y}"));
                self.line(depth, "}");
                self.line(depth, &format!("{sum} += try g{f}.call({n} + 1)"));
            }
            _ => self.begin(depth),
        }
    }

    fn begin(&mut self, depth: usize) {
        self.line(depth, "begin");
        self.body(depth + 1);
        for _ in 0..=self.random.below(3) {
            let types = match self.random.below(6) {
                0 => "Error".to_string(),
                1 => format!("{}, {}", self.random.error(), self.random.error()),
                _ => self.random.error().to_string(),
            };
            let (mark, around) = (self.number(), self.error.clone());
            if self.random.below(2) == 0 {
                let e = format!("e{mark}");
                self.line(depth, &format!("rescue {e} : {types}"));
                self.error = Some(e);
            } else {
                self.line(depth, &format!("rescue {types}"));
            }
            self.line(depth + 1, &format!("mark({mark})"));
            self.body(depth + 1);
            self.error = around;
        }
        if self.random.below(4) == 0 {
            self.line(depth, "finally");
            self.body(depth + 1);
        }
        self.line(depth, "end");
    }
}

/// A function: what is in its `raises` and the lines below the first one.
struct Function {
    raises: BTreeSet<String>,
    body: String,
}

fn write(seed: u64) -> Vec<Function> {
    let mut random = Random(seed);
    let mut functions = Vec::new();
    for function in 0..3 + random.below(2) {
        let mut writer = Writer {
            random: Random(random.next()),
            text: "  sum = 0\n".into(),
            function,
            count: function * 1000,
            n: "n".into(),
            sum: "sum".into(),
            error: None,
        };
        writer.body(1);
        writer.body(1);
        writer.line(1, "sum");
        let (raises, body) = (BTreeSet::new(), writer.text);
        functions.push(Function { raises, body });
    }
    functions
}

/// The program and where the body of each function starts.
fn join(functions: &[Function]) -> (String, Vec<usize>) {
    let (mut source, mut starts) = (START.to_string(), Vec::new());
    for (i, Function { raises, body }) in functions.iter().enumerate() {
        let names: Vec<&str> = raises.iter().map(String::as_str).collect();
        let names = names.join(", ");
        let raises = if names.is_empty() { "" } else { " raises " };
        source += &format!("def f{i}(n : Int) : Int{raises}{names}\n");
        starts.push(source.len());
        source += &format!("{body}end\n");
    }
    for (i, function) in functions.iter().enumerate() {
        for n in 0..5 {
            source += &if function.raises.is_empty() {
                format!("f{i}({n})\n")
            } else {
                format!(
                    "begin\n  try f{i}({n})\nrescue e : Error\n  puts \"f{i} #{{e.message}}\"\nend\n"
                )
            };
        }
    }
    (source, starts)
}

fn run(program: &Program, source: &str) -> (String, Option<Stop>) {
    let mut out = Vec::new();
    let (input, errors) = (&mut std::io::empty(), &mut std::io::sink());
    let stop = common::launch_program(program, source, &[], input, &mut out, errors);
    (String::from_utf8(out).unwrap(), stop)
}

/// The program as if it had the line `# dynamic`.
fn without_types(source: &str) -> Option<Program> {
    let tree = parse_one(source, 0).unwrap();
    let sources = Sources::one("a.dzg", "# dynamic\n");
    lower_files(&[tree], 0, &sources).program.ok()
}

/// Removes a `rescue` part: from its line to the next word at the same depth.
fn cut_part(body: &mut String, at: usize) {
    let start = body[..at].rfind('\n').map_or(0, |i| i + 1);
    let depth = body[start..].len() - body[start..].trim_start().len();
    let mut end = start;
    for line in body[start..].split_inclusive('\n') {
        let is_first = end == start;
        if !is_first && line.len() - line.trim_start().len() <= depth {
            break;
        }
        end += line.len();
    }
    body.replace_range(start..end, "");
}

/// Fixes the error the way its text advises, the text before it stays in place. Returns the number of `mark` that must never
/// work if the error says that a `rescue` is useless.
fn fix(
    functions: &mut [Function],
    source: &str,
    starts: &[usize],
    error: &Error,
) -> Option<String> {
    let place = &source[error.span.start..error.span.end];
    let i = starts.iter().rposition(|start| *start <= error.span.start);
    let i = i.unwrap_or_else(|| panic!("{error:?}\n{source}"));
    let at = error.span.start - starts[i];
    let end = error.span.end - starts[i];
    let Function { raises, body } = &mut functions[i];
    let message = error.message.as_str();
    let mark = |text: &str| {
        let text = &text[text.find("mark(").unwrap() + 5..];
        Some(text[..text.find(')').unwrap()].to_string())
    };
    if message.contains("does not say so") {
        let list = message.rsplit("`raises ").next().unwrap();
        raises.extend(list.trim_end_matches('`').split(", ").map(String::from));
        if raises.contains("Error") {
            raises.retain(|name| name == "Error");
        }
    } else if message.contains("`try` is not needed") {
        assert_eq!(place, "try", "{message}\n{source}");
        body.replace_range(at..at + "try ".len(), "");
    } else if message.contains("`rescue` is not needed") {
        let rescue = at + body[at..].find(" rescue mark(").unwrap();
        let found = mark(&body[rescue..]);
        let end = rescue + body[rescue..].find(')').unwrap() + 1;
        body.replace_range(rescue..end, "");
        return found;
    } else if message.contains("`try` is needed") || message.contains("write `try` before") {
        body.insert_str(at, "try ");
    } else if message.contains("this block can only raise") {
        // A block that raises too much gets another function.
        // Another error could have changed it already.
        if let Some(head) = body[..at].rfind("only_b(3)") {
            body.replace_range(head..head + "only_b(3)".len(), "twice(10)");
        }
    } else if place.starts_with("rescue") {
        let found = mark(&body[at..]);
        cut_part(body, at);
        return found;
    } else if ERRORS.contains(&place) || place == "Error" {
        // One of several types.
        let line = body[..at].rfind('\n').unwrap() + 1;
        let is_last = !body[end..].starts_with(", ");
        assert!(
            body[line..].trim_start().starts_with("rescue"),
            "{message}\n{source}"
        );
        if !is_last {
            body.replace_range(at..end + 2, "");
        } else if body[..at].ends_with(", ") {
            body.replace_range(at - 2..end, "");
        }
    } else {
        panic!("{error:?}: {place}\n{source}");
    }
    None
}

#[test]
fn checked_program_keeps_its_word() {
    let threads = std::thread::scope(|scope| {
        let part = |first| scope.spawn(move || check_programs(first));
        let threads: Vec<_> = (0..THREADS).map(part).collect();
        let threads = threads.into_iter().map(|thread| thread.join().unwrap());
        threads.collect::<Vec<_>>()
    });
    let sum = |i: usize| threads.iter().map(|counts| counts[i]).sum::<u32>();
    // The programs are not empty: errors are caught, leave functions and are never raised.
    let counts = [sum(0), sum(1), sum(2)];
    assert!(counts.iter().all(|count| *count > 5000), "{counts:?}");
}

/// Each `THREADS`-th program. Returns how many useless `rescue` there were, how many errors were
/// caught and how many left a function.
fn check_programs(first: u64) -> [u32; 3] {
    let (mut useless, mut caught, mut left) = (0, 0, 0);
    for seed in (first..PROGRAMS).step_by(THREADS as usize) {
        let mut functions = write(seed);
        for step in 0.. {
            let (source, starts) = join(&functions);
            assert!(step < 200, "{source}");
            let lowered = lower(&parse(&source).unwrap_or_else(|e| panic!("{e:?}\n{source}")));
            let program = lowered
                .program
                .unwrap_or_else(|e| panic!("{e:?}\n{source}"));
            let mut errors = lowered.type_errors;
            if !errors.is_empty() {
                // What is useless can be judged only when each function names all its errors.
                let is_useless = |error: &Error| {
                    let first = &source[error.span.start..error.span.end];
                    let is_type = ERRORS.contains(&first) || first == "Error";
                    let is_word = error.message.contains("is not needed");
                    is_word || is_type || first.starts_with("rescue")
                };
                let is_ready = errors.iter().all(is_useless);
                if !is_ready {
                    errors.retain(|error| !is_useless(error));
                }
                // From the end, so the places of the others stay right.
                errors.sort_by_key(|error| std::cmp::Reverse(error.span.start));
                // A dynamic file may want a `try` that an ordinary one calls useless.
                let program = without_types(&source).filter(|_| is_ready);
                let out = program.map(|program| run(&program, &source).0);
                for error in &errors {
                    let Some(mark) = fix(&mut functions, &source, &starts, error) else {
                        continue;
                    };
                    let Some(out) = &out else {
                        continue;
                    };
                    useless += 1;
                    let mark = format!("mark {mark}");
                    let is_silent = !out.lines().any(|line| line == mark);
                    assert!(is_silent, "{mark}: {error:?}\n{source}");
                }
                continue;
            }
            let (out, stop) = run(&program, &source);
            assert!(stop.is_none(), "{stop:?}\n{source}");
            for line in out.lines() {
                let (name, message) = line.split_once(' ').unwrap();
                let Some(number) = name.strip_prefix('f') else {
                    caught += 1;
                    continue;
                };
                left += 1;
                let raises = &functions[number.parse::<usize>().unwrap()].raises;
                let is_told = raises.contains(message) || raises.contains("Error");
                assert!(is_told, "{line}\n{source}");
            }
            break;
        }
    }
    [useless, caught, left]
}
