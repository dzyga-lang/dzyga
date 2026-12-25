//! Calls between ordinary files and dynamic ones, `Dynamic` and `.as`.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::lower_files;
use dzyga_syntax::{Sources, check_together, parse_one};

/// What happened: the errors before the run, each with its code, or the output and the reason why
/// the program stopped.
#[derive(Debug, PartialEq)]
enum End {
    Errors(Vec<(String, String)>),
    Output(String, Option<(String, String)>),
}

/// Runs `main.dzg` together with `lib.dzg`. One of them starts with `# dynamic`.
#[track_caller]
fn launch(lib: &str, main: &str) -> End {
    let mut sources = Sources::one("lib.dzg", lib);
    sources.add("main.dzg", main);
    let trees = sources.files().iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    check_together(&trees).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
    let lowered = lower_files(&trees, 1, &sources);
    let show =
        |error: &dzyga_syntax::Error| (sources.text(error.span).to_string(), error.message.clone());
    let program = match lowered.program {
        Ok(program) if lowered.type_errors.is_empty() => program,
        Ok(_) => return End::Errors(lowered.type_errors.iter().map(show).collect()),
        Err(errors) => return End::Errors(errors.iter().map(show).collect()),
    };
    let mut out = Vec::new();
    let env = Env {
        sources: &sources,
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    let stop = run(&program, env).err().map(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => show(&error),
        stop => panic!("{stop:?}"),
    });
    End::Output(String::from_utf8(out).unwrap(), stop)
}

#[track_caller]
fn check(lib: &str, main: &str, expected: &str) {
    let end = launch(lib, main);
    assert_eq!(end, End::Output(expected.into(), None), "{main}");
}

/// There is one error before the run, it points at `code` and has all these `parts`.
#[track_caller]
fn check_error(lib: &str, main: &str, code: &str, parts: &[&str]) {
    let End::Errors(errors) = launch(lib, main) else {
        panic!("there are no errors: {main}");
    };
    let [(place, message)] = &errors[..] else {
        panic!("{main}: {errors:?}");
    };
    assert_eq!(place, code, "{main}: {message}");
    for part in parts {
        assert!(message.contains(part), "{main}: {message}");
    }
}

/// The program prints `output` and panics at `code`, the text has all these `parts`.
#[track_caller]
fn check_panic(lib: &str, main: &str, output: &str, code: &str, parts: &[&str]) {
    let End::Output(printed, Some((place, message))) = launch(lib, main) else {
        panic!("{main}: {:?}", launch(lib, main));
    };
    assert_eq!((&*printed, &*place), (output, code), "{main}: {message}");
    assert!(message.starts_with("panic: "), "{message}");
    for part in parts {
        assert!(message.contains(part), "{main}: {message}");
    }
}

const ADD: &str = "# dynamic\ndef add(a, b) : Int\n  a + b\nend\ndef title : String\n  \"abc\"\nend\n\
                   def give(x) : Dynamic\n  x\nend";

/// The value of a dynamic function that returns `code`.
fn giving(code: &str) -> String {
    format!("# dynamic\ndef value : Dynamic\n  {code}\nend")
}

// Values from a dynamic file

#[test]
fn result_is_dynamic_even_with_a_type() {
    check_error(
        ADD,
        "x : Int = try add(1, 2)",
        "try add(1, 2)",
        &["`Int`", "`Dynamic`", ".as(Int)"],
    );
    check(ADD, "x = (try add(1, 2)).as(Int)\nputs x + 1", "4\n");
    check_error(ADD, "(try title).size", "title", &["`Dynamic`", ".as("]);
}

#[test]
fn call_needs_try() {
    check_error(ADD, "puts add(1, 2)", "add(1, 2)", &["`try`"]);
    check_error(
        ADD,
        "def f\n  puts try add(1, 2)\nend\nf",
        "add(1, 2)",
        &["`raises Error`"],
    );
    check(
        ADD,
        "def f raises Error\n  puts try add(1, 2)\nend\ntry f",
        "3\n",
    );
}

