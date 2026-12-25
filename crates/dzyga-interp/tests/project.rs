//! A project of several files: shared names and constants. Reading files is checked by the command
//! tests.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::{Program, lower_files};
use dzyga_syntax::{Error, Sources, check_together, parse_one};

/// The name of a file and its text, in the order of the files.
type Files<'a> = &'a [(&'a str, &'a str)];

/// The file and the line, the code at that place and the text.
type Found = (String, String, String);

fn compile(files: Files, main: &str) -> (Sources, Result<Program, Vec<Error>>) {
    // `Spinfile` goes before the code, as in a real project.
    let mut sources = Sources::one("Spinfile", "dzyga \"0.1\"\n");
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let code = &sources.files()[1..];
    let trees = code.iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    let main = files.iter().position(|(name, _)| *name == main).unwrap();
    let program = check_together(&trees).and_then(|()| lower_files(&trees, main, &sources).program);
    (sources, program)
}

fn describe(sources: &Sources, error: &Error) -> Found {
    let name = &sources.file(error.span.start).name;
    let (line, _) = sources.line_col(error.span.start);
    let code = sources.text(error.span).to_string();
    (format!("{name}:{line}"), code, error.message.clone())
}

/// Errors before the run.
#[track_caller]
fn errors(files: Files, main: &str) -> Vec<Found> {
    let (sources, program) = compile(files, main);
    let errors = program.expect_err("there are no errors");
    errors.iter().map(|e| describe(&sources, e)).collect()
}

/// There is one error, and it is the same whichever file is run.
#[track_caller]
fn check_error(files: Files, place: &str, code: &str, message: &str) {
    for (main, _) in files {
        let expected = (place.into(), code.into(), message.into());
        assert_eq!(errors(files, main), [expected], "{main}");
    }
}

/// The output and why the program stopped before the end.
fn launch(files: Files, main: &str) -> (String, Option<Found>) {
    let (sources, program) = compile(files, main);
    let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    let mut out = Vec::new();
    let env = Env {
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        args: vec!["x".into()],
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    let stop = run(&program, env).err().map(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => describe(&sources, &error),
        stop => panic!("{stop:?}"),
    });
    (String::from_utf8(out).unwrap(), stop)
}

#[track_caller]
fn check(files: Files, expected: &str) {
    assert_eq!(launch(files, "main.dzg"), (expected.to_string(), None));
}

/// The program printed nothing and stopped.
#[track_caller]
fn check_stop(files: Files, place: &str, code: &str, message: &str) {
    let stop = (place.into(), code.into(), message.into());
    assert_eq!(launch(files, "main.dzg"), (String::new(), Some(stop)));
}

// Names are visible in all files

#[test]
fn parent_from_another_file() {
    check(
        &[
            ("a.dzg", "class Admin < User\nend"),
            ("lib/user.dzg", "class User\n  name : String\nend"),
            ("main.dzg", "puts Admin.new(name: \"Anya\").name"),
        ],
        "Anya\n",
    );
}

#[test]
fn all_kinds_of_names() {
    check(
        &[
            (
                "a.dzg",
                "struct Point\n  x : Int\nend\nerror Lost\n  message : String = \"no\"\nend",
            ),
            (
                "main.dzg",
                "puts Point.new(x: MAX).x\nputs Shop.twice(2)\nc : Color = :red\nputs c\n\
                 begin\n  raise Lost\nrescue e : Lost\n  puts e.message\nend",
            ),
            (
                "z.dzg",
                "enum Color\n  red\nend\nMAX = 5\nmodule Shop\n  def twice(n : Int) : Int\n    n * 2\n  end\nend",
            ),
        ],
        "5\n4\nred\nno\n",
    );
}

#[test]
fn calls_in_both_directions() {
    check(
        &[
            ("lib/text.dzg", "def line : String\n  \"<#{word}>\"\nend"),
            ("main.dzg", "def word : String\n  \"yes\"\nend\nputs line"),
        ],
        "<yes>\n",
    );
}

