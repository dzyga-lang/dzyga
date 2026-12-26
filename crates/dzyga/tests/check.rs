//! Checks before the run: `dzyga check`, type errors in every command and `# dynamic`.

mod common;

use std::path::Path;
use std::process::Command;

use common::*;

type Outcome = (Option<i32>, String, String);

fn dzyga_in(folder: &Path, args: &[&str]) -> Outcome {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.env_remove("DZYGA_ENV");
    let out = command.args(args).current_dir(folder).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn one(name: &str, source: &str, command: &str) -> Outcome {
    let folder = save_project(name, &[("a.dzg", source.as_bytes())]);
    dzyga_in(&folder, &[command, "a.dzg"])
}

/// The first line of each error: the place and the text.
fn places(errors: &str) -> Vec<&str> {
    let lines = errors.lines().filter(|line| line.contains(".dzg:"));
    lines.collect()
}

/// The program is not run, and the command gives one error with these words.
#[track_caller]
fn check_one(name: &str, source: &str, command: &str, place: &str, words: &[&str]) {
    let (code, stdout, stderr) = one(name, source, command);
    assert_eq!((code, &*stdout), (Some(1), ""), "{stderr}");
    let found = places(&stderr);
    assert_eq!(found.len(), 1, "{stderr}");
    assert!(found[0].starts_with(place), "{stderr}");
    for word in words {
        assert!(found[0].contains(word), "{stderr}");
    }
}

// dzyga check

#[test]
fn correct_file() {
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/numbers.dzg");
    let done = (Some(0), String::new(), String::new());
    assert_eq!(dzyga_in(Path::new("."), &["check", example]), done);
    let project = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/project");
    assert_eq!(dzyga_in(Path::new(project), &["check"]), done);
    assert_eq!(one("check_no_run", "puts 1\nexit 5", "check"), done);
}

#[test]
fn check_shows_the_error_of_run() {
    let source = "x : Int = 1.5\nputs x";
    let error = one("check_error", source, "check");
    assert_eq!(error, one("check_error_run", source, "run"));
    check_one("check_error_2", source, "check", "a.dzg:1:11: ", &["`Int`"]);
}

#[test]
fn check_shows_warnings() {
    let source = "n = 1\nfor n in 1..2\n  puts n\nend\nputs n";
    let (code, stdout, stderr) = one("check_warning", source, "check");
    assert_eq!((code, &*stdout), (Some(0), ""));
    assert!(stderr.contains("warning: `n` already exists"), "{stderr}");
}

/// The code stands in the program twice, but the person wrote it once.
#[test]
fn check_shows_an_error_from_a_macro_once() {
    let twice = "macro twice(x, &body)\n  quote\n    puts $x\n    $body\n    puts $x\n    $body\n  \
                 end\nend\n";
    let source = format!("{twice}twice(1) do\n  puts nope\nend");
    let words = &["unknown name `nope`"];
    check_one("check_macro_once", &source, "check", "a.dzg:10:8: ", words);
    check_one(
        "check_macro_once_run",
        &source,
        "run",
        "a.dzg:10:8: ",
        words,
    );
    let source = format!("{twice}twice(lost) do\n  puts nope\nend");
    let (_, _, stderr) = one("check_macro_two", &source, "check");
    assert_eq!(places(&stderr).len(), 2, "{stderr}");
    let warned = "n = 1\ntwice(n) do\n  for n in 1..2\n    puts n\n  end\nend\nputs n";
    let (code, _, stderr) = one("check_macro_warning", &format!("{twice}{warned}"), "check");
    assert_eq!(code, Some(0), "{stderr}");
    assert_eq!(stderr.matches("warning: ").count(), 1, "{stderr}");
}

#[test]
fn check_the_whole_project() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", b"puts double(2)"),
        (
            "lib/a.dzg",
            b"def double(n : Int) : Int\n  n * 2\nend\ntest \"a\" do\n  x : Int = 1.5\nend",
        ),
    ];
    let folder = save_project("check_project", files);
    for args in [&["check"][..], &["check", "main.dzg"]] {
        let (code, stdout, stderr) = dzyga_in(&folder, args);
        assert_eq!((code, &*stdout), (Some(1), ""), "{args:?}");
        assert_eq!(places(&stderr).len(), 1, "{stderr}");
        assert!(stderr.starts_with("lib/a.dzg:5:13: "), "{stderr}");
    }
}

