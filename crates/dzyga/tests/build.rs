//! `dzyga build`: the command itself, and compiled programs next to the interpreter.
//! These tests need `clang`.

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

mod common;

use common::save_project;

/// Exit code, output and errors.
type Outcome = (Option<i32>, String, String);

fn outcome(out: Output) -> Outcome {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn command(folder: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.args(args).current_dir(folder);
    command
}

fn dzyga(folder: &Path, args: &[&str]) -> Outcome {
    outcome(command(folder, args).output().unwrap())
}

fn with_clang(folder: &Path, clang: impl AsRef<OsStr>, args: &[&str]) -> Outcome {
    let out = command(folder, args).env("DZYGA_CLANG", clang).output();
    outcome(out.unwrap())
}

/// Runs a compiled program from this folder.
fn program(folder: &Path, name: &str) -> Outcome {
    let out = Command::new(folder.join(name)).current_dir(folder).output();
    outcome(out.unwrap())
}

fn done(output: &str) -> Outcome {
    (Some(0), output.into(), String::new())
}

fn files(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

/// A new folder with the program in `a.dzg`.
fn save(name: &str, source: &str) -> PathBuf {
    save_project(&format!("build_{name}"), &[("a.dzg", source.as_bytes())])
}

/// Runs the program both ways, checks that nothing differs and gives what came out.
#[track_caller]
fn same(name: &str, source: &str) -> Outcome {
    let folder = save(name, source);
    let built = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(built, done(""), "is `clang` installed?\n{source}");
    let compiled = program(&folder, "a");
    compare(&compiled, &dzyga(&folder, &["run", "a.dzg"]), source);
    compiled
}

#[track_caller]
fn compare(compiled: &Outcome, interpreted: &Outcome, source: &str) {
    assert_eq!(compiled, interpreted, "compiled and interpreted\n{source}");
}

#[test]
#[should_panic(expected = "compiled and interpreted\nputs 1\n  left: (Some(0), \"2")]
fn comparison_shows_the_difference() {
    compare(&done("2\n"), &done("1\n"), "puts 1");
}

/// Both ways the program panics with this reason at this place of `a.dzg`.
#[track_caller]
fn same_panic(name: &str, source: &str, place: &str, reason: &str) {
    let (code, _, errors) = same(name, source);
    assert_eq!(code, Some(1), "{source}");
    let start = format!("a.dzg:{place}: panic: {reason}");
    assert!(errors.starts_with(&start), "{errors}");
}

/// The build fails with exactly these errors: a place and a part of the text.
#[track_caller]
fn check_errors(name: &str, source: &str, expected: &[(&str, &str)]) {
    let folder = save(name, source);
    let (code, output, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""), "{source}\n{errors}");
    let lines: Vec<&str> = errors.lines().collect();
    let found = lines.iter().filter(|line| line.starts_with("a.dzg:"));
    let found: Vec<&&str> = found.collect();
    assert_eq!(found.len(), expected.len(), "{source}\n{errors}");
    for (line, (place, text)) in found.iter().zip(expected) {
        assert!(line.starts_with(&format!("a.dzg:{place}: ")), "{errors}");
        assert!(line.contains(text), "{errors}");
    }
    assert_eq!(files(&folder), ["a.dzg"]);
}

fn repo(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path)
}

// The command

#[test]
fn builds_the_example() {
    let folder = save_project("build_example", &[("empty", b"")]);
    let example = repo("examples/numbers.dzg");
    let built = dzyga(&folder, &["build", example.to_str().unwrap()]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/numbers.out")).unwrap();
    assert_eq!(program(&folder, "numbers"), done(&expected));
    let interpreted = dzyga(&folder, &["run", example.to_str().unwrap()]);
    assert_eq!(interpreted, done(&expected));
}

#[test]
fn benchmarks_give_their_answers() {
    let folder = save_project("build_bench", &[("empty", b"")]);
    std::thread::scope(|scope| {
        for name in ["fib", "collatz", "mandelbrot"] {
            let folder = &folder;
            scope.spawn(move || {
                let source = repo(&format!("bench/{name}.dzg"));
                let built = dzyga(folder, &["build", source.to_str().unwrap()]);
                assert_eq!(built, done(""));
                let expected = fs::read_to_string(repo(&format!("bench/{name}.out"))).unwrap();
                assert_eq!(program(folder, name), done(&expected));
            });
        }
    });
}

#[test]
fn own_path() {
    let folder = save("own_path", "puts 1");
    fs::create_dir(folder.join("out")).unwrap();
    let built = dzyga(&folder, &["build", "-o", "out/app", "a.dzg"]);
    assert_eq!(built, done(""));
    assert_eq!(files(&folder), ["a.dzg", "out"]);
    assert_eq!(files(&folder.join("out")), ["app"]);
    assert_eq!(program(&folder, "out/app"), done("1\n"));
}

#[test]
fn failed_build_keeps_the_old_program() {
    let folder = save("old_program", "puts 1");
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    fs::write(folder.join("a.dzg"), "puts 1 + true").unwrap();
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]).0, Some(1));
    assert_eq!(program(&folder, "a"), done("1\n"));
    fs::write(folder.join("a.dzg"), "puts 2").unwrap();
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert_eq!(program(&folder, "a"), done("2\n"));
    assert_eq!(files(&folder), ["a", "a.dzg"]);
}