#[test]
fn variable_of_the_main_file_is_not_visible() {
    let files = [
        ("lib/text.dzg", "def f : Int\n  x\nend"),
        ("main.dzg", "x = 5\nputs f"),
    ];
    let message = "unknown name `x`: there is no variable or function called that";
    let expected = ("lib/text.dzg:2".into(), "x".into(), message.into());
    assert_eq!(errors(&files, "main.dzg"), [expected]);
}

const GONE: &str = "if true\n  v = 1\nend\nputs v";

#[test]
fn function_instead_of_a_closed_variable() {
    check(
        &[("lib/v.dzg", "def v : Int\n  7\nend"), ("main.dzg", GONE)],
        "7\n",
    );
    let files = [("lib/v.dzg", "def w : Int\n  7\nend"), ("main.dzg", GONE)];
    let found = errors(&files, "main.dzg");
    assert_eq!(found.len(), 1);
    assert_eq!((&*found[0].0, &*found[0].1), ("main.dzg:4", "v"));
    assert!(
        found[0].2.starts_with("`v` is created inside `if`"),
        "{found:?}"
    );
}

const GONE_IN_SHOP: &str =
    "module Shop\n  def f : Int\n    if true\n      v = 1\n    end\n    v\n  end\nend";

#[test]
fn closed_variable_and_a_part_of_the_module() {
    let v = "module Shop\n  def v : Int\n    7\n  end\nend";
    let main = ("main.dzg", "puts Shop.f");
    check(&[("a.dzg", GONE_IN_SHOP), ("b.dzg", v), main], "7\n");
    // An inner module sees the functions of the outer one too.
    let inner = GONE_IN_SHOP.replace("Shop", "Cart");
    let inner = format!("module Shop\n{inner}\nend");
    let main = ("main.dzg", "puts Shop::Cart.f");
    check(&[("a.dzg", &inner), ("b.dzg", v), main], "7\n");
    // A function of another module does not fit.
    let other = v.replace("Shop", "Other");
    let found = errors(&[("a.dzg", GONE_IN_SHOP), ("b.dzg", &other)], "b.dzg");
    assert_eq!((&*found[0].0, &*found[0].1), ("a.dzg:6", "v"));
}

#[test]
fn closed_variable_and_a_parent_from_another_file() {
    let class =
        "class Dog < Animal\n  def f : Int\n    if true\n      v = 1\n    end\n    v\n  end\nend";
    let main = ("main.dzg", "puts Dog.new.f");
    let parent = "class Animal\n  def v : Int\n    7\n  end\nend";
    check(&[("a.dzg", class), ("b.dzg", parent), main], "7\n");
    let parent = "class Animal\n  private def v : Int\n    7\n  end\nend";
    let found = errors(&[("a.dzg", class), ("b.dzg", parent), main], "main.dzg");
    assert_eq!((&*found[0].0, &*found[0].1), ("a.dzg:6", "v"));
}

/// The place of the first error in each file.
#[test]
fn closed_variables_in_two_files() {
    let files = [
        (
            "a.dzg",
            "def f\n  if true\n    v = 1\n  end\n  puts v\n  puts v\nend",
        ),
        ("main.dzg", GONE),
    ];
    let found = errors(&files, "main.dzg");
    let places: Vec<&str> = found.iter().map(|(place, ..)| &**place).collect();
    assert_eq!(places, ["a.dzg:5", "main.dzg:4"]);
}

#[test]
fn own_assert_raises_belongs_to_its_file() {
    let own = "class Checks\n  def assert_raises(n : Int) : Int\n    n\n  end\nend";
    let main = "error A\nend\nassert_raises(A) { raise A }\nputs 1";
    check(&[("lib/a.dzg", own), ("main.dzg", main)], "1\n");
}

/// With parentheses right after the name it is an ordinary call, whichever file has the function.
#[test]
fn functions_named_like_words_of_tests() {
    for word in [
        "assert",
        "it",
        "let",
        "before",
        "after",
        "describe",
        "context",
        "assert_raises",
    ] {
        let own = format!("def {word}(n : Int)\n  puts n\nend");
        let calls = format!(
            "{word}(1)\ndef f\n  {word}(2)\nend\nf\nmodule M\n  def g\n    {word}(3)\n  end\nend\nM.g"
        );
        check(&[("lib/a.dzg", &own), ("main.dzg", &calls)], "1\n2\n3\n");
        check(&[("main.dzg", &calls), ("z.dzg", &own)], "1\n2\n3\n");
    }
}