#[test]
fn commands_of_every_file_are_checked() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("a.dzg", b"x : Int = 1.5"),
        ("b.dzg", b"y : Int = true"),
    ];
    let folder = save_project("check_commands", files);
    let (code, _, stderr) = dzyga_in(&folder, &["check"]);
    assert_eq!(code, Some(1));
    assert_eq!(places(&stderr).len(), 2, "{stderr}");
}

/// A file with commands is a program, and `run` lets only one file of the project have them.
#[test]
fn check_of_one_file_is_as_strict_as_run() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b"dzyga \"0.1\""),
        ("main.dzg", b"puts twice(2)"),
        (
            "lib.dzg",
            b"def twice(x : Int) : Int\n  x * 2\nend\ntest \"twice\" do\n  assert twice(2) == 4\nend",
        ),
        ("other.dzg", b"puts 1"),
    ];
    let folder = save_project("check_two_mains", &files);
    let checked = dzyga_in(&folder, &["check", "main.dzg"]);
    assert_eq!(checked, dzyga_in(&folder, &["run", "main.dzg"]));
    assert_eq!((checked.0, &*checked.1), (Some(1), ""));
    let found = places(&checked.2);
    assert_eq!(found.len(), 1, "{found:?}");
    let words = "other.dzg:1:1: the file being run is `main.dzg`";
    assert!(found[0].starts_with(words), "{found:?}");
    // Each of the two is a program here, and `lib.dzg` is not.
    let done = (Some(0), String::new(), String::new());
    assert_eq!(dzyga_in(&folder, &["check", "lib.dzg"]), done);
    assert_eq!(dzyga_in(&folder, &["check"]), done);

    let folder = save_project("check_one_main", &files[..3]);
    for file in ["main.dzg", "lib.dzg"] {
        assert_eq!(dzyga_in(&folder, &["check", file]), done);
    }
}