#[test]
fn program_does_not_need_its_source() {
    let folder = save("no_source", "puts 1 / 0");
    let interpreted = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    fs::remove_file(folder.join("a.dzg")).unwrap();
    let compiled = program(&folder, "a");
    assert_eq!(compiled, interpreted);
    assert!(compiled.2.contains("puts 1 / 0"), "{}", compiled.2);
}

#[test]
fn warning_does_not_stop_the_build() {
    let folder = save("warning", "n = 5\nfor n in 1..2\n  puts n\nend");
    let (code, output, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(0), ""));
    assert!(errors.starts_with("a.dzg:2:1: "), "{errors}");
    assert_eq!(program(&folder, "a"), done("1\n2\n"));
}

#[test]
fn wrong_options() {
    let folder = save("wrong_options", "puts 1");
    fs::write(folder.join("prog"), "puts 1").unwrap();
    for (args, problem) in [
        (&["build"][..], "no file to build"),
        (&["build", "-o"], "no path after `-o`"),
        (&["build", "--fast", "a.dzg"], "unknown option `--fast`"),
        (&["build", "a.dzg", "b.dzg"], "`b.dzg` is extra"),
        (&["build", "prog"], "`-o PATH`"),
    ] {
        let (code, output, errors) = dzyga(&folder, args);
        assert_eq!((code, &*output), (Some(2), ""), "{args:?}");
        let first = errors.lines().next().unwrap();
        assert!(
            first.starts_with("dzyga: ") && first.contains(problem),
            "{errors}"
        );
        assert!(
            errors.contains("dzyga build [-o PATH] FILE.dzg"),
            "{errors}"
        );
        assert_eq!(files(&folder), ["a.dzg", "prog"], "{args:?}");
    }
    assert_eq!(fs::read_to_string(folder.join("prog")).unwrap(), "puts 1");
}

#[test]
fn place_for_the_result_is_taken() {
    let folder = save("taken", "puts 1");
    fs::create_dir(folder.join("out")).unwrap();
    for path in ["out", "a.dzg", "./a.dzg"] {
        let (code, output, errors) = dzyga(&folder, &["build", "-o", path, "a.dzg"]);
        assert_eq!((code, &*output), (Some(1), ""), "{path}");
        assert!(errors.contains(&format!("`{path}`")), "{errors}");
    }
    assert_eq!(files(&folder), ["a.dzg", "out"]);
    assert_eq!(files(&folder.join("out")), [""; 0]);
    assert_eq!(fs::read_to_string(folder.join("a.dzg")).unwrap(), "puts 1");
}