#[test]
fn assert_call_without_a_visible_function() {
    let message = "write `assert` with a space: `assert x`";
    let call = "x = 1\nassert(x)\nassert(x)";
    // A function in a module and a method of another class are not visible from here.
    let own = "module Checks\n  def assert(x : Int)\n  end\nend\n\
               class A\n  def assert(x : Int)\n  end\nend";
    let found = errors(&[("lib/a.dzg", own), ("main.dzg", call)], "main.dzg");
    assert_eq!(
        found,
        [("main.dzg:2".into(), "assert(x)".into(), message.into())]
    );
}

#[test]
fn assert_call_of_a_module_and_a_parent() {
    let own = "module Checks\n  def assert(x : Int)\n    puts x\n  end\nend\n\
               class A\n  def assert(x : Int)\n    puts x\n  end\nend";
    let calls = "module Checks\n  def f\n    assert(1)\n  end\nend\n\
                 class B < A\n  def f\n    assert(2)\n  end\nend\nChecks.f\nB.new.f";
    check(&[("lib/a.dzg", own), ("main.dzg", calls)], "1\n2\n");
}

// Errors in project files

#[test]
fn file_that_is_not_used_is_checked() {
    let files = [
        ("lib/draft.dzg", "def f\n  helo\nend"),
        ("main.dzg", "puts \"a\""),
    ];
    let found = errors(&files, "main.dzg");
    assert_eq!(found.len(), 1);
    assert_eq!((&*found[0].0, &*found[0].1), ("lib/draft.dzg:2", "helo"));
}

// The same name in different files

#[test]
fn repeated_function() {
    check_error(
        &[
            ("lib/a.dzg", "\n\ndef hello\nend"),
            ("lib/b.dzg", "def hello\nend"),
            ("main.dzg", ""),
        ],
        "lib/b.dzg:1",
        "def hello\nend",
        "function `hello` already exists. Other declaration: lib/a.dzg:3",
    );
}

#[test]
fn different_declarations_with_one_name() {
    let module = "module Shop\nend";
    for (first, second, place, code, message) in [
        (
            "class Shop\nend",
            module,
            "b.dzg:1",
            "Shop",
            "class `Shop` already exists. Other declaration: a.dzg:1",
        ),
        (
            module,
            "class Shop\nend",
            "b.dzg:1",
            "Shop",
            "module `Shop` already exists. Other declaration: a.dzg:1",
        ),
        (
            "struct Shop\n  x : Int\nend",
            "enum Shop\n  a\nend",
            "b.dzg:1",
            "Shop",
            "struct `Shop` already exists. Other declaration: a.dzg:1",
        ),
        (
            "enum Shop\n  a\nend",
            "enum Shop\n  b\nend",
            "b.dzg:1",
            "Shop",
            "`enum` `Shop` already exists. Other declaration: a.dzg:1",
        ),
        (
            "error Shop\nend",
            "\nerror Shop\nend",
            "b.dzg:2",
            "Shop",
            "error `Shop` already exists. Other declaration: a.dzg:1",
        ),
        (
            "\nA = 1",
            "A = 2",
            "b.dzg:1",
            "A = 2",
            "constant `A` already exists, it cannot be changed. Other declaration: a.dzg:2",
        ),
        // It is the type that gets another name, whichever file has the constant.
        (
            module,
            "\nShop = 1",
            "a.dzg:1",
            "Shop",
            "`Shop` is already a constant, choose another name for the module. \
             Other declaration: b.dzg:2",
        ),
        (
            "Shop = 1",
            module,
            "b.dzg:1",
            "Shop",
            "`Shop` is already a constant, choose another name for the module. \
             Other declaration: a.dzg:1",
        ),
    ] {
        check_error(&[("a.dzg", first), ("b.dzg", second)], place, code, message);
    }
}

#[test]
fn class_in_two_parts() {
    check_error(
        &[
            ("lib/a.dzg", "class Cart\n  def a\n  end\nend"),
            ("lib/b.dzg", "class Cart\n  def b\n  end\nend"),
        ],
        "lib/b.dzg:1",
        "Cart",
        "class `Cart` already exists. Other declaration: lib/a.dzg:1",
    );
}