/// Tests of all files are still checked, although `run` skips them.
#[test]
fn check_of_one_file_with_commands_looks_into_tests() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b"dzyga \"0.1\""),
        ("main.dzg", b"puts 1"),
        ("lib.dzg", b"test \"one\" do\n  x : Int = 1.5\nend"),
    ];
    let folder = save_project("check_main_tests", &files);
    let (code, _, errors) = dzyga_in(&folder, &["check", "main.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(places(&errors)[0].starts_with("lib.dzg:2:13: "), "{errors}");
}

#[test]
fn wrong_usage_of_check() {
    let folder = save_project("check_usage", &[("a.dzg", b"")]);
    for (args, problem) in [
        (&["check", "a.dzg", "b.dzg"][..], "`b.dzg` is extra"),
        (&["check", "--all"], "unknown option `--all`"),
        (&["check", "a.dzg", "--all"], "unknown option `--all`"),
        (&["check"], "no file given"),
    ] {
        let (code, stdout, stderr) = dzyga_in(&folder, args);
        assert_eq!((code, &*stdout), (Some(2), ""), "{args:?}");
        assert!(stderr.contains(problem), "{stderr}");
        assert!(stderr.contains("Usage: "), "{stderr}");
    }
    let (code, _, stderr) = dzyga_in(&folder, &["check", "no.dzg"]);
    assert_eq!(code, Some(1));
    assert!(stderr.contains("could not read `no.dzg`"), "{stderr}");
    let (_, help, _) = dzyga_in(&folder, &["--help"]);
    assert!(help.contains("dzyga check [FILE.dzg]"), "{help}");
}

#[test]
fn calls_with_a_bang() {
    let source = "puts [1].first!, find!(1)\ntest \"a\" do\n  find!(2)\nend\n\
                  def find!(n : Int) : Int?\n  n\nend\nclass A\n  def self.make! : Int\n    1\n  end\nend\n";
    let expected = "a.dzg:1:10: first!\na.dzg:1:18: find!\n".to_string();
    let found = one("check_bang", source, "check");
    assert_eq!((found.0, &found.1), (Some(0), &expected), "{}", found.2);
    // Errors go without the list.
    let (code, stdout, _) = one(
        "check_bang_error",
        "puts [1].first!\nputs 1 + true",
        "check",
    );
    assert_eq!((code, &*stdout), (Some(1), ""));
    let source = "x = [\"1\"].map(&:to_i!)\nputs \"#{x.first!} #{x[0]}\"";
    let expected = "a.dzg:1:16: to_i!\na.dzg:2:11: first!\n".to_string();
    let found = one("check_bang_symbol", source, "check");
    assert_eq!((found.0, &found.1), (Some(0), &expected), "{}", found.2);
}

// Types in every command

#[test]
fn both_errors_in_every_command() {
    let source = "x = 1 + true\ny : Int = 1.5";
    let all = ["run", "test", "check", "build"].map(|command| {
        let (code, stdout, stderr) = one("two_errors", source, command);
        assert_eq!((code, &*stdout), (Some(1), ""), "{command}");
        assert_eq!(places(&stderr).len(), 2, "{command}: {stderr}");
        stderr
    });
    assert!(all.iter().all(|errors| *errors == all[0]), "{all:#?}");
}

#[test]
fn function_nobody_calls() {
    let source = "puts 1\ndef extra\n  x : Int = 1.5\nend";
    for command in ["run", "check", "build"] {
        let name = format!("extra_{command}");
        check_one(&name, source, command, "a.dzg:3:13: ", &["`Int`"]);
    }
}

#[test]
fn no_test_is_run() {
    let source = "test \"a\" do\n  puts 1\nend\ntest \"b\" do\n  x = 1 + \"a\"\nend";
    let words = &["`+`", "`Int`", "`String`"];
    check_one("types_in_tests", source, "test", "a.dzg:5:7: ", words);
}

#[test]
fn errors_in_names_go_first() {
    let source = "x : Int = 1.5\nputs coutn";
    check_one("names_first", source, "run", "a.dzg:2:6: ", &["`coutn`"]);
}

#[test]
fn error_instead_of_a_panic() {
    let source = "puts \"a\"\n\"a\".round";
    let words = &["`round`", "`String`"];
    check_one("instead_of_panic", source, "run", "a.dzg:2:1: ", words);
    let (code, stdout, stderr) = one("dynamic_panic", &format!("# dynamic\n{source}"), "run");
    assert_eq!((code, &*stdout), (Some(1), "a\n"));
    assert!(stderr.contains("a.dzg:3:1: NoMethodError: "), "{stderr}");
    // A panic because of the value itself stays.
    let (code, _, stderr) = one("value_panic", "zero = 0\nputs 5 / zero", "run");
    assert_eq!(code, Some(1));
    assert!(stderr.contains("Error: "), "{stderr}");
}

// `# dynamic`

#[test]
fn dynamic_file() {
    for (name, source, output) in [
        (
            "untyped",
            "def double(x)\n  puts x * 2\nend\ndouble(2)",
            "4\n",
        ),
        ("no_type", "def f(x : Nope)\n  puts x\nend\nf(1)", "1\n"),
        ("question", "def ok? : Int\n  5\nend\nputs ok?", "5\n"),
        ("float", "x : Float = 1 + 2\nputs x", "3\n"),
    ] {
        let source = format!("# dynamic\n{source}");
        let found = one(&format!("dynamic_{name}"), &source, "run");
        assert_eq!(found, (Some(0), output.into(), String::new()), "{source}");
        let (code, _, stderr) = one(&format!("dynamic_check_{name}"), &source, "check");
        assert_eq!((code, &*stderr), (Some(0), ""), "{source}");
    }
    let (code, _, stderr) = one("dynamic_plus", "# dynamic\nputs 1 + \"a\"", "run");
    assert_eq!(code, Some(1));
    assert!(stderr.contains("a.dzg:2:6: TypeError: "), "{stderr}");
    let source = "# dynamic\nputs coutn";
    check_one("dynamic_typo", source, "run", "a.dzg:2:6: ", &["`coutn`"]);
}

#[test]
fn dynamic_and_ordinary_files() {
    let code = "def f_NAME\n  x = 1 + \"a\"\nend";
    let a = format!("# dynamic\n{}", code.replace("NAME", "a"));
    let b = code.replace("NAME", "b");
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("a.dzg", a.as_bytes()),
        ("b.dzg", b.as_bytes()),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("dynamic_two_files", files);
    let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!((code, &*stdout), (Some(1), ""));
    assert_eq!(places(&stderr).len(), 1, "{stderr}");
    assert!(stderr.starts_with("b.dzg:2:7: "), "{stderr}");
}

/// The specs say `panic` about these programs in a dynamic file.
#[test]
fn ordinary_and_dynamic_answers() {
    for (name, source, place) in [
        ("exit", "exit \"1\"", "a.dzg:1:6: "),
        ("exit_false", "exit false", "a.dzg:1:6: "),
        ("exit_nil", "exit nil", "a.dzg:1:6: "),
        ("bound_nil", "x = 1..nil\nputs x", "a.dzg:1:8: "),
        ("bound", "x = 1..2.5\nputs x", "a.dzg:1:8: "),
        (
            "letters",
            "for c in \"a\"..\"z\"\n  puts c\nend",
            "a.dzg:1:10: ",
        ),
        ("range_index", "puts (1..3)[0]", "a.dzg:1:6: "),
    ] {
        let (code, stdout, stderr) = one(&format!("ordinary_{name}"), source, "run");
        assert_eq!((code, &*stdout), (Some(1), ""), "{name}");
        assert!(stderr.starts_with(place), "{stderr}");
        assert!(!stderr.contains("panic"), "{stderr}");
        let source = format!("# dynamic\n{source}");
        let (code, _, stderr) = one(&format!("dynamic_{name}"), &source, "run");
        assert_eq!(code, Some(1), "{name}");
        assert!(stderr.contains("Error: "), "{stderr}");
    }
}

const SHOP: &str = "\
class User
  name : String = \"\"
  position : Spot = Spot.new
  points : Array(Spot) = [Spot.new]
  lazy total : Int = 5
  lazy place : Spot = Spot.new
  private token : String = \"\"
  def rename(name : String)
    puts name
  end
  def spot : Spot
    position
  end
  private def secret : Int
    1
  end
end
class Order
  id : Int = 1
  def mark(status : Status)
    puts status
  end
  def run(&block : Int -> nil)
    block.call(1)
  end
  def apply(change : Int -> Int) : Int
    change.call(1)
  end
  def all(first : Int, *more : Int)
    puts first
  end
end
struct Spot
  x : Int = 0
  def move(dx : Int)
    x += dx
  end
  def add : Spot
    x += 1
    self
  end
end
struct Card
  owner : User
end
class Placed
  position : Spot = Spot.new
  def position=(value : Spot)
    position = value
  end
end
error NotFound
  id : Int
  at : Spot = Spot.new
end
error Bad
  user : User
end
enum Status
  ok
  failed
end
enum Payment
  pending
  paid(sum : Int)
end
def make : Spot
  Spot.new
end
user = User.new
order = Order.new
gone = NotFound.new(id: 7)
payment = Payment.pending
";

/// An ordinary file tells about it before the run, a dynamic one stops at the call. The words are
/// in both texts.
#[test]
fn own_types_in_both_kinds_of_files() {
    for (i, (code, words)) in [
        // Classes
        ("user.run", &["run", "User"][..]),
        ("user.rename(name: \"a\", step: 4)", &["step", "rename"]),
        ("user.rename(\"a\", \"b\")", &["rename"]),
        ("user.rename", &["rename", "name"]),
        ("order.run", &["run", "block"]),
        ("order.run { |m, n| puts m, n }", &["1", "2"]),
        ("order.apply(->(m, n) { m })", &["2", "1"]),
        ("order.all", &["all", "first"]),
        ("order.all(1, 2, more: 3)", &["more"]),
        ("order.all(1, 2, last: 3)", &["last", "all"]),
        ("puts user.secret", &["secret", "private"]),
        ("ADMIN = User.new(name: \"Anya\")", &["ADMIN", "User"]),
        ("CARD = Card.new(owner: User.new)", &["CARD", "User"]),
        ("BAD = Bad.new(user: User.new)", &["BAD", "User"]),
        // Fields
        ("user.name = \"Olya\"", &["name", "writable"]),
        ("puts user.token", &["token", "private"]),
        ("user.age = 5", &["age", "User"]),
        ("n = 1\nn.name = 2", &["name", "Int"]),
        ("user.name(\"x\")", &["name", "no arguments"]),
        (
            "class P\n  def up(other : Q)\n    other.level = 5\n  end\nend\n\
             class Q < P\n  level : Int = 1\nend\nP.new.up(Q.new)",
            &["level", "writable"],
        ),
        ("user.position.x = 5", &["position", "writable"]),
        ("user.position.move(3)", &["writable"]),
        ("Placed.new.position.x = 5", &["position", "setter"]),
        ("user.total = 5", &["total", "lazy"]),
        ("user.place.x = 7", &["place", "lazy"]),
        // Structs
        ("make().x = 5", &["x", "copy"]),
        ("make().move(3)", &["copy"]),
        ("user.spot.x = 5", &["x", "copy"]),
        ("s = make\ns.add.add", &["copy"]),
        // Errors
        ("gone.id = 8", &["id", "errors never change"]),
        ("gone.message = \"no\"", &["message"]),
        ("gone.at.x = 5", &["errors never change"]),
        ("puts gone.code", &["code", "NotFound"]),
        ("puts gone == 7", &["NotFound", "Int"]),
        // Enums
        ("order.mark(:okk)", &["okk", "Status"]),
        ("puts payment == :paid", &["in :paid(_)"]),
        ("puts payment == :pendng", &["pendng", "Payment"]),
        ("puts payment == Status.ok", &["Payment", "Status"]),
        ("puts Status.ok < Status.failed", &["<", "Status"]),
        ("puts payment.sum", &["sum", "Payment", "`in`"]),
        ("payment.sum = 5", &["sum", "Payment"]),
        // Operators
        ("puts user == 5", &["User", "Int"]),
        ("puts user == order", &["User", "Order"]),
        ("puts make < make", &["<", "Spot"]),
    ]
    .into_iter()
    .enumerate()
    {
        for (kind, first) in [("ordinary", ""), ("dynamic", "# dynamic\n")] {
            let source = format!("{first}puts \"start\"\n{SHOP}{code}");
            let (status, stdout, stderr) = one(&format!("own_{kind}_{i}"), &source, "run");
            let is_dynamic = kind == "dynamic";
            let output = if is_dynamic { "start\n" } else { "" };
            assert_eq!((status, &*stdout), (Some(1), output), "{code}: {stderr}");
            assert_eq!(stderr.contains("Error: "), is_dynamic, "{code}: {stderr}");
            assert_eq!(places(&stderr).len(), 1, "{code}: {stderr}");
            let missing = words
                .iter()
                .find(|word| !places(&stderr)[0].contains(**word));
            assert_eq!(missing, None, "{code}: {stderr}");
        }
    }
}

/// The value itself is wrong, and only a dynamic file gets this far.
#[test]
fn results_of_the_wrong_type() {
    for (i, (def, code, words)) in [
        (
            "def ==(other : A) : Bool\n    5\n  end\n  def hash : Int\n    1\n  end",
            "puts A.new == A.new",
            ["`Bool`", "`Int`"],
        ),
        (
            "def <=>(other : A) : Int\n    \"a\"\n  end",
            "puts A.new < A.new",
            ["`Int`", "`String`"],
        ),
        (
            "def hash : Int\n    \"a\"\n  end",
            "puts Set[A.new].size",
            ["`Int`", "`String`"],
        ),
        (
            "def to_s : String\n    5\n  end",
            "puts A.new",
            ["`String`", "`Int`"],
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("class A\n  {def}\nend\n{code}");
        check_one(
            &format!("result_{i}"),
            &source,
            "run",
            "a.dzg:3:5: ",
            &words,
        );
        let source = format!("# dynamic\n{source}");
        let (status, _, stderr) = one(&format!("result_dynamic_{i}"), &source, "run");
        assert_eq!(status, Some(1), "{source}");
        assert!(stderr.contains("Error: "), "{stderr}");
    }
}

/// In a dynamic file only a literal right in the argument gets the type of the parameter.
#[test]
fn numbers_through_a_dot() {
    let class = "class Calc\n  def half(x : Float) : Float\n    x / 2\n  end\n  \
                 def first(items : Array(Float)) : Float\n    items.first!\n  end\n  \
                 def run(&block : Int -> Float) : Float\n    block.call(0)\n  end\nend\n\
                 calc = Calc.new\n";
    for (i, (code, ordinary, dynamic)) in [
        ("calc.half(3)", "1.5\n", "1.5\n"),
        ("calc.first([1, 2])", "1.0\n", "1\n"),
        ("calc.run { |_| 1 }", "1.0\n", "1\n"),
    ]
    .into_iter()
    .enumerate()
    {
        for (kind, first, expected) in [("", "", ordinary), ("dynamic", "# dynamic\n", dynamic)] {
            let source = format!("{first}{class}puts {code}");
            let found = one(&format!("numbers_{kind}_{i}"), &source, "run");
            assert_eq!(found, (Some(0), expected.into(), String::new()), "{code}");
        }
    }
    let status = "enum Status\n  ok\nend\nclass Order\n  def show(all : Array(Status))\n    puts all\n  \
                  end\nend\nOrder.new.show([:ok])";
    for (name, first, expected) in [("", "", "[ok]\n"), ("dynamic", "# dynamic\n", "[:ok]\n")] {
        let found = one(
            &format!("symbols_{name}"),
            &format!("{first}{status}"),
            "run",
        );
        assert_eq!(found, (Some(0), expected.into(), String::new()));
    }
    let source = format!("# dynamic\n{class}puts calc.half(dbg(3))");
    let expected = "a.dzg:14:16: 3 = 3\n".to_string();
    assert_eq!(
        one("numbers_dbg", &source, "run"),
        (Some(0), "1.5\n".into(), expected)
    );
    let source = format!("{class}n = 3\nputs calc.half(n)");
    check_one("numbers_var", &source, "run", "a.dzg:14:16: ", &[".to_f"]);
    let (_, stdout, _) = one(
        "numbers_var_dynamic",
        &format!("# dynamic\n{source}"),
        "run",
    );
    assert_eq!(stdout, "1\n");
}

const MACROS: &str = "macro double(value)\n  quote\n    x = $value\n    x + x\n  end\nend\n\
                      macro noisy(x)\n  dbg x.value\n  nil\nend\n";

#[test]
fn macros_in_tests() {
    let source = format!(
        "{MACROS}test \"in a test\" do\n  noisy 5\n  assert double(2) == 4\nend\n\
         test \"broken\" do\n  assert double(2) == 5\nend\n"
    );
    let (code, output, errors) = one("macros_in_tests", &source, "test");
    assert_eq!(code, Some(1), "{errors}");
    assert!(output.contains("✓ in a test"), "{output}");
    assert!(output.contains("✗ broken"), "{output}");
    assert!(output.contains("a.dzg:16:10: "), "{output}");
    assert!(output.contains("  assert double(2) == 5\n"), "{output}");
    // The macro has run once.
    assert_eq!(errors, "a.dzg:8:3: x.value = 5\n");
}

#[test]
fn tests_from_a_macro() {
    let source = "macro both(names)\n  names.value.map do |name|\n    quote\n      test \"has #{$name}\" do\n        \
                  assert $name.size == 1\n      end\n    end\n  end\nend\nboth [\"a\", \"bc\"]\n";
    let folder = save_project(
        "check_tests_from_a_macro",
        &[
            ("Spinfile", b""),
            ("a.dzg", source.as_bytes()),
            ("b.dzg", b""),
        ],
    );
    for args in [&["test", "a.dzg"][..], &["test"]] {
        let (code, output, errors) = dzyga_in(&folder, args);
        assert_eq!((code, &*errors), (Some(1), ""), "{output}");
        assert!(output.contains("✓ has a"), "{output}");
        assert!(output.contains("has bc (a.dzg:10)"), "{output}");
    }
    let (_, output, _) = dzyga_in(&folder, &["test", "b.dzg"]);
    assert_eq!(output, "No tests\n");
}

#[test]
fn error_in_a_macro_is_shown_once() {
    let source = format!("puts \"start\"\n{MACROS}x = double(oops)\n");
    for command in ["run", "test", "check", "build"] {
        let (code, output, errors) = one("macro_error", &source, command);
        assert_eq!((code, &*output), (Some(1), ""), "{command}: {errors}");
        assert_eq!(errors.matches("unknown name `oops`").count(), 1, "{errors}");
        assert_eq!(places(&errors).len(), 1, "{command}: {errors}");
    }
    let source = "puts \"start\"\nmacro m()\n  compile_error \"no way\"\nend\nm\n";
    for command in ["run", "test", "check", "build"] {
        let (code, output, errors) = one("compile_error", source, command);
        assert_eq!((code, &*output), (Some(1), ""), "{command}");
        assert_eq!(errors, "a.dzg:5:1: no way\nm\n^\n", "{command}");
    }
}

#[test]
fn bangs_in_a_file_with_macros() {
    let source = format!(
        "{MACROS}def g! : Int\n  1\nend\ndef f(x : Int?) : Int\n  double(g!)\nend\ntest \"a\" do\n  f(1)\nend\n"
    );
    let (code, output, errors) = one("macro_bangs", &source, "check");
    assert_eq!((code, &*errors), (Some(0), ""), "{output}");
    assert_eq!(output, "a.dzg:15:10: g!\n");
}

#[test]
fn files_for_macros_in_tests() {
    let source = "macro names(path)\n  list = File.read!(path.value).lines\n  quote\n    $list\n  end\nend\n\
                  test \"list\" do\n  assert names(\"list.txt\") == [\"a\", \"b\"]\nend\n";
    let folder = save_project(
        "check_files_for_macros",
        &[
            ("Spinfile", b""),
            ("lib/a.dzg", source.as_bytes()),
            ("list.txt", b"a\nb\n"),
        ],
    );
    // The path goes from the root, not from the current folder.
    for (from, args) in [("lib", &["test", "a.dzg"][..]), ("lib", &["test"])] {
        let (code, output, errors) = dzyga_in(&folder.join(from), args);
        assert_eq!((code, &*errors), (Some(0), ""), "{output}");
        assert!(output.contains("✓ list"), "{output}");
    }
}