#[test]
fn result_folder_does_not_exist() {
    let folder = save("no_folder", "puts 1");
    let (code, _, errors) = dzyga(&folder, &["build", "-o", "no/app", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("no/app"), "{errors}");
}

#[test]
fn no_such_file() {
    let folder = save("no_file", "puts 1");
    let (code, output, errors) = dzyga(&folder, &["build", "missing.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.contains("missing.dzg"), "{errors}");
}

#[test]
fn clang_does_not_start() {
    let folder = save("no_clang", "puts 1");
    let (code, output, errors) = with_clang(&folder, "/missing/clang", &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.contains("`/missing/clang`"), "{errors}");
    assert!(
        errors.contains("nstall") && errors.contains("DZYGA_CLANG"),
        "{errors}"
    );
    assert_eq!(files(&folder), ["a.dzg"]);
    // The rest of the commands do not need it.
    assert_eq!(
        with_clang(&folder, "/missing/clang", &["run", "a.dzg"]),
        done("1\n")
    );
}

#[test]
#[cfg(unix)]
fn clang_fails() {
    use std::os::unix::fs::PermissionsExt;

    let folder = save("broken_clang", "puts 1");
    let clang = folder.join("clang");
    fs::write(&clang, "#!/bin/sh\necho broken >&2\nexit 1\n").unwrap();
    fs::set_permissions(&clang, fs::Permissions::from_mode(0o755)).unwrap();
    let (code, output, errors) = with_clang(&folder, &clang, &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.ends_with("broken\n"), "{errors}");
    assert_eq!(files(&folder), ["a.dzg", "clang"]);
}

// What the build checks

#[test]
fn not_supported_yet() {
    for (i, (source, place, what)) in [
        ("items = [1, 2]", "1:9", "an array"),
        ("name = \"a\"", "1:1", "a string"),
        ("LIMIT = \"a\"\nputs LIMIT", "1:1", "constant `LIMIT`"),
        ("LIMIT = nil", "1:1", "`nil`"),
        ("x = nil", "1:1", "`nil`"),
        ("exit 1", "1:1", "`exit`"),
        ("puts ARGS", "1:6", "`ARGS`"),
        ("loop do\n  break\nend", "1:1", "a call with a block"),
        ("f = ->(x) { 1 }", "1:5", "a lambda"),
        ("puts \"a\".size", "1:6", "method `size` of a string"),
        ("puts 5.to_s", "1:6", "method `to_s`"),
        ("puts (1, 2)", "1:6", "a tuple"),
        ("puts gets()", "1:6", "`gets`"),
        ("puts dbg(1)", "1:6", "`dbg`"),
        ("a, b = nil", "1:1", "unpacking"),
        ("x = 5 ?? 2", "1:5", "a check for `nil`"),
        ("x = 1\nx.name = 2", "2:1", "changing a field"),
        ("x = [*5]", "1:6", "`*` before a value"),
        ("case 5\nin 5\n  puts 1\nend", "2:4", "`case`"),
        ("begin\nrescue e : Error\nend", "", "handling errors here"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("unsupported_{i}"), source);
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{source}");
        let found = errors.lines().any(|line| {
            line.starts_with(&format!("a.dzg:{place}"))
                && line.contains(&format!(": not supported yet: {what}"))
        });
        assert!(found, "{source}\n{errors}");
    }
}

#[test]
fn errors_and_objects_are_not_supported() {
    let source = "error Wrong\nend\ndef f : Int raises Wrong\n  raise Wrong.new\nend\n\
                  begin\n  puts try f()\nrescue e : Wrong\n  puts 1\nend";
    let folder = save("raise", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.contains("a.dzg:4:3: not supported yet: "),
        "{errors}"
    );

    let source = "class Point\n  x : Int\nend\npoint = Point.new(x: 1)";
    let folder = save("object", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.contains("a.dzg:4:9: not supported yet: "),
        "{errors}"
    );
}

#[test]
fn several_places() {
    let expected = [("1:5", "an array"), ("2:5", "symbol `:ok`")];
    check_errors("several", "x = [1, 2]\ny = :ok", &expected);
}

#[test]
fn types_in_the_signature() {
    let expected = [("1:14", "type `String`")];
    check_errors(
        "string_param",
        "def f(name : String)\nend\nf(\"a\")",
        &expected,
    );
    let expected = [("1:9", "type `Int?`")];
    check_errors(
        "optional_result",
        "def f : Int?\n  5\nend\nx = f()",
        &expected,
    );
}

#[test]
fn dynamic_file() {
    let source = "# dynamic\nputs 1";
    check_errors(
        "dynamic",
        source,
        &[("1:1", "not supported yet: dynamic files")],
    );
}

#[test]
fn only_reachable_code_matters() {
    let output = |source, name| same(name, source).1;
    let source = "def title : String\n  \"a\"\nend\nputs 1";
    assert_eq!(output(source, "extra_function"), "1\n");
    let source = "test \"list\" do\n  assert [1].size == 1\nend\nputs 1";
    assert_eq!(output(source, "with_tests"), "1\n");
    let source = "def a : Int\n  b()\nend\ndef b : Int\n  x = [1]\n  2\nend\nputs a()";
    check_errors("through_a_function", source, &[("5:7", "an array")]);
}

#[test]
fn names_are_checked_everywhere() {
    let folder = save("typo", "def extra : Int\n  wrong\nend\nputs 1");
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(errors.starts_with("a.dzg:2:3: "), "{errors}");
    assert_eq!(files(&folder), ["a.dzg"]);
}

#[test]
fn types_are_checked_only_in_build() {
    let source = "x : Float = 1 + 2\nputs x";
    check_errors("only_build", source, &[("1:13", "write `.to_f`")]);
    let folder = save("only_build", source);
    assert_eq!(dzyga(&folder, &["run", "a.dzg"]), done("3\n"));
    let expected = [("1:5", "`Int` and `Bool`"), ("2:11", "expected `Int`")];
    check_errors("two_types", "x = 1 + true\ny : Int = 1.5", &expected);
}

#[test]
fn project_of_several_files() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        (
            "main.dzg",
            b"puts twice(4)\nputs twice(9223372036854775807)",
        ),
        ("lib/twice.dzg", b"def twice(n : Int) : Int\n  n * 2\nend"),
    ];
    let folder = save_project("build_of_a_project", files);
    assert_eq!(dzyga(&folder, &["build", "main.dzg"]), done(""));
    let compiled = program(&folder, "main");
    assert_eq!(compiled, dzyga(&folder, &["run", "main.dzg"]));
    assert_eq!(compiled.1, "8\n");
    assert!(
        compiled.2.starts_with("lib/twice.dzg:2:3: "),
        "{}",
        compiled.2
    );
}

// The same as in the interpreter

const INT_MIN: &str = "(-9223372036854775807 - 1)";

/// Operands get to the operation through a function, so `clang` cannot compute it in advance.
const HIDE: &str = "def int(n : Int) : Int\n  n\nend\ndef num(n : Float) : Float\n  n\nend\n";

#[test]
fn all_operations_with_int() {
    let numbers = [
        "0",
        "1",
        "-1",
        "7",
        "-7",
        "3",
        "-3",
        "9223372036854775807",
        INT_MIN,
    ];
    let operators = [
        "+", "-", "*", "/", "%", "+%", "-%", "*%", "&", "|", "^", "<<", ">>", "==", "!=", "<",
        "<=", ">", ">=", "<=>",
    ];
    let value = |text: &str| match text {
        INT_MIN => i128::from(i64::MIN),
        text => text.parse().unwrap(),
    };
    let mut source = HIDE.to_string();
    for a in numbers {
        for b in numbers {
            for op in operators {
                let (x, y) = (value(a), value(b));
                let wide = match op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" | "%" if y == 0 => continue,
                    "/" => x / y,
                    "<<" | ">>" if y < 0 => continue,
                    "<<" if y > 7 && x != 0 => continue,
                    "<<" => x << y.min(7),
                    _ => 0,
                };
                if i64::try_from(wide).is_ok() {
                    source += &format!("puts int({a}) {op} int({b})\n");
                }
            }
        }
        let methods = if a == INT_MIN {
            ""
        } else {
            "puts(-int(N))\nputs int(N).abs\n"
        };
        source += &format!("{methods}puts ~int(N)\nputs int(N).to_f\n").replace('N', a);
    }
    let (code, output, _) = same("all_int", &source);
    assert_eq!(code, Some(0));
    assert!(output.lines().count() > 1300, "{}", output.lines().count());
}

