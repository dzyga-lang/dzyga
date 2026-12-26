//! Calls between ordinary files and dynamic ones, `Dynamic` and `.as`.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::{Ty, Types, block_methods, builtin_methods, lower_files};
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
        settings: &dzyga_interp::Settings::default(),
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
    assert!(message.contains("Error: "), "{message}");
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
        "x : Int = add(1, 2)",
        "add(1, 2)",
        &["`Int`", "`Dynamic`", ".as(Int)"],
    );
    check(ADD, "x = add(1, 2).as(Int)\nputs x + 1", "4\n");
    check_error(ADD, "title.size", "title", &["`Dynamic`", ".as("]);
}

#[test]
fn call_can_raise_any_error() {
    check(ADD, "puts add(1, 2), add(1, 2)", "3\n3\n");
    check_error(
        ADD,
        "def f\n  puts add(1, 2)\nend\nf",
        "add(1, 2)",
        &["`raises Error`"],
    );
    check_error(
        ADD,
        "def f\n  puts add(1, 2)\nend\nf",
        "add(1, 2)",
        &["`raises Error`"],
    );
    check(ADD, "def f raises Error\n  puts add(1, 2)\nend\nf", "3\n");
}

#[test]
fn objects() {
    let lib = "# dynamic\nclass User\n  name : String\n  writable age : Int = 1\n  \
               def self.make : User\n    User.new(name: \"Ira\")\n  end\n  \
               def [](n) : Int\n    n\n  end\nend\nstruct Pair\n  a : Int\n  b : Int\nend";
    check(
        lib,
        "user : User = User.new(name: \"Anya\")\nputs user.name",
        "Anya\n",
    );
    check(lib, "puts User.new(name: \"Anya\").name", "Anya\n");
    let words = &["`raises Error`"];
    let inside = |code: &str| format!("def f\n  {code}\nend");
    let user = "User.new(name: \"Anya\")";
    check_error(lib, &inside(user), user, words);
    let pair = "Pair.new(a: 1, b: 2)";
    check_error(lib, &inside(pair), pair, words);
    // The parent runs its code too.
    let child = "class Admin < User\nend\n";
    let admin = "Admin.new(name: \"Anya\")";
    check_error(lib, &format!("{child}{}", inside(admin)), admin, words);
    check(
        lib,
        &format!("{child}admin = Admin.new(name: \"Anya\")\nputs admin.name"),
        "Anya\n",
    );
    let user = "user = User.new(name: \"Anya\")\n";
    check_error(
        lib,
        &format!("{user}user.name.size"),
        "user.name",
        &["Dynamic", ".as("],
    );
    check(lib, &format!("{user}puts user.name.as(String).size"), "4\n");
    check(lib, &format!("{user}puts (user[3]).as(Int) + 1"), "4\n");
    check(lib, "puts User.make.as(User).name", "Ira\n");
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
        let End::Errors(errors) = launch(ADD, &format!("puts 1\n{call}")) else {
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
        let code = format!("x = add(1, 2)\n{code}");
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
        "x = add(1, 2)\nputs x\nputs \"sum: #{x}\"\nputs x == nil, x != nil\nputs [x]\n\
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
               block.call(1)\n  block.call(2)\nend\ndef add(a, b) : Dynamic\n  a\nend";
    check(lib, "puts half(3)", "1.5\n");
    check(lib, "add([], 1)\nadd([1], \"a\")", "");
    check(lib, "f = ->(n : Int) { puts n\n  n }\ntwice(&f)", "1\n2\n");
    check_error(lib, "twice { |n| puts n + 1 }", "n", &["Dynamic"]);
    check(lib, "twice { |n| puts n.as(Int) + 1 }", "2\n3\n");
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
            "class User\nend\nclass Admin < User\nend\nx = value\nputs 1\ny = x.as({ty})\nputs y"
        );
        check_panic(&lib, &main, "1\n", &format!("x.as({ty})"), &parts);
    }
}

#[test]
fn right_types() {
    check(
        "class User\nend\nclass Admin < User\nend\nenum Color\n  red\nend\nerror Lost\nend",
        "# dynamic\nputs 5.as(Int)\nputs nil.as(String?)\nputs (1, \"a\").as((Int, String))\n\
         puts Admin.new.as(User)\nputs [1].to(Array(Int)).as(Array(Int))\nputs Color.red.as(Color)\n\
         puts Lost.new.as(Error)\nputs Lost.new.as(Lost)\nputs nil.as(nil)\n\
         puts ->(a) { a }.as(Int -> Int).call(5)\nputs :a.as(Symbol), 1.5.as(Float), true.as(Bool)",
        "5\n\n(1, \"a\")\nAdmin()\n[1]\nred\nLost\nLost\n\n5\na\n1.5\ntrue\n",
    );
}

#[test]
fn lambda_there_and_back() {
    let start = "f = ->(s : String) { s.size }\nx = give(f)\n";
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
    let raising = "error Lost\nend\nf = ->(n : Int) { raise Lost if n > 1\n  n }\nx = give(f)\n";
    check_panic(
        ADD,
        &format!("{raising}y = x.as(Int -> Int)"),
        "",
        "x.as(Int -> Int)",
        &["raises Lost"],
    );
    check(
        ADD,
        &format!("{raising}y = x.as(Int -> Int raises Lost)\nputs y.call(1)"),
        "1\n",
    );
}

#[test]
fn where_as_can_be() {
    check_error(ADD, "x = 5\nx.as(Int)", "x", &["`x` is already `Int`"]);
    check_error(ADD, "x = add(1, 2)\nx.as(Nope)", "Nope", &["`Nope`"]);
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
fn field_to_s_of_a_dynamic_class() {
    for field in ["to_s : String = 5", "lazy to_s : String = 5"] {
        let lib = format!("# dynamic\nclass B < A\n  {field}\nend\ndef made : A\n  B.new\nend");
        let main = "class A\nend\ndef text(a : A) : String\n  a.to_s\nend\n\
                    def size(a : T) : Int forall T\n  a.to_s.size\nend\n";
        for call in ["text", "size"] {
            let main = format!("{main}puts {call}(made.as(A))");
            let parts = ["`to_s` of class `B`", "Int", "String"];
            check_panic(&lib, &main, "", "a.to_s", &parts);
        }
    }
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
    let main = "f = ->(n : Int) { n + 1 }\nputs run(f)";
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
                      def repeat(n : Int, &block : Int -> Int) : Int\n  block.call(n)\nend";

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
        "# dynamic\nbegin\n  repeat(1) { |x| raise NotFound }\nrescue NotFound\n  puts 5\nend",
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
        let bad = format!("g = (bad).as({ty})\nputs {code}");
        check_panic(lib, &bad, "", code, &["got String \"BAD\""]);
        let loud = format!("g = (loud).as({ty})\nputs {code}");
        check_panic(lib, &loud, "", code, &["`Lost`"]);
    }
    let caught = "g = loud.as(Int -> Int raises Lost)\nbegin\n  puts g.call(1)\n\
                  rescue Lost\n  puts 7\nend";
    check(lib, caught, "7\n");
}

/// An error fits where its parent is written, also when it comes from a dynamic file.
#[test]
fn heir_of_an_error() {
    let lib = "# dynamic\nerror Failed\n  id : Int = 1\nend\nerror Lost < Failed\nend\nerror Other\nend\n\
               def lost : Dynamic\n  Lost.new\nend\ndef other : Dynamic\n  Other.new\nend\n\
               def loud : Dynamic\n  ->(n) { raise Lost }\nend\n\
               def wrong : Dynamic\n  ->(n) { raise Other }\nend";
    let show = "def show(e : Failed)\n  puts e\nend\n";
    check(lib, &format!("{show}show((lost).as(Failed))"), "Lost\n");
    let code = "other.as(Failed)";
    check_panic(
        lib,
        &format!("{show}show({code})"),
        "",
        code,
        &["expected Failed, got Other"],
    );
    let call = |name: &str| {
        format!(
            "g = ({name}).as(Int -> Int raises Failed)\nbegin\n  puts g.call(1)\n\
             rescue e : Failed\n  puts e\nend"
        )
    };
    check(lib, &call("loud"), "Lost\n");
    check_panic(lib, &call("wrong"), "", "g.call(1)", &["`Other`"]);
}