#[test]
fn objects() {
    let lib = "# dynamic\nclass User\n  name : String\n  writable age : Int = 1\n  \
               def self.make : User\n    User.new(name: \"Ira\")\n  end\n  \
               def [](n) : Int\n    n\n  end\nend\nstruct Pair\n  a : Int\n  b : Int\nend";
    check(
        lib,
        "user : User = try User.new(name: \"Anya\")\nputs user.name",
        "Anya\n",
    );
    check_error(
        lib,
        "User.new(name: \"Anya\")",
        "User.new(name: \"Anya\")",
        &["`try`"],
    );
    check_error(
        lib,
        "puts Pair.new(a: 1, b: 2)",
        "Pair.new(a: 1, b: 2)",
        &["`try`"],
    );
    // The parent runs its code too.
    let child = "class Admin < User\nend\n";
    check_error(
        lib,
        &format!("{child}Admin.new(name: \"Anya\")"),
        "Admin.new(name: \"Anya\")",
        &["`try`"],
    );
    check(
        lib,
        &format!("{child}admin = try Admin.new(name: \"Anya\")\nputs admin.name"),
        "Anya\n",
    );
    let user = "user = try User.new(name: \"Anya\")\n";
    check_error(
        lib,
        &format!("{user}user.name.size"),
        "user.name",
        &["Dynamic", ".as("],
    );
    check(lib, &format!("{user}puts user.name.as(String).size"), "4\n");
    check(lib, &format!("{user}puts (try user[3]).as(Int) + 1"), "4\n");
    check(lib, "puts (try User.make).as(User).name", "Ira\n");
}

#[test]
fn variants_and_errors() {
    let lib = "# dynamic\nenum Status\n  paid(sum : Int)\nend\nerror NotFound\n  id : Int\nend";
    let start = "s = Status.paid(5)\nputs s\nbegin\n  raise NotFound.new(id: 1)\n\
                 rescue e : NotFound\n  puts";
    check(
        lib,
        &format!("{start} e.id.as(Int) + 1\nend"),
        "paid(sum: 5)\n2\n",
    );
    check_error(lib, &format!("{start} e.id + 1\nend"), "e.id", &[".as("]);
    check_error(
        lib,
        "s = Status.paid(5)\ncase s\nin :paid(sum) then puts sum + 1\nend",
        "sum",
        &["Dynamic"],
    );
}

#[test]
fn constants() {
    let lib = "# dynamic\nLIMIT = 5\nNAME : String = \"a\"";
    check(lib, "puts LIMIT\nputs LIMIT.as(Int) + 1", "5\n6\n");
    check_error(lib, "puts LIMIT + 1", "LIMIT", &["Dynamic", ".as("]);
    check_error(
        lib,
        "x : String = NAME",
        "NAME",
        &["Dynamic", ".as(String)"],
    );
}

#[test]
fn arguments_are_counted_before_the_run() {
    for (call, part) in [
        ("add(1)", "`b`"),
        ("add(1, 2, 3)", "extra argument"),
        ("add(1, 2, c: 2)", "`c`"),
    ] {
        let End::Errors(errors) = launch(ADD, &format!("puts 1\ntry {call}")) else {
            panic!("{call}");
        };
        assert!(errors[0].1.contains(part), "{errors:?}");
    }
}

// Type `Dynamic`