#[test]
fn all_operations_with_float() {
    let numbers = [
        "0.0",
        "-0.0",
        "0.1",
        "-2.5",
        "1e16",
        "5e-324",
        "1.7976931348623157e308",
        "2.5",
        "-0.5",
    ];
    let operators = [
        "+", "-", "*", "/", "%", "==", "!=", "<", "<=", ">", ">=", "<=>",
    ];
    let mut source = HIDE.to_string();
    for a in numbers {
        for b in numbers {
            for op in operators {
                let (x, y): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
                let result = match op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" => x / y,
                    "%" => x % y,
                    _ => 0.0,
                };
                if result.is_finite() {
                    source += &format!("puts num({a}) {op} num({b})\n");
                }
            }
        }
        source += &format!("puts(-num({a}))\nputs num({a}).abs\n");
        if a != "1.7976931348623157e308" {
            source += "puts num(N).to_i\nputs num(N).floor\nputs num(N).round\n"
                .replace('N', a)
                .as_str();
        }
        for n in ["3", "-1", "9007199254740993"] {
            source += &format!("puts num({a}) < int({n})\nputs int({n}) == num({a})\n");
            source += &format!("puts num({a}) - int({n})\nputs int({n}) <=> num({a})\n");
        }
    }
    let (code, output, _) = same("all_float", &source);
    assert_eq!(code, Some(0));
    assert!(output.lines().count() > 900, "{}", output.lines().count());
}

#[test]
fn everything_that_can_be_built() {
    let source = "\
def grade(n : Int) : Int
  return 0 if n < 0
  if n > 90
    5
  elsif n > 50
    4
  else
    n.even_or_not(n)
  end
end
";
    // Methods of `Int` cannot be added, so the last branch is an ordinary call.
    let source = source.replace("n.even_or_not(n)", "small(n)");
    let source = format!(
        "{source}\
def small(n : Int, half : Float = 0.5) : Int
  (n * half).round
end
def report(n : Int, ok : Bool)
  puts \"n = #{{n}}, half = #{{n / 2.0}}, ok = #{{ok}}, done\"
  puts
  puts \"\"
end
total = 0
for n in 1..10
  next if n == 3
  break if n > 8
  total += n
end
for n in 1...4
  total += n * (n % 2 == 0 ? 10 : 1)
end
for n in 5..1
  puts n
end
i = 10
while i > 0 && total != 0
  i -= 3
  next if i == 4
  puts i, i.to_f, i > 5
  break if i < 0
end
puts total
puts grade(-1), grade(95), grade(60), grade(7)
report(total, !(total > 5) || total == 47)
x = if total > 10 then 1.5 else 2.0 end
x += 1
puts x, x.to_i, x.floor, (-x).round, (-3).abs, ~5, 7 >> 1, 1 << 4, 6 & 3, 6 | 3, 6 ^ 3
y : Float = 3
puts y, \"έξοδος \\\"quotes\\\" \\\\ end\"
z = 9223372036854775807 +% 1
puts z, z -% 1, z *% 3
puts true == false, true != false
if total != 0
  puts 100
end
"
    );
    let (code, output, errors) = same("everything", &source);
    assert_eq!(code, Some(0), "{errors}");
    assert_eq!(output.lines().count(), 36);
    assert!(output.starts_with("7\n7.0\ntrue\n1\n1.0\nfalse\n-2\n-2.0\nfalse\n57\n"));
}

#[test]
fn order_of_evaluation() {
    let source = "\
def yes(n : Int) : Bool
  puts n
  true
end
def no(n : Int) : Bool
  puts n
  false
end
def num(n : Int) : Int
  puts n
  n
end
puts no(1) && yes(2), yes(3) || no(4), yes(5) && no(6), no(7) || yes(8)
puts yes(9) ? num(10) : num(11)
puts num(12) + num(13) * num(14)
def sum(a : Int, b : Int) : Int
  a + b
end
puts sum(b: num(15), a: num(16))";
    assert_eq!(same("order", source).0, Some(0));
}

#[test]
fn default_values() {
    let source = "def area(a : Int, b : Int = a * 2) : Int\n  a * b\nend\n\
                  puts area(3), area(3, 5), area(b: 1, a: 4)";
    assert_eq!(same("defaults", source), done("18\n15\n4\n"));
}

#[test]
fn end_of_a_range() {
    let source = "for n in 9223372036854775806..9223372036854775807\n  puts n\nend\n\
                  for n in 1...1\n  puts n\nend";
    let expected = "9223372036854775806\n9223372036854775807\n";
    assert_eq!(same("range_end", source), done(expected));
}

