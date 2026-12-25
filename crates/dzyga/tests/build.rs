//! `dzyga build`: the command itself, and compiled programs next to the interpreter.
//! These tests need `clang`.
//!
//! With `DZYGA_SANITIZE=1` the programs are built with AddressSanitizer: it finds reads of freed
//! memory and memory that is freed twice.

use std::env;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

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
    command.env_remove("DZYGA_ENV");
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
    let built = match env::var_os("DZYGA_SANITIZE") {
        Some(_) => sanitized(&folder, ""),
        None => dzyga(&folder, &["build", "a.dzg"]),
    };
    assert_eq!(built, done(""), "is `clang` installed?\n{source}");
    let compiled = program(&folder, "a");
    compare(&compiled, &dzyga(&folder, &["run", "a.dzg"]), source);
    compiled
}

/// Builds `a.dzg` with AddressSanitizer. It looks only at functions with a mark. `sed` is one more
/// change of the code.
fn sanitized(folder: &Path, sed: &str) -> Outcome {
    let sed = format!("/^define /s/ {{$/ sanitize_address {{/\n{sed}");
    changed(folder, &sed, "-fsanitize=address")
}

/// Builds `a.dzg`, but a script changes the code with `sed` before it calls `clang`.
fn changed(folder: &Path, sed: &str, option: &str) -> Outcome {
    let clang = env::var("DZYGA_CLANG").unwrap_or_else(|_| "clang".into());
    let script = format!(
        "#!/bin/sh\nfor file in \"$@\"; do case \"$file\" in *program.ll)\n\
         sed -e '{sed}' \"$file\" > \"$file.new\" && mv \"$file.new\" \"$file\" || exit 1\n\
         ;; esac; done\nexec '{clang}' {option} \"$@\"\n"
    );
    // In a separate folder: tests look at what is in this one.
    let tools = folder.with_extension("tools");
    fs::create_dir_all(&tools).unwrap();
    let path = tools.join("clang.sh");
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    with_clang(folder, path, &["build", "a.dzg"])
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
fn builds_the_example_with_structs() {
    let folder = save_project("build_structs", &[("empty", b"")]);
    let example = repo("examples/structs.dzg");
    let built = dzyga(&folder, &["build", example.to_str().unwrap()]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/structs.out")).unwrap();
    assert_eq!(program(&folder, "structs"), done(&expected));
}

#[test]
fn builds_the_example_with_arrays() {
    let folder = save_project("build_arrays", &[("empty", b"")]);
    let example = repo("examples/arrays.dzg");
    let built = dzyga(&folder, &["build", example.to_str().unwrap()]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/arrays.out")).unwrap();
    assert_eq!(program(&folder, "arrays"), done(&expected));
}

#[test]
fn benchmarks_give_their_answers() {
    let folder = save_project("build_bench", &[("empty", b"")]);
    std::thread::scope(|scope| {
        for name in ["fib", "collatz", "mandelbrot", "nbody", "sieve", "matrix"] {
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
fn string_repeated_in_the_wrong_order() {
    let folder = save("repeat_order", "puts 2 * \"a\"");
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    let expected = "a.dzg:1:6: `*` does not work with `Int` and `String`";
    assert!(errors.contains(expected), "{errors}");
}

#[test]
fn not_supported_yet() {
    for (i, (source, place, what)) in [
        ("names = [\"a\", \"b\"]", "1:10", "a string in an array"),
        ("name = \"a\"", "1:1", "a string"),
        ("LIMIT = \"a\"\nputs LIMIT", "1:1", "constant `LIMIT`"),
        ("LIMIT = nil", "1:1", "`nil`"),
        ("x : Int? = nil", "1:1", "`nil`"),
        ("exit 1", "1:1", "`exit`"),
        ("puts ARGS", "1:6", "`ARGS`"),
        ("loop do\n  break\nend", "1:1", "a call with a block"),
        ("f = ->(x) { 1 }", "1:5", "a lambda"),
        ("puts \"a\".size", "1:6", "method `size` of a string"),
        ("puts \"abc\"[0]", "1:6", "`[ ]` here"),
        (
            "puts \"a,b\".split(\",\")",
            "1:6",
            "method `split` of a string",
        ),
        ("puts \"a\" * 2", "1:6", "an operation with a string"),
        ("puts 5.to_s", "1:6", "method `to_s`"),
        ("puts (1, 2)", "1:6", "a tuple"),
        ("puts gets()", "1:6", "`gets`"),
        ("puts dbg(1)", "1:6", "`dbg`"),
        ("Log.info(\"a\")", "1:1", "`Log`"),
        ("puts JSON.parse!(\"1\", Int)", "1:6", "`JSON`"),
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
fn types_in_parentheses_are_not_supported() {
    let class = "class Stack(T)\n  items : Array(T) = []\nend\n";
    let pair =
        "struct Pair(A, B)\n  left : A\n  right : B\n  def self.zero : Int\n    0\n  end\nend\n";
    let id = "def id(x : T) : T forall T\n  x\nend\n";
    for (i, (before, code, place)) in [
        (class, "Stack(Int).new", "4:1"),
        (pair, "Pair(Int, Int).new(left: 1, right: 2)", "8:1"),
        (pair, "puts Pair(Int, Int).zero", "8:6"),
        (id, "puts id(3)", "4:6"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("generic_{i}"), &format!("{before}{code}"));
        let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(status, Some(1), "{code}");
        let place = format!("a.dzg:{place}: not supported yet: ");
        assert!(errors.starts_with(&place), "{code}\n{errors}");
        assert_eq!(errors.matches("not supported yet").count(), 1, "{errors}");
    }
}

#[test]
fn settings_are_not_supported() {
    let app = "config App\n  page_size : Int = 20\nend\n";
    for (i, code) in ["App.page_size", "ENV[\"A\"] ?? \"b\"", "Dzyga.env"]
        .iter()
        .enumerate()
    {
        let folder = save(&format!("settings_{i}"), &format!("{app}puts {code}"));
        let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(status, Some(1), "{code}");
        assert!(
            errors.starts_with("a.dzg:4:6: not supported yet: "),
            "{code}\n{errors}"
        );
        assert!(!folder.join("a").exists(), "{code}");
    }
    let folder = save("settings_unread", &format!("{app}puts 1"));
    let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(status, Some(0), "{errors}");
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

/// The body has no place of its own, so the error is about the function.
#[test]
fn type_error_in_an_empty_body() {
    let nil = |ty: &str| format!("expected `{ty}`, but this is `nil`");
    check_errors(
        "empty_function",
        "puts 1\ndef e : Int\nend\nputs e()",
        &[("2:5", &nil("Int"))],
    );
    let source = "struct P
  x : Int
  def size : Int
    # nothing
  end
  def self.zero : Float
  end
  def initialize : Bool
  end
  def +(other : P) : P
  end
  def [](i : Int) : Int
  end
end
p = P.new(x: 1)
puts p.size, P.zero, p.initialize, p[0]
q = p + p";
    let expected = [
        ("3:7", &*nil("Int")),
        ("6:12", &nil("Float")),
        ("8:7", &nil("Bool")),
        ("10:7", &nil("P")),
        ("12:7", &nil("Int")),
    ];
    check_errors("empty_methods", source, &expected);
    let source = "module M\n  def k(n : Int) : Int\n  end\nend\nputs M.k(1)";
    check_errors("empty_in_a_module", source, &[("2:7", &nil("Int"))]);
    // Without a type there is nothing to compare with.
    let output = same_done("empty_without_a_type", "def e\nend\ne\nputs 1");
    assert_eq!(output, "1\n");
}

#[test]
fn type_error_in_an_empty_body_in_a_project() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", b"puts 1\nputs e()"),
        ("lib/e.dzg", b"# e\ndef e : Int\nend"),
    ];
    let folder = save_project("empty_body_in_a_project", files);
    let (code, output, errors) = dzyga(&folder, &["build", "main.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    let expected = "lib/e.dzg:2:5: expected `Int`, but this is `nil`";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn new_of_a_class_is_one_error() {
    let class = "class P\n  writable x : Int\n  y : Int = 2\nend\n";
    let object = ("5:5", "an object of `P`");
    check_errors("object", &format!("{class}p = P.new(x: 1)"), &[object]);
    // A change after `new` is a separate one.
    let source = format!("{class}p = P.new(x: 1)\np.x = 5");
    let expected = [object, ("6:1", "changing a field")];
    check_errors("object_and_a_change", &source, &expected);
}

/// The place is `begin`, even if there is no code in it.
#[test]
fn place_of_error_handling() {
    for (i, (source, place)) in [
        ("puts 1\nbegin\n  try l\nrescue Error\nend", "2:1"),
        ("puts 1\nbegin\n  try l\nrescue Error\n  puts 2\nend", "2:1"),
        ("puts 1\nbegin\nfinally\nend", "2:1"),
        ("puts 1\nbegin\nfinally\n  puts 2\nend", "2:1"),
        ("puts 1\nbegin\n  puts try l\nrescue Error\nend", "2:1"),
        (
            "puts 1\nif true\n  begin\n    try l\n  rescue Error\n  end\nend",
            "3:3",
        ),
        (
            "puts 1\nbegin\n  begin\n    try l\n  rescue Error\n  end\nfinally\nend",
            "2:1",
        ),
        // The body of a function has no `begin`.
        ("def f\n  try l\nrescue Error\nend\nputs 1\nf", "2:3"),
        ("def f\nfinally\n  puts 2\nend\nputs 1\nf", "2:1"),
        (
            "def f : Int raises Error\n  5\nend\nputs 1\nx = try f rescue 3",
            "5:5",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let expected = [(place, "handling errors here")];
        let source = format!("{source}\ndef l : Int raises Error\n  5\nend");
        check_errors(&format!("handling_{i}"), &source, &expected);
    }
}

#[test]
fn several_places() {
    let expected = [("1:5", "a hash"), ("2:5", "symbol `:ok`")];
    check_errors("several", "x = {1 => 2}\ny = :ok", &expected);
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
        &[("2:1", "not supported yet: dynamic files")],
    );
}

/// The program is built if it never gets to the dynamic file.
#[test]
fn dynamic_file_of_a_project() {
    let lib = "# dynamic\ndef add(a, b) : Int\n  a + b\nend\nstruct Pair\n  a : Int\nend\n\
               enum Color\n  red\nend\nclass User\n  def self.make : User\n    User.new\n  end\nend";
    let build = |name: &str, lib: &str, main: &str| {
        let files = [
            ("Spinfile", &b"dzyga \"0.1\"\n"[..]),
            ("lib/a.dzg", lib.as_bytes()),
            ("main.dzg", main.as_bytes()),
        ];
        let folder = save_project(&format!("build_mixed_{name}"), &files);
        dzyga(&folder, &["build", "main.dzg"])
    };
    let unused = "def f raises Error\n  puts try add(1, 2)\nend\nputs 1";
    assert_eq!(build("unused", lib, unused), done(""));
    for (i, (main, place)) in [
        ("puts 1\nputs try add(1, 2)", "2:10"),
        ("def f raises Error\n  try add(1, 2)\nend\ntry f", "2:7"),
        ("p = try Pair.new(a: 1)", "1:9"),
        ("c = Color.red", "1:5"),
        ("u = try User.new", "1:9"),
        ("u = try User.make", "1:9"),
    ]
    .into_iter()
    .enumerate()
    {
        let (code, _, errors) = build(&format!("used_{i}"), lib, main);
        let expected = format!("main.dzg:{place}: not supported yet: code from a dynamic file");
        assert_eq!(code, Some(1), "{main}");
        assert!(errors.contains(&expected), "{main}: {errors}");
    }
    // Constants of all files get their values at the start.
    let (code, _, errors) = build("constant", "# dynamic\nLIMIT = 5", "puts 1");
    let expected = "lib/a.dzg:2:1: not supported yet: code from a dynamic file";
    assert_eq!(code, Some(1));
    assert!(errors.contains(expected), "{errors}");
}

#[test]
fn only_reachable_code_matters() {
    let output = |source, name| same(name, source).1;
    let source = "def title : String\n  \"a\"\nend\nputs 1";
    assert_eq!(output(source, "extra_function"), "1\n");
    let source = "test \"list\" do\n  assert {1 => 2}.size == 1\nend\nputs 1";
    assert_eq!(output(source, "with_tests"), "1\n");
    let source = "def a : Int\n  b()\nend\ndef b : Int\n  x = {1 => 2}\n  2\nend\nputs a()";
    check_errors("through_a_function", source, &[("5:7", "a hash")]);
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
fn build_and_run_give_the_same_type_error() {
    let source = "x : Float = 1 + 2\nputs x";
    check_errors("same_type_error", source, &[("1:13", "write `.to_f`")]);
    let folder = save("same_type_error", source);
    let run = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!((run.0, &*run.1), (Some(1), ""));
    assert_eq!(run, dzyga(&folder, &["build", "a.dzg"]));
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
        ("MAX : Int = MAX".into(), "1:13"),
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

// Structs

const POINT: &str = "struct Point\n  x : Float = 0\n  y : Float = 0\n  def move(dx : Float)\n    \
    x += dx\n  end\n  def sum : Float\n    x + y\n  end\nend\n\
    struct Line\n  from : Point\n  to : Point\n  def shift\n    from.move(1)\n  end\n  \
    def twice\n    shift\n    shift\n  end\nend\n\
    def make : Point\n  Point.new(x: 1)\nend\n\
    def make_line : Line\n  Line.new(from: make, to: make)\nend\n\
    ORIGIN = Point.new(x: 1)\nBORDER = make_line\n";

/// `place` is counted from the line after the common code.
#[track_caller]
fn struct_error(name: &str, code: &str, place: &str, text: &str) {
    let (line, column) = place.split_once(':').unwrap();
    let line = line.parse::<usize>().unwrap() + POINT.lines().count();
    let place = format!("{line}:{column}");
    check_errors(name, &format!("{POINT}{code}"), &[(&*place, text)]);
}

#[test]
fn copy_of_a_struct_cannot_be_changed() {
    let copy = "it is a copy, the change would be lost";
    struct_error("copy_field", "make().x = 5", "1:1", copy);
    struct_error("copy_method", "make().move(3)", "1:1", copy);
    struct_error("copy_deep", "make_line().twice", "1:1", copy);
    struct_error("copy_nested", "make_line().from.x = 5", "1:1", copy);
    struct_error("copy_with", "ORIGIN.with(x: 5).move(1)", "1:1", copy);
    let getter = "struct Box\n  from : Point\n  def from : Point\n    from\n  end\nend\n\
                  box = Box.new(from: make)\nbox.from.x = 5";
    struct_error("copy_getter", getter, "8:1", copy);
}

#[test]
fn constant_struct_cannot_be_changed() {
    let constant = "the struct is in constant";
    struct_error("constant_method", "ORIGIN.move(3)", "1:1", constant);
    struct_error("constant_nested", "BORDER.from.move(3)", "1:1", "`BORDER`");
    struct_error("constant_shift", "BORDER.twice", "1:1", "`BORDER`");
    let folder = save("constant_field", &format!("{POINT}BORDER.from.x = 5"));
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(errors.contains("`BORDER`"), "{errors}");
}

/// The same changes stop `run` too, and in a dynamic file it is a `panic`.
#[test]
fn run_panics_when_a_copy_is_changed() {
    let sum = "struct Sum\n  x : Int\n  def +(o : Sum) : Sum\n    x += o.x\n    o\n  end\nend\n\
               s = Sum.new(x: 1)\nputs s + s";
    for (i, code) in [
        "make().x = 5",
        "make().move(3)",
        "ORIGIN.move(3)",
        "BORDER.from.x = 5",
        sum,
    ]
    .into_iter()
    .enumerate()
    {
        for (kind, first, is_panic) in [("ordinary", "", false), ("dynamic", "# dynamic\n", true)] {
            let folder = save(
                &format!("run_change_{kind}_{i}"),
                &format!("{first}{POINT}{code}"),
            );
            let (status, output, errors) = dzyga(&folder, &["run", "a.dzg"]);
            assert_eq!((status, &*output), (Some(1), ""), "{code}: {errors}");
            assert_eq!(errors.contains(": panic: "), is_panic, "{code}: {errors}");
        }
    }
}

#[test]
fn copies_and_constants_can_be_read() {
    let code = "puts make().x, make().sum, ORIGIN.sum, ORIGIN.with(x: 5), ORIGIN\n\
                puts make_line().from.sum, BORDER.to.x";
    assert_eq!(
        same_done("read_copy", &format!("{POINT}{code}")),
        "1.0\n1.0\n1.0\nPoint(x: 5.0, y: 0.0)\nPoint(x: 1.0, y: 0.0)\n1.0\n1.0\n"
    );
}

/// A dynamic file panics only when it gets to the change.
#[test]
fn change_under_a_condition() {
    let source = "struct Point\n  x : Int\n  def move(dx : Int)\n    if false\n      x += dx\n    \
                  end\n  end\nend\ndef make : Point\n  Point.new(x: 1)\nend\nmake().move(3)\nputs 1";
    check_errors("change_condition", source, &[("12:1", "it is a copy")]);
    let folder = save("change_condition_run", source);
    let (status, output, errors) = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!((status, &*output), (Some(1), ""));
    assert!(errors.starts_with("a.dzg:12:1: ") && errors.contains("copy"));
    let folder = save("change_condition_dynamic", &format!("# dynamic\n{source}"));
    assert_eq!(dzyga(&folder, &["run", "a.dzg"]), done("1\n"));
}

#[test]
fn operator_cannot_change_its_struct() {
    let sum = "struct Sum\n  x : Int\n  def +(other : Sum) : Sum\n    x += other.x\n    \
               Sum.new(x: x)\n  end\nend\ns = Sum.new(x: 1)\n";
    // Nobody has to call it.
    check_errors("operator_unused", sum, &[("4:5", "`+` works with a copy")]);
    check_errors(
        "operator_change",
        &format!("{sum}puts s + s"),
        &[("4:5", "`+` works with a copy")],
    );
}

#[test]
fn structs_that_are_not_supported() {
    for (i, (ty, value)) in [
        ("String", "\"a\""),
        ("Int?", "nil"),
        ("Array(Int)", "[1]"),
        ("nil", "nil"),
    ]
    .into_iter()
    .enumerate()
    {
        let source =
            format!("struct Point\n  a : Int = 0\n  b : {ty}\nend\nq = Point.new(b: {value})");
        let folder = save(&format!("field_type_{i}"), &source);
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{errors}");
        let expected = format!("a.dzg:3:7: not supported yet: type `{ty}`");
        assert!(errors.contains(&expected), "{errors}");
    }

    let own = "struct Point\n  x : Int = 0\n  def to_s : String\n    \"p\"\n  end\nend\n\
               struct Box\n  point : Point\nend\np = Point.new\n";
    check_errors(
        "own_to_s",
        &format!("{own}puts p"),
        &[("11:1", "own `to_s` of struct `Point`")],
    );
    check_errors(
        "own_to_s_inside",
        &format!("{own}box = Box.new(point: p)\nputs \"#{{box}}\""),
        &[("12:6", "own `to_s` of struct `Point`")],
    );
    let setter = "struct Point\n  x : Int = 0\n  def x=(value : Int)\n    x = value\n  end\nend\n";
    check_errors(
        "own_setter",
        &format!("{setter}p = Point.new\np.x = 5"),
        &[
            ("7:5", "own setter `x=` of struct `Point`"),
            ("8:1", "own setter `x=`"),
        ],
    );
    let plain = "struct Point\n  x : Int = 0\nend\np = Point.new\n";
    check_errors(
        "struct_hash",
        &format!("{plain}puts p.hash"),
        &[("5:6", "method `hash`")],
    );
    check_errors(
        "struct_to_s",
        &format!("{plain}puts p.to_s"),
        &[("5:6", "method `to_s`")],
    );
}

#[test]
fn nil_parameter_is_not_supported() {
    check_errors(
        "nil_parameter",
        "def f(x : nil)\n  puts 1\nend\nf(nil)",
        &[("1:11", "type `nil`")],
    );
}

const RANDOM_STRUCTS: &str = "\
struct P
  x : Float = 0
  y : Float = x + 1
  n : Int = 2
  b : Bool = true
  private code : Int = 7
  def move(dx : Float, dn : Int = n + 1) : Int
    x += dx
    n += dn
    n
  end
  def bump
    move(1)
    code += 1
  end
  def sum : Float
    x + y
  end
  def mixed(k : Int, f : Float = x * 2, g : Float = f + k) : Float
    f * k - g
  end
  def secret : Int
    code
  end
  def +(o : P) : P
    P.new(x: x + o.x, y: y - o.y, n: n + o.n)
  end
  def *(k : Float) : P
    self.with(x: x * k, b: !b)
  end
  def <=>(o : P) : Int
    x <=> o.x
  end
  def [](i : Int) : Float
    i == 0 ? x : y
  end
  def []=(i : Int, value : Float)
    if i == 0
      x = value
    else
      y = value
    end
  end
  def <<(k : Int) : Int
    n += k
    n
  end
end
struct Q
  w : Float = 1
  z : Int = 0
  def ==(o : Q) : Bool
    puts \"eq\"
    w == o.w
  end
  def hash : Int
    z
  end
end
struct L
  from : P
  to : P = from
  q : Q = Q.new
  k : Int = 3
  def shift(d : Float) : P
    from.move(d)
    to = from
    to.bump
    to
  end
  def turned : L
    L.new(from: to, to: from, k: k)
  end
  def reset(p : P) : Float
    from = p
    from.sum
  end
end
struct B
  l : L
  r : L = l.turned
  p : P = r.from + l.to
  c : Int = 0
  def fix(d : Float)
    l.from.x += d
    r.shift(d)
    c += p << 2
  end
  def pick(left : Bool) : L
    left ? l : r
  end
  def grown(p : P) : B
    self.with(p: p, c: c + 1)
  end
end
CP = P.new(x: 1.5, n: 4)
CL = L.new(from: CP, to: P.new)
CB = B.new(l: CL)
";

/// Random programs with structs. Only a variable, a parameter or their field is changed.
struct RandomStructs {
    random: Random,
    names: usize,
    /// Variables with their types.
    vars: Vec<(String, &'static str)>,
    /// Functions written so far: the type of the result.
    functions: Vec<&'static str>,
}

impl RandomStructs {
    fn var(&mut self, ty: &str) -> Option<String> {
        let vars = self.vars.iter().filter(|(_, of)| *of == ty);
        let vars: Vec<String> = vars.map(|(name, _)| name.clone()).collect();
        if vars.is_empty() {
            return None;
        }
        Some(vars[self.random.below(vars.len())].clone())
    }

    /// Something that can be changed.
    fn place(&mut self, ty: &str) -> Option<String> {
        let nested = self.random.below(2) == 0;
        match ty {
            "P" if nested => {
                if self.random.below(3) == 0 {
                    return Some(format!("{}.p", self.var("B")?));
                }
                let field = self.random.pick(&["from", "to"]).to_string();
                Some(format!("{}.{field}", self.place("L")?))
            }
            "L" if nested => {
                let field = self.random.pick(&["l", "r"]).to_string();
                Some(format!("{}.{field}", self.var("B")?))
            }
            ty => self.var(ty),
        }
    }

    /// A place or a constant.
    fn source(&mut self, ty: &str) -> String {
        if self.random.below(6) > 0
            && let Some(place) = self.place(ty)
        {
            return place;
        }
        match ty {
            "P" => self.random.pick(&["CP", "CL.from", "CB.r.to"]).into(),
            "L" => self.random.pick(&["CL", "CB.l"]).into(),
            _ => "CB".into(),
        }
    }

    fn simple(&mut self, ty: &str) -> String {
        if self.random.below(4) > 0
            && let Some(var) = self.var(ty)
        {
            return var;
        }
        match ty {
            "Int" => self.random.pick(&["0", "1", "-3", "7", "40"]).into(),
            "Float" => self.random.pick(&["0.5", "-1.25", "3.0", "1e300"]).into(),
            "Bool" => self.random.pick(&["true", "false"]).into(),
            ty => self.source(ty),
        }
    }

    fn expr(&mut self, ty: &'static str, depth: usize) -> String {
        if depth == 0 {
            return self.simple(ty);
        }
        let depth = depth - 1;
        let called: Vec<usize> = (0..self.functions.len())
            .filter(|id| self.functions[*id] == ty)
            .collect();
        if !called.is_empty() && self.random.below(5) == 0 {
            let id = called[self.random.below(called.len())];
            return self.call(id, depth);
        }
        if self.random.below(9) == 0 {
            let condition = self.expr("Bool", depth);
            let (yes, no) = (self.expr(ty, depth), self.expr(ty, depth));
            return format!("({condition} ? {yes} : {no})");
        }
        let case = self.random.below(8);
        let mut new = |ty| self.expr(ty, depth);
        match (ty, case) {
            ("Int", 0) => format!("({} + {})", new("Int"), new("Int")),
            ("Int", 1) => format!("({} * {})", new("Int"), new("Int")),
            ("Int", 2) => format!("({} <=> {})", new("P"), new("P")),
            ("Int", 3) => format!("{}.secret", self.source("P")),
            ("Int", 4) => format!("{}.n", self.source("P")),
            ("Int", 5) => format!("{}.k", self.source("L")),
            ("Int", 6) => format!("{}.c", self.source("B")),
            ("Float", 0) => format!("({} + {})", new("Float"), new("Float")),
            ("Float", 1) => format!("({} * {})", new("Float"), new("Float")),
            ("Float", 2) => format!("({} / {})", new("Float"), new("Float")),
            ("Float", 3) => {
                let args = format!("({}, f: {})", new("Int"), new("Float"));
                format!("{}.mixed{args}", self.source("P"))
            }
            ("Float", 4) => {
                let arg = new("Int");
                format!("{}.mixed({arg})", self.source("P"))
            }
            ("Float", 5) => {
                let index = new("Int");
                format!("{}[{index}]", self.source("P"))
            }
            ("Float", 6) => format!("{}.sum", self.source("P")),
            ("Float", _) => format!("{}.x", self.source("P")),
            ("Bool", 0) => format!("({} == {})", new("P"), new("P")),
            ("Bool", 1) => format!("({} != {})", new("L"), new("L")),
            ("Bool", 2) => format!("({} == {})", new("B"), new("B")),
            ("Bool", 3) => format!("({} < {})", new("P"), new("P")),
            ("Bool", 4) => format!("({} >= {})", new("P"), new("P")),
            ("Bool", 5) => format!("({} < {})", new("Int"), new("Int")),
            ("Bool", 6) => format!("{}.b", self.source("P")),
            ("P", 0) => format!("P.new(x: {}, n: {})", new("Float"), new("Int")),
            ("P", 1) => format!("P.new(y: {}, x: 2)", new("Float")),
            ("P", 2) => format!("({} + {})", new("P"), new("P")),
            ("P", 3) => format!("({} * {})", new("P"), new("Float")),
            ("P", 4) => {
                let args = format!("(y: {}, x: {})", new("Float"), new("Float"));
                format!("{}.with{args}", self.source("P"))
            }
            ("P", 5) => {
                let arg = new("Float");
                match self.place("L") {
                    Some(place) => format!("{place}.shift({arg})"),
                    None => format!("P.new(x: {arg})"),
                }
            }
            ("P", 6) => format!("{}.to", self.source("L")),
            ("L", 0) => format!("L.new(from: {}, to: {})", new("P"), new("P")),
            ("L", 1) => format!("L.new(from: {}, k: 5)", new("P")),
            ("L", 2) => {
                let args = format!("(to: {}, k: {})", new("P"), new("Int"));
                format!("{}.with{args}", self.source("L"))
            }
            ("L", 3) => format!("{}.turned", self.source("L")),
            ("L", 4) => {
                let arg = new("Bool");
                format!("{}.pick({arg})", self.source("B"))
            }
            ("B", 0) => format!("B.new(l: {})", new("L")),
            ("B", 1) => format!("B.new(l: {}, r: {})", new("L"), new("L")),
            ("B", 2) => {
                let arg = new("P");
                format!("{}.grown({arg})", self.source("B"))
            }
            ("B", 3) => {
                let arg = new("L");
                format!("{}.with(r: {arg})", self.source("B"))
            }
            (ty, _) => self.simple(ty),
        }
    }

    fn call(&mut self, id: usize, depth: usize) -> String {
        let args = ["P", "B", "Float"].map(|ty| self.expr(ty, depth));
        let default = self.random.below(2) == 0;
        let more = if default { "" } else { ", n: 5" };
        format!("f{id}({}{more})", args.join(", "))
    }

    fn name(&mut self) -> String {
        self.names += 1;
        format!("v{}", self.names)
    }

    fn any_type(&mut self) -> &'static str {
        ["Int", "Float", "Bool", "P", "P", "L", "B"][self.random.below(7)]
    }

    fn statements(&mut self, count: usize, indent: &str, text: &mut String) {
        for _ in 0..count {
            self.statement(indent, text);
        }
    }

    /// Variables from inside are not visible after `end`.
    fn body(&mut self, count: usize, indent: &str, text: &mut String) {
        let known = self.vars.len();
        self.statements(count, &format!("{indent}  "), text);
        self.vars.truncate(known);
    }

    fn statement(&mut self, indent: &str, text: &mut String) {
        let line = match self.random.below(13) {
            0..3 => {
                let ty = self.any_type();
                let value = self.expr(ty, 2);
                let name = self.name();
                self.vars.push((name.clone(), ty));
                format!("{name} = {value}")
            }
            3 => {
                let ty = self.any_type();
                let value = self.expr(ty, 2);
                match self.place(ty) {
                    Some(place) => format!("{place} = {value}"),
                    None => format!("puts({value})"),
                }
            }
            4 => {
                let value = self.expr("Float", 2);
                let op = self.random.pick(&["=", "+=", "*="]).to_string();
                match self.place("P") {
                    Some(place) => format!("{place}.x {op} {value}"),
                    None => format!("puts({value})"),
                }
            }
            5 => {
                let value = self.expr("Float", 1);
                let method = self.random.below(4);
                match self.place("P") {
                    Some(place) if method == 0 => format!("puts {place}.move({value})"),
                    Some(place) if method == 1 => format!("{place}.bump"),
                    Some(place) if method == 2 => format!("{place}[1] = {value}"),
                    Some(place) => format!("{place} << 3"),
                    None => format!("puts({value})"),
                }
            }
            6 => {
                let value = self.expr("P", 1);
                match self.place("L") {
                    Some(place) => format!("puts {place}.reset({value})"),
                    None => format!("puts({value})"),
                }
            }
            7 => match self.var("B") {
                Some(place) => format!("{place}.fix({})", self.simple("Float")),
                None => "puts CB".into(),
            },
            // The variable is replaced while the value is computed.
            8 => {
                let (Some(var), number) = (self.var("P"), self.simple("Float")) else {
                    return;
                };
                let (condition, new) = (self.expr("Bool", 1), self.expr("P", 1));
                let write = self.random.pick(&["x = ", "move("]).to_string();
                let end = if write == "move(" { ")" } else { "" };
                format!(
                    "{var}.{write}if {condition}\n{indent}  {var} = {new}\n{indent}  \
                     {number}\n{indent}else\n{indent}  2.5\n{indent}end{end}"
                )
            }
            9 => {
                let condition = self.expr("Bool", 2);
                writeln!(text, "{indent}if {condition}").unwrap();
                self.body(2, indent, text);
                writeln!(text, "{indent}else").unwrap();
                self.body(1, indent, text);
                "end".into()
            }
            10 => {
                let name = self.name();
                writeln!(text, "{indent}for {name} in 1..3").unwrap();
                self.body(2, indent, text);
                "end".into()
            }
            11 => {
                let (a, b) = (self.expr("P", 1), self.simple("L"));
                format!("puts \"#{{{a}}} and #{{{b}}}\"")
            }
            _ => {
                let ty = self.any_type();
                format!("puts({})", self.expr(ty, 2))
            }
        };
        writeln!(text, "{indent}{line}").unwrap();
    }

    fn function(&mut self, id: usize, text: &mut String) {
        let params = [("p", "P"), ("b", "B"), ("f", "Float"), ("n", "Int")];
        self.vars = params.map(|(name, ty)| (name.to_string(), ty)).to_vec();
        let result = self.any_type();
        let default = ["1", "p.n", "p.move(f)", "p << 1", "b.p.move(1)"];
        let default = self.random.pick(&default).to_string();
        writeln!(
            text,
            "def f{id}(p : P, b : B, f : Float, n : Int = {default}) : {result}"
        )
        .unwrap();
        self.statements(3, "  ", text);
        let value = self.expr(result, 2);
        writeln!(text, "  {value}\nend").unwrap();
        self.functions.push(result);
    }

    fn program(random: Random) -> String {
        let (vars, functions) = (Vec::new(), Vec::new());
        let mut new = Self {
            random,
            names: 0,
            vars,
            functions,
        };
        let mut text = RANDOM_STRUCTS.to_string();
        for id in 0..3 {
            new.function(id, &mut text);
        }
        new.vars.clear();
        text.push_str("a = P.new(x: 1)\nl = CL\nb = CB\n");
        let start = [("a", "P"), ("l", "L"), ("b", "B")];
        new.vars = start.map(|(name, ty)| (name.to_string(), ty)).to_vec();
        for _ in 0..8 {
            new.statement("", &mut text);
        }
        for (name, _) in &new.vars {
            writeln!(text, "puts {name}").unwrap();
        }
        text + "puts CP, CL, CB\n"
    }
}

/// `RANDOM_PROGRAMS=1000 cargo test` checks more of them.
#[test]
fn random_programs_with_structs() {
    let count = std::env::var("RANDOM_PROGRAMS").map_or(24, |count| count.parse().unwrap());
    let good = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let good = &good;
            scope.spawn(move || {
                for i in (thread..count).step_by(4) {
                    let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1) << 32);
                    for _ in 0..10 {
                        random.below(2);
                    }
                    let source = RandomStructs::program(random);
                    let (code, ..) = same(&format!("random_structs_{thread}"), &source);
                    if code == Some(0) {
                        good.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let good = good.into_inner();
    assert!(good * 3 > count, "only {good} of {count} do not panic");
}

/// Runs a program both ways: it prints something and does not panic.
#[track_caller]
fn same_done(name: &str, source: &str) -> String {
    let (code, output, errors) = same(name, source);
    assert_eq!((code, &*errors), (Some(0), ""), "{source}");
    output
}

/// A struct of `count` numbers with a method that changes it.
fn wide(count: usize) -> String {
    let mut source = "struct Wide\n".to_string();
    for i in 0..count {
        writeln!(source, "  a{i} : Int = {i}").unwrap();
    }
    source
        + "  def bump : Int\n    a0 += 1\n    a0\n  end\n  def first : Int\n    a0\n  end\n  \
           def +(other : Wide) : Wide\n    self.with(a0: a0 + other.a0)\n  end\nend\n"
}

#[test]
fn copies_are_independent() {
    for count in [1, 16, 17, 40] {
        let source = wide(count)
            + "struct Box\n  w : Wide\nend\nORIGIN = Wide.new\n\
               def change(w : Wide) : Wide\n  w.a0 = 50\n  w.bump\n  w\nend\n\
               def same_one(w : Wide) : Wide\n  w\nend\n\
               w = Wide.new\nv = w\nw.a0 = 1\nputs v.a0, w.a0\n\
               box = Box.new(w: w)\nw.a0 = 2\nputs box.w.a0, w.a0\n\
               box.w.a0 = 3\nputs box.w.a0, w.a0\n\
               r = change(w)\nputs w.a0, r.a0\n\
               r = same_one(w)\nr.bump\nputs w.a0, r.a0\n\
               r = w.with(a0: 9)\nr.bump\nputs w.a0, r.a0\n\
               r = w + w\nr.bump\nputs w.a0, r.a0\n\
               p = ORIGIN\np.a0 = 5\nputs ORIGIN.a0, p.a0\n\
               other = box\nother.w = r\nother.w.bump\nputs box.w.a0, other.w.a0, r.a0\n\
               puts w == v, w == same_one(w), box == other\nputs w, box, ORIGIN";
        let output = same_done(&format!("copies_{count}"), &source);
        let expected =
            "0\n1\n1\n2\n3\n2\n2\n51\n2\n3\n2\n10\n2\n5\n0\n5\n3\n6\n5\nfalse\ntrue\nfalse\n";
        assert!(output.starts_with(expected), "{count}: {output}");
    }
}

#[test]
fn method_changes_its_struct_in_place() {
    let source = "def f(p : Point) : Float\n  p.move(5)\n  p.x\nend\n\
                  p = Point.new(x: 1)\np.move(2)\nputs p, f(p), p\n\
                  line = make_line\nline.from.move(3)\nputs line\nline.twice\nputs line";
    let output = same_done("in_place", &format!("{POINT}{source}"));
    assert!(output.starts_with("Point(x: 3.0, y: 0.0)\n8.0\nPoint(x: 3.0, y: 0.0)\n"));
    assert!(output.contains("from: Point(x: 6.0"), "{output}");
}

#[test]
fn order_with_structs() {
    for count in [2, 17] {
        let source = wide(count)
            + "def show(w : Wide, n : Int, v : Wide)\n  puts w.a0, n, v.a0\nend\n\
               w = Wide.new\nshow(w, w.bump, w)\n\
               def say(n : Int) : Int\n  puts n\n  n\nend\n\
               struct Pair\n  a : Int = say(1)\n  b : Int = say(2)\n  c : Int = say(a + b)\n  \
               def sum(x : Int, y : Int = say(x + a), z : Int = say(y)) : Int\n    x + y + z\n  \
               end\nend\n\
               pair = Pair.new(c: say(30), a: say(10))\nputs pair\nputs Pair.new\n\
               puts pair.sum(z: say(7), x: say(8))\nputs pair.sum(say(5))\n\
               puts pair.with(c: say(3), a: say(4))\n\
               pair.a = if pair.a == 10\n  pair.b = 100\n  pair.b + 1\nelse\n  0\nend\nputs pair\n\
               def late(w : Wide, n : Int = w.bump) : Int\n  w.a0 * 10 + n\nend\n\
               puts late(w), w.a0\nputs w.first + w.bump + w.first";
        same_done(&format!("struct_order_{count}"), &source);
    }
}

#[test]
fn write_goes_to_what_lies_there_now() {
    for count in [2, 17] {
        let new = "if true\n  p = Wide.new(a0: 0)\n  7\nelse\n  1\nend";
        let source = wide(count)
            + &format!(
                "struct Box\n  p : Wide\n  def put(n : Int) : Int\n    p.a0 = n\n    p.a0\n  end\n  \
                 def swap : Int\n    p = Wide.new(a0: 20)\n    7\n  end\nend\n\
                 p = Wide.new\nold = p\np.a0 = {new}\nputs p.a0, old.a0\n\
                 p.a0 += {new}\nputs p.a0\n\
                 def f(p : Wide) : Wide\n  p.a0 = {new}\n  p\nend\nputs f(p).a0, p.a0\n\
                 def g(p : Wide, n : Int = {new}) : Int\n  p.a0 * 10 + n\nend\nputs g(old), old.a0\n\
                 box = Box.new(p: p)\nbox.p.a0 = box.swap\nputs box.p.a0\nputs box.put(box.swap)\n"
            );
        same_done(&format!("replaced_{count}"), &source);
    }
}

#[test]
fn all_struct_operators() {
    for count in [1, 17] {
        let mut source = "struct Num\n  v : Int\n".to_string();
        for i in 1..count {
            writeln!(source, "  a{i} : Int = {i}").unwrap();
        }
        let ops = ["+", "-", "*", "/", "%"];
        for op in ops {
            let method = format!("  def {op}(o : Num) : Num\n    Num.new(v: v {op} o.v)\n  end\n");
            source += &method;
        }
        source += "  def <<(n : Int)\n    v += n\n  end\n  def ==(o : Num) : Bool\n    \
                   v == o.v\n  end\n  def hash : Int\n    v\n  end\n  def <=>(o : Num) : Int\n    \
                   (v <=> o.v) * 5\n  end\n  def [](i : Int, j : Int) : Int\n    v * i + j\n  end\n  \
                   def []=(i : Int, j : Int, value : Int)\n    v = value * i + j\n  end\nend\n\
                   a = Num.new(v: 13)\nb = Num.new(v: 4)\n";
        for op in ops {
            writeln!(source, "puts (a {op} b).v").unwrap();
        }
        for op in ["==", "!=", "<", "<=", ">", ">=", "<=>"] {
            writeln!(source, "puts a {op} b, b {op} a, a {op} a").unwrap();
        }
        source += "a << 3\nputs a\na += b\na *= b\na -= b\nputs a, b\nputs a[2, 3]\na[2, 3] = 5\n\
                   puts a\na[1, 0] += 10\nputs a";
        same_done(&format!("operators_{count}"), &source);
    }
}

#[test]
fn own_equality_inside() {
    let source = "struct In\n  v : Int\n  def ==(o : In) : Bool\n    puts \"eq\"\n    v == o.v\n  end\n  \
                  def hash : Int\n    v\n  end\nend\n\
                  struct Out\n  a : Int = 1\n  i : In\n  j : In\n  b : Float = 1\nend\n\
                  i = In.new(v: 1)\nk = In.new(v: 2)\no = Out.new(i: i, j: i)\n\
                  puts o == o, o != o\nputs o == o.with(a: 2)\nputs o == o.with(b: 2)\n\
                  puts o == o.with(i: k)\nputs o != o.with(j: k)";
    let output = same_done("own_equality", source);
    assert_eq!(
        output,
        "eq\neq\neq\neq\ntrue\nfalse\nfalse\neq\neq\nfalse\neq\nfalse\neq\neq\ntrue\n"
    );
}

#[test]
fn printing_structs() {
    let source = "module Shop\n  struct Size\n    x : Float\n  end\n  SMALL = Size.new(x: 1)\nend\n\
                  struct Empty\nend\nstruct Hidden\n  private a : Int = 1\nend\n\
                  struct All\n  private z : Int = 1\n  i : Int = -5\n  private s : Int = 2\n  \
                  f : Float = 1e300\n  b : Bool = true\n  \
                  size : Shop::Size = Shop::SMALL\n  e : Empty = Empty.new\nend\n\
                  p = All.new\nputs p, Empty.new, Hidden.new\nputs \"a #{p} b #{p.i}\"\n\
                  puts Shop::SMALL, Shop::Size.new(x: 2)\nputs Empty.new == Empty.new\n\
                  def f(e : Empty) : Empty\n  e\nend\nputs f(Empty.new)\npanic \"#{p}\"";
    let (code, output, _) = same("printing", source);
    assert_eq!(code, Some(1));
    assert!(
        output.starts_with(
            "All(i: -5, f: 1e300, b: true, size: Shop::Size(x: 1.0), e: Empty())\n\
             Empty()\nHidden()\n"
        ),
        "{output}"
    );
    assert!(output.contains("\nShop::Size(x: 1.0)\nShop::Size(x: 2.0)\ntrue\nEmpty()\n"));
}

#[test]
fn floats_in_structs() {
    let vec = "struct Vec\n  x : Float\n  y : Float\n  z : Float\n  \
               def *(k : Float) : Vec\n    Vec.new(x: x * k, y: y * k, z: z * k)\n  end\nend\n";
    let big = "v = Vec.new(x: 1.7e154, y: 1.7e154, z: 1.7e154)\nputs v * 1e154";
    same_done("struct_big", &format!("{vec}{big}"));
    let unused = "v = Vec.new(x: 1, y: 1e200, z: 1)\nw = v * 1e200\nputs 1";
    same_panic("struct_unused", &format!("{vec}{unused}"), "6:26", "");
    let write = "v = Vec.new(x: 1, y: 1e200, z: 1)\nv.x = v.y * 1e200\nputs v.x + 1";
    same_panic("struct_write", &format!("{vec}{write}"), "10:7", "");
}

#[test]
fn only_used_methods_are_compiled() {
    let source = "struct Point\n  x : Int\n  y : Int = 1\n  def title : String\n    \"p\"\n  end\n  \
                  def ==(o : Point) : Bool\n    x == o.x\n  end\n  def hash : Int\n    [x, y].hash\n  \
                  end\nend\nstruct Other\n  name : String\nend\n\
                  a = Point.new(x: 1)\nputs a == a.with(y: 5)";
    assert_eq!(same_done("unused_method", source), "true\n");
    for (code, place) in [
        (
            "def bad(n : Int = {1 => 2}.size) : Int\n    n\n  end",
            "3:21",
        ),
        ("def bad : Int\n    {1 => 2}.size\n  end", "4:5"),
    ] {
        let source = format!("struct Point\n  x : Int = 1\n  {code}\nend\nputs Point.new.bad");
        check_errors("bad_method", &source, &[(place, "a hash")]);
    }
    let operator = "struct Point\n  x : Int = {1 => 2}.size\n  def +(o : Point) : Point\n    \
                    puts({1 => 3})\n    o\n  end\nend\np = Point.new\np += p";
    let expected = [("2:13", "a hash"), ("4:10", "a hash")];
    check_errors("bad_operator", operator, &expected);
}

/// Methods get their own struct as an argument, for both ways to pass it.
#[test]
fn struct_is_its_own_argument() {
    for count in [2, 20] {
        let source = wide(count)
            + "struct Pair\n  w : Wide\n  v : Wide\n  def mix(o : Wide, k : Wide = o) : Wide\n    \
               w.a0 += 1\n    w.a0 += o.a0\n    o.a0 = 8\n    k.a0 += 9\n    puts w.a0, o.a0, k.a0\n    \
               w\n  end\n  def all(p : Pair) : Int\n    w.a0 = 50\n    p.w.a0 * 100 + w.a0\n  end\nend\n\
               p = Pair.new(w: Wide.new(a0: 1), v: Wide.new(a0: 2))\n\
               puts p.mix(p.w), p\np.w = p.mix(p.w, p.w)\nputs p\np.v = p.mix(p.v)\nputs p\n\
               puts p.all(p), p";
        same_done(&format!("own_argument_{count}"), &source);
    }
}

/// Forty levels of two empty structs each: a trillion of them, but no numbers.
#[test]
fn many_empty_structs() {
    let mut source = "struct E0\nend\n".to_string();
    for i in 1..=40 {
        let inner = format!("E{0} = E{0}.new", i - 1);
        writeln!(source, "struct E{i}\n  a : {inner}\n  b : {inner}\nend").unwrap();
    }
    source += "struct Last\n  n : Int\n  e : E40\nend\n\
               def f(last : Last) : Last\n  last\nend\n\
               def g(e : E40) : Int\n  f(Last.new(n: 1, e: e)).n\nend\n\
               puts 1\nputs g(E40.new) if 1 > 2";
    assert_eq!(same_done("many_empty", &source), "1\n");
}

/// Values that never appear, structs from conditions and loops, class methods.
#[test]
fn odd_programs_with_structs() {
    for (i, code) in [
        "p = Point.new(x: panic(\"a\"))",
        "p = make\np.x = panic(\"a\")",
        "p = make\np.move(panic(\"a\"))",
        "p = make.with(x: panic(\"a\"))",
        "puts make == panic(\"a\")",
        "def f : Point\n  panic \"a\"\nend\nputs f().x",
        "def f : Point\n  panic \"a\"\nend\nputs 1 if f() == f()",
        "p = if ORIGIN.x > 0 then make else ORIGIN end\nputs p\nputs (p.x > 5 ? p : ORIGIN)",
        "for i in 1..3\n  p = Point.new(x: i.to_f)\n  p.move(1)\n  puts p\nend",
        "p = make\nwhile p.x < 5\n  p.move(1)\n  next if p.x == 3\n  puts p\nend",
        "make\nmake.sum\np = make\np\np.x = 5\nputs p.x.abs, p.x.to_i",
        "struct C\n  a : Int\n  def self.one : C\n    new(a: 1)\n  end\n  def self.two : C\n    \
         one\n  end\nend\nputs C.two, C.one == C.two",
        "def f(p : Point, n : Int) : Point\n  return p if n == 0\n  p.move(1)\n  f(p, n - 1)\nend\n\
         puts f(ORIGIN, 50), ORIGIN",
        "l = make_line\nl.from = l.to\nl.to.x = 9\nl.from = l.from\nputs l\nl = l\nputs l",
        "struct Deep\n  l : Line\n  m : Line\nend\nd = Deep.new(l: BORDER, m: make_line)\n\
         d.l.from.x += 4\nd.m.shift\nputs d, BORDER, d.l == d.m",
    ]
    .into_iter()
    .enumerate()
    {
        same(&format!("odd_struct_{i}"), &format!("{POINT}{code}"));
    }
}

/// Every way to call takes as much of the call limit as in the interpreter.
#[test]
fn depth_of_struct_calls() {
    let source = "struct In\n  v : Int = 0\n  def ==(o : In) : Bool\n    true\n  end\n  \
                  def hash : Int\n    v\n  end\nend\n\
                  struct Point\n  x : Int = one()\n  i : In = In.new\n  def get : Int\n    x\n  end\n  \
                  def more(n : Int = one()) : Int\n    n\n  end\n  def plain(n : Int = 1) : Int\n    \
                  n\n  end\n  def +(o : Point) : Int\n    1\n  end\n  def <=>(o : Point) : Int\n    \
                  0\n  end\n  def [](i : Int) : Int\n    i\n  end\n  def []=(i : Int, n : Int)\n    \
                  x = n\n  end\n  def <<(n : Int)\n    x = n\n  end\nend\n\
                  def one : Int\n  1\nend\nP = Point.new\n";
    let calls = [
        "P.get",
        "P.plain",
        "P.more",
        "Point.new.x",
        "Point.new(x: 1).x",
        "P.with(x: 2).x",
        "P + P",
        "P <=> P",
        "P < P ? 1 : 2",
        "P[0]",
        "P == P ? 1 : 2",
        "P.i == P.i ? 1 : 2",
    ];
    std::thread::scope(|scope| {
        for (i, call) in calls.into_iter().enumerate() {
            scope.spawn(move || {
                let mut codes = Vec::new();
                for depth in 9994..=9999 {
                    let run = format!(
                        "def f(n : Int) : Int\n  return {call} if n == 0\n  f(n - 1)\nend\nputs f({depth})"
                    );
                    let (code, ..) = same(&format!("depth_{i}"), &format!("{source}{run}"));
                    codes.push(code);
                }
                assert_eq!(codes[0], Some(0), "{call}");
                assert_eq!(codes[5], Some(1), "{call}");
            });
        }
    });
}

// The stack

/// A struct of `count` numbers and a function that calls itself with four such structs: before
/// optimization the copies count too.
fn recursive(count: usize) -> String {
    wide(count)
        + "def f(n : Int) : Int\n  w = Wide.new(a0: n)\n  return w.bump if n == 0\n  f(n - 1) + w.first\nend\n"
}

#[test]
fn big_struct_in_recursion() {
    let source = recursive(7000) + "puts f(2)";
    let folder = save("big_frame", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    let place = "a.dzg:7014:3: not supported yet: function `f` calls itself and needs ";
    assert!(errors.starts_with(place), "{errors}");
    assert!(errors.contains("the limit is 48 KB\n"), "{errors}");
    assert!(!folder.join("a").exists());

    let through = wide(7000)
        + "def a(n : Int) : Int\n  w = Wide.new(a0: n)\n  n == 0 ? w.first : b(n - 1)\nend\n\
           def b(n : Int) : Int\n  a(n)\nend\nputs a(2)";
    let folder = save("big_frame_through", &through);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("function `a` calls itself"), "{errors}");
}

#[test]
fn big_struct_without_recursion() {
    let source = wide(7000)
        + "def f(n : Int) : Int\n  w = Wide.new(a0: n)\n  w.bump\nend\n\
           def g(n : Int) : Int\n  n == 0 ? f(1) : g(n - 1)\nend\nputs f(1), g(9900)";
    same_done("big_apart", &source);
}

/// Sixty levels of pairs: 2^60 numbers.
#[test]
fn struct_of_pairs() {
    let pairs = |count: usize| {
        let mut source = "struct P0\n  n : Int = 1\nend\n".to_string();
        for i in 1..=count {
            let inner = format!("P{0} = P{0}.new", i - 1);
            writeln!(source, "struct P{i}\n  a : {inner}\n  b : {inner}\nend").unwrap();
        }
        source
    };
    let source = pairs(60) + "p = P60.new\nputs 1";
    let folder = save("pairs", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("struct `P60` is bigger than 16 MB"),
        "{errors}"
    );
    // One such struct is 8 MB, but there are several of them.
    let source = pairs(20) + "C = P20.new\ndef f : P20\n  p = C\n  p\nend\nputs f().a == C.b";
    let folder = save("pairs_sum", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("variables of all functions need"),
        "{errors}"
    );
    assert!(errors.contains("the limit is 16 MB"), "{errors}");
}

/// The biggest frames that we still take, at the full depth.
#[test]
fn almost_the_limit() {
    // The interpreter creates so many fields for half a minute, so the answer is counted by hand.
    let compiled = |name: &str, source: &str, answer: i64| {
        let folder = save(name, source);
        assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
        assert_eq!(program(&folder, "a"), done(&format!("{answer}\n")));
    };
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let source = recursive(1500) + "puts f(9990)";
            compiled("almost_limit", &source, 49_905_046);
        });
        // Functions that `clang` can put into the recursive one.
        scope.spawn(|| {
            let mut source = recursive(1500).replace("w.first\nend", "w.first + g0(w.a1)\nend");
            for i in 0..12 {
                let next = if i == 11 { "n".into() } else { format!("g{}(n)", i + 1) };
                writeln!(
                    source,
                    "struct S{i}\n{}  def sum : Int\n    a0 + a200\n  end\nend\n\
                     def g{i}(n : Int) : Int\n  s = S{i}.new(a0: n)\n  s.a200 = {next}\n  s.sum\nend",
                    (0..220).fold(String::new(), |text, i| text + &format!("  a{i} : Int = {i}\n"))
                )
                .unwrap();
            }
            compiled("almost_limit_inside", &(source + "puts f(9980)"), 49_934_931);
        });
    });
}

/// Each function calls the next one twice: a billion calls if all of them are put together.
#[test]
fn chain_of_small_functions() {
    let mut source = String::new();
    for i in 0..30 {
        writeln!(
            source,
            "def f{i}(n : Int) : Int\n  n > 5 ? f{0}(n - 1) : f{0}(n + 1)\nend",
            i + 1
        )
        .unwrap();
    }
    source += "def f30(n : Int) : Int\n  n\nend\nputs f0(1)";
    let start = std::time::Instant::now();
    let folder = save("chain", &source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    assert_eq!(program(&folder, "a"), dzyga(&folder, &["run", "a.dzg"]));
}

// Arrays

const ARRAYS: &str = "\
struct Point
  x : Int = 0
  y : Int = 0
  def move(n : Int)
    x += n
  end
  def move_by(all : borrow Array(Point))
    x += all.size
  end
  def move_twice(n : Int)
    self.move(n)
  end
  def sum(n : Int) : Int
    x + n
  end
  def look(all : borrow mut Array(Point)) : Int
    x
  end
  def <<(all : borrow mut Array(Point)) : Int
    x
  end
  def +(all : borrow mut Array(Point)) : Int
    x
  end
  def [](all : borrow mut Array(Point)) : Int
    x
  end
end
struct Line
  from : Point = Point.new
  def fix(n : Int)
    from.move(n)
  end
end
def total(items : borrow Array(Int)) : Int
  items.size
end
def reset(items : borrow mut Array(Int))
  items << 5
end
def use(items : borrow Array(Int), n : Int)
end
def copy(from : borrow Array(Int), to : borrow mut Array(Int))
end
def same(a : borrow Array(Int), b : borrow Array(Int))
end
def add(items : borrow mut Array(Int), n : Int)
end
def see_points(items : borrow Array(Point))
end
def reset_points(items : borrow mut Array(Point))
end
ready = true
a = [1]
b = [2]
points = [Point.new]
lines = [Line.new]
";

/// What is wrong with arrays in this code, if it stands after `ARRAYS`: the code each error points
/// to and its text.
fn array_errors(code: &str) -> Vec<(String, String)> {
    let source = format!("{ARRAYS}{code}");
    let body = dzyga_syntax::parse(&source).unwrap_or_else(|e| panic!("{code}: {}", e[0].message));
    let lowered = dzyga_ir::lower(&body);
    let program = lowered.program;
    let program = program.unwrap_or_else(|e| panic!("{code}: {}", e[0].message));
    let errors = dzyga_native::check(&program, &lowered.type_errors, &lowered.unsupported);
    let errors = errors.err().unwrap_or_default().into_iter();
    let errors = errors.map(|error| {
        let place = &source[error.span.start..error.span.end];
        (place.to_string(), error.message)
    });
    errors.collect()
}

/// The code is built and gives the same as in the interpreter.
#[track_caller]
fn array_ok(code: &str) -> Outcome {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    assert_eq!(array_errors(code), [], "{code}");
    let name = format!("array_{}", COUNT.fetch_add(1, Ordering::Relaxed));
    same(&name, &format!("{ARRAYS}{code}"))
}

/// Both ways the program panics with this reason, `output` is what it prints before that.
#[track_caller]
fn array_panic(code: &str, output: &str, reason: &str) {
    let (code_, printed, errors) = array_ok(code);
    assert_eq!((code_, &*printed), (Some(1), output), "{code}\n{errors}");
    assert!(errors.contains(&format!("panic: {reason}")), "{errors}");
}

/// Exactly one error with this place and these words.
#[track_caller]
fn array_error(code: &str, place: &str, words: &[&str]) {
    let found = array_errors(code);
    let [(found_place, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(found_place, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

#[test]
fn arrays_that_pass_the_checks() {
    for code in [
        "total([1, 2, 3])\nfor n in [1, 2]\n  puts n\nend\nfor n in [1] << 2\n  puts n\nend",
        "items = if ready then [1] else [2, 3] end\ntotal(items)",
        "items : Array(Int) = ready ? [1] : []\ntotal(items)",
        "total(if ready\n  a = [1, 2, 3]\nelse\n  [1]\nend)",
        "x = ready ? [1] : panic(\"no\")\nputs x",
        "a[0] += 1\na << 2 << 3\na[1] = a[0]\nputs a, a.size, a.empty?, \"#{a}\"",
        "points[0].x = 5\npoints[0].x += 1\npoints[0].move(2)\npoints[0] = points[0].with(x: 1)\n\
         lines[0].from.x = 1\nlines[0].fix(2)\nlines[0].from.move_twice(1)\nputs points, lines",
        "while ready\n  x = [1]\n  total(x)\n  ready = false\nend",
        "a = [a.size]\na = [3]\ntotal(a)",
        "for n in a\n  a[0] = n\nend\na = [9]\nfor n in b\n  a = [n]\nend",
    ] {
        array_ok(code);
    }
}

#[test]
fn parameter_without_borrow() {
    let source = "def total(items : Array(Int)) : Int\n  1\nend\nputs total([1])";
    let expected = [("1:19", "not supported yet: parameter of type `Array(Int)`")];
    check_errors("no_borrow", source, &expected);
    check_errors(
        "no_borrow",
        source,
        &[("1:19", "write `borrow Array(Int)`")],
    );
}

#[test]
fn second_owner_of_an_array() {
    let yet = "not supported yet";
    array_error("x = a", "a", &[yet, "`a`"]);
    array_error("b = a", "a", &[yet, "`a`"]);
    array_error("b = a << 3", "a << 3", &[yet, "`a`"]);
    array_error("a <<= 5", "a <<= 5", &[yet, "`a`"]);
    let assigned = "if ready then a = [1] else [2] end";
    array_error(&format!("x = {assigned}"), assigned, &[yet, "`a`"]);
    array_error("x = [1] << 2", "[1] << 2", &[yet]);
    array_error("x = [[1], [2]]", "[[1], [2]]", &[yet]);
    array_error("x = [a]", "[a]", &[yet]);
    array_error("ITEMS = [1]", "ITEMS = [1]", &[yet, "`ITEMS`"]);
    array_error(
        "def f : Array(Int)\n  [1]\nend\nputs f().size",
        "Array(Int)",
        &[yet],
    );
    array_error(
        "struct Bag\n  items : Array(Int)\nend\nx = Bag.new(items: [1])",
        "Array(Int)",
        &[yet],
    );
}

#[test]
fn array_methods_that_are_not_supported() {
    for (code, place) in [
        ("a.map { |n| n * 2 }", "a.map { |n| n * 2 }"),
        ("a.each { |n| puts n }", "a.each { |n| puts n }"),
        ("puts a.sum", "a.sum"),
        ("x = a.sort", "a.sort"),
        ("puts a.first", "a.first"),
        ("puts a.include?(1)", "a.include?(1)"),
        ("x = a[1..]", "1.."),
        ("puts a == b", "a == b"),
        ("puts a.hash", "a.hash"),
        ("puts a.to_s", "a.to_s"),
        ("x = [0, *a]", "[0, *a]"),
        ("for (x, y) in a\nend", "(x, y)"),
        ("for x, y in a\nend", "a"),
    ] {
        let found = array_errors(code);
        let known = found
            .iter()
            .any(|(at, message)| at == place && message.contains("not supported yet"));
        assert!(known, "{code}: {found:?}");
    }
    let found = array_errors("first, *rest = a");
    assert!(found[0].1.contains("not supported yet"), "{found:?}");
}

#[test]
fn elements_that_are_not_supported() {
    let found = array_errors("def f(names : borrow Array(String))\nend\nf([])");
    let places: Vec<&str> = found.iter().map(|(place, _)| &**place).collect();
    assert_eq!(places, ["Array(String)", "[]"], "{found:?}");
    let yet = |(_, text): &(String, String)| text.contains("not supported yet");
    assert!(found.iter().all(yet), "{found:?}");
    array_error(
        "class Car\nend\ncars = [Car.new]",
        "Car.new",
        &["not supported yet", "`Car`"],
    );
    let found = array_errors("x : Array(Int?) = [nil]");
    assert!(found.iter().any(|(place, _)| place == "nil"), "{found:?}");
    assert!(found.iter().all(yet), "{found:?}");
    let named = "struct Name\n  x : Int = 0\n  def to_s : String\n    \"a\"\n  end\nend\n";
    let code = format!("{named}names = [Name.new]\nputs names");
    array_error(&code, "puts names", &["not supported yet", "`to_s`"]);
    let field = "struct Name\n  name : String\nend\nx : Array(Name) = []";
    array_error(field, "String", &["not supported yet", "`String`"]);
}

#[test]
fn array_with_an_owner_in_a_branch() {
    let yet = "not supported yet";
    let found = array_errors("copy(ready ? a : b, a)");
    let places: Vec<&str> = found.iter().map(|(place, _)| &**place).collect();
    assert_eq!(places, ["copy(ready ? a : b, a)", "a", "b"], "{found:?}");
    assert!(found[1].1.contains(yet), "{found:?}");
    array_error("x = ready ? a : [3]", "a", &[yet, "`a`"]);
    array_error("x = ready ? [3] : a", "a", &[yet, "`a`"]);
    array_error("total(ready ? a << 1 : [3])", "a << 1", &[yet, "`a`"]);
    array_error("total(if ready then a else [3] end)", "a", &[yet, "`a`"]);
    array_error("total(ready ? [1] : (ready ? a : [3]))", "a", &[yet, "`a`"]);
}

#[test]
fn array_as_a_default_value() {
    for call in ["f()", "f([3])"] {
        array_error(
            &format!("def f(items : borrow Array(Int) = [1, 2])\nend\n{call}"),
            "[1, 2]",
            &["not supported yet"],
        );
    }
    array_ok("def f(items : borrow Array(Int), n : Int = items.size)\nend\nf(a)");
}

#[test]
fn new_array_while_the_old_one_is_needed() {
    for code in [
        "use(a, if ready\n  a = [9]\n  1\nelse\n  2\nend)",
        "a << (if ready\n  a = [9]\n  1\nelse\n  2\nend)",
        "a[0] = if ready\n  a = [9]\n  1\nelse\n  2\nend",
        "a[0] += if ready\n  a = [9]\n  1\nelse\n  2\nend",
        "for n in a\n  a = [9]\nend",
        "for n in a << 3\n  a = [9]\nend",
        "for n in a\n  a = [9]\n  break\nend",
        "for n in a\n  for m in b\n    if ready\n      a = [9]\n      panic(\"no\")\n    end\n  end\nend",
        "same(a, if ready\n  a = [9]\nelse\n  [1]\nend)",
    ] {
        array_error(code, "a = [9]", &["not supported yet", "`a`"]);
    }
    let one = "points = [Point.new]";
    let value = format!("if ready\n  {one}\n  1\nelse\n  2\nend");
    for code in [
        format!("points[0].x = {value}"),
        format!("points[0].x += {value}"),
        format!("points[0].move({value})"),
        format!("puts points[0].sum({value})"),
    ] {
        array_error(&code, one, &["not supported yet", "`points`"]);
    }
    let lines = "lines[0].from.move(if ready\n  lines = [Line.new]\n  1\nelse\n  2\nend)";
    array_error(
        lines,
        "lines = [Line.new]",
        &["not supported yet", "`lines`"],
    );
}

// `borrow`

/// The code stands in a function with this parameter.
fn in_function(param: &str, code: &str) -> String {
    let code = code.replace('\n', "\n  ");
    let value = if param.contains("Line") {
        "lines"
    } else if param.contains("Point") {
        "points"
    } else {
        "a"
    };
    format!("def f({param})\n  p = Point.new\n  {code}\nend\nf({value})")
}

#[test]
fn nothing_changes_through_borrow() {
    let advice = &["`items`", "`items : borrow mut Array(Point)`"];
    for (code, place) in [
        ("items << p", "items << p"),
        ("items << p << p", "items << p"),
        ("items[0] = p", "items[0]"),
        ("items[0].x = 5", "items[0].x"),
        ("items[0].x += 5", "items[0].x"),
        ("items[0].move(3)", "items[0].move(3)"),
        ("items[0].move_twice(3)", "items[0].move_twice(3)"),
        ("reset_points(items)", "reset_points(items)"),
        ("reset_points(items: items)", "reset_points(items: items)"),
        ("p.look(items)", "p.look(items)"),
        ("puts p + items", "p + items"),
        ("puts p << items", "p << items"),
        ("puts p[items]", "p[items]"),
        ("puts 1 + p.look(items)", "p.look(items)"),
        ("puts \"#{p.look(items)}\"", "p.look(items)"),
        ("p.move(p.look(items))", "p.look(items)"),
    ] {
        let code = in_function("items : borrow Array(Point)", code);
        let found = array_errors(&code);
        assert!(!found.is_empty(), "{code}");
        let (at, message) = &found[0];
        assert_eq!(at, place, "{code}: {message}");
        for word in advice {
            assert!(message.contains(word), "{code}: {message}");
        }
    }
    for code in [
        "items[0].from.x = 1",
        "items[0].from.move(1)",
        "items[0].fix(1)",
    ] {
        let code = in_function("items : borrow Array(Line)", code);
        let found = array_errors(&code);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert!(found[0].1.contains("borrow mut Array(Line)"), "{found:?}");
    }
    let code = "struct Box\n  def f(items : borrow Array(Int))\n    items << 1\n  end\n  \
                def self.g(items : borrow Array(Int))\n    items[0] = 1\n  end\nend\n\
                Box.new.f(a)\nBox.g(a)";
    let found = array_errors(code);
    assert_eq!(found.len(), 2, "{found:?}");
    let default = "def f(items : borrow Array(Point), n : Int = Point.new.look(items))\nend\n\
                   f(points)";
    array_error(default, "Point.new.look(items)", &["`items`", "borrow mut"]);
}

#[test]
fn reading_through_borrow() {
    for code in [
        "puts items[0].x\np = items[0]\np.x = 5\np.move(2)",
        "puts items.size, items.empty?, items",
        "for p2 in items\n  p2.x = 1\n  puts p2\nend",
        "see_points(items)\nputs items[0].sum(items.size)",
        "x = items[0].with(x: 5)\nx.move(1)",
    ] {
        array_ok(&in_function("items : borrow Array(Point)", code));
    }
    let further = "total(items)\nreset(items)\nitems << 1\nitems[0] = 2\nuse(items, items[0])";
    array_ok(&in_function("items : borrow mut Array(Int)", further));
}

/// Every command shows the same error before the start.
#[test]
fn rules_of_borrow_are_the_same_everywhere() {
    let start = "def add(items : borrow Array(Int))\n  items << 5\nend\n\
                 def copy(from : borrow Array(Int), to : borrow mut Array(Int))\nend\nitems = [1]\n";
    for (i, (code, place, words)) in [
        ("add(items)", "2:3", "`items` is borrowed"),
        ("copy(items, items)", "7:1", "uses `items` twice"),
        (
            "def save(list : borrow Array(Int))\n  x = list\nend",
            "8:7",
            "`list` is borrowed, it cannot be saved",
        ),
        (
            "def set(list : borrow mut Array(Int))\n  list = [1]\nend",
            "8:3",
            "another array cannot be assigned",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("borrow_{i}"), &format!("{start}{code}"));
        let mut seen = Vec::new();
        for command in ["run", "test", "check", "build"] {
            let (status, output, errors) = dzyga(&folder, &[command, "a.dzg"]);
            assert_eq!(status, Some(1), "{command}: {output}");
            seen.push(format!("{output}{errors}"));
        }
        let of_start = seen[0].matches("a.dzg:").count();
        assert_eq!(of_start, if i == 0 { 1 } else { 2 }, "{seen:?}");
        assert!(seen[0].contains(&format!("a.dzg:{place}: ")), "{seen:?}");
        assert!(seen[0].contains(words), "{seen:?}");
        assert!(seen.iter().all(|text| *text == seen[0]), "{seen:?}");
    }
}

#[test]
fn borrowed_strings_only_run() {
    let code = "def f(names : borrow Array(String))\n  puts names.size\nend\nf([\"a\"])";
    let folder = save("borrow_strings", code);
    let (status, output, _) = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!((status, &*output), (Some(0), "1\n"));
    let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(status, Some(1));
    assert!(errors.contains("a.dzg:1:22: not supported yet"), "{errors}");
}

#[test]
fn borrowed_array_cannot_be_saved() {
    for param in ["items : borrow Array(Int)", "items : borrow mut Array(Int)"] {
        for (code, place) in [
            ("other = items", "items"),
            ("other = [1]\nother = items", "items"),
            ("other : Array(Int) = items", "items"),
            ("other = [items]", "items"),
            ("other = ready() ? items : [1]", "items"),
        ] {
            let code = format!(
                "def ready : Bool\n  true\nend\n{}",
                in_function(param, code)
            );
            array_error(&code, place, &["`items`"]);
        }
        // The result type itself is not supported either.
        for body in ["return items", "items", "if true then items else items end"] {
            let code = format!("def f({param}) : Array(Int)\n  {body}\nend\nputs f(a).size");
            let found = array_errors(&code);
            let named = found.iter().any(|(at, message)| {
                body.contains(&**at) && message.contains("`items`") && at != "Array(Int)"
            });
            assert!(named, "{code}: {found:?}");
        }
    }
    let param = "items : borrow mut Array(Int)";
    let found = array_errors(&in_function(param, "other = items << 1"));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "items << 1");
    let bag = "struct Bag\n  items : Array(Int) = []\nend\n";
    for code in [
        "bag = Bag.new(items: items)",
        "bag = Bag.new\nbag.items = items",
    ] {
        let found = array_errors(&format!("{bag}{}", in_function(param, code)));
        let named = found
            .iter()
            .any(|(at, message)| at == "items" && message.contains("`items` is borrowed"));
        assert!(named, "{code}: {found:?}");
    }
    array_error(
        &in_function(param, "items = [1]"),
        "items = [1]",
        &["`items`"],
    );
    array_error(
        &in_function(param, "items = items"),
        "items = items",
        &["`items`"],
    );
    array_ok(&in_function(param, "items << 5"));
}

#[test]
fn one_writes_or_many_read() {
    for (code, name) in [
        ("copy(a, a)", "`a`"),
        ("copy(to: a, from: a)", "`a`"),
        ("copy(a << 1, a)", "`a`"),
        ("copy(a, a << 1 << 2)", "`a`"),
        ("points[0].move_by(points)", "`points`"),
        ("points[0].look(points)", "`points`"),
        (
            "lines[0].from.move_by(points)\npoints[0].look(points)",
            "`points`",
        ),
        ("puts points[0] << points", "`points`"),
        ("puts points[0] + points", "`points`"),
        ("puts points[0][points]", "`points`"),
        ("copy(if ready\n  a = [1]\nelse\n  [2]\nend, a)", "`a`"),
        ("puts 1 + points[0].look(points)", "`points`"),
    ] {
        let found = array_errors(code);
        assert_eq!(found.len(), 1, "{code}: {found:?}");
        assert!(found[0].1.contains(name), "{code}: {found:?}");
    }
    let lines = "struct Eye\n  x : Int = 0\n  def look(all : borrow mut Array(Pair)) : Int\n    x\n  \
                 end\nend\nstruct Pair\n  from : Eye = Eye.new\nend\npairs = [Pair.new]\n";
    let code = format!("{lines}puts pairs[0].from.look(pairs)");
    array_error(&code, "pairs[0].from.look(pairs)", &["`pairs`"]);
    // The same through a parameter.
    let code = in_function("items : borrow mut Array(Int)", "copy(items, items)");
    array_error(&code, "copy(items, items)", &["`items`"]);
    for code in [
        "same(a, a)",
        "copy(a, b)",
        "add(a, a[0])",
        "add(a, total(a))",
        "points[0].move(points.size)",
        "p = points[0]\np.look(points)\np.move_by(points)",
        "lines[0].from.move_by(points)",
        "same(a << 1, a << 2)",
    ] {
        array_ok(code);
    }
}

// Arrays in machine code

/// They print their names, so the order is seen.
const SHOW: &str = "\
def show(n : Int) : Int
  puts n
  n
end
def index(items : borrow mut Array(Int)) : Int
  puts \"index\"
  items << 10
  1
end
def value(items : borrow mut Array(Int)) : Int
  puts \"value\"
  for n in 0...100
    items << n
  end
  items.size
end
def grow(items : borrow mut Array(Int)) : Int
  for n in 0...1000
    items << n
  end
  1
end
def grow_points(items : borrow mut Array(Point)) : Int
  for n in 0...1000
    items << Point.new(x: n)
  end
  1
end
def push_point(items : borrow mut Array(Point)) : Int
  items << Point.new
  5
end
def swap(items : borrow mut Array(Point)) : Int
  items[0] = Point.new(x: 0)
  7
end
def add_one(items : borrow mut Array(Int)) : Int
  items << 1
  items.size
end
";

#[test]
fn array_grows() {
    let code = "items : Array(Int) = []\nfor n in 0...100_000\n  items << n\nend\nsum = 0\n\
                for n in items\n  sum += n\nend\nputs sum, items.size";
    assert_eq!(array_ok(code), done("4999950000\n100000\n"));
}

#[test]
fn order_with_arrays() {
    for code in [
        "a = [1, 2]\na[index(a)] = value(a)\nputs a",
        "a = [1, 2]\na[index(a)] += 1\nputs a",
        "a = [1, 2]\na[index(a)] += value(a)\nputs a",
        "a = [1, 2]\na << value(a) << index(a)\nputs a",
        "a = [value(a), index(a), a.size]\nputs a",
    ] {
        let (_, output, _) = array_ok(&format!("{SHOW}{code}"));
        let indexes = output.lines().filter(|line| *line == "index").count();
        assert_eq!(indexes, code.matches("index(").count(), "{code}\n{output}");
    }
}

#[test]
fn array_that_grew_before_the_call() {
    let show =
        "def see(items : borrow Array(Int), n : Int)\n  puts items.size, items[1000], n\nend\n";
    let (_, output, _) = array_ok(&format!("{SHOW}{show}see(a, grow(a))"));
    assert_eq!(output, "1001\n999\n1\n");
    for (code, first) in [
        (
            "points[0].move(grow_points(points))\nputs points[0].x",
            "1\n",
        ),
        (
            "points[0].x += grow_points(points)\nputs points[0].x",
            "1\n",
        ),
        ("points[0].x = swap(points)\nputs points[0].x", "7\n"),
        ("points[0].move(swap(points))\nputs points[0].x", "7\n"),
        ("points << points[0] << points[0]\nputs points.size", "3\n"),
    ] {
        assert_eq!(array_ok(&format!("{SHOW}{code}")), done(first), "{code}");
    }
    // The same with a struct inside the element.
    let code = "def grow_lines(items : borrow mut Array(Line)) : Int\n  for n in 0...1000\n    \
                items << Line.new\n  end\n  4\nend\nlines[0].from.move(grow_lines(lines))\n\
                lines[0].from.x += grow_lines(lines)\nputs lines[0]";
    assert_eq!(array_ok(code), done("Line(from: Point(x: 8, y: 0))\n"));
}

#[test]
fn new_value_of_a_variable() {
    let code = "items = [0]\nfor n in 0...100\n  row : Array(Int) = []\n  row << n << n + 1\n  \
                items << row[1]\n  next if n % 3 == 0\n  row << 7\n  items = [n] if n == 50\nend\n\
                puts items\nitems = [5]\nputs items\nitems = [items[0], items.size]\nputs items";
    array_ok(code);
    let code = "a = [1]\ntotal(if ready\n  a = [1, 2, 3]\nelse\n  [1]\nend)\nputs a\n\
                x = if ready\n  if a.empty? then [1] else [2, 3] end\nelse\n  [4]\nend\n\
                x << 1\nputs x, a\nputs total(if ready\n  if a.size == 3\n    a = [8, 9]\n  else\n    \
                [5]\n  end\nelse\n  [1]\nend)\nputs a";
    array_ok(code);
}

#[test]
fn text_of_an_array() {
    for code in [
        "puts \"#{a} #{add_one(a)}\"",
        "puts \"#{\"#{a}\"} #{add_one(a)} #{a}\"",
        "for n in 0...3\n  puts \"#{\"#{a}\"} #{if n == 1 then a.size else a[0] end}\"\nend",
        "def f(a : borrow Array(Int)) : Int\n  puts \"#{\"#{a}\"} #{if a.size == 1 then return 5 else 1 end}\"\n  6\nend\nputs f(a), f([1, 2])",
        "empty : Array(Point) = []\nputs empty, [1.5, -0.0, 1e300], [true, false], [-1]",
        "struct Bag\n  line : Line = Line.new\n  private secret : Int = 5\n  ok : Bool = true\nend\n\
         struct None\nend\nputs [Bag.new, Bag.new(ok: false)], [None.new, None.new]",
    ] {
        array_ok(&format!("{SHOW}{code}"));
    }
    array_panic(
        "puts 1\npanic \"bad: #{a << 2} #{points}\"",
        "1\n",
        "bad: [1, 2] [Point(",
    );
}

const NO_ELEMENT: &str = "there is no element with index";
const WALKED: &str = "`<<` changes the size of the array";

#[test]
fn index_outside() {
    for index in ["2", "-1", "9223372036854775807", "-9223372036854775807 - 1"] {
        for code in [
            "puts a[{}]",
            "a[{}]",
            "a[{}] = 5",
            "a[{}] += 1",
            "puts points[{}].x",
            "points[{}].x = 5",
            "points[{}].move(1)",
            "puts points[{}]",
        ] {
            let code = code.replace("{}", index);
            let before = "a = [1, 2]\npoints = [Point.new, Point.new]\nputs 0\n";
            array_panic(&format!("{before}{code}"), "0\n", NO_ELEMENT);
        }
    }
    array_panic("flags : Array(Bool) = []\nputs flags[0]", "", NO_ELEMENT);
}

#[test]
fn what_is_before_the_check_of_the_index() {
    for (code, output) in [
        ("a[9] = show(1)", "1\n"),
        ("a[9] += show(1)", ""),
        ("points[9].x = show(1)", ""),
        ("points[9].x += show(1)", ""),
        ("points[9].move(show(1))", ""),
        ("points[1].x = push_point(points)", ""),
        ("puts a[show(9)]", "9\n"),
    ] {
        array_panic(&format!("{SHOW}{code}"), output, NO_ELEMENT);
    }
    let code = "points << Point.new\npoints[1] = Point.new(x: push_point(points))\nputs points";
    array_ok(&format!("{SHOW}{code}"));
}

#[test]
fn adding_in_a_loop_over_the_array() {
    for code in [
        "for n in a\n  puts n\n  a << n\nend",
        "for n in a\n  puts n\n  reset(a)\nend",
        "for n in a << 2\n  puts n\n  a << n\nend",
        "for n in a\n  for m in a\n  end\n  puts n\n  a << 1\nend",
        "def f(items : borrow mut Array(Int))\n  for n in items\n    puts n\n    reset(items)\n  \
         end\nend\nf(a)",
        "def f(items : borrow mut Array(Int))\n  for n in items\n    return\n  end\nend\n\
         for n in a\n  f(a)\n  puts n\n  a << 1\nend",
    ] {
        array_panic(code, "1\n", WALKED);
    }
}

#[test]
fn adding_after_a_loop_over_the_array() {
    for code in [
        "for n in a\n  break\nend",
        "for n in a\n  next\nend",
        "for n in a\n  for m in a\n    break\n  end\n  next if n == 1\n  break\nend",
        "def f(items : borrow mut Array(Int)) : Int\n  for n in items\n    for m in items\n      \
         return n if m == 1\n    end\n  end\n  0\nend\nputs f(a)",
        "def f(items : borrow Array(Int)) : Int\n  for n in items\n    return n\n  end\n  0\nend\n\
         puts f(a)",
    ] {
        let (code_, output, errors) = array_ok(&format!("{code}\na << 7\nputs a"));
        assert_eq!(code_, Some(0), "{errors}");
        assert!(output.ends_with("[1, 7]\n"), "{code}\n{output}");
    }
}

#[test]
fn everything_with_arrays() {
    let wide: String = (0..16).map(|i| format!("  f{i} : Int = {i}\n")).collect();
    let structs =
        format!("struct Wide\n  x : Int = 0\n{wide}  def move(n : Int)\n    x += n\n  end\nend\n");
    let numbers = "items[0] += 1\nitems[1] -= 1\nitems[1] *= 2\n";
    let own = "items[0].x = 5\nitems[1].x += 2\nitems[1].move(3)\nputs items[0].x, items[1].x\n\
               copy = items[0]\ncopy.x = 100\n";
    for (ty, a, b, more) in [
        ("Int", "1", "-7", numbers),
        ("Float", "1.5", "2", numbers),
        ("Bool", "true", "false", "items[0] = !items[1]\n"),
        ("Point", "Point.new(x: 1, y: 2)", "Point.new", own),
        ("Wide", "Wide.new(x: 1, f15: 7)", "Wide.new", own),
    ] {
        let code = format!(
            "{structs}def see(items : borrow Array({ty}))\n  puts items.size, items.empty?, items\n  \
             for item in items\n    puts item\n  end\nend\n\
             def fill(items : borrow mut Array({ty}), item : {ty}) : {ty}\n  items << item << item\n  \
             items[0] = item\n  see(items)\n  items[1]\nend\n\
             items : Array({ty}) = []\nputs items.empty?, items\nitems << {a} << {b}\n{more}\
             puts items\nputs fill(items, {b}), fill(items, items[1])\nsee([{a}, {b}])\n\
             other : Array({ty}) = ready ? [{b}] : []\nsee(other)\nitems[2] = other[0]\nputs items\n"
        );
        assert_eq!(array_ok(&code).0, Some(0));
    }
}

#[test]
fn methods_with_borrow() {
    let code = "struct Box\n  n : Int = 1\n  def put(items : borrow mut Array(Int), n : Int = \
                items.size) : Int\n    items << n\n    self.n += items[0]\n    items.size\n  end\n  \
                def self.first(items : borrow Array(Int)) : Int\n    items[0]\n  end\nend\n\
                box = Box.new\nputs box.put(a), box.put(a), box, a, Box.first(a)";
    assert_eq!(array_ok(code), done("2\n3\nBox(n: 3)\n[1, 1, 2]\n1\n"));
}

// Memory

/// Builds the program and gives how much memory it takes at most, in MB.
#[track_caller]
fn memory(name: &str, source: &str, expected: &str) -> usize {
    let folder = save(name, source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""), "{source}");
    // It prints what `getrusage` tells about the program.
    let mut command = Command::new("/usr/bin/time");
    let mac = cfg!(target_os = "macos");
    let command = if mac {
        command.arg("-l")
    } else {
        command.args(["-f", "%M"])
    };
    let out = command.arg(folder.join("a")).output().unwrap();
    let (code, output, notes) = outcome(out);
    assert_eq!((code, &*output), (Some(0), expected), "{notes}");
    let line = if mac {
        let mut lines = notes.lines();
        lines.find(|line| line.contains("maximum resident set size"))
    } else {
        notes.lines().last()
    };
    let size = line.and_then(|line| line.split_whitespace().next());
    let size: usize = size.unwrap().parse().unwrap();
    size / if mac { 1 << 20 } else { 1 << 10 }
}

const MAKE: &str = "\
def total(items : borrow Array(Int)) : Int
  items.size
end
def make(n : Int) : Int
  items : Array(Int) = []
  for i in 0...1000
    items << i
  end
  return items[n] if n % 2 == 0
  items.size
end
";

#[test]
fn memory_of_arrays_is_freed() {
    let thousand = (0..1000).map(|n| n.to_string()).collect::<Vec<_>>();
    let thousand = format!("[{}]", thousand.join(", "));
    let passes = "sum = 0\nfor n in 0...100_000\n  ";
    for (name, code, expected) in [
        ("calls", format!("{MAKE}{passes}sum += make(n % 10)\nend\nputs sum"), "50200000\n"),
        (
            "temporary",
            format!("{MAKE}{passes}sum += total({thousand})\nend\nputs sum"),
            "100000000\n",
        ),
        (
            "branches",
            format!(
                "{MAKE}{passes}items = if n % 2 == 0\n    {thousand}\n  else\n    {thousand}\n  \
                 end\n  sum += total(n % 3 == 0 ? {thousand} : [n]) + items[1]\nend\nputs sum"
            ),
            "33500666\n",
        ),
        (
            "loops",
            format!(
                "def find(n : Int) : Int\n  for i in {thousand}\n    break if n % 2 == 0\n    \
                 for j in {thousand}\n      return i + j if j == 3\n    end\n  end\n  0\nend\n\
                 {passes}sum += find(n)\nend\nputs sum"
            ),
            "150000\n",
        ),
        (
            "body",
            "sum = 0\nn = 0\nwhile n < 100_000\n  n += 1\n  items : Array(Int) = []\n  \
             for i in 0...1000\n    items << i\n  end\n  next if n % 2 == 0\n  sum += items[5]\nend\n\
             puts sum"
                .into(),
            "250000\n",
        ),
    ] {
        let size = memory(&format!("memory_{name}"), &code, expected);
        assert!(size < 100, "{name}: {size} MB");
    }
}

#[test]
fn memory_of_texts_is_freed() {
    // Most of these texts are never printed: the function ends in the middle of the line.
    let source = "\
def f(items : borrow Array(Int), n : Int) : Int
  puts \"#{\"#{items}\"} #{if n % 100 != 0 then return 1 else 2 end}\"
  0
end
items : Array(Int) = []
for n in 0...1000
  items << n
end
sum = 0
for n in 0...100_000
  sum += f(items, n)
end
puts sum == 99_000";
    let folder = save("memory_texts_run", source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    let (_, output, _) = program(&folder, "a");
    assert!(output.ends_with("\ntrue\n"));
    let size = memory("memory_texts", source, &output);
    assert!(size < 100, "{size} MB");
}

/// Real arrays do not grow that much in a test, so the first place here is for a huge one.
#[test]
fn no_memory_for_an_array() {
    let folder = save(
        "no_memory",
        "items : Array(Int) = []\nputs 1\nitems << 5\nputs 2",
    );
    // In the first case the number of bytes does not fit in `Int`, in the second nobody has them.
    for room in ["4611686018427387904", "576460752303423488"] {
        let sed = format!("s/\\(umax.*\\) i64 4)/\\1 i64 {room})/");
        assert_eq!(changed(&folder, &sed, ""), done(""));
        let (code, output, errors) = program(&folder, "a");
        assert_eq!((code, &*output), (Some(1), "1\n"), "{errors}");
        let expected = format!(
            "a.dzg:3:1: panic: not enough memory for an array: it needs a place for {room} elements"
        );
        assert!(errors.starts_with(&expected), "{errors}");
    }
}

#[test]
fn sanitizer_finds_memory_that_is_freed_twice() {
    let source = "a = [1, 2]\na << 3\nputs a";
    let folder = save("sanitizer", source);
    let built = sanitized(&folder, "");
    if built.0 != Some(0) {
        // This `clang` came without the sanitizer.
        assert!(built.2.contains("asan"), "{}", built.2);
        return;
    }
    assert_eq!(program(&folder, "a"), done("[1, 2, 3]\n"));
    let twice = "/^  call void @free/p";
    assert_eq!(sanitized(&folder, twice), done(""));
    let (code, _, errors) = program(&folder, "a");
    assert_ne!(code, Some(0));
    assert!(errors.contains("attempting double-free"), "{errors}");
}

// Variables that get a value only in code the program cannot get to

#[test]
fn value_after_a_panic() {
    let point = "struct P\n  x : Int\nend\n";
    for (i, code) in [
        "x = panic(\"a\")\nx = true ? x : 5",
        "x = panic(\"a\")\nx = x > 1 ? x : 3\nputs \"#{x} #{x + 1}\"",
        "x = panic(\"a\")\nx = true ? x : 1.5\nputs(-x)",
        "x = panic(\"a\")\nx = !(true ? x : false)\nputs x",
        "x = panic(\"a\")\nwhile x < 3\n  y = x\n  x = y + 1\nend\nputs x",
        "a = panic(\"a\")\na = true ? a : [1, 2]\nputs a",
        "a = panic(\"a\")\nif true\n  b = a\nend\na = [1]\na << 2\nputs a[0], a",
        "p = panic(\"a\")\np = true ? p : P.new(x: 1)\nq = p\np.x = 5\nputs q.x, p",
        "p = panic(\"a\")\nif true\n  q = p\n  puts q\nend\np = P.new(x: 1)\nputs p",
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{point}{code}");
        same_panic(&format!("after_a_panic_{i}"), &source, "4:5", "a");
    }
}

#[test]
fn value_after_every_branch_left() {
    let source = "def ternary : Int
  x = if true then return 1 else return 2 end
  x = (x > 1 ? x : 3)
  x
end
def loop_after(n : Int) : Int
  x = if n > 0 then return 1 else return 2 end
  while x < 5
    y = x
    x = y + 1
  end
  x
end
def array(n : Int) : Int
  a = if n > 0 then return 1 else return 2 end
  a = n > 5 ? a : [1, 2]
  for i in a
    puts i
  end
  a[0]
end
def inside(n : Int) : Int
  for i in 1..5
    x = if i > n then return i else next end
    x = x > 1 ? x : 3
    puts x
  end
  0
end
puts ternary, loop_after(1), loop_after(0), array(1), array(0), inside(2), inside(9)
x = 1
while true
  y = if x > 2 then break else x end
  x = y + 1
end
puts x";
    let output = same_done("every_branch_left", source);
    assert_eq!(output, "1\n1\n2\n1\n2\n3\n0\n3\n");
}

#[test]
fn mixins_are_not_supported() {
    let shape =
        "mixin Shape\n  abstract def area : Int\n  def twice : Int\n    area * 2\n  end\nend\n";
    let source = format!(
        "{shape}struct Square\n  include Shape\n  area : Int\nend\nputs Square.new(area: 2).twice"
    );
    check_errors(
        "mixins",
        &source,
        &[("8:11", "not supported yet: `include`")],
    );
    check_errors(
        "comparable",
        "def f(x : Comparable) : Bool\n  x > x\nend\nputs f(2)",
        &[("1:11", "not supported yet: type `Comparable`")],
    );
    check_errors(
        "enumerable",
        "puts [1, 2].reject { |n| n > 1 }\nputs [1, 2].first(1)",
        &[
            ("1:6", "not supported yet: a call with a block"),
            ("2:6", "not supported yet: method `first` of an array"),
        ],
    );
    // A mixin that nobody uses is not in the way.
    same("mixin_alone", &format!("{shape}puts 1"));
}

/// A method of an extension is an ordinary function. Mixins do not work yet.
#[test]
fn extensions() {
    let int = "extend Int\n  def open(x : Int = self + 1) : Int\n    helper + x\n  end\n  private\n  \
               def helper : Int\n    self * 10\n  end\nend\nputs 5.open, 5.open(1), (-7).open\n";
    let point = "struct P\n  x : Int\n  y : Int = 2\nend\nextend P\n  def sum : Int\n    \
                 x + self.y + diff\n  end\n  def diff : Int\n    x - y\n  end\n  \
                 def moved(by : Int) : P\n    P.new(x: x + by, y: y)\n  end\nend\n\
                 p = P.new(x: 5)\nputs p.sum, p.moved(3).sum, p\n";
    let end = same("extensions", &format!("{int}{point}"));
    assert_eq!(end, done("56\n51\n-76\n10\n16\nP(x: 5, y: 2)\n"));

    let mixin =
        "mixin Sized\n  abstract def width : Int\n  def twice : Int\n    width * 2\n  end\nend\n";
    let sized = |ty: &str| {
        format!("{mixin}extend {ty}\n  include Sized\n  def width : Int\n    1\n  end\nend\n")
    };
    let soon = "not supported yet";
    check_errors(
        "extension_mixin",
        &format!("{}puts true.twice", sized("Bool")),
        &[("13:6", &format!("{soon}: a method of a mixin"))],
    );
    check_errors(
        "extension_mixin_type",
        &format!(
            "{}def show(s : Sized) : Int\n  s.width\nend\nputs show(true)",
            sized("Bool")
        ),
        &[("13:14", &format!("{soon}: type `Sized`"))],
    );
    check_errors(
        "extension_mixin_struct",
        &format!(
            "struct P\n  x : Int\nend\n{}puts P.new(x: 1).twice",
            sized("P")
        ),
        &[("11:11", &format!("{soon}: `include`"))],
    );
    check_errors(
        "extension_array",
        "extend Array\n  def second : T\n    self[1]\n  end\nend\nputs [1, 2].second",
        &[(
            "6:6",
            &format!("{soon}: a call of a function with `forall`"),
        )],
    );
    assert_eq!(
        same(
            "extension_alone",
            &format!("{}puts true.width", sized("Bool"))
        ),
        done("1\n")
    );
}

#[test]
fn decorators() {
    let shown = "decorator shown(n : Int = 3)\n  around do |call|\n    n += 1\n    puts n, call.name\n    \
                 try call.run\n  end\nend\n";
    let end = same(
        "decorators",
        &format!(
            "{shown}@shown\ndef add(a : Int, b : Int = 2) : Int\n  a + b\nend\nputs add(1)\nstruct \
             P\n  x : Int\n  @shown(7)\n  @shown\n  def move(by : Int)\n    x += by\n  end\nend\np = \
             P.new(x: 1)\np.move(2)\nputs p.x\n"
        ),
    );
    assert_eq!(end, done("4\nadd\n3\n8\nmove\n4\nmove\n3\n"));

    let args =
        "decorator shown\n  around do |call|\n    puts call.args\n    try call.run\n  end\nend\n";
    check_errors(
        "decorator_args",
        &format!("{args}@shown\ndef f(x : Int) : Int\n  x\nend\nputs f(1)"),
        &[("3:10", "not supported yet: `call.args`")],
    );
    check_errors(
        "memoized",
        "class A\n  @memoized\n  def f : Int\n    1\n  end\nend\nputs A.new.f",
        &[("7:6", "not supported yet: an object of `A`")],
    );
}

// Macros

#[test]
fn macros() {
    let output = same_done(
        "macros",
        "macro double(x)\n  quote\n    y = $x\n    y + y\n  end\nend\n\
         macro twice(&body)\n  quote\n    $body\n    $body\n  end\nend\n\
         macro getters(names)\n  names.value.map do |name|\n    quote\n      \
         def $(\"#{name}_next\") : Int\n        $(name) + 1\n      end\n    end\n  end\nend\n\
         struct Point\n  x : Int\n  y : Int\n  getters [:x, :y]\nend\n\
         def f(a : Int) : Int\n  y = 1\n  double(a) * 2 + y\nend\n\
         twice do\n  puts f(3)\nend\np = Point.new(x: 1, y: 5)\nputs p.x_next, p.y_next",
    );
    assert_eq!(output, "13\n13\n2\n6\n");
}

#[test]
fn panic_in_the_code_of_a_macro() {
    let source = "macro part(x)\n  quote\n    1 / $x\n  end\nend\ndef f(a : Int) : Int\n  \
                  part(a)\nend\nputs f(1)\nputs f(0)";
    same_panic("macro_panic", source, "7:3", "division by zero");
    let source = source.replace("1 / $x", "$x.foo");
    check_errors("macro_type", &source, &[("7:3", "macro `part`")]);
}

#[test]
fn an_actor_is_not_supported_yet() {
    let source = "actor Account\n  a : Int = 0\n  b : Int = 0\nend\nAccount.spawn(a: 1, b: 2)\n";
    check_errors(
        "actor",
        source,
        &[("5:1", "not supported yet: actor `Account`")],
    );
    // The language starts it even when nobody calls it.
    check_errors(
        "single_actor",
        "single actor Metrics\nend\nputs 1\n",
        &[("1:14", "not supported yet: actor `Metrics`")],
    );
}

#[test]
fn contracts_are_not_supported_yet() {
    let source = "def f(n : Int) : Int\n  requires n > 0\n  n\nend\nputs f(1)\n";
    check_errors(
        "contracts",
        source,
        &[("2:3", "not supported yet: `requires`")],
    );
}

#[test]
fn own_new_does_not_compile() {
    let class = "class P\n  x : Int\n  def self.new : P\n    super(x: 1)\n  end\nend\n";
    let expected = [("3:18", "type `P`"), ("4:5", "an object of `P`")];
    check_errors("own_new", &format!("{class}p = P.new"), &expected);
}

#[test]
fn shared_table() {
    let text = "shared Hits : Table(String, Int)\nHits[\"a\"] = 1\n";
    let folder = save_project("build_shared_table", &[("a.dzg", text.as_bytes())]);
    let (code, out, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!((code, &*out), (Some(1), ""), "{errors}");
    assert!(errors.contains("not supported yet"), "{errors}");
    assert!(errors.contains("shared table `Hits`"), "{errors}");
    assert_eq!(errors.matches("not supported yet").count(), 1, "{errors}");
    // A table that nobody uses is not in the way.
    let text = "shared Hits : Table(String, Int)\nputs 1\n";
    let folder = save_project("build_unused_table", &[("a.dzg", text.as_bytes())]);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]).0, Some(0));
    assert_eq!(program(&folder, "a"), done("1\n"));
}