#[test]
fn repeat_in_one_file_does_not_name_it() {
    check_error(
        &[("a.dzg", "def f\nend\ndef f\nend"), ("b.dzg", "")],
        "a.dzg:3",
        "def f\nend",
        "function `f` already exists",
    );
}

// A module in several files

#[test]
fn module_in_parts() {
    check(
        &[
            (
                "lib/item.dzg",
                "module Shop\n  class Item\n    price : Int\n    def to_s : String\n      format(price)\n    end\n  end\nend",
            ),
            (
                "lib/prices.dzg",
                "module Shop\n  def format(price : Int) : String\n    \"#{price} #{SIGN}\"\n  end\nend",
            ),
            ("lib/sign.dzg", "module Shop\n  SIGN = \"UAH\"\nend"),
            ("main.dzg", "puts Shop::Item.new(price: 5)"),
        ],
        "5 UAH\n",
    );
}

#[test]
fn nested_module_in_parts() {
    let part = |name: &str, n: u8| {
        format!("module Shop\n  module Cart\n    def {name} : Int\n      {n}\n    end\n  end\nend")
    };
    let main = "puts Shop::Cart.size\nputs Shop::Cart.total";
    let (a, b) = (part("size", 1), part("total", 2));
    check(
        &[("a.dzg", &a), ("b.dzg", &b), ("main.dzg", main)],
        "1\n2\n",
    );
}

#[test]
fn two_parts_in_one_file() {
    let (one, two) = ("module Shop\nend", "module Shop\nend\nmodule Shop\nend");
    let message = "module `Shop` already exists";
    check_error(&[("a.dzg", two)], "a.dzg:3", "Shop", message);
    let other = format!("{message}. Other declaration: a.dzg:1");
    check_error(&[("a.dzg", one), ("b.dzg", two)], "b.dzg:3", "Shop", &other);
    check_error(
        &[("a.dzg", two), ("b.dzg", one)],
        "a.dzg:3",
        "Shop",
        message,
    );
}

#[test]
fn repeat_in_a_module() {
    let part = "module Shop\n  MAX = 5\nend";
    check_error(
        &[("a.dzg", part), ("b.dzg", part)],
        "b.dzg:2",
        "MAX = 5",
        "constant `MAX` already exists, it cannot be changed. Other declaration: a.dzg:2",
    );
    let part = "module Shop\n  def f\n  end\nend";
    check_error(
        &[("a.dzg", part), ("b.dzg", part)],
        "b.dzg:2",
        "def f\n  end",
        "function `f` already exists. Other declaration: a.dzg:2",
    );
}

// Commands in the other files

fn command(main: &str) -> String {
    format!(
        "the file being run is `{main}`, and the other project files can only have \
         declarations, constants and tests. Move this command to `{main}` or to a function"
    )
}

#[test]
fn command_in_another_file() {
    for text in [
        "def f\nend\nx = 5\nputs x",
        // The value of a constant does not add a second error.
        "def f\nend\nx = 5\nMAX = x + 1",
    ] {
        let files = [("lib/text.dzg", text), ("main.dzg", "puts 1")];
        let expected = ("lib/text.dzg:3".into(), "x = 5".into(), command("main.dzg"));
        assert_eq!(errors(&files, "main.dzg"), [expected]);
    }
}

#[test]
fn command_in_the_file_that_is_not_started() {
    let files = [("lib/text.dzg", "def f\nend"), ("main.dzg", "puts \"a\"")];
    let expected = (
        "main.dzg:1".into(),
        "puts \"a\"".into(),
        command("lib/text.dzg"),
    );
    assert_eq!(errors(&files, "lib/text.dzg"), [expected]);
}

#[test]
fn test_in_another_file() {
    let test = "test \"a\" do\n  puts \"test\"\nend\ndescribe \"b\" do\n  it \"c\" do\n  end\nend";
    check(&[("lib/text.dzg", test), ("main.dzg", "puts 1")], "1\n");
    let typo = "test \"a\" do\n  putss 1\nend";
    let found = errors(
        &[("lib/text.dzg", typo), ("main.dzg", "puts 1")],
        "main.dzg",
    );
    assert_eq!(found[0].0, "lib/text.dzg:2");
}