#[test]
fn what_dynamic_cannot() {
    let mut wrong = Vec::new();
    for code in [
        "x + 1",
        "x.size",
        "x == 3",
        "if x\n  puts 1\nend",
        "while x\n  puts 1\nend",
        "puts !x",
        "puts x && true",
        "puts x ?? 1",
        "puts x?.size",
        "puts x[0]",
        "x.size = 1",
        "x[0] = 1",
        "x.call(1)",
        "case x\nin 1 then puts 1\nin _ then puts 2\nend",
        "for a in x\n  puts a\nend",
        "[*x]",
        "a, b = x",
        "raise x",
        "puts(-x)",
        "x += 1",
        "x..5",
        "puts x.to_s",
    ] {
        let code = format!("x = try add(1, 2)\n{code}");
        let end = launch(ADD, &code);
        let is_right = matches!(&end, End::Errors(errors)
            if errors.len() == 1 && errors[0].0 == "x" && errors[0].1.contains(".as("));
        if !is_right {
            wrong.push(format!("{code}: {end:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn what_dynamic_can() {
    check(
        ADD,
        "x = try add(1, 2)\nputs x\nputs \"sum: #{x}\"\nputs x == nil, x != nil\nputs [x]\n\
         ready = true\ny = ready ? x : 5\nputs y\nputs (x, 1)\n\
         def pass(x : Dynamic) : Dynamic\n  x\nend\nputs pass(x)",
        "3\nsum: 3\nfalse\ntrue\n[3]\n3\n(3, 1)\n3\n",
    );
}

#[test]
fn own_dynamic_type() {
    check(
        ADD,
        "def show(value : Dynamic)\n  puts value\nend\nshow(1)\nshow(\"a\")\nshow(nil)",
        "1\na\n\n",
    );
    // It works without dynamic files too.
    check(
        "def show(value : Dynamic)\n  puts value.as(Int) + 1\nend",
        "show(1)",
        "2\n",
    );
    check_panic(
        "def show(value : Dynamic)\n  puts value.as(Int) + 1\nend",
        "show(\"a\")",
        "",
        "value.as(Int)",
        &["expected Int, got String \"a\""],
    );
}

#[test]
fn arguments_of_dynamic_functions() {
    let lib = "# dynamic\ndef half(x : Float) : Float\n  x / 2\nend\ndef twice(&block)\n  \
               try block.call(1)\n  try block.call(2)\nend\ndef add(a, b) : Dynamic\n  a\nend";
    check(lib, "puts try half(3)", "1.5\n");
    check(lib, "try add([], 1)\ntry add([1], \"a\")", "");
    check(
        lib,
        "f = ->(n : Int) { puts n\n  n }\ntry twice(&f)",
        "1\n2\n",
    );
    check_error(lib, "try twice { |n| puts n + 1 }", "n", &["Dynamic"]);
    check(lib, "try twice { |n| puts n.as(Int) + 1 }", "2\n3\n");
}

// `.as`

#[test]
fn wrong_types() {
    for (value, ty, parts) in [
        ("\"a\"", "Int", ["expected Int, got String \"a\"", ""]),
        ("3", "Float", ["expected Float, got Int 3", ""]),
        ("nil", "Int", ["expected Int, got nil", ""]),
        ("1", "String?", ["expected String?, got Int 1", ""]),
        (
            "(1, 2)",
            "(Int, String)",
            ["(Int, String)", "(Int 1, Int 2)"],
        ),
        ("(1, 2, 3)", "(Int, Int)", ["(Int, Int)", ""]),
        ("[1]", "Hash(Int, Int)", ["Hash(Int, Int)", "Array"]),
        ("->(a, b) { 1 }", "Int -> Int", ["Int -> Int", "2"]),
        ("\"a\"", "User", ["User", "String"]),
        ("User.new", "Admin", ["Admin", "User"]),
        ("5", "nil", ["expected nil, got Int 5", ""]),
    ] {
        let lib = format!("{}\nclass Base\nend", giving(value));
        let main = format!(
            "class User\nend\nclass Admin < User\nend\nx = try value\nputs 1\ny = x.as({ty})\nputs y"
        );
        check_panic(&lib, &main, "1\n", &format!("x.as({ty})"), &parts);
    }
}

#[test]
fn right_types() {
    check(
        "class User\nend\nclass Admin < User\nend\nenum Color\n  red\nend\nerror Lost\nend",
        "# dynamic\nputs 5.as(Int)\nputs nil.as(String?)\nputs (1, \"a\").as((Int, String))\n\
         puts Admin.new.as(User)\nputs [1].as(Array(Int))\nputs Color.red.as(Color)\n\
         puts Lost.new.as(Error)\nputs Lost.new.as(Lost)\nputs nil.as(nil)\n\
         puts ->(a) { a }.as(Int -> Int).call(5)\nputs :a.as(Symbol), 1.5.as(Float), true.as(Bool)",
        "5\n\n(1, \"a\")\nAdmin()\n[1]\nred\nLost\nLost\n\n5\na\n1.5\ntrue\n",
    );
}

#[test]
fn lambda_there_and_back() {
    let start = "f = ->(s : String) { s.size }\nx = try give(f)\n";
    check_panic(
        ADD,
        &format!("{start}y = x.as(Int -> Int)"),
        "",
        "x.as(Int -> Int)",
        &["String -> Int"],
    );
    check(
        ADD,
        &format!("{start}puts x.as(String -> Int).call(\"abc\")"),
        "3\n",
    );
    let raising =
        "error Lost\nend\nf = ->(n : Int) { raise Lost if n > 1\n  n }\nx = try give(f)\n";
    check_panic(
        ADD,
        &format!("{raising}y = x.as(Int -> Int)"),
        "",
        "x.as(Int -> Int)",
        &["raises Lost"],
    );
    check(
        ADD,
        &format!("{raising}y = x.as(Int -> Int raises Lost)\nputs try y.call(1)"),
        "1\n",
    );
}

#[test]
fn where_as_can_be() {
    check_error(ADD, "x = 5\nx.as(Int)", "x", &["`x` is already `Int`"]);
    check_error(ADD, "x = try add(1, 2)\nx.as(Nope)", "Nope", &["`Nope`"]);
    check_error(
        ADD,
        "def f(x : Dynamic, y : T) forall T\n  x.as(T)\nend\nf(1, 2)",
        "T",
        &["`T`"],
    );
    let report = "class Report\n  def as(name : String) : String\n    \"as #{name}\"\n  end\nend\n";
    check(
        ADD,
        &format!("{report}puts Report.new.as(\"pdf\")"),
        "as pdf\n",
    );
    check(report, "# dynamic\nputs Report.new.as(\"pdf\")", "as pdf\n");
    check_error("", "# dynamic\nx = 5\nx.as(Nope)", "Nope", &["`Nope`"]);
}

// Arguments from a dynamic file

#[test]
fn arguments_are_checked_at_the_call() {
    let lib = "def half(n : Int) : Int\n  puts \"body\"\n  n / 2\nend";
    check_panic(
        lib,
        "# dynamic\nhalf(\"a\")",
        "",
        "half(\"a\")",
        &["`n`", "Int", "String"],
    );
    check(lib, "# dynamic\nputs half(4)", "body\n2\n");
}

#[test]
fn fields_are_checked() {
    let lib = "class User\n  writable age : Int\nend\nclass Setter\n  def age=(n : Int)\n    puts n\n  \
               end\nend\nstruct Point\n  x : Int\nend";
    let user = "# dynamic\nuser = User.new(age: 5)\n";
    check_panic(
        lib,
        &format!("{user}user.age = \"5\""),
        "",
        "user.age",
        &["`age`", "Int", "String"],
    );
    check_panic(
        lib,
        "# dynamic\nUser.new(age: \"5\")",
        "",
        "User.new(age: \"5\")",
        &["`age`", "Int", "String"],
    );
    check_panic(
        lib,
        "# dynamic\nSetter.new.age = \"5\"",
        "",
        "Setter.new.age",
        &["Int", "String"],
    );
    check_panic(
        lib,
        "# dynamic\np = Point.new(x: 1)\np.x = nil",
        "",
        "p.x",
        &["`x`", "Int", "nil"],
    );
    check(lib, &format!("{user}user.age = 6\nputs user.age"), "6\n");
}

#[test]
fn variant_copy_and_child() {
    let lib = "enum Shape\n  circle(r : Int)\nend\nstruct P\n  x : Int\nend\n\
               class Animal\n  age : Int\nend";
    for (code, place) in [
        ("Shape.circle(\"a\")", "Shape.circle(\"a\")"),
        ("p = P.new(x: 1)\np.with(x: \"a\")", "p.with(x: \"a\")"),
        (
            "class Cat < Animal\nend\nCat.new(age: \"5\")",
            "Cat.new(age: \"5\")",
        ),
    ] {
        let code = format!("# dynamic\n{code}");
        check_panic(lib, &code, "", place, &["Int", "String"]);
    }
}

#[test]
fn lambda_in_a_built_in_method() {
    let lib = "# dynamic\ndef run(f) : Dynamic\n  [\"a\"].map(&f)\nend";
    let main = "f = ->(n : Int) { n + 1 }\nputs try run(f)";
    check_panic(lib, main, "", "[\"a\"].map(&f)", &["Int", "String"]);
}

#[test]
fn nothing_is_checked_inside_dynamic_files() {
    check(
        "# dynamic\ndef show(n : Int)\n  puts n\nend\nclass A\n  writable x : Int = 1\nend",
        "# dynamic\nshow(\"a\")\na = A.new\na.x = \"b\"\nputs a.x\nputs A.new(x: nil).x",
        "a\nb\n\n",
    );
}

// Dynamic code instead of ordinary one

const ANIMAL: &str = "class Animal\n  def name : String\n    \"animal\"\n  end\nend\n\
                      error NotFound\nend\ndef show(pet : Animal)\n  puts \"show\"\n  \
                      puts pet.name\nend\n\
                      def repeat(n : Int, &block : Int -> Int) : Int\n  try block.call(n)\nend";

#[test]
fn result_of_a_child() {
    let cat =
        "# dynamic\nclass Cat < Animal\n  def name : String\n    5\n  end\nend\nshow(Cat.new)";
    check_panic(
        ANIMAL,
        cat,
        "show\n",
        "pet.name",
        &["name", "String", "Int"],
    );
    let good = cat.replace("    5", "    \"cat\"");
    check(ANIMAL, &good, "show\ncat\n");
    // A dynamic caller takes anything.
    let own = cat.replace("show(Cat.new)", "puts Cat.new.name");
    check(ANIMAL, &own, "5\n");
}

#[test]
fn result_of_a_block() {
    check_panic(
        ANIMAL,
        "# dynamic\nrepeat(1) { |x| \"a\" }",
        "",
        "block.call(n)",
        &["Int", "String"],
    );
    check(ANIMAL, "# dynamic\nputs repeat(1) { |x| x + 1 }", "2\n");
}

#[test]
fn unexpected_error() {
    let cat =
        "# dynamic\nclass Cat < Animal\n  def name : String\n    raise NotFound\n  end\nend\n";
    check_panic(
        ANIMAL,
        &format!("{cat}show(Cat.new)"),
        "show\n",
        "pet.name",
        &["NotFound"],
    );
    // It cannot be caught, as any `panic`.
    let caught = "begin\n  show(Cat.new)\nrescue NotFound\n  puts 1\nend";
    check_panic(
        ANIMAL,
        &format!("{cat}{caught}"),
        "show\n",
        "pet.name",
        &["NotFound"],
    );
}

#[test]
fn error_of_a_block() {
    check(
        ANIMAL,
        "# dynamic\nbegin\n  try repeat(1) { |x| raise NotFound }\nrescue NotFound\n  puts 5\nend",
        "5\n",
    );
}

/// The type from `.as` is a promise, each call checks it.
#[test]
fn lambda_after_as() {
    let lib = "# dynamic\nerror Lost\nend\ndef bad : Dynamic\n  ->(n) { \"BAD\" }\nend\n\
               def loud : Dynamic\n  ->(n) { raise Lost }\nend";
    for (ty, code) in [
        ("Int -> Int", "g.call(1)"),
        ("Int -> Int", "[1].map(&g)"),
        ("Int -> Bool", "[1].select(&g)"),
    ] {
        let bad = format!("g = (try bad).as({ty})\nputs {code}");
        check_panic(lib, &bad, "", code, &["got String \"BAD\""]);
        let loud = format!("g = (try loud).as({ty})\nputs {code}");
        check_panic(lib, &loud, "", code, &["`Lost`"]);
    }
    let caught = "g = (try loud).as(Int -> Int raises Lost)\nbegin\n  puts try g.call(1)\n\
                  rescue Lost\n  puts 7\nend";
    check(lib, caught, "7\n");
}

/// The errors of an ordinary block go through a dynamic function.
#[test]
fn error_of_an_ordinary_block() {
    let lib = "# dynamic\ndef twice(&block) : Dynamic\n  try block.call(1)\nend";
    let main = "error Mine\nend\nbegin\n  try twice { |n| raise Mine }\nrescue Mine\n  puts 1\nend";
    check(lib, main, "1\n");
}

/// There is no `.to` yet, but it is an error and not a crash.
#[test]
fn type_that_is_not_in_as() {
    check_error(
        ADD,
        "puts (try add(1, 2)).to(Array(Int))",
        "Array(Int)",
        &["is a type, not a value"],
    );
}

// Implicit calls

const USER: &str = "# dynamic\nerror Invalid\nend\nclass User\n  name : String = \"\"\n  \
                    def to_s : String\n    \"user\"\n  end\n  def ==(other : User) : Bool\n    true\n  end\n  \
                    def hash : Int\n    1\n  end\n  \
                    def <=>(other : User) : Int\n    0\n  end\n  def []=(i, value)\n    nil\n  end\n  \
                    def name=(value)\n    raise Invalid if value == \"bad\"\n    name = value\n  end\nend";

#[test]
fn implicit_calls_need_no_try() {
    check(
        USER,
        "user = try User.new\nother = try User.new\nputs user\nputs \"#{user}\"\n\
         if user == other\n  puts 1\nend\nputs user < other\nputs user.to_s.size\nuser[0] = 1\n\
         names = {user => 1}\nputs names[other]\nuser.name = \"a\"\nputs user.hash == 1",
        "user\nuser\n1\nfalse\n4\n1\ntrue\n",
    );
}

#[test]
fn implicit_calls_can_only_panic() {
    check_panic(
        USER,
        "user = try User.new\nuser.name = \"bad\"",
        "",
        "user.name",
        &["Invalid"],
    );
    for (method, code, parts) in [
        ("to_s : String\n    5", "puts user", ["to_s", "Int"]),
        ("to_s : String\n    5", "x = user.to_s", ["to_s", "Int"]),
        ("to_s : String\n    raise Bad", "puts user", ["Bad", ""]),
        (
            "==(other : User) : Bool\n    5",
            "user == user",
            ["==", "Int"],
        ),
        (
            "==(other : User) : Bool\n    raise Bad",
            "user == user",
            ["Bad", ""],
        ),
        (
            "<=>(other : User) : Int\n    \"a\"",
            "user < user",
            ["<=>", "String"],
        ),
        ("hash : Int\n    \"a\"", "x = user.hash", ["hash", "String"]),
    ] {
        let hash = if method.starts_with("==") {
            "\n  def hash : Int\n    1\n  end"
        } else {
            ""
        };
        let lib =
            format!("# dynamic\nerror Bad\nend\nclass User\n  def {method}\n  end{hash}\nend");
        let main = format!("user = try User.new\n{code}");
        check_panic(&lib, &main, "", code.trim_start_matches("x = "), &parts);
    }
}

#[test]
fn bang() {
    check(ADD, "puts add!(1, 2)", "3\n");
    check_error(ADD, "add!(1, 2) + 1", "add!(1, 2)", &["Dynamic"]);
    check_panic(ADD, "give!(nil)", "", "give!(nil)", &["nil"]);
    let lib = "# dynamic\nerror Bad\nend\ndef f\n  raise Bad\nend\nclass User\n  def go : Int\n    5\n  end\n\
               end";
    check_panic(lib, "f!", "", "f!", &["Bad"]);
    check(lib, "user = User.new!\nputs user.go!", "5\n");
}

// All places where ordinary code gets a value

/// The ordinary file is `lib`, it must never print `BAD`.
#[test]
fn wrong_value_never_gets_into_ordinary_code() {
    let mut wrong = Vec::new();
    for (place, lib, main) in [
        ("parameter", "def f(n : Int)\n  puts n\nend", "f(\"BAD\")"),
        (
            "named parameter",
            "def f(n : Int, m : Int = 1)\n  puts n, m\nend",
            "f(m: \"BAD\", n: 1)",
        ),
        (
            "parameter after a default value",
            "def f(n : Int = 1, m : Int = n)\n  puts n, m\nend",
            "f(\"BAD\")",
        ),
        (
            "default value reads a parameter",
            "def loud(n : Int) : Int\n  puts n\n  n\nend\n\
             def f(n : Int, m : Int = loud(n))\n  puts m\nend",
            "f(\"BAD\")",
        ),
        ("*parts", "def f(*n : Int)\n  puts n\nend", "f(1, \"BAD\")"),
        (
            "spread",
            "def f(*n : Int)\n  puts n\nend",
            "f(*[1, \"BAD\"])",
        ),
        (
            "method",
            "class A\n  def f(n : Int)\n    puts n\n  end\nend",
            "A.new.f(\"BAD\")",
        ),
        (
            "class method",
            "class A\n  def self.f(n : Int)\n    puts n\n  end\nend",
            "A.f(\"BAD\")",
        ),
        (
            "operator",
            "class A\n  def +(n : Int) : Int\n    puts n\n    1\n  end\nend",
            "A.new + \"BAD\"",
        ),
        (
            "index",
            "class A\n  def [](n : Int) : Int\n    puts n\n    1\n  end\nend",
            "A.new[\"BAD\"]",
        ),
        (
            "field",
            "class A\n  writable n : Int = 1\n  def f\n    puts n\n  end\nend",
            "a = A.new\na.n = \"BAD\"\na.f",
        ),
        (
            "own field",
            "class A\n  writable n : Int = 1\n  def f\n    puts n\n  end\nend",
            "class B < A\n  def g\n    self.n = \"BAD\"\n  end\nend\nb = B.new\nb.g\nb.f",
        ),
        (
            "new",
            "class A\n  n : Int\n  def f\n    puts n\n  end\nend",
            "A.new(n: \"BAD\").f",
        ),
        (
            "with",
            "struct A\n  n : Int\n  def f\n    puts n\n  end\nend",
            "A.new(n: 1).with(n: \"BAD\").f",
        ),
        (
            "super",
            "class A\n  def f(n : Int)\n    puts n\n  end\nend",
            "class B < A\n  def f(n : Int)\n    super(\"BAD\")\n  end\nend\nB.new.f(1)",
        ),
        (
            "enum",
            "enum E\n  a(n : Int)\nend\ndef f(e : E)\n  case e\n  in :a(n) then puts n\n  end\nend",
            "f(E.a(\"BAD\"))",
        ),
        (
            "child",
            "class A\n  def n : Int\n    1\n  end\nend\ndef f(a : A)\n  puts a.n\nend",
            "class B < A\n  def n : Int\n    \"BAD\"\n  end\nend\nf(B.new)",
        ),
        (
            "child in a tuple",
            "class A\n  def n : (Int, Int)\n    (1, 2)\n  end\nend\ndef f(a : A)\n  puts a.n\nend",
            "class B < A\n  def n : (Int, Int)\n    (1, \"BAD\")\n  end\nend\nf(B.new)",
        ),
        (
            "own method of a child",
            "class A\n  def n : Int\n    1\n  end\n  def f\n    puts n\n    puts self.n\n  end\nend",
            "class B < A\n  def n : Int\n    \"BAD\"\n  end\nend\nB.new.f",
        ),
        (
            "lambda",
            "def f(g : Int -> Int)\n  puts g.call(1)\nend",
            "f(->(n) { \"BAD\" })",
        ),
        (
            "lambda as a block",
            "def f(g : Int -> Int)\n  puts [1].map(&g)\nend",
            "f(->(n) { \"BAD\" })",
        ),
        (
            "lambda as a condition",
            "def f(g : Int -> Bool)\n  puts [\"BAD\"].map { |s| [1].select(&g).size > 0 ? s : \"\" }\nend",
            "f(->(n) { 5 })",
        ),
        (
            "block",
            "def f(&block : Int -> Int)\n  puts try block.call(1)\nend",
            "f { |n| \"BAD\" }",
        ),
        (
            "block passed further",
            "def f(&block : Int -> Int) raises Error\n  puts try [1].map(&block)\nend",
            "f { |n| \"BAD\" }",
        ),
        (
            "next in a block",
            "def f(&block : Int -> Int)\n  puts try block.call(1)\nend",
            "f { |n| next \"BAD\" }",
        ),
        (
            "function that gives a lambda",
            "class A\n  def g : (Int -> Int)\n    ->(n) { n }\n  end\nend\n\
             def f(a : A)\n  puts a.g.call(1)\nend",
            "class B < A\n  def g : (Int -> Int)\n    ->(n) { \"BAD\" }\n  end\nend\nf(B.new)",
        ),
        (
            "lazy",
            "class A\n  n : Int\n  def f\n    puts n\n  end\nend",
            "class B < A\n  lazy m : Int = \"BAD\"\nend\nB.new(n: B.new(n: 1).m).f",
        ),
        (
            "error",
            "error E\n  n : Int\nend\ndef f(e : E)\n  puts e.n\nend",
            "f(E.new(n: \"BAD\"))",
        ),
        (
            "message",
            "def f(e : Error)\n  puts \"#{e.message}\"\nend",
            "error E\n  message : String\nend\nf(E.new(message: [\"BAD\"]))",
        ),
    ] {
        match launch(lib, &format!("# dynamic\n{main}")) {
            End::Output(output, Some((_, message)))
                if message.starts_with("panic: ") && !output.contains("BAD") => {}
            end => wrong.push(format!("{place}: {end:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same, but `break` and a constant give the value to an ordinary file only through `.as`.
#[test]
fn values_that_ordinary_code_takes_itself() {
    let lib = "# dynamic\nLIMIT : Int = \"BAD\"\ndef give(&block) : Int\n  try block.call(1)\n  \"BAD\"\n\
               end\nclass Box\n  value : Int = \"BAD\"\nend";
    for value in [
        "LIMIT",
        "(try give { |x| x })",
        "(try Box.new).value",
        "Box.new!.value",
    ] {
        let place = format!("{value}.as(Int)");
        let main = format!("puts 1\nputs {place}");
        let End::Output(output, Some((_, message))) = launch(lib, &main) else {
            panic!("{main}: {:?}", launch(lib, &main));
        };
        assert_eq!(output, "1\n", "{main}");
        assert!(message.contains("expected Int, got String"), "{message}");
    }
    check(lib, "puts (try give { |x| break 5 }).as(Int) + 1", "6\n");
}

// `borrow`

#[test]
fn one_array_twice() {
    let lib = "def copy(from : borrow Array(Int), to : borrow mut Array(Int))\n  puts \"body\"\n  \
               to << from[0]\nend\ndef same(a : borrow Array(Int), b : borrow Array(Int))\n  \
               puts a == b\nend";
    check_panic(
        lib,
        "# dynamic\na = [1]\nb = a\ncopy(a, b)",
        "",
        "copy(a, b)",
        &["`from`", "`to`"],
    );
    check(
        lib,
        "# dynamic\na = [1]\nb = [1]\ncopy(a, b)\nputs b\nsame(a, a)",
        "body\n[1, 1]\ntrue\n",
    );
}