#[test]
fn branch_that_leaves() {
    let source = "def f(n : Int) : Int\n  x = if n > 0 then n else panic(\"too small\") end\n  \
                  x\nend\ndef g(n : Int) : Int\n  y = n > 0 ? n : f(n)\n  \
                  if y > 5\n    return 5\n  else\n    return y\n  end\nend\nputs f(1), g(9), g(2), f(0)";
    let (code, output, errors) = same("leaves", source);
    assert_eq!((code, &*output), (Some(1), ""), "{errors}");
    assert!(errors.starts_with("a.dzg:2:28: panic: "), "{errors}");
}

#[test]
fn odd_programs() {
    for (i, source) in [
        "",
        "# only a comment",
        "panic \"at once\"",
        "panic \"at once\"\nputs 1",
        "def f : Int\n  panic \"a #{1 + 1}\"\nend\nputs f() + f()",
        "def f(n : Int)\n  return if n == 0\n  puts n\n  f(n - 1)\nend\nf(3)",
        "def a?(n : Int) : Bool\n  n == 0 ? true : b?(n - 1)\nend\n\
         def b?(n : Int) : Bool\n  n == 0 ? false : a?(n - 1)\nend\nputs a?(10), a?(7)",
        "while true\n  break\nend\nputs 1",
        "x = 5\nx = x\nputs(-x, -(-x), !!true)",
        "puts \"a\\nb\", \"tab\\t|\"",
        "puts(\"x: #{\"in #{1.5} side\"}\")",
        "puts panic(\"in puts\")",
        "x = 1 + panic(\"in sum\")\nputs x",
        "if panic(\"in if\")\n  puts 1\nend",
        "for n in 1..panic(\"in range\")\n  puts n\nend",
        "def f : Int\n  while true\n    return 5\n  end\n  6\nend\nputs f()",
        "for a in 1..3\n  for b in a..3\n    next if b == 2\n    puts a * b\n  end\nend",
        "n = 0\nn += 1 if n < 5\nputs n",
    ]
    .into_iter()
    .enumerate()
    {
        same(&format!("odd_{i}"), source);
    }
}