// Constants of the other files

#[test]
fn order_of_files_does_not_matter() {
    check(
        &[
            ("lib/a.dzg", "TOTAL = PRICE * 2"),
            ("lib/b.dzg", "PRICE = 10"),
            ("main.dzg", "puts TOTAL"),
        ],
        "20\n",
    );
}

#[test]
fn constant_is_computed_once_before_the_commands() {
    check(
        &[
            ("lib/a.dzg", "FIRST = LIMIT + LIMIT"),
            (
                "lib/b.dzg",
                "def load : Int\n  puts \"loading\"\n  3\nend\nLIMIT = load()",
            ),
            ("main.dzg", "puts \"start\"\nputs LIMIT + FIRST"),
        ],
        "loading\nstart\n9\n",
    );
}

#[test]
fn constants_are_computed_in_file_order() {
    let say = "def say(s : String) : String\n  puts s\n  s\nend\n";
    let b = format!("{say}B1 = say(\"b1\")\nmodule M\n  B2 = say(\"b2\")\nend\nB3 = say(\"b3\")");
    check(
        &[
            ("a.dzg", "A = say(\"a\")"),
            ("b.dzg", &b),
            (
                "main.dzg",
                "module M\n  X = say(\"x\")\nend\nputs \"start\"",
            ),
            ("z.dzg", "module M\n  Z = say(\"z\")\nend"),
        ],
        "a\nb1\nb2\nb3\nz\nx\nstart\n",
    );
}

