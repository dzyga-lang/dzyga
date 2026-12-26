//! `factory`, `sequence`, `trait`, `build` and `build_list`.

use std::io;

use dzyga_interp::{Sequences, TestEnv, run_before_worker, run_test};
use dzyga_ir::{lower, lower_file_tests, lower_project_tests};
use dzyga_syntax::{Error, Sources, parse, parse_one};

/// Runs all the tests in one process: the output of each and its failures.
fn launch(files: &[(&str, &str)]) -> Vec<(String, Vec<(String, String)>)> {
    let mut sources = Sources::default();
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let trees = sources.files().iter();
    let trees = trees.map(|file| parse_one(&file.text, file.start).unwrap());
    let program = lower_project_tests(&trees.collect::<Vec<_>>(), &sources).checked();
    let program = program.unwrap_or_else(|errors| panic!("{files:?}\n{errors:?}"));
    let sequences = &mut Sequences::default();
    let runs = (0..=program.tests.len()).map(|number| {
        let mut out = Vec::new();
        let mut failures = Vec::new();
        let failed = &mut |error: Error| {
            failures.push((sources.text(error.span).to_string(), error.message));
            Ok(())
        };
        let env = TestEnv {
            sources: &sources,
            settings: &dzyga_interp::Settings::default(),
            out: &mut out,
            errors: &mut io::sink(),
            failed,
            sequences,
        };
        match number.checked_sub(1) {
            None => run_before_worker(&program, 1, env).unwrap(),
            Some(test) => run_test(&program, test, env).unwrap(),
        }
        (String::from_utf8(out).unwrap(), failures)
    });
    let mut runs: Vec<_> = runs.collect();
    assert_eq!(runs.remove(0).1, [], "`before_worker` failed");
    runs
}

/// The tests print this and pass.
#[track_caller]
fn check_files(files: &[(&str, &str)], expected: &[&str]) {
    let expected = expected.iter().map(|out| (out.to_string(), Vec::new()));
    assert_eq!(launch(files), expected.collect::<Vec<_>>(), "{files:?}");
}

#[track_caller]
fn check(source: &str, expected: &[&str]) {
    check_files(&[("a.dzg", source)], expected);
}

/// One test with this code after `USER`.
#[track_caller]
fn check_body(body: &str, expected: &str) {
    check(&with_body(body), &[expected]);
}

fn with_body(body: &str) -> String {
    let lines: String = body.lines().map(|line| format!("  {line}\n")).collect();
    format!("{USER}test \"a\" do\n{lines}end\n")
}

/// The only test fails at this place with these words.
#[track_caller]
fn check_failed(source: &str, output: &str, place: &str, words: &[&str]) {
    let runs = launch(&[("a.dzg", source)]);
    let [(out, failures)] = &runs[..] else {
        panic!("one test is needed: {source}");
    };
    let [(at, message)] = &failures[..] else {
        panic!("{source}\n{failures:?}");
    };
    assert_eq!((&**out, &**at), (output, place), "{message}");
    for word in words {
        assert!(message.contains(word), "no {word:?}: {message}");
    }
}

/// Errors before the run in order, in an ordinary run too: marked code and words.
#[track_caller]
fn check_errors(source: &str, expected: &[(&str, &[&str])]) {
    let tree = parse_one(source, 0).unwrap();
    let tests = lower_file_tests(&tree, &Sources::one("a.dzg", source)).checked();
    for lowered in [lower(&parse(source).unwrap()).checked(), tests] {
        let errors = lowered.map(drop).expect_err(source);
        let places = errors.iter().map(|e| &source[e.span.start..e.span.end]);
        let needed = expected.iter().map(|(place, _)| *place);
        let needed: Vec<_> = needed.collect();
        assert_eq!(places.collect::<Vec<_>>(), needed, "{source}\n{errors:?}");
        for (error, (_, words)) in errors.iter().zip(expected) {
            for word in *words {
                assert!(error.message.contains(word), "no {word:?}: {error:?}");
            }
        }
    }
}

#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    check_errors(source, &[(place, words)]);
}