#[test]
fn panics_with_int() {
    let max = "9223372036854775807";
    for (i, (code, reason)) in [
        (format!("int({max}) + int(1)"), "`Int` overflow"),
        (format!("int(-{max}) - int(2)"), "`Int` overflow"),
        (format!("int({max}) * int(2)"), "`Int` overflow"),
        ("int(1) << int(63)".into(), "`Int` overflow"),
        ("int(1) << int(64)".into(), "`Int` overflow"),
        ("int(1) << int(-1)".into(), "shift `<<`"),
        ("int(1) >> int(-1)".into(), "shift `>>`"),
        (format!("0 + -int{INT_MIN}"), "`Int` overflow: -("),
        (format!("int{INT_MIN}.abs"), "`Int` overflow"),
        (format!("int{INT_MIN} / int(-1)"), "`Int` overflow"),
        ("int(1) / int(0)".into(), "division by zero"),
        ("int(1) % int(0)".into(), "division by zero"),
        // `clang` can compute these in advance.
        (format!("{max} + 1"), "`Int` overflow"),
        ("1 / 0".into(), "division by zero"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{HIDE}puts 1\nputs {code}");
        let place = if code.starts_with("0 + ") {
            "8:10"
        } else {
            "8:6"
        };
        same_panic(&format!("int_panic_{i}"), &source, place, reason);
    }
    let source = format!("{HIDE}puts int{INT_MIN} % int(-1)");
    assert_eq!(same("min_rem", &source), done("0\n"));
}

#[test]
fn panics_with_float() {
    for (i, (code, reason)) in [
        ("num(1.0) / 0", "division by zero"),
        ("num(1.0) % 0", "division by zero"),
        ("num(1.0) / -0.0", "division by zero"),
        ("num(1e300) * 1e300", "`Float` overflow"),
        ("num(1e308) + 1e308", "`Float` overflow"),
        ("num(-1e308) - 1e308", "`Float` overflow"),
        ("num(1e300) / 1e-300", "`Float` overflow"),
        ("num(1e300).to_i", "`to_i`: 1e300"),
        ("num(-1e300).floor", "`floor`: -1e300"),
        ("num(1e300).round", "`round`: 1e300"),
        ("num(9223372036854775808.0).to_i", "`to_i`"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{HIDE}puts 1\nputs {code}");
        same_panic(&format!("float_panic_{i}"), &source, "8:6", reason);
    }
    let source = format!("{HIDE}puts num(-9223372036854775808.0).to_i, num(1e18).to_i");
    let expected = "-9223372036854775808\n1000000000000000000\n";
    assert_eq!(same("float_edges", &source), done(expected));
}

// Constants

#[test]
fn constants_are_computed_in_their_places() {
    let source = "\
def say(n : Int) : Int
  puts n
  n + 1
end
puts 0
LIMIT = 5
module Shop
  RATE : Float = 2
  NEXT = say(LIMIT)
  ON = NEXT > 3
  module Inner
    DEEP = RATE * 1.5
  end
end
puts Shop::RATE, Shop::NEXT, Shop::ON, Shop::Inner::DEEP
n = LIMIT * 2
TWICE = n + LIMIT
class Box
  SIZE = -TWICE
end
def late(n : Int = LAST) : Int
  n + Shop::NEXT
end
LAST = 100
puts Box::SIZE, late(), late(1)";
    let expected = "0\n5\n2.0\n6\ntrue\n3.0\n-15\n106\n7\n";
    assert_eq!(same("constants", source), done(expected));
}

#[test]
fn constant_without_a_value() {
    let reason = "constant `MAX` has no value yet";
    let read = "def f : Int\n  MAX + 1\nend\n";
    for (i, (source, place)) in [
        (format!("{read}puts 1\nputs f()\nMAX = 5"), "2:3"),
        (
            format!("{read}def g : Int\n  f()\nend\ng()\nMAX = 5"),
            "2:3",
        ),
        (format!("{read}MAX = f()"), "2:3"),
        (
            format!("{read}if true\n  f()\nend\nMAX = 5\nputs f()"),
            "2:3",
        ),
        (
            "def f(n : Int = MAX) : Int\n  n\nend\nf()\nMAX = 5".into(),
            "1:17",
        ),
        // Right in the commands.
        ("puts 1\nputs MAX\nMAX = 5".into(), "2:6"),
        ("x = 1 + MAX\nputs x\nMAX = 5".into(), "1:9"),
        ("x : Bool = MAX\nputs x\nMAX = true".into(), "1:12"),
        ("MAX = MAX".into(), "1:7"),
        (
            "for n in 1..2\n  puts n\n  puts MAX\nend\nMAX = 5".into(),
            "3:8",
        ),
        ("module A\n  B = MAX\nend\nMAX = 5\nputs A::B".into(), "2:7"),
    ]
    .into_iter()
    .enumerate()
    {
        same_panic(&format!("no_constant_{i}"), &source, place, reason);
    }
    let source = "module A\n  ONE = TWO + 1\n  TWO = 2\nend\nputs A::ONE";
    same_panic(
        "no_constant_in_a_module",
        source,
        "2:9",
        "constant `A::TWO` has no value yet",
    );
}

#[test]
fn function_before_and_after_a_constant() {
    let function = "def f(n : Int) : Int\n  n > 0 ? MAX : 0\nend\n";
    let source = format!("{function}puts f(0)\nMAX = 5\nputs f(1), f(0)");
    assert_eq!(same("before_and_after", &source), done("0\n5\n0\n"));
    let source = format!("{function}puts f(0), f(1)\nMAX = 5\nputs f(1)");
    same_panic("before", &source, "2:11", "constant `MAX`");
}

#[test]
fn odd_constants() {
    for (i, source) in [
        "MAX = panic(\"at once\")\nputs MAX",
        "def f : Int\n  MAX\nend\nMAX = panic(\"at once\")\nputs f()",
        "module A\n  B = panic(\"at once\")\nend\nputs A::B",
        "def big : Float\n  1e200\nend\nBIG = big() * big()\nputs 1",
        "def big : Float\n  1e200\nend\nputs 1\nmodule A\n  BIG = 1.0 / (big() * big())\nend",
        "UNUSED = 1\nputs 2",
        "ZERO = 0\nx = 1 / ZERO",
        "RATE = 1.5\nx = 0.0\nfor n in 1..5\n  x += RATE * n\nend\nputs x",
        "SMALL = -0.0\nputs SMALL, -SMALL, \"#{SMALL}\"",
        "ON = true\nputs ON ? 1 : 2, !ON\nputs 3 if ON",
    ]
    .into_iter()
    .enumerate()
    {
        same(&format!("odd_constant_{i}"), source);
    }
}

#[test]
fn constants_in_a_project() {
    let main = b"puts limit(0)\nLIMIT = 5\nputs limit(1)";
    let early = b"puts limit(1)\n\nLIMIT = 5";
    let limit = b"def limit(n : Int) : Int\n  n > 0 ? LIMIT : n\nend";
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", main),
        ("lib/limit.dzg", limit),
    ];
    let folder = save_project("constants_in_a_project", files);
    assert_eq!(dzyga(&folder, &["build", "main.dzg"]), done(""));
    let compiled = program(&folder, "main");
    assert_eq!(compiled, done("0\n5\n"));
    assert_eq!(compiled, dzyga(&folder, &["run", "main.dzg"]));

    // The function is in another file, so the reason tells where the value appears.
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", early),
        ("lib/limit.dzg", limit),
    ];
    let folder = save_project("early_constant_in_a_project", files);
    assert_eq!(dzyga(&folder, &["build", "main.dzg"]), done(""));
    let compiled = program(&folder, "main");
    assert_eq!(compiled, dzyga(&folder, &["run", "main.dzg"]));
    let reason =
        "constant `LIMIT` has no value yet: it will get one when execution reaches main.dzg:3";
    assert!(compiled.2.contains(reason), "{}", compiled.2);
}