#[test]
fn broken_constant_stops_the_program() {
    check_stop(
        &[("lib/a.dzg", "A = 1 / 0"), ("main.dzg", "puts 1")],
        "lib/a.dzg:1",
        "1 / 0",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn error_from_a_constant_is_not_rescued() {
    let load = "error NotFound\n  message : String = \"empty\"\nend\n\
                def load : Int raises NotFound\n  raise NotFound\nend\nB = try load()";
    let expected = ("lib/b.dzg:5", "raise NotFound", "NotFound: empty");
    for a in [
        "A = B rescue 1",
        "A = 1\ndef f : Int\n  B rescue 1\nend\nC = f()",
    ] {
        let files = [
            ("lib/a.dzg", a),
            ("lib/b.dzg", load),
            ("main.dzg", "puts 1"),
        ];
        check_stop(&files, expected.0, expected.1, expected.2);
    }
    // The value catches its own error itself.
    let own = load.replace("try load()", "load() rescue 4");
    check(&[("lib/b.dzg", &own), ("main.dzg", "puts B")], "4\n");
}

#[test]
fn finally_around_a_broken_constant() {
    let a = "def f : Int\n  begin\n    B\n  finally\n    puts \"end\"\n  end\nend\nA = f()";
    let b = "error Bad\nend\ndef g : Int raises Bad\n  raise Bad\nend\nB = try g()";
    let (out, stop) = launch(&[("a.dzg", a), ("b.dzg", b), ("main.dzg", "")], "main.dzg");
    assert_eq!(out, "end\n");
    assert_eq!(stop.unwrap().0, "b.dzg:4");
}

#[test]
fn constant_is_read_from_everywhere() {
    check(
        &[
            (
                "a.dzg",
                "A1 = [1, 2].map { |n| n + C1 }\nA2 = ->() { C2 }.call()\nA3 = sum()\nA4 = Box.new(n: 1).n\n\
                 A5 = C4.x\nA6 = \"#{Show::C5}\"\n\
                 def sum(a : Int = C3) : Int\n  a + 1\nend\nstruct Box\n  n : Int\n  m : Int = C1\nend",
            ),
            (
                "c.dzg",
                "C1 = 10\nC2 = 20\nC3 = 30\nstruct P\n  x : Int\nend\nC4 = P.new(x: 40)\n\
                 class Show\n  C5 = C6 + 1\n  C6 = 49\nend",
            ),
            ("main.dzg", "puts A1, A2, A3, A4, A5, A6"),
        ],
        "[11, 12]\n20\n31\n1\n40\n50\n",
    );
}

#[test]
fn object_in_a_constant_of_another_file() {
    check_stop(
        &[
            (
                "a.dzg",
                "B = 1\nclass User\nend\nmodule Shop\n  ADMIN = User.new\nend",
            ),
            ("main.dzg", "puts 1"),
        ],
        "a.dzg:5",
        "ADMIN = User.new",
        "TypeError: constant `Shop::ADMIN` cannot hold an object of class `User`",
    );
}

#[test]
fn type_of_a_constant_from_another_file() {
    let files = [("a.dzg", "RATE : Float = 2"), ("main.dzg", "puts RATE")];
    check(&files, "2.0\n");
}

#[test]
fn arguments_are_visible_in_other_files() {
    let a = "FIRST = ARGS[0]\ndef args : Array(String)\n  ARGS\nend";
    check(
        &[("lib/a.dzg", a), ("main.dzg", "puts args, FIRST")],
        "[\"x\"]\nx\n",
    );
}

/// Each constant reads the next one, so the first one is computed last.
fn chain(count: usize) -> Vec<(String, String)> {
    let files = (0..count).map(|i| {
        let value = if i + 1 < count {
            format!("C{} + 1", i + 1)
        } else {
            "1".into()
        };
        (format!("lib/{i:05}.dzg"), format!("C{i} = {value}"))
    });
    let main = ("main.dzg".to_string(), "puts C0".to_string());
    files.chain([main]).collect()
}

fn launch_chain(count: usize) -> (String, Option<Found>) {
    let files = chain(count);
    let files: Vec<_> = files
        .iter()
        .map(|(name, text)| (&**name, &**text))
        .collect();
    launch(&files, "main.dzg")
}

#[test]
fn long_chain_of_constants() {
    assert_eq!(launch_chain(1000), ("1000\n".into(), None));
    let (out, stop) = launch_chain(12_000);
    assert_eq!(out, "");
    assert_eq!(stop.unwrap().2, "RecursionError: recursion is too deep");
}

// Constants of the file being run

#[test]
fn constant_of_the_main_file_is_not_ready() {
    let a = "def f : Int\n  1\nend\nLIMIT = MAX + 1";
    check_stop(
        &[("lib/a.dzg", a), ("main.dzg", "puts 1\nMAX = 5")],
        "lib/a.dzg:4",
        "MAX",
        "NoValueError: constant `MAX` has no value yet: it will get one when execution reaches \
         main.dzg:2",
    );
    let main = "module Shop\n  MAX = 5\nend";
    let files = [("lib/a.dzg", "LIMIT = Shop::MAX + 1"), ("main.dzg", main)];
    let (_, stop) = launch(&files, "main.dzg");
    assert!(stop.unwrap().2.contains("`Shop::MAX`"));
}

#[test]
fn text_in_one_file_does_not_name_it() {
    check_stop(
        &[("lib/a.dzg", ""), ("main.dzg", "puts MAX\nMAX = 5")],
        "main.dzg:1",
        "MAX",
        "NoValueError: constant `MAX` has no value yet",
    );
}

#[test]
fn constant_of_the_main_file_from_a_function() {
    let files = [
        ("lib/a.dzg", "def max : Int\n  MAX\nend"),
        ("main.dzg", "MAX = 5\nputs max"),
    ];
    check(&files, "5\n");
}

// A circle in constants

#[test]
fn circle_of_two_files() {
    check_stop(
        &[
            ("lib/a.dzg", "A = B + 1"),
            ("lib/b.dzg", "B = A + 1"),
            ("main.dzg", ""),
        ],
        "lib/b.dzg:1",
        "A",
        "NoValueError: the value of constant `A` depends on itself: `A` → `B` → `A`",
    );
}

#[test]
fn circle_through_a_function() {
    check_stop(
        &[
            ("lib/a.dzg", "A = size()"),
            ("lib/b.dzg", "def size : Int\n  A\nend"),
            ("main.dzg", ""),
        ],
        "lib/b.dzg:2",
        "A",
        "NoValueError: the value of constant `A` depends on itself: `A` → `A`",
    );
}

#[test]
fn constant_that_reads_itself() {
    check_stop(
        &[("a.dzg", "A = A + 1"), ("main.dzg", "")],
        "a.dzg:1",
        "A",
        "NoValueError: the value of constant `A` depends on itself: `A` → `A`",
    );
}

/// The constant we started with is not in the circle.
#[test]
fn circle_through_a_module() {
    check_stop(
        &[
            ("a.dzg", "START = Shop::X\nmodule Shop\n  X = Y\nend"),
            ("b.dzg", "module Shop\n  Y = [1].map { |n| n + X }\nend"),
            ("main.dzg", ""),
        ],
        "b.dzg:2",
        "X",
        "NoValueError: the value of constant `Shop::X` depends on itself: \
         `Shop::X` → `Shop::Y` → `Shop::X`",
    );
}

#[test]
fn files_refer_to_each_other_without_a_circle() {
    check(
        &[
            ("lib/a.dzg", "A = 1\nC = B"),
            ("lib/b.dzg", "B = A"),
            ("main.dzg", "puts C"),
        ],
        "1\n",
    );
}

// The place of an error in `assert_raises`

#[test]
fn assert_raises_names_the_other_file() {
    let a = "error A\nend\nerror B\nend\ndef f raises B\n  raise B\nend";
    let check = "assert_raises(A) { try f }";
    let (_, stop) = launch(&[("lib/a.dzg", a), ("main.dzg", check)], "main.dzg");
    let expected = "assert_raises failed\n  expected: A\n  got:      B\n  line:     lib/a.dzg:6";
    assert_eq!(stop.unwrap().2, expected);
}

// Mixins

#[test]
fn mixin_from_another_file() {
    let named = "mixin Named\n  def hello : String\n    \"hi\"\n  end\nend";
    let user = "class User\n  include Named\nend";
    check(
        &[
            ("lib/named.dzg", named),
            ("lib/user.dzg", user),
            ("main.dzg", "puts User.new.hello"),
        ],
        "hi\n",
    );
    check(
        &[
            ("a.dzg", user),
            ("main.dzg", "puts User.new.hello"),
            ("z.dzg", named),
        ],
        "hi\n",
    );
    let wrong = "mixin Named\n  def hello\n    puts sise\n  end\nend";
    check_error(
        &[("lib/named.dzg", wrong), ("lib/user.dzg", user)],
        "lib/named.dzg:3",
        "sise",
        "unknown name `sise`: there is no variable or function called that. If the types with this \
         mixin have it, write `abstract def sise` in the mixin",
    );
}

#[test]
fn shared_table_from_another_file() {
    let main = "note(\"a\")\nHits[\"b\"] = 5\nputs Hits[\"a\"] ?? 0, Hits[\"b\"] ?? 0";
    let note = "def note(key : String)\n  Hits[key] = 1\nend";
    let files = [
        ("lib/hits.dzg", "shared Hits : Table(String, Int)"),
        ("lib/note.dzg", note),
        ("main.dzg", main),
    ];
    check(&files, "1\n5\n");
}

#[test]
fn shared_table_from_a_dynamic_file() {
    let files = [
        ("hits.dzg", "# dynamic\nshared Hits : Table(String, Int)"),
        ("main.dzg", "puts (Hits[\"a\"] ?? 0) + 1"),
    ];
    check(&files, "1\n");
}

#[test]
fn constant_that_is_first_needed_in_the_block_of_update() {
    let table = "shared Hits : Table(String, Int)\nFIRST = Hits.update(\"a\") { |old| LIMIT }";
    let limit = "LIMIT = Hits.size + 10";
    let main = ("main.dzg", "puts FIRST");
    // Ready before the block.
    let files = [("lib/a.dzg", limit), ("lib/b.dzg", table), main];
    check(&files, "10\n");
    let files = [("lib/a.dzg", table), ("lib/b.dzg", limit), main];
    let (out, stop) = launch(&files, "main.dzg");
    let (place, code, message) = stop.unwrap();
    assert_eq!((&*out, &*place, &*code), ("", "lib/b.dzg:1", "Hits"));
    assert!(message.contains("the block of `update` cannot do this: it uses shared table `Hits`"));
}