const USER: &str = r#"class User
  name : String
  email : String
  role : Symbol = :guest
  tags : Array(Int) = []
  private secret : Int = 5
end
class Admin < User
end
factory User do
  name = "Anya"
  email = sequence { |n| "user#{n}@test.com" }
  tags = []
  trait :admin do
    role = :admin
    name = "Boss"
  end
  trait :anon do
    name = ""
  end
end
"#;

#[test]
fn values_and_replacements() {
    check_body(
        "u = build(User)\nputs u.name, u.role\nputs build(User, name: \"Oleg\", role: :a).role",
        "Anya\nguest\na\n",
    );
    check_body("u = build User, :admin\nputs u.name", "Boss\n");
    check_body(
        "puts [build(User, :admin, :anon)].map { |u| \"#{u.role} #{u.name}\" }",
        "[\"admin \"]\n",
    );
    check_body("puts build(User, :anon, :admin, name: \"x\").name", "x\n");
    let order = r#"class Order
  user : User
  total : Int
end
factory Order do
  user = panic("no")
  total = 100
end
test "a" do
  user = build(User)
  order = build(Order, user: user)
  puts order.total, order.user.name
end
"#;
    check(&[USER, order].concat(), &["100\nAnya\n"]);
}

#[test]
fn own_array_for_each_object() {
    check_body(
        "a = build(User)\nb = build(User)\na.tags << 1\nputs a.tags, b.tags",
        "[1]\n[]\n",
    );
}

/// Arguments of the call go first, then values of the factory in the order of fields.
#[test]
fn order_of_values() {
    let source = r#"def say(x : Int) : Int
  puts x
  x
end
class A
  a : Int
  b : Int
  c : Int
end
factory A do
  c = say(1)
  b = say(2)
  a = say(3)
end
test "a" do
  build(A, c: say(4))
end
"#;
    check(source, &["4\n3\n2\n"]);
}

/// `new` works as always: setters, types of fields, structs, `enum`, modules.
#[test]
fn all_that_new_does() {
    let source = r#"module Shop
  struct Price
    sum : Int
    def sum=(value : Int)
      panic "negative" if value < 0
      sum = value * 2
    end
  end
end
class Item
  writable price : Shop::Price
  size : Float
  color : Color
  twice : (Int -> Int)
  note : String?
end
enum Color
  red
  blue
end
factory Shop::Price do
  sum = 5
end
factory Item do
  price = build(Shop::Price)
  size = 5
  color = :red
  twice = ->(x) { x * 2 }
  note = nil
end
"#;
    let good = r#"test "a" do
  item = build(Item)
  puts item.price, item.size, item.color, item.twice.call(4)
  list = build_list(Item, 2, price: build(Shop::Price, sum: 1))
  list[0].price.sum = 7
  puts list.map { |one| one.price.sum }
end
"#;
    let printed = "Shop::Price(sum: 10)\n5.0\nred\n8\n[14, 2]\n";
    check(&[source, good].concat(), &[printed]);
    let bad = "test \"a\" do\n  build(Shop::Price, sum: -1)\nend\n";
    let place = "panic \"negative\" if value < 0";
    let source = [source, bad].concat();
    check_failed(&source, "", &place[..16], &["negative"]);
}

#[test]
fn sequences() {
    check_body(
        "puts build(User).email, build(User).email",
        "user1@test.com\nuser2@test.com\n",
    );
    check_body(
        "build(User, email: \"a\")\nputs build(User).email",
        "user1@test.com\n",
    );
    // Numbers go on in the next test, and `before_worker` takes them too.
    let source = r#"class A
  a : Int
  b : Int
end
factory A do
  a = sequence { |n| n }
  b = sequence do |n|
    x = n * 10
    [1, 2].map { |y| x + y }.sum
  end
  trait :x do
    a = sequence { |_| 0 }
  end
end
test_setup do
  before_worker do
    build(A)
  end
end
test "a" do
  x = build(A)
  puts x.a, x.b
end
test "b" do
  puts build(A, :x).a, build(A).a
end
"#;
    check(source, &["2\n43\n", "0\n3\n"]);
}