/// The errors of an ordinary block go through a dynamic function.
#[test]
fn error_of_an_ordinary_block() {
    let lib = "# dynamic\ndef twice(&block) : Dynamic\n  block.call(1)\nend";
    let main = "error Mine\nend\nbegin\n  twice { |n| raise Mine }\nrescue Mine\n  puts 1\nend";
    check(lib, main, "1\n");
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
        "user = User.new\nother = User.new\nputs user\nputs \"#{user}\"\n\
         if user == other\n  puts 1\nend\nputs user < other\nputs user.to_s.size\nuser[0] = 1\n\
         names = {user => 1}\nputs names[other]\nuser.name = \"a\"\nputs user.hash == 1",
        "user\nuser\n1\nfalse\n4\n1\ntrue\n",
    );
}

#[test]
fn implicit_calls_can_only_panic() {
    check_panic(
        USER,
        "user = User.new\nuser.name = \"bad\"",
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
        let main = format!("user = User.new\n{code}");
        check_panic(&lib, &main, "", code.trim_start_matches("x = "), &parts);
    }
}

#[test]
fn bang() {
    let words = &["`add!`", "write `add ?? raise ..."];
    check_error(ADD, "puts add!(1, 2)", "add!(1, 2)", words);
    let lib = "# dynamic\ndef add!(a, b) : Int\n  a + b\nend";
    check(lib, "puts add!(1, 2)", "3\n");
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
            "def f(&block : Int -> Int)\n  puts block.call(1)\nend",
            "f { |n| \"BAD\" }",
        ),
        (
            "block passed further",
            "def f(&block : Int -> Int) raises Error\n  puts [1].map(&block)\nend",
            "f { |n| \"BAD\" }",
        ),
        (
            "next in a block",
            "def f(&block : Int -> Int)\n  puts block.call(1)\nend",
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
                if message.contains("Error: ") && !output.contains("BAD") => {}
            end => wrong.push(format!("{place}: {end:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The same, but `break` and a constant give the value to an ordinary file only through `.as`.
#[test]
fn values_that_ordinary_code_takes_itself() {
    let lib = "# dynamic\nLIMIT : Int = \"BAD\"\ndef give(&block) : Int\n  block.call(1)\n  \"BAD\"\n\
               end\nclass Box\n  value : Int = \"BAD\"\nend";
    for value in ["LIMIT", "(give { |x| x })", "Box.new.value"] {
        let place = format!("{value}.as(Int)");
        let main = format!("puts 1\nputs {place}");
        let End::Output(output, Some((_, message))) = launch(lib, &main) else {
            panic!("{main}: {:?}", launch(lib, &main));
        };
        assert_eq!(output, "1\n", "{main}");
        assert!(message.contains("expected Int, got String"), "{message}");
    }
    check(lib, "puts (give { |x| break 5 }).as(Int) + 1", "6\n");
}

// `borrow`

#[test]
fn one_array_twice() {
    let lib = "def copy(from : borrow Array(Int), to : borrow mut Array(Int))\n  puts \"body\"\n  \
               to << from[0]\nend\ndef same(a : borrow Array(Int), b : borrow Array(Int))\n  \
               puts a == b\nend";
    check_panic(
        lib,
        "# dynamic\na = [1].to(Array(Int))\nb = a\ncopy(a, b)",
        "",
        "copy(a, b)",
        &["BorrowError: ", "`from`", "`to`"],
    );
    check(
        lib,
        "# dynamic\na = [1].to(Array(Int))\nb = [1].to(Array(Int))\ncopy(a, b)\nputs b\nsame(a, a)",
        "body\n[1, 1]\ntrue\n",
    );
}

const LENT: &str = "\
struct Point
  x : Int = 0
  def <<(point : borrow mut Point)
    point.x += 1
  end
  def +(point : borrow mut Point) : Int
    point.x += 10
  end
  def [](point : borrow mut Point) : Int
    point.x += 100
  end
  def give(point : borrow mut Point)
    point.x += 1000
  end
end
struct Line
  from : Point = Point.new
  to : Point = Point.new
end
class User
  writable place : Point = Point.new
  home : Point = Point.new
end
class Mover
  def move_right(point : borrow mut Point, by : Int)
    point.x += by
  end
  def swap(a : borrow mut Point, b : borrow mut Point)
  end
  def look(point : borrow Point) : Int
    point.x
  end
  def store(point : Point) : Point
    point.x = 90
    point
  end
  def <<(point : borrow mut Point)
    point.x += 1
  end
  def +(point : borrow mut Point) : Int
    point.x += 10
  end
  def [](point : borrow mut Point) : Int
    point.x += 100
  end
  def []=(index : Int, point : borrow mut Point)
    point.x += index
  end
  def last=(point : borrow mut Point)
    point.x += 5
  end
end
ORIGIN = Point.new
def make : Point
  Point.new
end
def move_right(point : borrow mut Point, by : Int)
  point.x += by
end
def show(point : borrow Point)
  puts point.x
end
def swap(a : borrow mut Point, b : borrow mut Point)
end
def join(line : borrow mut Line, point : borrow Point)
end
def join_all(points : borrow mut Array(Point), point : borrow Point)
end
def fill(points : borrow mut Hash(String, Point), point : borrow Point)
end
def merge(one : borrow Hash(String, Int), two : borrow mut Hash(String, Int))
end
def unite(one : borrow Set(Int), two : borrow mut Set(Int))
end
def add(ages : borrow mut Hash(String, Int), ids : borrow mut Set(Int))
  ages[\"b\"] = 2
  ids << 2
end
";

#[test]
fn a_dynamic_file_lends_a_struct() {
    for (made, place) in [
        ("p = Point.new", "p"),
        ("line = Line.new", "line.from"),
        ("user = User.new", "user.place"),
        ("points = [Point.new]", "points[0]"),
        ("p = Point.new.as(Dynamic)", "p"),
    ] {
        for call in [
            format!("move_right({place}, 4)"),
            format!("move_right(by: 4, point: {place})"),
            format!("mover.move_right({place}, 4)"),
            format!("mover.move_right(by: 4, point: {place})"),
            format!("mover.move_right({place}, by: 4)"),
            format!("[4].each {{ |n| mover.move_right({place}, n) }}"),
        ] {
            let main = format!(
                "# dynamic\ndef own(x) : Dynamic\n  x\nend\nmover = own(Mover.new)\n{made}\n{call}\n\
                 puts {place}.x"
            );
            check(LENT, &main, "4\n");
        }
    }
    let start = "# dynamic\nmover = Mover.new.as(Dynamic)\np = Point.new\n";
    let code = "q = mover.store(p)\nputs p.x, q.x, mover.look(p), mover.look(Point.new(x: 3))";
    check(LENT, &format!("{start}{code}"), "0\n90\n0\n3\n");
    let code = "show(p)\nshow(make())\nshow(ORIGIN)\nshow(User.new.home)";
    check(LENT, &format!("{start}{code}"), "0\n0\n0\n0\n");
    let code = "ages = {\"a\" => 1}.to(Hash(String, Int))\nids = Set[1].to(Set(Int))\n\
                add(ages, ids)\nputs ages, ids";
    let shown = "{\"a\" => 1, \"b\" => 2}\nSet[1, 2]\n";
    check(LENT, &format!("{start}{code}"), shown);
}

#[test]
fn a_block_of_parallel_map_cannot_lend_an_outer_struct() {
    let call = "[1].parallel_map(limit: 1) { |n| move_right(p, n) }";
    let main = format!("# dynamic\np = Point.new\n{call}");
    check_panic(LENT, &main, "", call, &["parallel_map", "`p`"]);
}

#[test]
fn a_dynamic_file_lends_a_struct_to_an_operator() {
    for start in ["Mover.new", "Mover.new.as(Dynamic)"] {
        for (code, x) in [
            ("mover << p", 1),
            ("mover + p", 10),
            ("mover[p]", 100),
            ("mover[7] = p", 7),
            ("mover.last = p", 5),
        ] {
            let main = format!("# dynamic\nmover = {start}\np = Point.new\n{code}\nputs p.x");
            check(LENT, &main, &format!("{x}\n"));
        }
    }
    let code = "q << p\nq + p\nq[p]\nq.give(p)\nputs p.x";
    for start in ["Point.new", "Point.new.as(Dynamic)"] {
        let main = format!("# dynamic\nq = {start}\np = Point.new\n{code}");
        check(LENT, &main, "1111\n");
    }
}

/// A parameter in a dynamic file has no `borrow`, so the method is not the same.
#[test]
fn a_dynamic_child_has_another_signature() {
    let main = "# dynamic\nclass Child < Mover\n  def look(point : Point) : Int\n    \
                point.x = 5\n    point.x\n  end\nend\n";
    let End::Errors(errors) = launch(LENT, main) else {
        panic!("a child without `borrow` is accepted");
    };
    assert!(errors[0].1.contains("`point`"), "{errors:?}");
}

#[test]
fn a_dynamic_file_has_nowhere_to_change() {
    for (value, reason) in [
        ("make()", "it is a copy"),
        ("Point.new", "it is a copy"),
        ("ORIGIN", "constant `ORIGIN`"),
        ("User.new.home", "field `home`"),
    ] {
        for object in ["", "mover."] {
            let call = format!("{object}move_right({value}, 2)");
            let main = format!("# dynamic\nmover = Mover.new.as(Dynamic)\n{call}");
            let parts = ["ReadOnlyError: ", "`point`", "move_right`", reason];
            check_panic(LENT, &main, "", &call, &parts);
        }
    }
}

#[test]
fn a_dynamic_file_gives_one_value_twice() {
    let start = "# dynamic\nmover = Mover.new.as(Dynamic)\np = Point.new\nline = Line.new\n\
                 points = [Point.new, Point.new].to(Array(Point))\n\
                 named = {\"a\" => Point.new}.to(Hash(String, Point))\n\
                 ages = {\"a\" => 1}.to(Hash(String, Int))\nages2 = ages\n\
                 ids = Set[1].to(Set(Int))\nids2 = ids\n";
    for (call, names, what) in [
        ("swap(p, p)", ["`a`", "`b`"], "the same struct"),
        ("mover.swap(p, p)", ["`a`", "`b`"], "the same struct"),
        (
            "join(line, line.from)",
            ["`line`", "`point`"],
            "a part of it",
        ),
        (
            "join_all(points, points[0])",
            ["`points`", "`point`"],
            "a part of it",
        ),
        ("merge(ages, ages2)", ["`one`", "`two`"], "the same hash"),
        ("unite(ids, ids2)", ["`one`", "`two`"], "the same set"),
    ] {
        let main = format!("{start}{call}");
        let parts = ["BorrowError: ", names[0], names[1], what];
        check_panic(LENT, &main, "", call, &parts);
    }
    let fine = "swap(p, line.from)\nswap(line.from, line.to)\nmerge(ages, {}.to(Hash(String, Int)))\n\
                merge({\"a\" => 1}.to(Hash(String, Int)), ages)\nunite(Set[1].to(Set(Int)), ids)\nfill(named, p)\n\
                join(line, p)\nputs 1";
    check(LENT, &format!("{start}{fine}"), "1\n");
}

// What is inside collections

/// `code` is a dynamic function that gets `x`, `value` is what an ordinary file gives to it.
#[track_caller]
fn check_given(types: &str, value: &str, code: &str, place: &str, parts: &[&str]) {
    let lib = format!("# dynamic\ndef hit(x) : Dynamic\n  {code}\nend");
    let main = format!("{types}\nx = {value}\nhit(x)");
    if place.is_empty() {
        let End::Output(_, None) = launch(&lib, &main) else {
            panic!("{code}: {:?}", launch(&lib, &main));
        };
    } else {
        check_panic(&lib, &main, "", place, parts);
    }
}

/// An error about an assignment points at its left side.
fn left(code: &str) -> &str {
    code.split(" = ").next().unwrap()
}

#[test]
fn array_remembers_its_type() {
    for code in ["x << \"x\"", "x[0] = \"x\""] {
        let parts = &["Array(Int)", "expected Int, got String \"x\""];
        check_given("", "[1]", code, left(code), parts);
    }
    // The array stays the same.
    check(
        "# dynamic\nerror E\nend\ndef hit(x) : Dynamic\n  x << 5\n  x[0] = 7\n  x\nend",
        "items = [1, 2]\nsame = hit(items).as(Array(Int))\nputs items\nputs same.sum",
        "[7, 2, 5]\n14\n",
    );
    check_given(
        "",
        "[1.5]",
        "x << 3",
        "x << 3",
        &["expected Float, got Int 3"],
    );
    check_given("", "[[1]]", "x << [2]", "x << [2]", &["`.to(Array(Int))`"]);
    check_given(
        "",
        "[[1]]",
        "x[0] << \"a\"",
        "x[0] << \"a\"",
        &["Array(Int)"],
    );
    check_given("", "[1]", "x[0] += \"a\".size\n  x[0]", "", &[]);
}

#[test]
fn hash_and_set_remember_their_types() {
    for code in ["x[5] = 1", "x[\"a\"] = \"b\""] {
        check_given("", "{\"a\" => 1}", code, left(code), &["Hash(String, Int)"]);
    }
    check_given(
        "",
        "{\"a\" => 1}",
        "x[\"b\"] ??= \"c\"",
        "x[\"b\"]",
        &["String"],
    );
    check_given("", "{\"a\" => 1}", "x[\"b\"] ??= 2", "", &[]);
    check_given(
        "",
        "Set[1]",
        "x << \"x\"",
        "x << \"x\"",
        &["Set(Int)", "String"],
    );
    check_given("", "Set[1]", "x << 2", "", &[]);
}

/// A part of an array has the same type, and `map` gives a new array.
#[test]
fn arrays_made_from_others() {
    for part in ["x.select { |n| n > 1 }", "x.sort", "x[0..1]", "x[1..]"] {
        let code = format!("part = {part}\n  part << \"x\"");
        check_given("", "[1, 2, 3]", &code, "part << \"x\"", &["Array(Int)"]);
    }
    let rest = "a, *part = x\n  part << \"x\"";
    check_given("", "[1, 2]", rest, "part << \"x\"", &["Array(Int)"]);
    check_given(
        "",
        "[1, 2]",
        "part = x.map { |n| n }\n  part << \"x\"",
        "",
        &[],
    );
    for part in ["keys", "values"] {
        let code = format!("part = x.{part}\n  part << :b");
        check_given("", "{\"a\" => 1}", &code, "part << :b", &["Array("]);
    }
    // The marks of `.to` work without ordinary files too.
    let start = "# dynamic\na = [2, 1].to(Array(Int)).sort\n";
    check_panic(
        "",
        &format!("{start}a << \"x\""),
        "",
        "a << \"x\"",
        &["Array(Int)"],
    );
    // An own `<=>` gives the result later than the call.
    let task = "# dynamic\nclass Task\n  id : Int\n  def <=>(other : Task) : Int\n    \
                id <=> other.id\n  end\nend\n";
    let sort = "a = [Task.new(id: 2), Task.new(id: 1)].to(Array(Task)).sort\n";
    check_panic(
        "",
        &format!("{task}{sort}puts a[0].id\na << \"x\""),
        "1\n",
        "a << \"x\"",
        &["Array(Task)"],
    );
}

/// All built-in methods: how to call them, the type of the result in an ordinary file and in a
/// dynamic one. It is empty if nothing can be told about the result.
const METHODS: &[(&str, &str, &str, &str)] = &[
    ("[1, 2]", "size", "", ""),
    ("[1, 2]", "empty?", "", ""),
    ("[1, 2]", "first", "", ""),
    ("[1, 2]", "last", "", ""),
    ("[1, 2]", "include?(1)", "", ""),
    ("[1, 2]", "join", "", ""),
    ("[1, 2]", "sum", "", ""),
    ("[1, 2]", "sort", "Array(Int)", "Array(Int)"),
    ("[1, 2]", "sort_in_place", "", ""),
    ("[1, 2]", "max", "", ""),
    ("[1, 2]", "min", "", ""),
    ("[1, 2]", "first!", "", ""),
    ("[1, 2]", "last!", "", ""),
    ("[1, 2]", "max!", "", ""),
    ("[1, 2]", "min!", "", ""),
    ("[1, 2]", "each { |n| n }", "Array(Int)", "Array(Int)"),
    (
        "[1, 2]",
        "map { |n| \"a\" }",
        "Array(String)",
        "Array(Dynamic)",
    ),
    ("[1, 2]", "select { |n| true }", "Array(Int)", "Array(Int)"),
    ("[1, 2]", "first(1)", "Array(Int)", "Array(Int)"),
    ("[1, 2]", "reject { |n| true }", "Array(Int)", "Array(Int)"),
    ("[1, 2]", "find { |n| true }", "", ""),
    ("[1, 2]", "any? { |n| true }", "", ""),
    ("[1, 2]", "all? { |n| true }", "", ""),
    ("[1, 2]", "none? { |n| true }", "", ""),
    ("[1, 2]", "count { |n| true }", "", ""),
    ("[1, 2]", "to_a", "Array(Int)", "Array(Int)"),
    (
        "[1, 2]",
        "flat_map { |n| [\"a\"] }",
        "Array(String)",
        "Array(Dynamic)",
    ),
    ("[1, 2]", "reduce(0) { |a, n| a + n }", "", ""),
    (
        "[1, 2]",
        "each_with_index { |n, i| n }",
        "Array(Int)",
        "Array(Int)",
    ),
    (
        "[1, 2]",
        "each_slice(1) { |p| p }",
        "Array(Int)",
        "Array(Int)",
    ),
    ("[1, 2]", "group_by { |n| n }", "Hash(Int, Array(Int))", ""),
    (
        "[1, 2]",
        "partition { |n| true }",
        "(Array(Int), Array(Int))",
        "(Array(Dynamic), Array(Dynamic))",
    ),
    ("[1, 2]", "sort_by { |n| n }", "Array(Int)", "Array(Int)"),
    ("[1, 2]", "max_by { |n| n }", "", ""),
    ("[1, 2]", "min_by { |n| n }", "", ""),
    ("Set[1]", "first!", "", ""),
    ("Set[1]", "max!", "", ""),
    ("Set[1]", "min!", "", ""),
    ("Set[1]", "first", "", ""),
    ("Set[1]", "first(1)", "Array(Int)", "Array(Int)"),
    (
        "Set[1]",
        "map { |n| \"a\" }",
        "Array(String)",
        "Array(Dynamic)",
    ),
    ("Set[1]", "select { |n| true }", "Array(Int)", "Array(Int)"),
    ("Set[1]", "reject { |n| true }", "Array(Int)", "Array(Int)"),
    ("Set[1]", "find { |n| true }", "", ""),
    ("Set[1]", "any? { |n| true }", "", ""),
    ("Set[1]", "all? { |n| true }", "", ""),
    ("Set[1]", "none? { |n| true }", "", ""),
    ("Set[1]", "count { |n| true }", "", ""),
    ("Set[1]", "to_a", "Array(Int)", "Array(Int)"),
    (
        "Set[1]",
        "flat_map { |n| [\"a\"] }",
        "Array(String)",
        "Array(Dynamic)",
    ),
    ("Set[1]", "reduce(0) { |a, n| a + n }", "", ""),
    ("Set[1]", "sum", "", ""),
    (
        "Set[1]",
        "each_with_index { |n, i| n }",
        "Set(Int)",
        "Set(Int)",
    ),
    ("Set[1]", "each_slice(1) { |p| p }", "Set(Int)", "Set(Int)"),
    ("Set[1]", "group_by { |n| n }", "Hash(Int, Array(Int))", ""),
    (
        "Set[1]",
        "partition { |n| true }",
        "(Array(Int), Array(Int))",
        "(Array(Dynamic), Array(Dynamic))",
    ),
    ("Set[1]", "sort", "Array(Int)", "Array(Int)"),
    ("Set[1]", "sort_by { |n| n }", "Array(Int)", "Array(Int)"),
    ("Set[1]", "max", "", ""),
    ("Set[1]", "min", "", ""),
    ("Set[1]", "max_by { |n| n }", "", ""),
    ("Set[1]", "min_by { |n| n }", "", ""),
    ("(1..2)", "first!", "", ""),
    ("(1..2)", "max!", "", ""),
    ("(1..2)", "min!", "", ""),
    ("(1..2)", "first", "", ""),
    ("(1..2)", "first(1)", "Array(Int)", "Array(Dynamic)"),
    (
        "(1..2)",
        "reject { |n| true }",
        "Array(Int)",
        "Array(Dynamic)",
    ),
    ("(1..2)", "find { |n| true }", "", ""),
    ("(1..2)", "any? { |n| true }", "", ""),
    ("(1..2)", "all? { |n| true }", "", ""),
    ("(1..2)", "none? { |n| true }", "", ""),
    ("(1..2)", "count { |n| true }", "", ""),
    (
        "(1..2)",
        "flat_map { |n| [\"a\"] }",
        "Array(String)",
        "Array(Dynamic)",
    ),
    ("(1..2)", "reduce(0) { |a, n| a + n }", "", ""),
    ("(1..2)", "each_with_index { |n, i| n }", "", ""),
    ("(1..2)", "each_slice(1) { |p| p }", "", ""),
    ("(1..2)", "group_by { |n| n }", "Hash(Int, Array(Int))", ""),
    (
        "(1..2)",
        "partition { |n| true }",
        "(Array(Int), Array(Int))",
        "(Array(Dynamic), Array(Dynamic))",
    ),
    ("(1..2)", "sort", "Array(Int)", "Array(Dynamic)"),
    (
        "(1..2)",
        "sort_by { |n| n }",
        "Array(Int)",
        "Array(Dynamic)",
    ),
    ("(1..2)", "max", "", ""),
    ("(1..2)", "min", "", ""),
    ("(1..2)", "max_by { |n| n }", "", ""),
    ("(1..2)", "min_by { |n| n }", "", ""),
    ("{1 => \"a\"}", "size", "", ""),
    ("{1 => \"a\"}", "empty?", "", ""),
    ("{1 => \"a\"}", "key?(1)", "", ""),
    ("{1 => \"a\"}", "delete(1)", "", ""),
    ("{1 => \"a\"}", "keys", "Array(Int)", "Array(Int)"),
    ("{1 => \"a\"}", "values", "Array(String)", "Array(String)"),
    (
        "{1 => \"a\"}",
        "each { |k, v| k }",
        "Hash(Int, String)",
        "Hash(Int, String)",
    ),
    ("Set[1]", "size", "", ""),
    ("Set[1]", "empty?", "", ""),
    ("Set[1]", "include?(1)", "", ""),
    ("Set[1]", "delete(1)", "", ""),
    ("Set[1]", "each { |n| n }", "Set(Int)", "Set(Int)"),
    ("(1..2)", "size", "", ""),
    ("(1..2)", "sum", "", ""),
    ("(1..2)", "to_a", "Array(Int)", "Array(Dynamic)"),
    ("(1..2)", "include?(1)", "", ""),
    ("(1..2)", "each { |n| n }", "", ""),
    (
        "(1..2)",
        "map { |n| [n] }",
        "Array(Array(Int))",
        "Array(Dynamic)",
    ),
    (
        "(1..2)",
        "select { |n| true }",
        "Array(Int)",
        "Array(Dynamic)",
    ),
    ("\"a b\"", "chars", "Array(String)", "Array(Dynamic)"),
    ("\"a b\"", "lines", "Array(String)", "Array(Dynamic)"),
    ("\"a b\"", "split", "Array(String)", "Array(Dynamic)"),
    (
        "[1]",
        "parallel_map(limit: 2) { |n| [n] }",
        "Array(Array(Int))",
        "Array(Dynamic)",
    ),
    (
        "Set[1]",
        "parallel_map(limit: 2) { |n| [n] }",
        "Array(Array(Int))",
        "Array(Dynamic)",
    ),
    (
        "(1..2)",
        "parallel_map(limit: 2) { |n| [n] }",
        "Array(Array(Int))",
        "Array(Dynamic)",
    ),
];

#[test]
fn every_method_gives_a_marked_collection() {
    let types = Types::default();
    for (start, ty) in [
        ("[", types.array(Ty::Int)),
        ("{", types.hash(Ty::Int, Ty::Text)),
        ("S", types.set(Ty::Int)),
        ("(", Ty::Range),
    ] {
        for name in builtin_methods(ty).into_iter().chain(block_methods(ty)) {
            let is_it = |call: &str| call.split(['(', ' ']).next() == Some(name);
            let mut known = METHODS.iter();
            let known = known.any(|(value, call, ..)| value.starts_with(start) && is_it(call));
            assert!(known || matches!(name, "to_s" | "hash"), "{start} {name}");
        }
    }
    for (value, call, ordinary, dynamic) in METHODS {
        if ordinary.is_empty() {
            continue;
        }
        let main = format!("x = {value}\ny = x.{call}\nputs (give(y)).as({ordinary}) == y");
        check(ADD, &main, "true\n");
        if dynamic.is_empty() {
            continue;
        }
        let lib = format!("# dynamic\ndef hit(x) : Dynamic\n  x.{call}\nend");
        let main = format!("x = {value}\ny = (hit(x)).as({dynamic})\nputs 1");
        check(&lib, &main, "1\n");
    }
}

/// A class whose `each` is in a dynamic file.
fn dynamic_bag(items: &str) -> String {
    format!(
        "# dynamic\nclass Bag\n  include Enumerable(Int)\n  def each(&block : Int -> nil)\n    \
         {items}.each {{ |n| block.call(n) }}\n    nil\n  end\nend"
    )
}

#[test]
fn library_methods_of_a_dynamic_class() {
    check(
        &dynamic_bag("[3, 1]"),
        "bag = Bag.new
items : Array(Int) = bag.sort
items << 5
puts items, bag.map { |n| n + 1 }, bag.partition { |n| n > 1 }
puts bag.group_by { |n| n > 1 }, bag.max
bag.each_slice(1) { |part| puts part }",
        "[1, 3, 5]\n[4, 2]\n([3], [1])\n{true => [3], false => [1]}\n3\n[3]\n[1]\n",
    );
}

#[test]
fn wrong_element_from_a_dynamic_class() {
    let lib = dynamic_bag("[1, \"a\"]");
    let wrong = "expected Int, got String \"a\"";
    for (call, place) in [
        ("bag.to_a", "result of `to_a`"),
        ("bag.sort_by { |n| 1 }", "argument `n`"),
        ("bag.map { |n| n }", "argument `n`"),
        ("bag.partition { |n| true }", "argument `n`"),
        ("bag.group_by { |n| 1 }", "argument `n`"),
        ("bag.find { |n| n > 5 }", "argument `n`"),
        ("bag.each_slice(2) { |part| puts part }", "argument `part`"),
        ("bag.reduce(0) { |sum, n| sum + n }", "argument `n`"),
        (
            "bag.each_with_index { |n, i| puts i if i > 5 }",
            "argument `n`",
        ),
    ] {
        let main = format!("bag = Bag.new\n{call}");
        check_panic(&lib, &main, "", call, &[place, wrong]);
    }
}

#[test]
fn library_methods_in_a_dynamic_file() {
    let lib = "class Bag
  include Enumerable(Int)
  def each(&block : Int -> nil)
    [3, 1].each { |n| block.call(n) }
  end
end";
    let main = "# dynamic
bag = Bag.new
puts bag.sort, bag.map { |n| \"a#{n}\" }, bag.partition { |n| n > 1 }, bag.first(1)
bag.each_with_index { |n, i| puts \"#{i} #{n}\" }
puts bag.group_by { |n| n > 1 }.size";
    check(
        lib,
        main,
        "[1, 3]\n[\"a3\", \"a1\"]\n([3], [1])\n[3]\n0 3\n1 1\n2\n",
    );
}

#[test]
fn call_by_name_checks_the_types_too() {
    let lib = "class Calc\n  def half(x : Float) : Float\n    x / 2\n  end\nend";
    let main = "# dynamic\nputs Calc.new.send(:half, 3)\nCalc.new.send(:half, \"a\")";
    let place = "Calc.new.send(:half, \"a\")";
    check_panic(
        lib,
        main,
        "1.5\n",
        place,
        &["`x`", "expected Float, got String \"a\""],
    );
}

#[test]
fn call_by_name_in_a_condition() {
    let lib = "# dynamic\ndef loud(x) : Bool\n  x.send(:push_it)\nend\n\
               def any(x) : Bool\n  x.send(\"si\" + \"ze\")\nend\n\
               def quiet(x) : Bool\n  x.send(:include?, 1)\nend";
    let main = |name: &str| {
        format!(
            "class A\n  def push_it : Bool\n    puts 1\n    true\n  end\nend\n\
             x = case 5\nin _ if ({name}([1]) rescue false).as(Bool) then 1\nin _ then 2\nend\n\
             puts x"
        )
    };
    check_error(
        lib,
        &main("loud"),
        "loud([1])",
        &["`loud` calls `A.push_it`", "prints"],
    );
    check_error(
        lib,
        &main("any"),
        "any([1])",
        &["name is not known in advance"],
    );
    check(lib, &main("quiet"), "1\n");
}

#[test]
fn own_array_of_a_dynamic_file() {
    check(
        "",
        "# dynamic\na = [1]\na << \"x\"\nputs a\nx : Array(Int) = [1]\nx << \"x\"\nputs x",
        "[1, \"x\"]\n[1, \"x\"]\n",
    );
    check(
        &giving("[1]"),
        "x = value\nputs same(x, [1])\ndef same(a : Dynamic, b : Array(Int)) : Bool\n  a.to(Array(Int)) == b\nend",
        "true\n",
    );
    check(
        "X = [1]",
        "# dynamic\nputs X == [1], [1] == X",
        "true\ntrue\n",
    );
}

const TOTAL: &str = "def total(items : Array(Int)) : Int\n  items.sum\nend\n\
                     def log(*parts : Int) : Int\n  parts << 1\n  parts.sum\nend";

#[test]
fn collection_from_a_dynamic_file() {
    for call in ["total([1, 2])", "total([])"] {
        let main = format!("# dynamic\nputs {call}");
        check_panic(
            TOTAL,
            &main,
            "",
            call,
            &["Array(Dynamic)", ".to(Array(Int))"],
        );
    }
    let main = "# dynamic\nputs log(1, 2)\nputs log(*[1, 2])\nputs log(1, \"a\")";
    check_panic(TOTAL, main, "4\n4\n", "log(1, \"a\")", &["Int", "String"]);
    check(TOTAL, "# dynamic\nputs total([1, 2].to(Array(Int)))", "3\n");
}

#[test]
fn collection_there_and_back() {
    let start = "items = [1, 2]\nx = give(items)\n";
    let main = format!("{start}y = x.as(Array(Int))\nputs y.sum");
    check(ADD, &main, "3\n");
    let main = format!("{start}y = x.as(Array(String))\nputs y");
    let types = ["Array(Int)", "Array(String)"];
    check_panic(ADD, &main, "", "x.as(Array(String))", &types);
    for (value, ty) in [
        ("{1 => \"a\"}", "Hash(Int, String)"),
        ("Set[1]", "Set(Int)"),
    ] {
        let main = format!("x = {value}\ny = (give(x)).as({ty})\nputs y == x");
        check(ADD, &main, "true\n");
    }
}

#[test]
fn to_copies_and_checks() {
    check(
        TOTAL,
        "# dynamic\na = [1, 2]\nb = a.to(Array(Int))\na << \"x\"\nputs b, total(b)\nputs a",
        "[1, 2]\n3\n[1, 2, \"x\"]\n",
    );
    let main = "# dynamic\na = []\nloop do\n  break if a.size == 600\n  a << a.size\nend\n\
                a[517] = \"abc\"\na.to(Array(Int))";
    let text = "element 517: expected Int, got String \"abc\"";
    check_panic("", main, "", "a.to(Array(Int))", &[text]);
    for (value, ty, parts) in [
        (
            "{\"a\" => nil}",
            "Hash(String, Int)",
            ["key \"a\"", "expected Int, got nil"],
        ),
        (
            "{5 => 1}",
            "Hash(String, Int)",
            ["key 5", "expected String, got Int 5"],
        ),
        (
            "[[1], [\"b\"]]",
            "Array(Array(Int))",
            ["element 1, element 0: ", "String"],
        ),
        ("Set[1]", "Set(String)", ["element 0: ", "Int"]),
        (
            "(1, [:a])",
            "(Int, Array(Int))",
            ["part 1, element 0: ", "Symbol"],
        ),
        ("[1]", "Int", ["expected Int, got Array(Dynamic)", ""]),
        ("5", "Array(Int)", ["expected Array(Int), got Int 5", ""]),
    ] {
        let code = format!("{value}.to({ty})");
        check_panic("", &format!("# dynamic\nx = {code}"), "", &code, &parts);
    }
    let main = "# dynamic\na = [1]\na << a\na.to(Array(Int))";
    check_panic("", main, "", "a.to(Array(Int))", &["element 1"]);
    check(
        "def show(x : (Int, Array(Int)))\n  puts x\nend\ndef names(x : Hash(String, Array(Int?)))\n  \
         puts x\nend",
        "# dynamic\nx = (1, [1]).to((Int, Array(Int)))\nputs x\nshow(x)\nputs 5.to(Int), nil.to(Int?)\n\
         names({\"a\" => [nil, 1]}.to(Hash(String, Array(Int?))))",
        "(1, [1])\n(1, [1])\n5\n\n{\"a\" => [nil, 1]}\n",
    );
}

/// The copy has its own arrays and its own structs.
#[test]
fn nothing_is_shared_after_to() {
    check(
        "",
        "# dynamic\nstruct P\n  x : Int = 0\nend\na = [[1]]\nb = a.to(Array(Array(Int)))\n\
         a[0] << 2\nputs b\nc = [P.new]\nd = c.to(Array(P))\nc[0].x = 5\nputs d\nputs c",
        "[[1]]\n[P(x: 0)]\n[P(x: 5)]\n",
    );
}

#[test]
fn to_in_an_ordinary_file() {
    let main = "items : Array(Dynamic) = [1]\nids : Array(Int) = [1]\nputs items.to(Array(Int)).sum\n\
                x = ids.to(Array(Int))";
    check_error("", main, "ids", &["`.to`", "Dynamic"]);
    let main = main.replace("x = ids.to(Array(Int))", "puts give(5).to(Int) + 1");
    check(ADD, &main, "1\n6\n");
    let own = "class Money\n  def to(name : String) : String\n    name\n  end\nend\n\
               puts Money.new.to(\"USD\")";
    check("", own, "USD\n");
    check("", &format!("# dynamic\n{own}"), "USD\n");
}

// Own types with parameters

const TYPES: &str = "class Stack(T)\n  private items : Array(T) = []\n  def push(item : T)\n    \
                     items << item\n  end\n  def all : Array(T)\n    items\n  end\nend\n\
                     struct Pair(A, B)\n  left : A\n  right : B\nend\n\
                     enum Option(T)\n  none\n  some(value : T)\nend\n\
                     class Names < Stack(String)\nend\n\
                     def show(s : Stack(Int))\n  puts s.all.sum\nend\n\
                     def take(s : Stack(String))\n  puts s.all\nend\n\
                     def open(o : Option(Int))\n  puts o\nend";

#[test]
fn own_type_remembers_its_types() {
    check_given(
        TYPES,
        "Stack(Int).new",
        "x.push(\"a\")",
        "x.push(\"a\")",
        &["Int", "String"],
    );
    check_given(TYPES, "Stack(Int).new", "x.push(1)\n  x.all << 2", "", &[]);
    let all = "x.all << \"a\"";
    check_given(TYPES, "Stack(Int).new", all, all, &["Array(Int)"]);
    check_given(
        TYPES,
        "Names.new",
        "x.push(5)",
        "x.push(5)",
        &["String", "Int"],
    );
    let field = "x.left = \"a\"";
    check_given(
        &TYPES.replace(
            "struct Pair(A, B)\n  left",
            "class Pair(A, B)\n  writable left",
        ),
        "Pair(Int, String).new(left: 1, right: \"a\")",
        field,
        left(field),
        &["field `left`", "expected Int, got String"],
    );
}

#[test]
fn own_type_from_a_dynamic_file() {
    let main = "# dynamic\ns = Stack(Int).new\ns.push(5)\nshow(s)\nn = Names.new\nn.push(\"a\")\n\
                take(n)\nopen(:none)\nopen(Option(Int).some(1))\nshow(Stack.new)";
    let output = "5\n[\"a\"]\nnone\nsome(value: 1)\n";
    let parts = ["Stack(Dynamic)", "Stack(Int).new"];
    check_panic(TYPES, main, output, "show(Stack.new)", &parts);
    let main = "# dynamic\nopen(Option.none)";
    check_panic(TYPES, main, "", "open(Option.none)", &["Option(Int).none"]);
    let main = "# dynamic\nopen(Option.some(1))";
    check_panic(
        TYPES,
        main,
        "",
        "open(Option.some(1))",
        &["Option(Int).some"],
    );
    let main = "# dynamic\ns = Stack.new\ns.push(1)\ns.push(\"a\")\nputs s.all\nx = Stack(Int).new\n\
                x.push(\"a\")";
    check_panic(
        TYPES,
        main,
        "[1, \"a\"]\n",
        "x.push(\"a\")",
        &["expected Int"],
    );
    let main = "# dynamic\nx = Option(Int).some(\"a\")";
    check_panic(
        TYPES,
        main,
        "",
        "Option(Int).some(\"a\")",
        &["expected Int"],
    );
    let main = "# dynamic\nx = Pair(Int, Int).new(left: 1, right: \"a\")";
    let place = "Pair(Int, Int).new(left: 1, right: \"a\")";
    check_panic(TYPES, main, "", place, &["field `right`", "expected Int"]);
}

#[test]
fn struct_and_variant_there_and_back() {
    for (value, right, wrong) in [
        (
            "Pair(Int, String).new(left: 1, right: \"a\")",
            "Pair(Int, String)",
            "Pair(Int, Int)",
        ),
        (
            "Option(String).some(\"a\")",
            "Option(String)",
            "Option(Int)",
        ),
        ("Stack(Int).new", "Stack(Int)", "Stack(String)"),
        ("Names.new", "Stack(String)", "Stack(Int)"),
    ] {
        let main = |ty| format!("{TYPES}\nx = give({value})\ny = x.as({ty})\nputs 1");
        check(ADD, &main(right), "1\n");
        check_panic(ADD, &main(wrong), "", &format!("x.as({wrong})"), &[wrong]);
    }
    let main = format!(
        "{TYPES}\nx = Pair(Int, String).new(left: 1, right: \"a\").with(left: 2)\n\
         puts (give(x)).as(Pair(Int, String)).left"
    );
    check(ADD, &main, "2\n");
}

const GENERIC: &str = "def add(items : Array(T), item : T) forall T\n  items << item\nend\n\
                       def convert(items : Array(T), &block : T -> U) : Array(U) forall T, U\n  \
                       result : Array(U) = []\n  items.each { |item| result << block.call(item) }\n  \
                       result\nend\n\
                       def twice(items : Array(T)) : Array(Array(T)) forall T\n  \
                       make = ->() { [items, items] }\n  make.call\nend\n\
                       def deep(items : Array(T)) : Array(Array(T)) forall T\n  twice(items)\nend\n\
                       def first(x : Option(T), y : Array(T) = []) : Array(T) forall T\n  y\nend";

#[test]
fn forall_from_a_dynamic_file() {
    let main = "# dynamic\nMINE = [1]\nadd(MINE, \"a\")\nputs MINE\nadd(NUMBERS, 5)\nputs NUMBERS\n\
                add(NUMBERS, \"a\")";
    let lib = format!("{GENERIC}\n{TYPES}\nNUMBERS = [1]");
    let output = "[1, \"a\"]\n[1, 5]\n";
    check_panic(
        &lib,
        main,
        output,
        "add(NUMBERS, \"a\")",
        &["expected Int", "String"],
    );
    // Nobody knows what `U` is, so the array takes everything.
    let main = "# dynamic\nx = convert(NUMBERS) { |n| \"a\" }\nx << 5\nputs x\n\
                y = twice(NUMBERS)\ny[0] << \"a\"";
    check_panic(&lib, main, "[\"a\", 5]\n", "y[0] << \"a\"", &["Array(Int)"]);
    let main = "# dynamic\nz = first(Option(Int).some(1))\nz << \"a\"";
    check_panic(&lib, main, "", "z << \"a\"", &["Array(Int)"]);
}

#[test]
fn arrays_made_inside_forall() {
    let types = format!("{GENERIC}\n{TYPES}");
    let names = "convert([1]) { |n| \"a\" }";
    check_given(&types, names, "x << 5", "x << 5", &["Array(String)"]);
    for call in [
        "twice([1])",
        "deep([1])",
        "deep(convert([\"a\"]) { |s| s.size })",
    ] {
        check_given(&types, call, "x << 5", "x << 5", &["Array(Array(Int))"]);
        check_given(
            &types,
            call,
            "x << [\"a\"]",
            "x << [\"a\"]",
            &["Array(Int)"],
        );
    }
    let made = "class Box(T)\n  writable value : T\n  def self.of(value : T) : Box(T)\n    make(value)\n  end\n  \
                def self.make(value : T) : Box(T)\n    Box(T).new(value: value)\n  end\n  \
                def pair(other : U) : (Array(T), Array(U)) forall U\n    ([value], [other])\n  end\nend\n\
                class Chars < Box(String)\nend";
    let value = "Box(Int).of(1)";
    check_given(made, value, "x.value = \"a\"", "x.value", &["expected Int"]);
    let value = "Chars.of(\"a\")";
    check_given(made, value, "x.value = 5", "x.value", &["expected String"]);
    let value = "Box(Int).of(1).pair(\"a\")";
    check_given(
        made,
        value,
        "a, b = x\n  a << \"a\"",
        "a << \"a\"",
        &["Array(Int)"],
    );
    check_given(
        made,
        value,
        "a, b = x\n  b << 1",
        "b << 1",
        &["Array(String)"],
    );
}

// Mixins

const SHAPE: &str = "mixin Shape\n  abstract def area : Int\n  def twice : Int\n    area * 2\n  end\n  \
                     def again : Int\n    self.area + self.area\n  end\nend\n\
                     def show(s : Shape) : Int\n  s.twice + s.again\nend\n";

/// A dynamic class with a mixin from an ordinary file.
fn dynamic_shape(value: &str) -> String {
    format!(
        "# dynamic\nclass Room\n  include Shape\n  def area : Int\n    {value}\n  end\nend\n\
         struct Square\n  include Shape\n  def area : Int\n    {value}\n  end\nend"
    )
}

#[test]
fn mixin_in_a_dynamic_class() {
    for name in ["Room", "Square"] {
        let main = format!("{SHAPE}puts show({name}.new)");
        check(&dynamic_shape("5"), &main, "20\n");
        // The mixin is promised `Int`, so its code is right, and the result is checked in it.
        let end = launch(&dynamic_shape("\"a\""), &main);
        let End::Output(out, Some((place, message))) = end else {
            panic!("{end:?}");
        };
        assert_eq!((&*out, &*place), ("", "area"));
        assert!(message.contains("expected Int, got String"), "{message}");
        let end = launch(&dynamic_shape("raise Error.new(\"a\")"), &main);
        assert!(matches!(end, End::Output(_, Some(_)) | End::Errors(_)));
    }
}

#[test]
fn dynamic_mixin_in_an_ordinary_class() {
    let lib = "# dynamic\nmixin Counted\n  count : Int = 0\n  def add(n) : Int\n    count += n\n    \
               count\n  end\nend";
    let main = "class Room\n  include Counted\nend\nroom = Room.new\nroom.add(2)\n\
                puts room.add(3).as(Int) + 1, room";
    check(lib, main, "6\nRoom(count: 5)\n");
}

#[test]
fn value_of_a_dynamic_file_has_a_mixin() {
    let lib = "# dynamic\ndef same(x) : Dynamic\n  x\nend";
    let room = "class Room\n  include Shape\n  area : Int = 2\nend\n";
    let main = format!("{SHAPE}{room}puts (same(Room.new)).as(Shape).twice");
    check(lib, &main, "4\n");
    let end = launch(lib, &format!("{SHAPE}{room}(same(5)).as(Shape)"));
    let End::Output(_, Some((_, message))) = end else {
        panic!("{end:?}");
    };
    assert_eq!(message, "TypeError: expected Shape, got Int 5");
}

// Actors

const COUNTER: &str = "actor Counter\n  count : Int = 0\n  def add(n : Int) : Int\n    \
                       self.count += n\n    count\n  end\n  def all : Array(Int)\n    [count]\n  \
                       end\nend\n";

#[test]
fn dynamic_code_calls_an_actor() {
    let main = "# dynamic\na = Counter.spawn\na.add(2)\nputs a.add(3)\nputs a.all";
    check(COUNTER, main, "5\n[5]\n");
    let main = "# dynamic\na = Counter.spawn\na.count = 1";
    check_panic(COUNTER, main, "", "a.count", &["`count`"]);
}

/// The code of the actor has not started, so the actor works on.
#[test]
fn wrong_argument_does_not_stop_an_actor() {
    let main = "# dynamic\na = Counter.spawn\na.add(1)\nbegin\n  a.add(\"x\")\nfinally\n  \
                puts a.add(1)\nend";
    check_panic(COUNTER, main, "2\n", "a.add(\"x\")", &["Int", "String"]);
}

#[test]
fn wrong_field_of_an_actor() {
    let main = "# dynamic\nCounter.spawn(count: \"x\")";
    let code = "Counter.spawn(count: \"x\")";
    check_panic(COUNTER, main, "", code, &["`count`", "Int"]);
}

#[test]
fn key_of_an_actor() {
    let lib = "actor Wallet\n  key user_id : Int\n  n : Int = 0\n  def add : Int\n    self.n += 1\n  \
               end\nend\n";
    let main = "# dynamic\nWallet.at(5).add\nputs Wallet.at(5).add";
    check(lib, main, "2\n");
    let main = "# dynamic\nWallet.at(\"a\")";
    let words = ["`user_id`", "Int", "String"];
    check_panic(lib, main, "", "Wallet.at(\"a\")", &words);
    let main = "# dynamic\nw = Wallet.at(5)\nw.user_id = 6";
    check_panic(lib, main, "", "w.user_id", &["`user_id`"]);
}

#[test]
fn ordinary_code_calls_a_dynamic_actor() {
    let lib = "# dynamic\nactor A\n  def good : Int\n    1\n  end\n  def bad : Int\n    \"x\"\n  \
               end\nend\n";
    check(lib, "a = A.spawn\nputs a.good", "1\n");
    check_panic(
        lib,
        "a = A.spawn\nx = a.bad.as(Int)",
        "",
        "a.bad.as(Int)",
        &["Int", "String"],
    );
}

/// `async` itself does not stop the program, and the actor works on.
#[test]
fn wrong_argument_of_a_message_without_waiting() {
    let main = "# dynamic\na = Counter.spawn\nf = a.async.add(\"x\")\nputs \"sent\"\nbegin\n  \
                f.await\nfinally\n  puts a.add(1)\nend";
    let words = &["Int", "String"];
    check_panic(COUNTER, main, "sent\n1\n", "a.async.add(\"x\")", words);
}

/// Types are checked on both ends: where the message was sent and where the answer is needed.
#[test]
fn futures_go_through_the_boundary() {
    let main = "# dynamic\na = Counter.spawn\nx = a.async.add(2)\nputs x.await, a.async.all.await";
    check(COUNTER, main, "2\n[2]\n");
    let get = "def get(f : Future(Int)) : Int raises Error\n  f.await\nend\n";
    let lib = format!("{COUNTER}{get}");
    let main = "# dynamic\na = Counter.spawn\nputs get(a.async.add(2))\nputs get(a.async.all)";
    check_panic(&lib, main, "2\n", "f.await", &["`all`", "Int"]);
}

#[test]
fn ordinary_code_waits_for_a_dynamic_actor() {
    let lib = "# dynamic\nactor A\n  def good : Int\n    1\n  end\n  def bad : Int\n    \"x\"\n  \
               end\n  def fail(x : Int) : Int\n    raise Bad if x == 1\n    x\n  end\nend\nerror Bad\nend\n";
    let main = "a = A.spawn\nputs a.async.good.await\nputs (a.async.fail(1).await rescue 5)";
    check(lib, main, "1\n5\n");
    let main = "a = A.spawn\nf = a.async.bad\nputs f.await.as(Int)";
    check_panic(lib, main, "", "f.await.as(Int)", &["Int", "String"]);
}

/// The code of a default value sees the arguments before the method does, or there is no such code.
#[test]
fn wrong_argument_next_to_a_default_value() {
    let lib = "actor A\n  step : Int = 2\n  def add(n : Int, by : Int = step) : Int\n    n + by\n  \
               end\nend\n";
    let main = "# dynamic\na = A.spawn\nbegin\n  a.add(\"x\")\nfinally\n  puts a.add(1)\nend";
    check_panic(lib, main, "3\n", "a.add(\"x\")", &["Int", "String"]);
    // Here the default value is fine, and the method refuses the argument after it.
    let lib = "actor A\n  step : Int = 2\n  def add(by : Int = step, n : Int = 1) : Int\n    n + by\n  \
               end\nend\n";
    let main = "# dynamic\na = A.spawn\nbegin\n  a.add(n: \"x\")\nfinally\n  puts a.add\nend";
    check_panic(lib, main, "3\n", "a.add(n: \"x\")", &["Int", "String"]);
}

// An own `new`

const OWN_NEW: &str = "class User
  id : Int
  name : String
  def self.new(id : Int) : User
    puts \"new\"
    super(id: id, name: \"n\")
  end
end
";

const ADMIN: &str = "class Admin < User
  level : Int
  mail : String = \"\"
  def mail=(value : String)
    mail = value.strip
  end
end
";

#[test]
fn own_new_from_a_dynamic_file() {
    let user = &format!("{OWN_NEW}{ADMIN}");
    let run = |code: &str| format!("# dynamic\n{code}");
    check(user, &run("puts User.new(1).id"), "new\n1\n");
    check(
        user,
        &run("puts Admin.new(1, mail: \" a \", level: 2)"),
        "new\nAdmin(id: 1, name: \"n\", level: 2, mail: \"a\")\n",
    );
    let account = "class Account
  sum : Int
  invariant sum >= 0
  def self.new(sum : Int) : Account
    super(sum: sum)
  end
end
";
    let words = ["`invariant sum >= 0`"];
    check_panic(
        account,
        &run("Account.new(-1)"),
        "",
        "Account.new(-1)",
        &words,
    );
    for (code, word) in [
        ("User.new(\"a\")", "`id`"),
        ("Admin.new(\"a\", level: 1)", "`id`"),
        ("Admin.new(1, level: \"a\")", "`level`"),
        ("Admin.new(1, level: 1, mail: 5)", "`Admin.mail=`"),
    ] {
        check_panic(user, &run(code), "", code, &[word]);
    }
    let class = "class Box(T)
  items : Array(T)
  def self.new(first : T) : Box(T)
    super(items: [first])
  end
end
";
    check(class, &run("puts Box.new(1)"), "Box(items: [1])\n");
}

#[test]
fn own_new_in_a_dynamic_file() {
    let user = "# dynamic
error Bad
end
class User
  name : String
  def self.new(name) : User
    raise Bad if name == \"bad\"
    super(name: name)
  end
end
";
    check(user, "puts User.new(\"a\")", "User(name: \"a\")\n");
    check_error(
        user,
        "def f\n  User.new(\"a\")\nend",
        "User.new(\"a\")",
        &["`raises Error`"],
    );
    check(
        user,
        "class Admin < User\n  level : Int\nend\nputs Admin.new(\"a\", level: 5)
begin\n  Admin.new(\"bad\", level: 5)\nrescue e : Error\n  puts e.message\nend",
        "Admin(name: \"a\", level: 5)\nBad\n",
    );
}

#[test]
fn subclass_in_a_dynamic_file() {
    let admin = "# dynamic
error Bad
end
class Admin < User
  level : Int
  def level=(value)
    raise Bad if value == 0
    level = value
  end
end
def admin(level) : Dynamic
  Admin.new(1, level: level)
end
";
    let main = format!("{OWN_NEW}puts admin(5)\nputs admin(0)");
    let End::Output(out, Some((_, message))) = launch(admin, &main) else {
        panic!("{:?}", launch(admin, &main));
    };
    assert_eq!(out, "new\nAdmin(id: 1, name: \"n\", level: 5)\nnew\n");
    assert!(
        message.contains("`Admin.level=` raised error `Bad`"),
        "{message}"
    );
}

// Falls of actors

const CALC: &str = "actor Calc
  n : Int = 0
  def div(n : Int) : Int
    10 / n
  end
end
";

#[test]
fn wrong_argument_of_a_message_is_not_a_fall() {
    let main = "# dynamic\ncalc = Calc.spawn\ncalc.div(\"a\")";
    let End::Output(_, Some((code, message))) = launch(CALC, main) else {
        panic!("it has not stopped");
    };
    assert_eq!(code, "calc.div(\"a\")");
    assert!(message.contains("Int"), "{message}");
    // The same for a value of a field.
    let main = "# dynamic\na = Calc.spawn(n: \"a\")\nputs 1";
    let End::Output(out, Some((code, _))) = launch(CALC, main) else {
        panic!("it has not stopped");
    };
    assert_eq!((out.as_str(), code.as_str()), ("", "Calc.spawn(n: \"a\")"));
}

#[test]
fn fall_of_an_actor_goes_through_the_boundary() {
    let main = "calc = Calc.spawn\nputs (calc.div(0) rescue 7)\nputs calc.div(5)";
    check(CALC, &format!("# dynamic\n{main}"), "7\n2\n");
    let main = "calc = Calc.spawn\nputs (calc.div(0) rescue 7)\nputs calc.div(5)";
    check(&format!("# dynamic\n{CALC}"), main, "7\n2\n");
    let half = "def half(calc : Calc) : Int raises ActorDown\n  calc.div(0)\nend\n";
    let main = "puts (half(Calc.spawn) rescue 7)";
    check(&format!("# dynamic\n{CALC}{half}"), main, "7\n");
    check(
        &format!("{CALC}{half}"),
        &format!("# dynamic\n{main}"),
        "7\n",
    );
}

/// Its own code cannot change the key even in a dynamic file.
#[test]
fn key_of_a_dynamic_actor() {
    let lib = "# dynamic\nactor Wallet\n  key id : Int\n  def go\n    self.id = 6\n  end\nend\n";
    check_error(
        lib,
        "Wallet.at(5).go",
        "self.id",
        &["`key`", "cannot be changed"],
    );
}

// A more precise result of an heir

#[test]
fn dynamic_heir_with_a_wrong_result() {
    let lib = "class Animal\n  def copy : Animal\n    Animal.new\n  end\nend\nclass Dog < Animal\n  \
               def copy : Dog\n    Dog.new\n  end\nend\n";
    let puppy = "# dynamic\nclass Puppy < Dog\n  def copy : Dog\n    Animal.new\n  end\nend";
    let main = "pet : Animal = Puppy.new\nputs pet.copy\ndog : Dog = Puppy.new\nputs dog.copy";
    let main = format!("{lib}{main}");
    check_panic(
        puppy,
        &main,
        "Animal()\n",
        "dog.copy",
        &["expected Dog, got Animal"],
    );
}

#[test]
fn dynamic_is_less_precise_in_a_dynamic_file_too() {
    let lib = "# dynamic\nclass Next < Home\n  def load : Dynamic\n    1\n  end\nend";
    let main = "class Home\n  def load : Int\n    1\n  end\nend";
    check_error(lib, main, "Dynamic", &["`Int` or more precise"]);
}

// `struct OrderId(Int)`

#[test]
fn struct_of_one_value() {
    let ids = "struct OrderId(Int)\nstruct UserId(Int)\ndef block(id : UserId)\nend\n\
               def show(id : OrderId) : String\n  \"order #{id}\"\nend\n";
    let dynamic = |code: &str| format!("# dynamic\ndef f(id) : Dynamic\n  {code}\nend");
    let call = "id = OrderId.new(5)\nputs f(id).as(String)";
    // The program itself is `main.dzg`, and the types are there too.
    check(&dynamic("show(id)"), &format!("{ids}{call}"), "order 5\n");
    for (code, words) in [
        ("block(id)", &["UserId", "OrderId"][..]),
        ("show(5)", &["OrderId", "Int"]),
        ("OrderId.new(\"a\")", &["Int", "String"]),
    ] {
        let main = format!("{ids}{call}");
        let End::Output(_, Some((place, message))) = launch(&dynamic(code), &main) else {
            panic!("{code}: {:?}", launch(&dynamic(code), &main));
        };
        assert!(message.starts_with("TypeError: "), "{place}: {message}");
        for word in words {
            assert!(message.contains(word), "{message}");
        }
    }
    // Back: the value of a dynamic file is checked.
    let lib = "# dynamic\ndef five : Dynamic\n  5\nend\ndef id : Dynamic\n  OrderId.new(5)\nend";
    check(lib, &format!("{ids}puts show(id.as(OrderId))"), "order 5\n");
    check_panic(
        lib,
        &format!("{ids}five.as(OrderId)"),
        "",
        "five.as(OrderId)",
        &["OrderId", "Int 5"],
    );
}