#[test]
fn constant_of_another_file() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", b"puts Shop::MAX"),
        ("lib/shop.dzg", b"module Shop\n  MAX = 5\nend"),
    ];
    let folder = save_project("constant_of_another_file", files);
    let (code, output, errors) = dzyga(&folder, &["build", "main.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    let expected = "main.dzg:1:6: not supported yet: constant `Shop::MAX`";
    assert!(errors.contains(expected), "{errors}");
}

// Several operations with `Float` share one check

/// `code` is computed in a function from `a`, `b`, `c`, `d` and `zero`.
fn float_code(code: &str, values: [&str; 4]) -> String {
    format!(
        "def f(a : Float, b : Float, c : Float, d : Float, zero : Float) : Float\n  {code}\nend\n\
         puts 1\nputs f({}, 0.0)\nputs 2",
        values.join(", ")
    )
}

#[test]
fn first_float_overflow_is_reported() {
    let multiply = "`Float` overflow: 1e200 * 1e200";
    for (i, (code, values, place, reason)) in [
        // The first operation, the middle one and the last one.
        (
            "a * b + c * d",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:3",
            multiply,
        ),
        (
            "a * b + c * d",
            ["1.0", "1.0", "1e200", "1e200"],
            "2:11",
            multiply,
        ),
        (
            "a * b + c * d",
            ["1e154", "1.7e154", "1.7e154", "1e154"],
            "2:3",
            "`Float` overflow: 1.7e308 + 1.7e308",
        ),
        // Both are too big, with different signs too: the sum of the checks is `NaN`.
        (
            "a * b + c * d",
            ["1e200", "1e200", "-1e200", "1e200"],
            "2:3",
            multiply,
        ),
        // Infinity disappears in a divisor.
        (
            "1.0 / (a * b)",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:9",
            multiply,
        ),
        (
            "1.0 % (a * b)",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:9",
            multiply,
        ),
        (
            "-1.0 % -(a * b)",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:11",
            multiply,
        ),
        (
            "1.0 / (a * b).abs + c",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:9",
            multiply,
        ),
        (
            "a * b % c",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:3",
            multiply,
        ),
        // Zero.
        (
            "a / zero * 0.0 + 1.0",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:3",
            "division by zero",
        ),
        (
            "a / -zero * 0.0 + 1.0",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:3",
            "division by zero",
        ),
        (
            "b + zero / zero",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:7",
            "division by zero",
        ),
        (
            "b + a % zero",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:7",
            "division by zero",
        ),
        (
            "1.0 / (a - b) * c",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:3",
            "division by zero",
        ),
        // The result is not used, or it is used only in a comparison.
        (
            "x = a * b\n  c",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "x = a * b\n  x = c\n  x",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "x = a * b > c\n  d",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "return c if a * b > c\n  d",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:15",
            multiply,
        ),
        // Another panic below does not get ahead.
        (
            "x = a * b\n  y = 1 / c.to_i\n  d",
            ["1e200", "1e200", "0.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "(a * b).to_i.to_f",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:3",
            multiply,
        ),
        (
            "x = a * b\n  panic \"own\"",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = float_code(code, values);
        same_panic(&format!("float_group_{i}"), &source, place, reason);
    }
}

#[test]
fn only_the_sum_of_checks_overflows() {
    // Three results that nothing else uses: each one fits, all together do not.
    let source = "\
def f(a : Float, b : Float) : Float
  x = a * b
  y = a * b
  z = b * a
  puts x, y, z
  x - y
end
total = 0.0
for n in 1..1000
  total += n
end
puts f(1.7e154, 1e154), f(-1.7e154, 1e154), total";
    let (code, output, errors) = same("sum_of_checks", source);
    assert_eq!(code, Some(0), "{errors}");
    assert!(output.starts_with("1.7e308\n1.7e308\n1.7e308\n"));
}

#[test]
fn output_between_float_operations() {
    let source = "def show(a : Float, b : Float)\n  x = a + 1\n  puts x\n  y = a * b * b\n  \
                  puts b\nend\nshow(1.0, 1e200)";
    let (code, output, errors) = same("between", source);
    assert_eq!((code, &*output), (Some(1), "2.0\n"));
    assert!(errors.starts_with("a.dzg:4:7: panic: "), "{errors}");
}

#[test]
fn many_float_operations_in_a_row() {
    let mut source = "def f(a : Float, b : Float) : Float\n  x = a\n".to_string();
    for i in 0..300 {
        source += &format!("  y{i} = b + {i}\n  x += y{i}\n");
    }
    source += "  x * b\nend\nputs f(1.0, 2.0)\nputs f(1.0, 1e200)";
    let (code, _, errors) = same("many_floats", &source);
    assert_eq!(code, Some(1));
    assert!(errors.starts_with("a.dzg:603:3: panic: "), "{errors}");
}

/// Random programs with `Float`, the same ones every time.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 20) % limit as u64).unwrap()
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    fn number(&mut self) -> &'static str {
        if self.below(5) > 0 {
            return self.pick(&["1.0", "-2.5", "0.1", "3.0", "-1.0", "7.25", "1e5", "-1e-5"]);
        }
        self.pick(&[
            "0.0", "-0.0", "1e200", "-1e200", "1.7e308", "-1.7e308", "1e-200", "5e-324", "9e153",
        ])
    }

    /// An expression with `Float`: `vars` are variables it can use.
    fn float(&mut self, vars: &[String], depth: usize) -> String {
        if depth == 0 || self.below(6) == 0 {
            return match self.below(8) {
                0 => self.number().into(),
                1 => "n.to_f".into(),
                _ => vars[self.below(vars.len())].clone(),
            };
        }
        let a = self.float(vars, depth - 1);
        match self.below(16) {
            0 => format!("-({a})"),
            1 => format!("({a}).abs"),
            2 => format!("num({a})"),
            3 => format!("({a} * n)"),
            4 => format!("({a} > n ? {a} : n.to_f)"),
            _ => {
                let op = self.pick(&["+", "-", "*", "*", "/", "/", "%"]);
                format!("({a} {op} {})", self.float(vars, depth - 1))
            }
        }
    }

    fn function(&mut self, id: usize) -> String {
        let mut vars: Vec<String> = ["a", "b", "c"].map(Into::into).into();
        let mut code = format!("def f{id}(a : Float, b : Float, c : Float, n : Int) : Float\n");
        for i in 0..2 + self.below(8) {
            let value = self.float(&vars, 3);
            match self.below(12) {
                0 => code += &format!("  puts({value})\n"),
                1 => code += &format!("  k{i} = ({value}).to_i + n\n"),
                2 => code += &format!("  k{i} = {value} < c\n"),
                3 => code += &format!("  k{i} = n / (n - {})\n", self.below(20)),
                4 => code += &format!("  if {value} > a\n    b = {value}\n  end\n"),
                5 => code += &format!("  a += {value}\n"),
                6 => code += &format!("  for i in 1..3\n    c = (c + {value}) / 2\n  end\n"),
                _ => {
                    code += &format!("  v{i} = {value}\n");
                    vars.push(format!("v{i}"));
                }
            }
        }
        code + &format!("  {}\nend\n", self.float(&vars, 2))
    }

    fn program(&mut self) -> String {
        let mut source = HIDE.to_string();
        for id in 0..6 {
            source += &self.function(id);
        }
        for i in 0..30 {
            let (a, b, c) = (self.number(), self.number(), self.number());
            source += &format!("puts f{}({a}, {b}, {c}, {})\n", i % 6, self.below(20));
        }
        source
    }
}

/// `RANDOM_PROGRAMS=1000 cargo test` checks more of them.
#[test]
fn random_programs_with_float() {
    let count = std::env::var("RANDOM_PROGRAMS").map_or(24, |count| count.parse().unwrap());
    let panics = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let panics = &panics;
            scope.spawn(move || {
                for i in (thread..count).step_by(4) {
                    let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1) << 32);
                    for _ in 0..10 {
                        random.below(2);
                    }
                    let source = random.program();
                    let (code, ..) = same(&format!("random_{thread}"), &source);
                    if code == Some(1) {
                        panics.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let panics = panics.into_inner();
    assert!(panics * 2 > count, "only {panics} of {count} panic");
}

#[test]
fn own_panic_keeps_the_output() {
    let source = "n = 3\nputs \"a\"\n  panic \"too small: #{n}\"\nputs \"b\"";
    let (code, output, errors) = same("own_panic", source);
    assert_eq!((code, &*output), (Some(1), "a\n"));
    assert!(
        errors.starts_with("a.dzg:3:3: panic: too small: 3\n"),
        "{errors}"
    );
}

#[test]
fn panic_when_the_result_is_not_needed() {
    let source = "zero = 0\nx = 1 / zero\nputs 5";
    same_panic("unused", source, "2:5", "division by zero");
}

#[test]
fn endless_recursion() {
    let source = "def f(n : Int) : Int\n  f(n + 1) + 1\nend\nputs f(0)";
    same_panic("endless", source, "2:3", "recursion is too deep");
    // `clang` turns this call into a loop, the limit stays.
    let source = "def f(n : Int) : Int\n  f(n + 1)\nend\nputs f(0)";
    same_panic("endless_tail", source, "2:3", "recursion is too deep");
}

#[test]
fn deepest_recursion() {
    let source = "def down(n : Int) : Int\n  n == 0 ? 0 : 1 + down(n - 1)\nend\n\
                  puts down(9999)\nputs down(10000)";
    let (code, output, errors) = same("deepest", source);
    assert_eq!((code, &*output), (Some(1), "9999\n"));
    assert!(errors.starts_with("a.dzg:2:20: panic: "), "{errors}");
}

#[test]
fn deep_recursion_with_many_variables() {
    let mut source = "def f(n : Int) : Int\n  return 0 if n == 0\n".to_string();
    for i in 0..200 {
        source += &format!("  v{i} = n * {i}\n");
    }
    source += "  result = f(n - 1)\n";
    for i in 0..200 {
        source += &format!("  result = result ^ v{i}\n");
    }
    source += "  result\nend\nputs f(9998)";
    assert_eq!(same("many_variables", &source).0, Some(0));
}

#[test]
#[cfg(unix)]
fn closed_output() {
    let source = "for n in 1..100000\n  puts n\nend";
    let folder = save("closed", source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    let into_closed = |mut command: Command| {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        outcome(child.wait_with_output().unwrap())
    };
    let compiled = into_closed(Command::new(folder.join("a")));
    assert_eq!(compiled, into_closed(command(&folder, &["run", "a.dzg"])));
    assert_eq!(compiled.0, Some(1));
    assert!(compiled.2.starts_with("dzyga: "), "{}", compiled.2);
}
