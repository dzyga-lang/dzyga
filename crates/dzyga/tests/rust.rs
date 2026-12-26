//! Functions in Rust: the `rust` spec. Most tests share one crate in the spin `calc`, so `cargo`
//! really builds only a few times.
#![cfg(unix)]

mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::Instant;

use common::{LIMIT, Running, check_gone, kill, save_project};

const LIB: &str = r##"use std::io::Read;
use std::sync::atomic::{AtomicI64, Ordering};

static COUNT: AtomicI64 = AtomicI64::new(0);

pub fn add(a: i64, b: i64) -> i64 { a + b }
pub fn int(a: i64) -> i64 { a }
pub fn float(a: f64) -> f64 { a }
pub fn flag(a: bool) -> bool { a }
pub fn text(a: &str) -> String { a.to_string() }
pub fn texts(a: &[String]) -> Vec<String> { a.to_vec() }
pub fn maybe(a: &Option<i64>) -> Option<i64> { *a }
pub fn pairs(a: &[(i64, String)]) -> Vec<(i64, String)> { a.to_vec() }
pub fn deep(a: &Option<(Vec<Option<f64>>, bool)>) -> Option<(Vec<Option<f64>>, bool)> { a.clone() }
pub fn save(text: &str) { assert!(!text.is_empty()); }
pub fn check(text: &str) -> Result<i64, String> {
    text.parse().map_err(|_| "bad pattern".to_string())
}
pub fn nothing() -> Result<(), std::fmt::Error> { Err(std::fmt::Error) }
pub fn first(a: &[i64]) -> i64 { a.first().copied().unwrap_or_else(|| panic!("empty list")) }
pub fn stop() { std::process::abort() }
pub fn leave() { std::process::exit(3) }
pub fn next() -> i64 { COUNT.fetch_add(1, Ordering::Relaxed) + 1 }
pub fn say(text: &str) { print!("{text}") }
pub fn warn(text: &str) { eprintln!("{text}") }
pub fn input() -> String {
    let mut text = String::new();
    std::io::stdin().read_to_string(&mut text).unwrap();
    text
}
pub fn nap(ms: i64) -> i64 { std::thread::sleep(std::time::Duration::from_millis(ms as u64)); ms }
pub fn spin() { loop { std::hint::spin_loop() } }
pub fn pid() -> i64 { std::process::id() as i64 }
pub fn big(size: i64) -> String { "x".repeat(size as usize) }
pub fn version() -> i64 { 2 }
"##;

const CALC: &str = "module Calc
  # Adds two numbers.
  rust def add(a : Int, b : Int = 1) : Int
  rust def int(a : Int) : Int
  rust def float(a : Float) : Float
  rust def flag(a : Bool) : Bool
  rust def text(a : String) : String
  rust def texts(a : Array(String)) : Array(String)
  rust def maybe(a : Int?) : Int?
  rust def pairs(a : Array((Int, String))) : Array((Int, String))
  rust def deep(a : (Array(Float?), Bool)?) : (Array(Float?), Bool)?
  rust def save(text : String)
  rust def check(text : String) : Int raises RustError
  rust def nothing raises RustError
  rust def first(a : Array(Int)) : Int
  rust def stop
  rust def leave
  rust def next : Int
  rust def say(text : String)
  rust def warn(text : String)
  rust def input : String
  rust def nap(ms : Int) : Int
  rust def spin
  rust def pid : Int
  rust def big(size : Int) : String
  rust def version : Int
end
";

const MANIFEST: &str =
    "[package]\nname = \"some-crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n";
const USES: &str = "spin \"calc\", path: \"../rust_calc\"\n";

/// The spin with functions in Rust that all tests use.
fn calc() {
    static READY: OnceLock<()> = OnceLock::new();
    READY.get_or_init(|| {
        // What is already built stays: only a change of the text has to cost time.
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rust_calc");
        for (name, text) in [
            ("Spinfile", "rust \"rust\"\n"),
            ("calc.dzg", CALC),
            ("rust/Cargo.toml", MANIFEST),
            ("rust/src/lib.rs", LIB),
        ] {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if fs::read_to_string(&path).is_ok_and(|known| known == text) {
                continue;
            }
            fs::write(path, text).unwrap();
        }
    });
}

