//! Decorators: what `@name` before a method does and what `around` can do with the call.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::lower_files;
use dzyga_syntax::{Sources, check_together, parse_one};

/// The errors before the run, each with its code, or the output and why the program stopped.
#[derive(Debug, PartialEq)]
enum End {
    Errors(Vec<(String, String)>),
    Output(String, Option<(String, String)>),
}

/// Runs `main.dzg` together with other files of the project.
#[track_caller]
fn launch(others: &[&str], main: &str) -> End {
    let mut sources = Sources::default();
    for (i, text) in others.iter().enumerate() {
        sources.add(format!("lib{i}.dzg"), *text);
    }
    sources.add("main.dzg", main);
    let trees = sources.files().iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    let show =
        |error: &dzyga_syntax::Error| (sources.text(error.span).to_string(), error.message.clone());
    if let Err(errors) = check_together(&trees) {
        return End::Errors(errors.iter().map(show).collect());
    }
    let lowered = lower_files(&trees, others.len(), &sources);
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
fn check_files(others: &[&str], main: &str, expected: &str) {
    let end = launch(others, main);
    assert_eq!(end, End::Output(expected.into(), None), "{main}");
}

#[track_caller]
fn check(source: &str, expected: &str) {
    check_files(&[], source, expected);
}

/// The errors before the run: each points at this code and has these words.
#[track_caller]
fn check_errors(others: &[&str], main: &str, expected: &[(&str, &[&str])]) {
    let End::Errors(errors) = launch(others, main) else {
        panic!("there are no errors: {main}");
    };
    assert_eq!(errors.len(), expected.len(), "{errors:?}\n{main}");
    for ((code, message), (place, words)) in errors.iter().zip(expected) {
        assert_eq!(code, place, "{message}\n{main}");
        for word in *words {
            assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
        }
    }
}

#[track_caller]
fn check_error(source: &str, code: &str, words: &[&str]) {
    check_errors(&[], source, &[(code, words)]);
}

/// The program stops here.
#[track_caller]
fn check_panic(main: &str, output: &str, code: &str, words: &[&str]) {
    let end = launch(&[], main);
    let End::Output(out, Some((place, message))) = end else {
        panic!("no panic: {end:?}\n{main}");
    };
    assert_eq!((&*out, &*place), (output, code), "{message}\n{main}");
    for word in words {
        assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
    }
}

const LOGGED: &str = "
decorator logged
  around do |call|
    puts \"-> #{call.name}\"
    result = try call.run
    puts \"<- #{call.name}\"
    result
  end
end
";

const COUNTED: &str = "
decorator counted
  count : Int = 0
  around do |call|
    count += 1
    puts count
    try call.run
  end
end
";

const RETRY: &str = "
error NotFound
end
decorator retry(times : Int)
  around do |call|
    attempt = 1
    while true
      begin
        return try call.run
      rescue e : Error
        raise e if attempt >= times
        puts attempt
        attempt += 1
      end
    end
  end
end
";

/// A decorator with this body of `around`.
fn around(name: &str, body: &str) -> String {
    format!("decorator {name}\n  around do |call|\n{body}\n  end\nend\n")
}

// The declaration

#[test]
fn unknown_decorator() {
    check_error(
        &format!("{LOGGED}@loged\ndef f\nend"),
        "loged",
        &["there is no decorator `loged`"],
    );
    check_error(
        "mixin M\n  @loged\n  def f\n  end\nend\nclass A\n  include M\nend",
        "loged",
        &["there is no decorator"],
    );
}

#[test]
fn two_decorators_with_one_name() {
    check_error(
        &format!("{LOGGED}{}", around("logged", "5")),
        "logged",
        &["decorator `logged` already exists"],
    );
    check_errors(
        &[LOGGED],
        LOGGED,
        &[("logged", &["already exists", "lib0.dzg:2"])],
    );
}

#[test]
fn function_with_the_same_name() {
    check(
        &format!("{LOGGED}@logged\ndef logged : Int\n  5\nend\nputs logged"),
        "-> logged\n<- logged\n5\n",
    );
}

#[test]
fn decorator_from_another_file() {
    let user = "class User\n  @logged\n  def load\n    puts 1\n  end\nend";
    check_files(&[LOGGED, user], "User.new.load", "-> load\n1\n<- load\n");
}

#[test]
fn errors_in_the_text_of_a_decorator() {
    // Once, although the decorator stands before two methods.
    let twice = "@bad\ndef f : Int\n  1\nend\n@bad\ndef g : Int\n  1\nend";
    let bad = around("bad", "    x : Int = \"a\"\n    try call.run");
    check_error(&format!("{bad}{twice}"), "\"a\"", &["expected `Int`"]);
    check_error(&around("bad", "    foo"), "foo", &["unknown name"]);
    check_error(
        "decorator bad(x : Nope)\n  around do |call|\n  end\nend",
        "Nope",
        &["there is no type"],
    );
    check_error(
        "decorator bad(x : Int = \"a\")\n  around do |call|\n  end\nend",
        "\"a\"",
        &["expected `Int`"],
    );
    check_error(
        "decorator bad\n  x : Int = \"a\"\n  around do |call|\n  end\nend",
        "\"a\"",
        &["expected `Int`"],
    );
}

#[test]
fn no_self_in_around() {
    for body in ["self", "self.name"] {
        check_error(&around("bad", body), "self", &["`self` is only allowed"]);
    }
}

// The call

#[test]
fn before_and_after() {
    let work = "@logged\ndef work\n  puts \"work\"\nend\n";
    check(
        &format!("{LOGGED}{work}work\nwork()"),
        "-> work\nwork\n<- work\n-> work\nwork\n<- work\n",
    );
}

#[test]
fn method_is_not_called() {
    let five = around("five", "5");
    check(
        &format!("{five}@five\ndef f : Int\n  puts \"no\"\n  1\nend\nputs f"),
        "5\n",
    );
}

#[test]
fn call_with_a_bang() {
    let user = "error NotFound\nend\nclass User\n  @logged\n  def load raises NotFound\n    \
                raise NotFound.new\n  end\nend\n";
    check_panic(
        &format!("{LOGGED}{user}User.new.load!"),
        "-> load\n",
        "User.new.load!",
        &["NotFound"],
    );
    check_panic(
        &format!("{LOGGED}@logged\ndef find : Int?\n  nil\nend\nfind!"),
        "-> find\n<- find\n",
        "find!",
        &["`nil`"],
    );
}

#[test]
fn wrong_arguments() {
    let load = "def load(id : Int)\nend\n";
    let main = |mark: &str| format!("{LOGGED}{mark}{load}load()");
    let plain = launch(&[], &main(""));
    assert!(matches!(plain, End::Errors(_)));
    assert_eq!(launch(&[], &main("@logged\n")), plain);
}

#[test]
fn any_call_goes_through_the_decorator() {
    let class = "class A\n  @logged\n  def one : Int\n    1\n  end\n  def two : Int\n    one + \
                 self.one\n  end\nend\n";
    check(
        &format!("{LOGGED}{class}puts A.new.two\nputs [A.new].map(&:one)"),
        "-> one\n<- one\n-> one\n<- one\n2\n-> one\n<- one\n[1]\n",
    );
    check(
        &format!("# dynamic\n{LOGGED}{class}puts A.new.send(:one)"),
        "-> one\n<- one\n1\n",
    );
}

#[test]
fn recursion() {
    let down = "@logged\ndef down(n : Int) : Int\n  n == 0 ? 0 : down(n - 1)\nend\n";
    check(
        &format!("{LOGGED}{down}puts down(1)"),
        "-> down\n-> down\n<- down\n<- down\n0\n",
    );
}

// What `call` can do

#[test]
fn run_three_times() {
    let thrice = around("thrice", "try call.run\ntry call.run\ntry call.run");
    let class = "class A\n  n : Int = 0\n  @thrice\n  def add\n    n += 1\n  end\nend\n";
    check(&format!("{thrice}{class}a = A.new\na.add\nputs a.n"), "3\n");
}

#[test]
fn name_and_arguments() {
    let shown = around("shown", "puts call.name, call.args\ntry call.run");
    check(
        &format!("{shown}@shown\ndef add(a : Int, b : Int = 2) : Int\n  a + b\nend\nputs add(1)"),
        "add\n[1, 2]\n3\n",
    );
    let many = "@shown\ndef many(*all : Int, last : String = \"z\", &block : () -> nil)\n  try block.call\nend\n";
    check(
        &format!("{shown}{many}many(1, 2) {{ puts 7 }}\nmany(*[3])  {{ puts 8 }}"),
        "many\n[[1, 2], \"z\"]\n7\nmany\n[[3], \"z\"]\n8\n",
    );
    check_error(
        &format!("{shown}@shown\ndef f(list : borrow Array(Int))\nend"),
        "@shown",
        &["`call.args` would keep `list`", "`borrow`"],
    );
    // Without `call.args` such a parameter is fine.
    check(
        &format!(
            "{LOGGED}@logged\ndef f(list : borrow Array(Int)) : Int\n  list.size\nend\nputs f([1])"
        ),
        "-> f\n<- f\n1\n",
    );
}

#[test]
fn run_with_and_without_try() {
    for run in ["call.run", "try call.run"] {
        let body = format!("result = {run}\nputs \"after\"\nresult");
        check(
            &format!("{}@a\ndef f : Int\n  1\nend\nputs f", around("a", &body)),
            "after\n1\n",
        );
    }
    check(
        &format!(
            "{}error No\nend\n@zero\ndef f : Int raises No\n  raise No.new\nend\nputs try f",
            around("zero", "call.run rescue 0")
        ),
        "0\n",
    );
}

#[test]
fn call_is_not_a_value() {
    let words = ["only `call.run`, `call.name` and `call.args`"];
    for body in [
        "saved = call\nsaved",
        "puts(call)",
        "call.stop",
        "\"#{call}\"",
        "call = 5",
        "a, call = (1, 2)",
        "[1].each { |n| puts call }",
    ] {
        check_error(&around("a", body), "call", &words);
    }
    check_error(
        &around("a", "f = ->() { try call.run }\nputs 1"),
        "call",
        &["not allowed inside a lambda"],
    );
    check_error(&around("a", "try call.run(5)"), "call", &["no arguments"]);
    check_error(&around("a", "try call.run!"), "call", &["`!`"]);
    check_error(&around("a", "try call?.run"), "call", &["always exists"]);
}

#[test]
fn block_of_the_method() {
    let logged = "decorator logged\n  around do |call|\n    puts \"in\"\n    try call.run\n    puts \
                  \"no\"\n  finally\n    puts \"finally\"\n  end\nend\n";
    let each =
        "@logged\ndef both(&block : Int -> nil)\n  try block.call(1)\n  try block.call(2)\nend\n";
    check(
        &format!("{logged}{each}puts both {{ |n| break 5 }}"),
        "in\nfinally\n5\n",
    );
    check(
        &format!("{logged}{each}both {{ |n| puts n }}"),
        "in\n1\n2\nno\nfinally\n",
    );
}

#[test]
fn error_of_the_method_is_caught() {
    let zero = around("zero", "try call.run\nrescue e : Error\n0");
    check(
        &format!(
            "{zero}error No\nend\n@zero\ndef f : Int raises No\n  raise No.new\nend\nputs try f"
        ),
        "0\n",
    );
}

#[test]
fn errors_must_be_in_the_signature() {
    let throws = around("throws", "raise No.new");
    check_error(
        &format!("error No\nend\n{throws}@throws\ndef f : Int\n  1\nend"),
        "@throws",
        &["`@throws` cannot be here", "`raises No`"],
    );
    check(
        &format!(
            "error No\nend\n{throws}@throws\ndef f : Int raises No\n  1\nend\nputs (f rescue 7)"
        ),
        "7\n",
    );
    // There is nothing to repeat.
    let retry = RETRY.replace("e : Error", "e : NotFound");
    check_error(
        &format!("{retry}@retry(3)\ndef f : Int\n  1\nend"),
        "@retry(3)",
        &["`@retry` cannot be here", "nothing to catch"],
    );
    // An error in the code can be anywhere, so `rescue Error` can be over any method.
    check(
        &format!(
            "{RETRY}CALLS = [0]\n@retry(3)\ndef f : Int\n  CALLS[0] += 1\n  6 / (CALLS[0] - 1)\nend\nputs f"
        ),
        "1\n6\n",
    );
}

// Parameters

#[test]
fn arguments_of_a_decorator() {
    let shown = "decorator shown(times : Int, name : String = \"x\")\n  around do |call|\n    times \
                 += 1\n    puts times, name\n    try call.run\n  end\nend\nMAX = 3\n";
    for args in ["times: 3", "3", "times: MAX"] {
        check(
            &format!("{shown}@shown({args})\ndef f\nend\nf\nf"),
            "4\nx\n4\nx\n",
        );
    }
    check(
        &format!("{shown}@shown(name: \"b\", times: 1)\ndef f\nend\nf"),
        "2\nb\n",
    );
    let all = "decorator all(a : Array(Int), h : Hash(String, Float), t : (Int, Symbol))\n  around do \
               |call|\n    puts a, h, t\n  end\nend\n";
    check(
        &format!("{all}@all([1, 2], {{\"a\" => 1}}, (-1, :b))\ndef f\nend\nf"),
        "[1, 2]\n{\"a\" => 1.0}\n(-1, :b)\n",
    );
}

#[test]
fn wrong_arguments_of_a_decorator() {
    for (args, code, words) in [
        ("", "@retry", vec!["`retry`", "`times`"]),
        ("(times: \"a\")", "\"a\"", vec!["expected `Int`"]),
        ("(1, 2)", "2", vec!["extra argument"]),
        ("(count: 1, times: 2)", "1", vec!["no parameter `count`"]),
    ] {
        let source = format!("{RETRY}@retry{args}\ndef f raises NotFound\nend");
        check_error(&source, code, &words);
    }
}

// The result

#[test]
fn return_from_a_loop() {
    let load = "class A\n  left : Int = 2\n  @retry(times: 3)\n  def load : Int raises NotFound\n    \
                if left > 0\n      left -= 1\n      raise NotFound.new\n    end\n    9\n  end\nend\n";
    check(&format!("{RETRY}{load}puts try A.new.load"), "1\n2\n9\n");
    let block = around("a", "try [1].each { |n| return try call.run }\n7");
    check(&format!("{block}@a\ndef f : Int\n  5\nend\nputs f"), "5\n");
}

#[test]
fn method_without_a_result() {
    check(
        &format!(
            "{RETRY}@retry(times: 3)\ndef save(text : String) raises NotFound\n  puts text\nend\n\
             puts try save(\"a\")"
        ),
        "a\n\n",
    );
}

#[test]
fn another_result() {
    let wrapped = around("wrapped", "\"[#{try call.run}]\"");
    check(
        &format!("{wrapped}@wrapped\ndef f : String\n  \"a\"\nend\nputs f"),
        "[a]\n",
    );
    check_error(
        &format!("{wrapped}@wrapped\ndef f : Int\n  1\nend"),
        "@wrapped",
        &["`@wrapped` cannot be here", "`Int`", "`String`"],
    );
    check_error(
        &format!("{}@five\ndef f : Float\n  1.5\nend", around("five", "5")),
        "@five",
        &["`Float`", "`Int`"],
    );
}

// Several decorators

#[test]
fn order() {
    let named = |name: &str| {
        around(
            name,
            &format!("puts \"{name}\"\ntry call.run\nputs \"{name}\""),
        )
    };
    let both = named("outer") + &named("inner");
    check(
        &format!("{both}@outer\n@inner\ndef f\nend\nf"),
        "outer\ninner\ninner\nouter\n",
    );
    check(
        &format!("{both}@inner\n@inner\ndef f\nend\nf"),
        "inner\ninner\ninner\ninner\n",
    );
}

// Which methods

#[test]
fn child_and_super() {
    let users = "class User\n  @logged\n  def load : Int\n    1\n  end\nend\nclass Admin < User\n  \
                 def load : Int\n    puts \"admin\"\n    super\n  end\nend\n";
    check(
        &format!("{LOGGED}{users}puts Admin.new.load"),
        "admin\n-> load\n<- load\n1\n",
    );
}

#[test]
fn setter_and_operators() {
    let class = "class A\n  private kept : String = \"\"\n  @logged\n  def email=(value : String)\n    \
                 kept = value\n  end\n  @logged\n  def email : String\n    kept\n  end\n  @logged\n  \
                 def +(n : Int) : Int\n    n\n  end\n  @logged\n  def [](n : Int) : Int\n    n\n  \
                 end\nend\na = A.new\n";
    check(
        &format!("{LOGGED}{class}a.email = \"a\"\nputs a.email"),
        "-> email=\n<- email=\n-> email\n<- email\na\n",
    );
    check(
        &format!("{LOGGED}{class}puts a + 1, a[2]"),
        "-> +\n<- +\n-> []\n<- []\n1\n2\n",
    );
}

#[test]
fn methods_of_a_struct() {
    let point = "struct P\n  x : Int\n  @logged\n  def move(by : Int)\n    x += by\n  end\nend\n";
    check(
        &format!("{LOGGED}{point}p = P.new(x: 1)\np.move(3)\nputs p"),
        "-> move\n<- move\nP(x: 4)\n",
    );
    check_error(
        &format!("{LOGGED}{point}P.new(x: 1).move(3)"),
        "P.new(x: 1).move(3)",
        &["would be lost"],
    );
}

#[test]
fn other_places() {
    let hi = "@logged\ndef hi : Int\n  1\nend\n";
    let output = "-> hi\n<- hi\n1\n";
    for (code, call) in [
        (format!("module M\n{hi}end"), "M.hi"),
        (
            format!("mixin M\n{hi}end\nclass A\n  include M\nend"),
            "A.new.hi",
        ),
        (
            format!("mixin M\n{hi}end\nstruct A\n  include M\nend"),
            "A.new.hi",
        ),
        (format!("extend Int\n{hi}end"), "5.hi"),
        (format!("class A\nend\nextend A\n{hi}end"), "A.new.hi"),
        (
            "class A\n@logged\ndef self.hi : Int\n1\nend\nend".into(),
            "A.hi",
        ),
    ] {
        check(&format!("{LOGGED}{code}\nputs {call}"), output);
    }
    let private = "class A\n  @logged\n  private def hi\n  end\nend\n";
    check_error(
        &format!("{LOGGED}{private}A.new.hi"),
        "A.new.hi",
        &["private"],
    );
}

#[test]
fn types_with_parameters() {
    let class = "class Box(T)\n  value : T\n  @logged\n  def get : T\n    value\n  end\nend\n";
    check(
        &format!("{LOGGED}{class}puts Box(Int).new(value: 1).get + 1"),
        "-> get\n<- get\n2\n",
    );
    let second = "extend Array\n  @logged\n  def second : T?\n    self[1]\n  end\nend\n";
    check(
        &format!("{LOGGED}{second}puts [1, 2].second ?? 0"),
        "-> second\n<- second\n2\n",
    );
    let first = "@logged\ndef first(a : T, b : T) : T forall T\n  a\nend\n";
    check(
        &format!("{LOGGED}{first}puts first(1, 2) + 1, first(\"a\", \"b\")"),
        "-> first\n<- first\n-> first\n<- first\n2\na\n",
    );
}

// Dynamic files

#[test]
fn dynamic_decorator_of_an_ordinary_method() {
    let wrong = format!("# dynamic\n{}", around("wrong", "try call.run\n\"text\""));
    let main = "@wrong\ndef f : Int\n  1\nend\nputs f";
    let End::Output(_, Some((code, message))) = launch(&[&wrong], main) else {
        panic!("it must stop");
    };
    assert_eq!(code, "f");
    assert!(message.contains("expected Int, got String"), "{message}");

    let right = format!("# dynamic\n{}", around("right", "x = try call.run\nx + 1"));
    check_files(
        &[&right],
        "@right\ndef f : Int\n  1\nend\nputs f + 1",
        "3\n",
    );
}

#[test]
fn ordinary_decorator_of_a_dynamic_method() {
    let class = "# dynamic\nclass A\n  @logged\n  def go(x) : Int\n    x\n  end\n  @logged\n  def typed(x : \
                 Int) : Int\n    x\n  end\nend";
    check_files(
        &[LOGGED, class],
        "a = try A.new\nputs try a.go(1), try a.typed(2)",
        "-> go\n<- go\n-> typed\n<- typed\n1\n2\n",
    );
}

// Fields

#[test]
fn field_of_each_object() {
    let class = "class A\n  @counted\n  def one\n  end\n  @counted\n  def two\n  end\nend\na = \
                 A.new\nb = A.new\n";
    check(&format!("{COUNTED}{class}a.one\na.one\nb.one"), "1\n2\n1\n");
    check(&format!("{COUNTED}{class}a.one\na.two"), "1\n1\n");
}

#[test]
fn field_of_each_mark() {
    check(
        &format!(
            "{COUNTED}class A\n  @counted\n  @counted\n  def f\n  end\nend\na = A.new\na.f\na.f"
        ),
        "1\n1\n2\n2\n",
    );
}

#[test]
fn fields_of_a_parent_and_a_child() {
    let users = "class User\n  @counted\n  def load\n  end\nend\nclass Admin < User\n  @counted\n  def \
                 load\n    super\n  end\nend\n";
    check(&format!("{COUNTED}{users}Admin.new.load"), "1\n1\n");
}

#[test]
fn setter_in_new() {
    let user = "class User\n  email : String\n  @counted\n  def email=(value : String)\n    email = \
                value\n  end\nend\n";
    check(
        &format!("{COUNTED}{user}puts User.new(email: \"a\")"),
        "1\nUser(email: \"a\")\n",
    );
}

#[test]
fn hidden_in_an_object() {
    let user = "class User\n  name : String\n  @counted\n  def load\n  end\nend\n";
    check(
        &format!("{COUNTED}{user}u = User.new(name: \"Anya\")\nu.load\nputs u, u == u"),
        "1\nUser(name: \"Anya\")\ntrue\n",
    );
}

#[test]
fn field_below_around_and_in_a_lambda() {
    let decorator = "decorator a\n  around do |call|\n    add = ->() { total += 1 }\n    add.call()\n    \
                     names << call.name\n    puts total, names\n    try call.run\n  end\n  total : Int \
                     = 0\n  names : Array(String) = []\nend\n";
    check(
        &format!("{decorator}class A\n  @a\n  def f\n  end\nend\na = A.new\na.f\na.f"),
        "1\n[\"f\"]\n2\n[\"f\", \"f\"]\n",
    );
}

#[test]
fn field_that_can_be_nil() {
    let kept = |body: &str| {
        format!(
            "decorator kept\n  last : Int? = nil\n  around do |call|\n{body}\n    last = 5\n    try call.run\n  end\nend\n"
        )
    };
    check_error(
        &kept("    if last\n      puts last + 1\n    end"),
        "last",
        &["it can be `nil`", "put it into a variable first"],
    );
    let class = "class A\n  @kept\n  def f\n  end\nend\na = A.new\na.f\na.f";
    check(
        &format!(
            "{}{class}",
            kept("    old = last\n    if old\n      puts old + 1\n    end")
        ),
        "6\n",
    );
}

#[test]
fn fields_need_an_object_of_a_class() {
    let words = ["`@counted` has fields", "an object of a class"];
    let f = "@counted\ndef f\nend\n";
    for code in [
        f.to_string(),
        "class A\n@counted\ndef self.f\nend\nend".into(),
        format!("struct A\n{f}end"),
        format!("module A\n{f}end"),
        format!("extend Int\n{f}end"),
        format!("class A\nend\nextend A\n{f}end"),
    ] {
        check_error(&format!("{COUNTED}{code}"), "@counted", &words);
    }
    let mixin = format!("{COUNTED}mixin M\n{f}end\n");
    check(
        &format!("{mixin}class A\n  include M\nend\na = A.new\na.f\na.f"),
        "1\n2\n",
    );
    check_error(
        &format!("{mixin}struct S\n  include M\nend"),
        "M",
        &["cannot be included here", "`@counted` has fields"],
    );
}

#[test]
fn decorator_in_the_condition_of_a_branch() {
    let source = format!(
        "{COUNTED}class A\n  @counted\n  def ok : Bool\n    true\n  end\nend\na = A.new\ncase 1\nin \
         1 if a.ok\n  puts 1\nin _\n  puts 2\nend"
    );
    check_error(&source, "a.ok", &["must change nothing"]);
    let silent = source.replace("    puts count\n", "");
    check_error(&silent, "a.ok", &["must change nothing"]);
}