#[test]
fn lists() {
    check_body(
        "users = build_list(User, 3, :admin)\nputs users.map { |u| u.role }\n\
         puts users.map { |u| u.email }\nputs build_list(User, 0)",
        "[:admin, :admin, :admin]\n[\"user1@test.com\", \"user2@test.com\", \"user3@test.com\"]\n[]\n",
    );
    let load = "def load : String\n  puts \"loading\"\n  \"x\"\nend\ntest \"a\" do\n  \
                puts build_list(User, 2, name: load()).map { |u| u.name }\nend\n";
    check(&[USER, load].concat(), &["loading\n[\"x\", \"x\"]\n"]);
    check_failed(
        &with_body("build_list(User, -1)"),
        "",
        "build_list(User, -1)",
        &["CallError: ", "build_list"],
    );
}

#[test]
fn class_with_its_own_new() {
    let class = "class User
  name : String
  def self.new : User
    super(name: \"a\")
  end
end
class Admin < User
end
";
    for name in ["User", "Admin"] {
        let source = format!("{class}factory {name} do\nend\n");
        check_error(&source, name, &["not supported yet", "its own `new`"]);
    }
}

#[test]
fn wrong_types() {
    for (name, words) in [
        ("Usr", "Usr"),
        ("Status", "enum"),
        ("Shop", "module"),
        ("LIMIT", "constant"),
        ("Lost", "error"),
        ("Named", "mixin"),
        ("Box", "not supported yet"),
    ] {
        let source = format!(
            "enum Status\n  a\nend\nmodule Shop\nend\nLIMIT = 5\nerror Lost\nend\nmixin Named\nend\n\
             class Box(T)\n  x : T\nend\nfactory {name} do\nend\n"
        );
        check_error(&source, name, &[words]);
    }
}

#[test]
fn wrong_fields() {
    let source = r#"class A
  first : Int
  second : Int?
  private hidden : Int = 5
  name : String
  lazy later : Int = 5
end
factory A do
  frst = 5
  hidden = 5
  later = 5
  name = "a"
  name = "b"
  trait :x do
    second = 5
  end
end
"#;
    check_errors(
        source,
        &[
            ("A", &["`factory A`", "`first`", "`second`"]),
            ("frst", &["maybe you meant `first`"]),
            ("hidden", &["private"]),
            ("later", &["lazy"]),
            ("name", &["already has a value"]),
        ],
    );
    let source = r#"class A
  name : String
  email : String
  age : Int = 0
end
x = 5
factory A do
  name = "a"
  email = "a #{name}"
  age = x
end
"#;
    let errors: &[(&str, &[&str])] = &[
        ("name", &["is a field", "do not see each other"]),
        ("x", &["unknown name"]),
    ];
    check_errors(source, errors);
    let source = "class A\n  age : Int\nend\nfactory A do\n  age = \"5\"\nend\ntest \"a\" do\n  \
                  build(A)\n  build(A)\nend\n";
    check_error(source, "\"5\"", &["field `age`", "expected `Int`"]);
}

#[test]
fn field_only_in_a_trait() {
    let source =
        "class A\n  age : Int\nend\nfactory A do\n  trait :adult do\n    age = 20\n  end\nend\n";
    check_error(source, "A", &["`age`"]);
}

#[test]
fn repeated() {
    let source = "class A\nend\nfactory A do\n  trait :x do\n  end\n  trait :x do\n  end\nend\n";
    check_error(source, ":x", &["`trait :x` already exists"]);
    let (class, factory) = ("class A\nend\n", "factory A do\nend\n");
    let mut sources = Sources::default();
    for (name, text) in [("a.dzg", class), ("b.dzg", factory), ("c.dzg", factory)] {
        sources.add(name, text);
    }
    let trees = sources.files().iter();
    let trees = trees.map(|file| parse_one(&file.text, file.start).unwrap());
    let lowered = lower_project_tests(&trees.collect::<Vec<_>>(), &sources);
    let errors = lowered.checked().map(drop).unwrap_err();
    let shown: String = errors.iter().map(|e| e.render(&sources)).collect();
    assert_eq!(errors.len(), 1);
    assert!(shown.starts_with("c.dzg:1:9: "), "{shown}");
    assert!(shown.contains("b.dzg:1"), "{shown}");
}

#[test]
fn wrong_build() {
    for (code, place, words) in [
        ("build(User, nme: \"a\")", "\"a\"", "nme"),
        ("build(User, secret: 5)", "5", "private"),
        ("build(User, name: 5)", "5", "expected `String`"),
        ("user = 5\nbuild(user)", "user", "build(User)"),
        ("build()", "build()", "build(User)"),
        ("build(User, \"a\")", "\"a\"", "trait"),
        ("build(User, :admn)", ":admn", "maybe you meant `:admin`"),
        ("build(Admin)", "Admin", "`factory Admin do`"),
        ("build(Int)", "Int", "Int"),
        ("build(*[1])", "*[1]", "`*`"),
        ("build(User) { 5 }", "{ 5 }", "block"),
        ("build_list(User)", "build_list(User)", "number"),
        ("build_list(User, \"a\")", "\"a\"", "expected `Int`"),
        ("sequence { |n| n }", "sequence", "whole value"),
        ("x : Int = build(User)", "build(User)", "`User`"),
    ] {
        check_error(&with_body(code), place, &[words]);
    }
}

#[test]
fn wrong_sequence() {
    for (value, words) in [
        ("1 + sequence { |n| n }", "whole value"),
        ("sequence { 5 }", "one parameter"),
        ("sequence { |a, b| 5 }", "one parameter"),
        ("sequence()", "one parameter"),
        ("sequence(5) { |n| n }", "one parameter"),
    ] {
        let source = format!("class A\n  total : Int\nend\nfactory A do\n  total = {value}\nend\n");
        check_error(&source, "sequence", &[words]);
    }
}

#[test]
fn factories_in_a_circle() {
    let source = "class A\n  b : B\nend\nclass B\n  a : A\nend\nfactory A do\n  b = build(B)\nend\n\
                  factory B do\n  a = build(A)\nend\ntest \"a\" do\n  build(A)\nend\n";
    let runs = launch(&[("a.dzg", source)]);
    let message = &runs[0].1[0].1;
    assert!(message.contains("recursion is too deep"), "{message}");
}

#[test]
fn errors_in_values() {
    let source = |value: &str| {
        format!(
            "error Bad\nend\ndef load : Int raises Bad\n  raise Bad.new\nend\nclass A\n  \
             a : Int\nend\nfactory A do\n  a = {value}\nend\ntest \"a\" do\n  puts build(A).a\nend\n"
        )
    };
    check_error(&source("load()"), "load()", &["`Bad`", "factory"]);
    check(&source("(load() rescue 5)"), &["5\n"]);
    check_failed(
        &source("(load() rescue panic(\"Bad\"))"),
        "",
        "panic(\"Bad\")",
        &["Bad"],
    );
}

/// Each number is taken by the place where `build` works.
#[test]
fn everywhere_in_tests() {
    let source = r#"class A
  n : Int = 0
  name : String
end
factory A do
  name = "a"
  n = sequence { |n| n }
end
class B
  a : A
end
factory B do
  a = build(A)
end
module Http
  def get : A
    A.new(name: "real")
  end
end
mixin Api
  let me = build(A)
  def api(a : A = build(A)) : A
    f = ->() { build(A) }
    f.call()
  end
end
test_setup do
  before_worker do
    build(A)
  end
  before do
    puts "setup #{build(A).n}"
  end
  include Api, tag: :api
  before tag: :api do
    puts "api #{api().n}"
  end
end
matcher named(name : String, a : A = build(A))
  match do |x|
    puts "match #{a.n} #{build(A).n}"
    x.name == name
  end
end
shared_examples "s" do
  it "shared" do
    puts "shared #{a.n}"
  end
end
describe "x" do
  let subject = build(A)
  should named("a")
  it_behaves_like "s" do
    let a = build(A)
  end
end
describe "y", tags: [:api] do
  around do |example|
    puts "around #{build(A).n}"
    example.run
  end
  after do
    puts "after #{build(A).n}"
  end
  it "a" do
    stub Http.get : A
      build(A, name: "stub")
    end
    puts Http.get.n, me.n, build(B).a.n
    [1].each { |_| puts build_list(A, 2).map { |a| a.n } }
  end
end
"#;
    let expected = [
        "setup 2\nmatch 4 5\n",
        "setup 6\nshared 7\n",
        "around 8\nsetup 9\napi 11\n12\n13\n14\n[15, 16]\nafter 17\n",
    ];
    check(source, &expected);
}

#[test]
fn only_in_tests() {
    for code in [
        "def make : User\n  build(User)\nend\n",
        "class Shop\n  def make : User\n    build(User)\n  end\nend\n",
        "class Shop\n  user : User = build(User)\nend\n",
        "mixin Shop\n  def make : User\n    build(User)\n  end\nend\ndescribe \"x\" do\n  \
         include Shop\nend\n",
        "SOMEBODY = build(User)\n",
        "module Shop\n  SOMEBODY = build(User)\nend\n",
        "build(User)\n",
    ] {
        let source = [USER, code].concat();
        check_error(&source, "build", &["only works in tests"]);
        let list = source.replace("build(User)", "build_list(User, 1)");
        check_error(&list, "build_list", &["only works in tests"]);
    }
}

#[test]
fn own_names() {
    let source = r#"def build(x : Int) : Int
  x
end
class A
  n : Int
  def build_list(x : Int) : Int
    x + 1
  end
  def go : Int
    build_list(5)
  end
end
def sequence(&block : Int -> Int) : Int
  block.call(7)
end
factory A do
  n = sequence { |n| n }
end
describe "x" do
  let sequence = 8
  it "a" do
    puts build(5), A.new(n: 1).go, sequence
    puts build_list(A, 1)[0].n
  end
end
"#;
    check(source, &["5\n6\n8\n7\n"]);
    let source = "def factory(x : Int) : Int\n  x\nend\nfactory(5)\nfactory 5\ntest \"a\" do\n  \
                  build = factory(5)\n  puts build\nend\n";
    check(source, &["5\n"]);
}

/// Values from a dynamic file are checked when `build` takes them.
#[test]
fn dynamic_files() {
    let class = "class A\n  n : Int\nend\n";
    let factory =
        "# dynamic\nfactory A do\n  n = [1][0]\n  trait :bad do\n    n = \"s\"\n  end\nend\n";
    let good = "test \"a\" do\n  puts build(A).n\nend\n";
    let bad = "test \"b\" do\n  build(A, :bad)\nend\n";
    let tests = [good, bad].concat();
    let runs = launch(&[("a.dzg", class), ("f.dzg", factory), ("t.dzg", &tests)]);
    assert_eq!(runs[0], ("1\n".into(), Vec::new()));
    let (at, message) = &runs[1].1[0];
    assert_eq!(at, "build(A, :bad)");
    assert!(message.contains("`factory A.n`: expected Int"), "{message}");

    // Any code of a class from a dynamic file can raise an error.
    let class = &["# dynamic\n", class].concat();
    let factory = "factory A do\n  n = 5\nend\n";
    let tests = "test \"a\" do\n  puts build(A).n, build(A).n\n  \
                 puts build_list(A, 2).size\nend\n";
    let files = [("a.dzg", &**class), ("f.dzg", factory), ("t.dzg", tests)];
    check_files(&files, &["5\n5\n2\n"]);
}

#[test]
fn struct_of_one_value() {
    let source = "struct OrderId(Int)\nstruct Order\n  id : OrderId\nend\nfactory Order do\n  \
                  id = sequence { |n| OrderId.new(n) }\nend\n\
                  test \"a\" do\n  puts build(Order).id, build(Order)\nend\n";
    check(source, &["1\nOrder(id: OrderId(2))\n"]);
}