/// An application with these files, it can use the spin `calc`.
fn app(name: &str, files: &[(&str, &str)]) -> PathBuf {
    calc();
    let mut all: Vec<(&str, &[u8])> = vec![("Spinfile", USES.as_bytes())];
    all.extend(files.iter().map(|(name, text)| (*name, text.as_bytes())));
    save_project(&format!("rust_{name}"), &all)
}

/// A project with its own crate.
fn own(name: &str, code: &str, lib: &str) -> PathBuf {
    let files = [
        ("Spinfile", "rust \"rust\"\n"),
        ("a.dzg", code),
        ("rust/Cargo.toml", MANIFEST),
        ("rust/src/lib.rs", lib),
    ];
    save_project(
        &format!("rust_{name}"),
        &files.map(|(name, text)| (name, text.as_bytes())),
    )
}

fn command(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command
        .env_remove("DZYGA_ENV")
        .args(args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn done(process: Child) -> (String, String, i32) {
    let out = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let code = out.status.code().unwrap();
    (text(out.stdout), text(out.stderr), code)
}

fn run(folder: &Path, args: &[&str]) -> (String, String, i32) {
    done(command(folder, args).spawn().unwrap())
}

/// The program prints this and nothing else happens.
#[track_caller]
fn check(name: &str, code: &str, expected: &str) {
    let folder = app(name, &[("a.dzg", code)]);
    let ran = run(&folder, &["run", "a.dzg"]);
    assert_eq!(ran, (expected.into(), String::new(), 0));
}

/// The program prints this and stops with an error at this place and with these words.
#[track_caller]
fn check_stops(name: &str, code: &str, out: &str, place: &str, words: &[&str]) {
    let folder = app(name, &[("a.dzg", code)]);
    let (printed, errors, code) = run(&folder, &["run", "a.dzg"]);
    assert_eq!((&*printed, code), (out, 1), "{errors}");
    assert!(errors.starts_with(place), "{errors}");
    for word in words {
        assert!(errors.contains(word), "no {word:?} in {errors}");
    }
}

/// Nothing has run, and the only error is this.
#[track_caller]
fn check_refused(folder: &Path, args: &[&str], place: &str, words: &[&str]) {
    let (out, errors, code) = run(folder, args);
    assert_eq!((&*out, code), ("", 1), "{errors}");
    assert!(errors.starts_with(place), "{errors}");
    for word in words {
        assert!(errors.contains(word), "no {word:?} in {errors}");
    }
}

/// The text after `name` in the output: the program has printed it before it hangs.
fn read_line(from: &mut impl BufRead) -> String {
    let mut line = String::new();
    from.read_line(&mut line).unwrap();
    line.trim_end().into()
}

// Calls and values

#[test]
fn call() {
    check("call", "puts Calc.add(2, 3)\nputs Calc.add(2)", "5\n3\n");
}

#[test]
fn there_and_back() {
    let code = "puts Calc.int(-5) == -5
puts Calc.int(9_223_372_036_854_775_807) == 9_223_372_036_854_775_807
puts Calc.float(1.5) == 1.5
puts Calc.flag(true) == true
puts Calc.text(\"Аня\") == \"Аня\"
puts Calc.text(\"\") == \"\"
puts Calc.texts([\"a\", \"\"]) == [\"a\", \"\"]
none : Array(String) = []
puts Calc.texts(none) == none
puts Calc.maybe(nil) == nil
puts Calc.maybe(7) == 7
puts Calc.pairs([(1, \"a\")]) == [(1, \"a\")]
puts Calc.deep(([nil, 2.5], false)) == ([nil, 2.5], false)
puts Calc.deep(nil) == nil
";
    check("there_and_back", code, &"true\n".repeat(13));
}

#[test]
fn copies() {
    // The array that has come back is another one.
    let code = "a = [\"a\"]\nb = Calc.texts(a)\nb << \"b\"\nputs a\nputs b\n";
    check("copies", code, "[\"a\"]\n[\"a\", \"b\"]\n");
}

#[test]
fn no_result() {
    check("no_result", "Calc.save(\"a\")\nputs 1", "1\n");
}

/// Both sides write more than any socket takes at once.
#[test]
fn big_values() {
    let code = "text = \"x\" * 40_000_000
puts Calc.text(text).size
puts Calc.big(300_000_000).size
";
    let words = ["`big`", "256 MB"];
    check_stops("big_values", code, "40000000\n", "a.dzg:3:6: ", &words);
}

#[test]
fn many_calls() {
    let code = "sum = 0\nfor i in 1..20_000\n  sum = Calc.add(sum, i)\nend\nputs sum\n";
    check("many_calls", code, "200010000\n");
}

/// A dynamic file can give anything.
#[test]
fn wrong_value_from_a_dynamic_file() {
    let files = [
        ("a.dzg", "puts call_it\n"),
        ("b.dzg", "# dynamic\ndef call_it\n  Calc.texts([1])\nend\n"),
    ];
    let folder = app("dynamic", &files);
    check_refused_at_run(&folder, "b.dzg:3:");
}

#[track_caller]
fn check_refused_at_run(folder: &Path, place: &str) {
    let (_, errors, code) = run(folder, &["run", "a.dzg"]);
    assert!(errors.starts_with(place), "{errors}");
    assert_eq!(code, 1);
}

// Errors

#[test]
fn error() {
    let code = "begin
  puts Calc.check(\"12\")
  puts Calc.check(\"x\")
rescue error : RustError
  puts error.message
end
begin
  Calc.nothing
rescue error : RustError
  puts 1
end
";
    check("error", code, "12\nbad pattern\n1\n");
}

#[test]
fn nobody_caught_the_error() {
    let code = "puts 1\nputs Calc.check(\"x\")\n";
    let words = ["RustError", "bad pattern"];
    check_stops("nobody_caught", code, "1\n", "a.dzg:2:6: ", &words);
}

#[test]
fn panic() {
    let code = "puts Calc.first([4])\nputs Calc.first([])\n";
    let words = ["`first`", "empty list", "src/lib.rs:"];
    check_stops("panic", code, "4\n", "a.dzg:2:6: ", &words);
}

#[test]
fn end_of_the_process() {
    check_stops("abort", "Calc.stop\n", "", "a.dzg:1:1: ", &["`stop`"]);
    let words = ["`leave`", "exit status: 3"];
    check_stops("exit", "Calc.leave\n", "", "a.dzg:1:1: ", &words);
}

/// Both are ordinary errors with a name, and the crate works after them.
#[test]
fn rescue_of_a_fall() {
    let code = "begin
  puts Calc.first([])
rescue error : PanicError
  puts error.message.start_with?(\"`first` in Rust: empty list\")
end
begin
  Calc.stop
rescue error : CodeError
  puts error.message.start_with?(\"`stop` in Rust\")
end
puts Calc.next
";
    check("rescue", code, "true\ntrue\n1\n");
}

const WORKER: &str = "actor Worker
  def next : Int
    Calc.next
  end
  def fail : Int
    Calc.first([])
  end
  def stop
    Calc.stop
  end
end
";

/// `static` in Rust lives through `panic!`, but not through the end of the process.
#[test]
fn actor_after_a_fall() {
    let code = "worker = Worker.spawn
puts worker.next
puts worker.next
puts (worker.fail rescue 0)
puts worker.next
worker.stop rescue nil
puts worker.next
";
    let folder = app("actor", &[("worker.dzg", WORKER), ("a.dzg", code)]);
    let (out, errors, code) = run(&folder, &["run", "a.dzg"]);
    assert_eq!((&*out, code), ("1\n2\n0\n3\n1\n", 0), "{errors}");
}

// Time

const SLOW: &str = "actor Slow
  def nap(ms : Int) : Int
    Calc.nap(ms)
  end
  def add : Int
    Calc.add(1)
  end
end
";

/// The one who waits goes on in time, and the call ends later. Another actor waits for its turn.
#[test]
fn longer_than_the_limit() {
    let code = "slow = Slow.spawn
other = Slow.spawn
begin
  puts slow.within(1.seconds).nap(1500)
rescue error : ActorTimeout
  puts \"late\"
end
puts Calc.next
puts other.add
puts slow.add
puts Calc.next
";
    let start = Instant::now();
    let folder = app("limit", &[("slow.dzg", SLOW), ("a.dzg", code)]);
    let (out, errors, code) = run(&folder, &["run", "a.dzg"]);
    assert_eq!((&*out, code), ("late\n1\n2\n2\n2\n", 0), "{errors}");
    assert!(start.elapsed() < LIMIT);
}

#[test]
fn several_actors() {
    let code = "slow = [Slow.spawn, Slow.spawn, Slow.spawn]
futures = slow.map { |one| one.async.nap(20) }
puts futures.map { |one| one.await }
";
    let folder = app("several", &[("slow.dzg", SLOW), ("a.dzg", code)]);
    let ran = run(&folder, &["run", "a.dzg"]);
    assert_eq!(ran, ("[20, 20, 20]\n".into(), String::new(), 0));
}

// Input, output and the process

#[test]
fn order_of_output() {
    let code = "puts 1\nCalc.say(\"2\\n\")\nputs 3\nCalc.say(\"4\")\nputs 5\n";
    check("order", code, "1\n2\n3\n45\n");
}

#[test]
fn input_is_for_the_program() {
    let code = "puts Calc.input == \"\"\nputs (gets rescue nil)\n";
    let folder = app("input", &[("a.dzg", code)]);
    let mut command = command(&folder, &["run", "a.dzg"]);
    let mut process = command.stdin(Stdio::piped()).spawn().unwrap();
    process.stdin.take().unwrap().write_all(b"line\n").unwrap();
    assert_eq!(done(process), ("true\nline\n".into(), String::new(), 0));
}

#[test]
fn no_process_after_the_end() {
    let ends = [
        ("", 0),
        ("exit 4", 4),
        ("Calc.first([])", 1),
        ("a = [1]\nputs 1 / (a.size - 1)", 1),
    ];
    for (i, (end, code)) in ends.into_iter().enumerate() {
        let text = format!("puts Calc.pid\n{end}\n");
        let folder = app(&format!("end_{i}"), &[("a.dzg", &text)]);
        let (out, errors, got) = run(&folder, &["run", "a.dzg"]);
        assert_eq!(got, code, "{errors}");
        check_gone(&[out.trim().parse().unwrap()]);
    }
}

/// The program that is now in the middle of a call, and the number of the process of the crate.
fn in_a_call(name: &str, more: &str) -> (Running, u32) {
    let code = format!("{more}\nputs Calc.pid\nCalc.spin\n");
    let folder = app(name, &[("a.dzg", &code)]);
    let mut process = Running(command(&folder, &["run", "a.dzg"]).spawn().unwrap());
    let mut out = BufReader::new(process.0.stdout.take().unwrap());
    let pid = read_line(&mut out).parse().unwrap();
    (process, pid)
}

#[test]
fn killed_in_a_call() {
    let (mut process, pid) = in_a_call("killed", "");
    kill("KILL", process.0.id());
    process.0.wait().unwrap();
    check_gone(&[pid]);
}

#[test]
fn ctrl_c_in_a_call() {
    let (mut process, pid) = in_a_call("ctrl_c", "");
    kill("INT", process.0.id());
    assert!(!process.0.wait().unwrap().success());
    check_gone(&[pid]);
}

/// Actors stop as usual and can call Rust again.
#[test]
fn signal_with_on_stop() {
    let actor = "actor A
  def a : Int
    1
  end
  def on_stop
    Log.info(\"stop #{Calc.next}\")
  end
end
one = A.spawn
one.a";
    let (mut process, pid) = in_a_call("on_stop", actor);
    kill("TERM", process.0.id());
    let mut errors = String::new();
    let mut from = process.0.stderr.take().unwrap();
    from.read_to_string(&mut errors).unwrap();
    assert_eq!(errors, "[info] stop 1\n");
    assert_eq!(process.0.wait().unwrap().code(), Some(143));
    check_gone(&[pid]);
}

// Building

/// The crate has an error, so nothing runs. After that the first line is wrong in three ways.
#[test]
fn errors_of_the_crate() {
    let code = "puts 1\nrust def add(a : Int) : Int\n";
    let folder = own("errors", code, "pub fn add(a: i64) -> i64 { a + b }\n");
    let run = ["run", "a.dzg"];
    check_refused(&folder, &run, "error", &["cannot find value `b`", "lib.rs"]);
    for lib in [
        "",
        "fn add(a: i64) -> i64 { a }",
        "pub fn add(a: i64) -> String { a.to_string() }",
    ] {
        fs::write(folder.join("rust/src/lib.rs"), lib).unwrap();
        // `rustc` can warn about its code before that.
        let need = ["a.dzg:2:1: ", "`pub fn add(a: i64) -> i64`", "rust def add"];
        check_refused(&folder, &run, "", &need);
    }
}

/// `cargo` is not in `PATH`.
#[test]
fn no_cargo() {
    let folder = app("no_cargo", &[("a.dzg", "puts Calc.add(1)\n")]);
    let ran = |args: &[&str]| {
        let mut command = command(&folder, args);
        done(command.env("PATH", "/nowhere").spawn().unwrap())
    };
    let (out, errors, code) = ran(&["run", "a.dzg"]);
    assert_eq!((&*out, code), ("", 1));
    assert!(errors.contains("https://rustup.rs"), "{errors}");
    assert!(errors.contains("Rust"), "{errors}");
    // These commands run nothing. `check` lists calls with `!`, there are none.
    assert_eq!(ran(&["check", "a.dzg"]), (String::new(), String::new(), 0));
    let (out, errors, code) = ran(&["doc", "Calc.add"]);
    assert_eq!((&*errors, code), ("", 0));
    assert!(out.contains("Adds two numbers."), "{out}");
    // Without `rust def` nobody needs it.
    let folder = own("without", "puts 1\n", "");
    let mut command = command(&folder, &["run", "a.dzg"]);
    let process = command.env("PATH", "/nowhere").spawn().unwrap();
    assert_eq!(done(process), ("1\n".into(), String::new(), 0));
}

#[test]
fn no_crate_in_the_spinfile() {
    let code = "puts 1\nrust def add(a : Int) : Int\n";
    let need = ["`rust \"rust\"`"];
    for (name, files) in [
        ("no_command", &[("Spinfile", ""), ("a.dzg", code)][..]),
        ("no_spinfile", &[("a.dzg", code)][..]),
    ] {
        let folder = app(name, files);
        if files.len() == 1 {
            fs::remove_file(folder.join("Spinfile")).unwrap();
        }
        check_refused(&folder, &["run", "a.dzg"], "a.dzg:2:1: ", &need);
    }
}

#[test]
fn folder_of_the_crate() {
    let files = |spinfile: &'static str| {
        [
            ("app/Spinfile", spinfile.as_bytes()),
            ("app/a.dzg", b"puts 1\n"),
            ("app/rust/Cargo.toml", MANIFEST.as_bytes()),
            ("app/empty/a.txt", b""),
            ("out/Cargo.toml", MANIFEST.as_bytes()),
        ]
    };
    let run = ["run", "a.dzg"];
    let right = save_project("rust_folder", &files("rust \"rust\"\n"));
    let ran = self::run(&right.join("app"), &run);
    assert_eq!(ran, ("1\n".into(), String::new(), 0));
    symlink(right.join("out"), right.join("app/link")).unwrap();
    for (path, words) in [
        ("no", "there is no folder `no`"),
        ("empty", "`Cargo.toml`"),
        ("../out", "outside"),
        ("link", "outside"),
        ("/", "outside"),
    ] {
        fs::write(right.join("app/Spinfile"), format!("rust \"{path}\"\n")).unwrap();
        check_refused(&right.join("app"), &run, "Spinfile:1:6: ", &[words]);
    }
    // The folder is there, but the names of its crate cannot get into the text for `cargo`.
    let code = "rust def add(a : Int) : Int\n";
    let folder = own("no_name", code, "");
    fs::write(
        folder.join("rust/Cargo.toml"),
        "[package]\nname = \"a\\nb\"\n",
    )
    .unwrap();
    check_refused(&folder, &run, "Spinfile:1:6: ", &["`name`"]);
}

/// Two programs start at once, and nothing is built yet.
#[test]
fn two_at_once() {
    let code = "rust def add(a : Int) : Int\nputs add(1)\n";
    let folder = own("two_at_once", code, "pub fn add(a: i64) -> i64 { a + 1 }\n");
    let start = || command(&folder, &["run", "a.dzg"]).spawn().unwrap();
    let both = [start(), start()];
    for process in both {
        let (out, _, code) = done(process);
        assert_eq!((&*out, code), ("2\n", 0));
    }
}

#[test]
fn two_crates() {
    let code = "rust def version : Int\nputs version\nputs Calc.version\n";
    let folder = own("two_crates", code, "pub fn version() -> i64 { 1 }\n");
    calc();
    fs::write(folder.join("Spinfile"), format!("rust \"rust\"\n{USES}")).unwrap();
    let ran = run(&folder, &["run", "a.dzg"]);
    assert_eq!(ran, ("1\n2\n".into(), String::new(), 0));
}

// Other commands

#[test]
fn dzyga_test() {
    let tests = "def twice(a : Int) : Int
  ensures result == a * 2
  Calc.add(a, a)
end

def add(a : Int) : Int
  Calc.add(a)
end

def next(a : Int) : Int
  ensures result > a
  add(a)
end

class Box
  size : Int
  invariant size < 5

  def grow : Int
    Calc.say(\"grew\")
    Calc.add(size)
  end
end

test \"calls\" do
  Calc.say(\"from rust\")
  Calc.warn(\" and more\")
  assert twice(2) == 5
end

test \"has its own process\" do
  assert Calc.next == 1
end

test \"has its own process too\" do
  assert Calc.next == 1
end

test \"replaces it\" do
  stub Calc.add(a : Int, b : Int) : Int
    100
  end
  assert Calc.add(1) == 100
end
";
    let folder = app("test", &[("a.dzg", tests)]);
    let (out, errors, code) = run(&folder, &["test"]);
    assert_eq!((&*errors, code), ("", 1), "{out}");
    let lines = [
        "contract twice: not checked, it calls Rust",
        "contract next: not checked, it calls Rust",
        "from rust and more",
        "Tests: 4, failed: 1",
    ];
    for line in lines {
        assert!(out.contains(line), "no {line:?} in {out}");
    }
    // Methods of a class with `invariant` are not called either.
    assert!(!out.contains("grew"), "{out}");
}

/// The command kills the process with a test that lasts too long, and its crate goes with it.
#[test]
fn test_that_hangs() {
    let code = "test \"hangs\", timeout: 1 do\n  puts \"pid #{Calc.pid} \"\n  Calc.spin\nend\n";
    let folder = app("hangs", &[("a.dzg", code)]);
    let (out, errors, code) = run(&folder, &["test"]);
    assert_eq!((&*errors, code), ("", 1));
    let (_, pid) = out.split_once("pid ").unwrap_or_else(|| panic!("{out}"));
    let pid = pid.split_whitespace().next().unwrap();
    check_gone(&[pid.parse().unwrap()]);
}

#[test]
fn console() {
    let folder = app("console", &[("a.dzg", "")]);
    let mut command = command(&folder, &["console"]);
    let mut process = command.stdin(Stdio::piped()).spawn().unwrap();
    let input = "Calc.next\nCalc.next\nrust def f : Int\nCalc.first([])\nCalc.next\n";
    let mut to = process.stdin.take().unwrap();
    to.write_all(input.as_bytes()).unwrap();
    drop(to);
    let (out, errors, code) = done(process);
    assert_eq!((&*out, code), ("=> 1\n=> 2\n=> 3\n", 0), "{errors}");
    assert!(errors.contains("only allowed in files"), "{errors}");
    assert!(errors.contains("empty list"), "{errors}");
}

#[test]
fn build() {
    let folder = app("build", &[("a.dzg", "x = 1\nputs Calc.add(x)\n")]);
    let place = "a.dzg:2:6: not supported yet";
    check_refused(&folder, &["build", "a.dzg"], place, &[]);
    assert!(!folder.join("a").exists());
}

/// `cargo` can put anything there.
#[test]
fn target_is_not_searched() {
    let folder = own("target", "puts 1\n", "");
    fs::create_dir_all(folder.join("rust/target")).unwrap();
    fs::write(folder.join("rust/target/b.dzg"), "nmae = (").unwrap();
    for args in [&["check"][..], &["fmt", "--check"]] {
        assert_eq!(run(&folder, args), (String::new(), String::new(), 0));
    }
    // Without a crate nearby it is an ordinary folder.
    fs::remove_file(folder.join("rust/Cargo.toml")).unwrap();
    fs::write(folder.join("Spinfile"), "").unwrap();
    assert_eq!(run(&folder, &["check"]).2, 1);
}

/// The value of a contract cannot depend on the world outside.
#[test]
fn contract_cannot_call_it() {
    let code = "def f(a : Int) : Int\n  requires Calc.add(a) > 1\n  a\nend\nputs f(5)\n";
    let folder = app("contract", &[("a.dzg", code)]);
    check_refused(&folder, &["run", "a.dzg"], "a.dzg:2:12: ", &["calls Rust"]);
}

/// Other places where code runs in its own way.
#[test]
fn other_places() {
    let code = "SUM = Calc.add(40, 2)
shared Hits : Table(String, Int)
class Lazy
  lazy value : Int = Calc.add(1)
end
puts SUM
puts [1, 2, 3].parallel_map(limit: 2) { |x| Calc.add(x) }
Hits[\"a\"] = 1
Hits.update(\"a\") { |n| Calc.add(n ?? 0) }
puts Hits[\"a\"]
puts Lazy.new.value
";
    check("places", code, "42\n[2, 3, 4]\n2\n2\n");
    // The code that a macro gives is ordinary.
    let folder = own(
        "quote",
        "macro m\n  quote\n    rust def one : Int\n  end\nend\nm\nputs one\n",
        "pub fn one() -> i64 { 1 }\n",
    );
    let ran = run(&folder, &["run", "a.dzg"]);
    assert_eq!(ran, ("1\n".into(), String::new(), 0));
    let code = "macro m\n  Calc.add(1)\n  quote\n    puts 1\n  end\nend\nm\n";
    let folder = app("macro", &[("a.dzg", code)]);
    check_refused(&folder, &["run", "a.dzg"], "a.dzg:2:3: ", &["macro"]);
}

#[test]
fn patch() {
    let patch =
        "patch Calc\n  def add(a : Int, b : Int = 1) : Int\n    original * 10\n  end\nend\n";
    let folder = app(
        "patch",
        &[("patches/a.dzg", patch), ("a.dzg", "puts Calc.add(2)\n")],
    );
    let done = |args: &[&str]| {
        let out = command(&folder, args).output().unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (text(out.stdout), text(out.stderr), out.status.code())
    };
    assert_eq!(done(&["install"]).2, Some(0));
    let (out, errors, code) = done(&["run", "a.dzg"]);
    assert_eq!((&*out, code), ("30\n", Some(0)), "{errors}");
    // A draft calls the function in Rust, its code cannot be copied.
    fs::remove_file(folder.join("patches/a.dzg")).unwrap();
    assert_eq!(done(&["patch", "calc", "Calc.add"]).0, "patches/calc.dzg\n");
    let draft = "patch Calc\n  # Adds two numbers.\n  def add(a : Int, b : Int = 1) : Int\n    original\n  end\nend\n";
    let text = fs::read_to_string(folder.join("patches/calc.dzg")).unwrap();
    assert_eq!(text, draft);
    let (out, errors, code) = done(&["run", "a.dzg"]);
    assert_eq!((&*out, code), ("3\n", Some(0)), "{errors}");
}

/// The struct itself does not go there, but its value does.
#[test]
fn struct_of_one_value() {
    let code = "struct OrderId(Int)\nputs OrderId.new(Calc.add(OrderId.new(5).value))\n";
    check("one_value", code, "6\n");
    let code = "struct OrderId(Int)\nmodule Own\n  rust def add(id : OrderId) : Int\nend\n";
    let folder = own("one_value_type", code, "pub fn add(a: i64) -> i64 { a }\n");
    check_refused(
        &folder,
        &["run", "a.dzg"],
        "a.dzg:3:21: ",
        &["`OrderId` cannot be passed to Rust"],
    );
}

#[test]
fn second_name_of_a_type() {
    let code = "type Num = Int\nmodule Own\n  type Nums = Array(Num)\n  \
                rust def add(a : Num) : Num\n  rust def all(a : Nums) : Nums\nend\n\
                puts Own.add(1), Own.all([2])\n";
    let lib =
        "pub fn add(a: i64) -> i64 { a + 1 }\npub fn all(a: &[i64]) -> Vec<i64> { a.to_vec() }\n";
    let folder = own("type_names", code, lib);
    let out = command(&folder, &["run", "a.dzg"]).output().unwrap();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "2\n[2]\n", "{errors}");
}
