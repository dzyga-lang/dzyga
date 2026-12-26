//! What tests share: mixins in groups and in `test_setup`, `shared_examples`, `matcher` and
//! `should`.

use std::io;

use dzyga_interp::{Sequences, TestEnv, run_test};
use dzyga_ir::{Program, lower, lower_file_tests, lower_project_tests};
use dzyga_syntax::{Sources, parse_one};

fn program(source: &str) -> Program {
    let tree = parse_one(source, 0).unwrap();
    let lowered = lower_file_tests(&tree, &Sources::one("a.dzg", source));
    lowered
        .checked()
        .unwrap_or_else(|e| panic!("{e:?}\n{source}"))
}

/// The output of the test and its failures: the marked code and the text.
fn launch(source: &str, test: usize) -> (String, Vec<(&str, String)>) {
    let mut out = Vec::new();
    let mut failures = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &Sources::one("a.dzg", source),
        settings: &dzyga_interp::Settings::default(),
        out: &mut out,
        errors: &mut io::sink(),
        failed: &mut |error| {
            failures.push(error);
            Ok(())
        },
    };
    run_test(&program(source), test, env).unwrap();
    let failures = failures.into_iter();
    let failures = failures.map(|e| (&source[e.span.start..e.span.end], e.message));
    (String::from_utf8(out).unwrap(), failures.collect())
}

/// The tests print this and pass.
#[track_caller]
fn check(source: &str, expected: &[&str]) {
    let count = program(source).tests.len();
    let outcomes: Vec<_> = (0..count).map(|test| launch(source, test)).collect();
    let expected = expected.iter().map(|out| (out.to_string(), Vec::new()));
    assert_eq!(outcomes, expected.collect::<Vec<_>>(), "{source}");
}

/// The first test prints this and fails at this place with these words.
#[track_caller]
fn check_failed(source: &str, output: &str, place: &str, words: &[&str]) {
    let (out, failures) = launch(source, 0);
    let [(at, message)] = &failures[..] else {
        panic!("{source}\n{failures:?}");
    };
    assert_eq!((&*out, *at), (output, place), "{source}\n{message}");
    for word in words {
        assert!(message.contains(word), "no {word:?}: {message}");
    }
}

/// The only error before the run and its text.
#[track_caller]
fn error(source: &str, place: &str) -> String {
    let tree = parse_one(source, 0).unwrap();
    let lowered = lower_file_tests(&tree, &Sources::one("a.dzg", source));
    let errors = lowered.checked().err();
    let errors = errors.unwrap_or_else(|| panic!("no error:\n{source}"));
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let at = &source[error.span.start..error.span.end];
    assert_eq!(at, place, "{error:?}");
    // An ordinary run checks tests too.
    assert!(lower(&tree.body).checked().is_err(), "{source}");
    error.message.clone()
}

#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let message = error(source, place);
    for word in words {
        assert!(message.contains(word), "no {word:?}: {message}");
    }
}

/// The only error before the run in a project of these files. The place is in the last one.
#[track_caller]
fn check_files(files: &[(&str, &str)], expected: Result<&[&str], (&str, &[&str])>) {
    let mut sources = Sources::default();
    for (name, text) in files {
        sources.add(*name, *text);
    }
    let trees = sources.files().iter();
    let trees: Vec<_> = trees
        .map(|file| parse_one(&file.text, file.start).unwrap())
        .collect();
    let program = lower_project_tests(&trees, &sources).checked();
    match expected {
        Ok(expected) => {
            let program = program.unwrap_or_else(|e| panic!("{e:?}"));
            let outputs = (0..program.tests.len()).map(|test| {
                let mut out = Vec::new();
                let env = TestEnv {
                    sequences: &mut Sequences::default(),
                    sources: &sources,
                    settings: &dzyga_interp::Settings::default(),
                    out: &mut out,
                    errors: &mut io::sink(),
                    failed: &mut |error| panic!("{}", error.render(&sources)),
                };
                run_test(&program, test, env).unwrap();
                String::from_utf8(out).unwrap()
            });
            assert_eq!(outputs.collect::<Vec<_>>(), expected);
        }
        Err((place, words)) => {
            let errors = program.map(drop).expect_err("an error is expected");
            let [error] = &errors[..] else {
                panic!("{errors:?}");
            };
            assert_eq!(sources.text(error.span), place, "{error:?}");
            for word in words {
                assert!(error.message.contains(word), "no {word:?}: {error:?}");
            }
        }
    }
}

fn lower_error(source: &str) -> String {
    let tree = parse_one(source, 0).unwrap();
    let lowered = lower_file_tests(&tree, &Sources::one("a.dzg", source));
    let errors = lowered
        .checked()
        .map(drop)
        .expect_err("an error is expected");
    errors[0].message.clone()
}

const PAY: &str = r#"class Account
  balance : Int = 0
  def deposit(sum : Int)
    balance += sum
  end
end
mixin Pay
  let acc = Account.new(balance: 100)
  def pay(sum : Int)
    acc.deposit(sum)
  end
end
"#;

const API: &str = r#"mixin Api
  let token = "t"
  def login : String
    "login #{token}"
  end
end
"#;

const MATCHER: &str = r#"class Account
  balance : Int = 0
end
matcher have_balance(amount : Int)
  match do |account|
    account.balance == amount
  end
end
"#;

#[test]
fn mixin_in_a_group() {
    check(
        &[
            PAY,
            r#"describe Account do
  include Pay
  before do
    pay(1)
  end
  it "pays" do
    pay(10)
    puts acc.balance
  end
  context "inside" do
    it "is new" do
      puts acc.balance
    end
  end
end
"#,
        ]
        .concat(),
        &["111\n", "101\n"],
    );
    check(
        &[
            PAY,
            r#"describe Account do
  include Pay
  let acc = Account.new(balance: 5)
  it "a" do
    pay(10)
    puts acc.balance
  end
end
"#,
        ]
        .concat(),
        &["15\n"],
    );
    check(
        &[
            PAY,
            r#"describe Account do
  include Pay
  it "a" do
    pay(1)
    puts acc.balance
  end
  context "b" do
    let acc = Account.new(balance: 5)
    it "a" do
      pay(1)
      puts acc.balance
    end
  end
end
"#,
        ]
        .concat(),
        &["101\n", "6\n"],
    );
}

#[test]
fn abstract_def_of_a_mixin_in_a_group() {
    check(
        r#"mixin Page
  abstract def path : String
  def show : String
    "page #{path}"
  end
end

mixin Orders
  def path : String
    "/orders"
  end
end
describe "let" do
  include Page
  let path = "/cart"
  it "a" do
    puts show
  end
end
describe "mixin" do
  include Orders
  include Page
  it "a" do
    puts show
  end
end
"#,
        &["page /cart\n", "page /orders\n"],
    );
    check_error(
        r#"mixin Page
  abstract def path : String
  def show : String
    "page #{path}"
  end
end
describe "x" do
  include Page
  it "a" do
    puts show
  end
end
"#,
        "Page",
        &["path", "let path"],
    );
    check_error(
        r#"mixin Page
  abstract def path : String
  def show : String
    "page #{path}"
  end
end
describe "x" do
  include Page
  let path = 5
  it "a" do
    puts show
  end
end
"#,
        "path",
        &["let path", "Int", "def path : String"],
    );
}

#[test]
fn what_a_group_cannot_include() {
    check_error(
        r#"mixin Count
  count : Int = 0
end
describe "x" do
  include Count
end
"#,
        "Count",
        &["let count"],
    );
    check_error(
        &[
            PAY,
            r#"describe "x" do
  include Pay
  let pay = 5
end
"#,
        ]
        .concat(),
        "pay",
        &["method", "another name"],
    );
    check_error(
        &[
            PAY,
            r#"class A
  include Pay
end
"#,
        ]
        .concat(),
        "Pay",
        &["let acc", "only for tests"],
    );
    check_error(
        &[
            PAY,
            r#"struct A
  include Pay
end
"#,
        ]
        .concat(),
        "Pay",
        &["let acc", "only for tests"],
    );
    check_error(
        &[
            PAY,
            r#"mixin Both
  include Pay
end
class A
  include Both
end
"#,
        ]
        .concat(),
        "Both",
        &["only for tests"],
    );
    check_error(
        &[
            PAY,
            r#"describe "x" do
  include Pay
  let acc = 5
end
"#,
        ]
        .concat(),
        "5",
        &["Account"],
    );
}

#[test]
fn let_through_another_mixin() {
    check(
        &[
            PAY,
            r#"mixin Both
  include Pay
  def twice(sum : Int)
    pay(sum)
    pay(sum)
  end
end
describe "x" do
  include Both
  it "a" do
    twice(3)
    puts acc.balance
  end
end
"#,
        ]
        .concat(),
        &["106\n"],
    );
}

/// The type is not known yet when a group inside reads it.
#[test]
fn type_of_the_let_around() {
    check_error(
        r#"describe "x" do
  let n = 5
  context "y" do
    it "a" do
      assert n.empty?
    end
  end
end
"#,
        "n.empty?",
        &["Int", "empty?"],
    );
}

#[test]
fn mixin_for_a_tag() {
    check(
        &[
            API,
            r#"test_setup do
  include Api, tag: :api
  before tag: :api do
    puts "before #{login}"
  end
end

describe "in", tags: [:api] do
  it "a" do
    puts login
  end
  context "own" do
    let token = "own"
    it "b" do
      puts login
    end
  end
end
describe "out" do
  let own = 5
  it "tag", tags: [:api] do
    puts login, own
  end
  it "no tag" do
    puts own
  end
end
test "top", tags: [:api] do
  puts token
end
"#,
        ]
        .concat(),
        &[
            "before login t\nlogin t\n",
            "before login own\nlogin own\n",
            "before login t\nlogin t\n5\n",
            "5\n",
            "before login t\nt\n",
        ],
    );
    check(
        &[
            API,
            r#"test_setup do
  include Api
  around do |example|
    puts login
    example.run
  end
end
describe "in" do
  let token = "q"
  it "a" do
    puts token
  end
end
test "top" do
  puts login
end
"#,
        ]
        .concat(),
        &["login q\nq\n", "login t\nlogin t\n"],
    );
    check(
        &[
            API,
            r#"test_setup do
  include Api, tag: :api
  before tag: :api do
    puts "before #{login}"
  end
end

mixin Own
  let token = "mine"
  def login : String
    "own #{token}"
  end
end
describe "x", tags: [:api] do
  include Own
  it "a" do
    puts login
  end
end
"#,
        ]
        .concat(),
        &["before own mine\nown mine\n"],
    );
}

#[test]
fn no_mixin_without_the_tag() {
    check_error(
        &[
            API,
            r#"test_setup do
  include Api, tag: :api
  before tag: :api do
    puts "before #{login}"
  end
end
describe "x" do
  it "a" do
    puts login
  end
end
"#,
        ]
        .concat(),
        "login",
        &["unknown name"],
    );
    check_error(
        &[
            API,
            r#"test_setup do
  include Api, tag: :api
  before tag: :api do
    puts "before #{login}"
  end
end
describe "x" do
  before do
    puts login
  end
  it "a", tags: [:api] do
  end
end
"#,
        ]
        .concat(),
        "login",
        &["unknown name"],
    );
    check_error(
        &[
            API,
            r#"test_setup do
  include Api, tag: :api
  before tag: :api do
    puts login
  end
  before do
    login()
  end
end
"#,
        ]
        .concat(),
        "login()",
        &["login"],
    );
    let message = error(
        &[
            API,
            "test_setup do\n  include Api\n  before do\n    puts logn\n  end\nend\n",
        ]
        .concat(),
        "logn",
    );
    assert!(!message.contains("abstract"), "{message}");
}

#[test]
fn shared_examples_get_let() {
    check(
        r#"shared_examples "alone" do
  it "a" do
  end
end
"#,
        &[],
    );
    check(
        r#"shared_examples "list" do
  it "is empty" do
    assert items.empty?
  end
end
describe "x" do
  it_behaves_like "list" do
    let items : Array(Int) = []
  end
end
"#,
        &[""],
    );
    check(
        r#"shared_examples "list" do
  let items : Array(Int) = []
  it "a" do
    puts items
  end
end
describe "x" do
  let items = [9]
  it_behaves_like "list"
  it_behaves_like "list" do
    let items = [1]
  end
end
"#,
        &["[]\n", "[1]\n"],
    );
    let source = "shared_examples \"a\" do\n  it \"b\" do\n    puts x\n  end\nend\n\
                  describe \"q\" do\n  let x = 1\n  it_behaves_like \"a\"\nend\n";
    let program = program(source);
    assert_eq!(program.full_name(&program.tests[0]), "q behaves like a b");
}

#[test]
fn everything_is_allowed_in_shared_examples() {
    check(
        &[
            PAY,
            r#"module Http
  def get(url : String) : String
    "real"
  end
end
matcher be(n : Int)
  match do |x|
    x == n
  end
end
shared_examples "inner" do
  it "inner" do
    puts acc.balance
  end
end
shared_examples "all" do
  include Pay
  let subject = acc.balance
  before do
    pay(1)
  end
  should be(size)
  it "stubs" do
    sent = stub Http.get(url : String) : String
      "fake"
    end
    puts Http.get("u"), sent.calls.size
  end
  context "in" do
    it_behaves_like "inner"
  end
end
describe "x" do
  let size = 101
  it_behaves_like "all"
  it_behaves_like "all" do
    let acc = Account.new(balance: 5)
    let size = 6
  end
end
"#,
        ]
        .concat(),
        &["", "fake\n1\n", "101\n", "", "fake\n1\n", "6\n"],
    );
}

#[test]
fn wrong_shared_examples() {
    check_error(
        r#"shared_examples "list" do
  it "is empty" do
    assert items.empty?
  end
end
describe "x" do
  it_behaves_like "lst"
end
"#,
        "\"lst\"",
        &["shared_examples", "list"],
    );
    check_error(
        r#"shared_examples "list" do
  it "is empty" do
    assert items.empty?
  end
end
describe "x" do
  it_behaves_like "list"
  it_behaves_like "list"
end
"#,
        "items",
        &["unknown name", "Included at: a.dzg:7"],
    );
    check_error(
        r#"shared_examples "list" do
  it "is empty" do
    assert items.empty?
  end
end
describe "x" do
  let items = 5
  it_behaves_like "list"
end
"#,
        "items.empty?",
        &["Int", "Included at: a.dzg:8"],
    );
    check_error(
        r#"shared_examples "a" do
  it_behaves_like "a"
end
"#,
        "\"a\"",
        &["itself"],
    );
    check_error(
        r#"shared_examples "a" do
  it_behaves_like "b"
end
shared_examples "b" do
  it_behaves_like "a"
end
"#,
        "\"a\"",
        &["itself"],
    );
    check_error(
        r#"shared_examples "a" do
  include Zed
end
describe "x" do
  it_behaves_like "a"
  it_behaves_like "a"
end
"#,
        "Zed",
        &["mixin"],
    );
    check_error(
        r#"shared_examples "a" do
  let n : Int = 5
end
describe "x" do
  it_behaves_like "a" do
    let n : String = "a"
  end
end
"#,
        "n",
        &["let n : Int"],
    );
    let set = "shared_examples \"list\" do\nend\n";
    check_files(
        &[("a.dzg", set), ("b.dzg", set)],
        Err(("\"list\"", &["already exists", "a.dzg:1"])),
    );
}

#[test]
fn sets_that_grow() {
    let mut source = String::from("shared_examples \"s0\" do\n  it \"a\" do\n  end\nend\n");
    for i in 1..40 {
        let line = format!("  it_behaves_like \"s{}\"\n", i - 1);
        source += &format!("shared_examples \"s{i}\" do\n{line}{line}end\n");
    }
    assert!(lower_error(&source).contains("too many"));
    let mut source = String::from("shared_examples \"s0\" do\nend\n");
    for i in 1..150 {
        let before = i - 1;
        source += &format!("shared_examples \"s{i}\" do\n  it_behaves_like \"s{before}\"\nend\n");
    }
    assert!(lower_error(&source).contains("deeper"));
}

#[test]
fn should_is_a_test() {
    check(
        &[
            MATCHER,
            r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balance(50)
  should have_balance(amount: 50)
  context "in" do
    let subject = Account.new
    should have_balance(0)
  end
end
"#,
        ]
        .concat(),
        &["", "", ""],
    );
    let source = [
        MATCHER,
        r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balance(50)
end
"#,
    ]
    .concat();
    let program = program(&source);
    assert_eq!(program.tests[0].name, "should have_balance(50)");
    check_failed(
        &[
            MATCHER,
            r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balance(40)
end
"#,
        ]
        .concat(),
        "",
        "should have_balance(40)",
        &["should failed", "subject: Account(balance: 50)"],
    );
    check(
        r#"mixin Named
  let subject = "abc"
end
matcher size_is(n : Int = 3, m : Int = n)
  match do |x|
    x.size == n && m == n
  end
end
matcher be(*n : Int)
  match do |x|
    x == n
  end
end
describe "x" do
  include Named
  should size_is
  should size_is(3)
  context "array" do
    it "a" do
    end
  end
end
describe "y" do
  let subject = [1, 2]
  should size_is(2)
  should be(1, 2)
end
"#,
        &["", "", "", "", ""],
    );
}

#[test]
fn what_match_gives() {
    check_failed(
        r#"matcher m
  match do |x|
    x
  end
end
describe "x" do
  let subject = 5
  should m
end
"#,
        "",
        "x",
        &["match", "Bool", "Int"],
    );
    check_failed(
        r#"matcher m
  match do |x|
    puts x
    if x == 1
      true
    end
  end
end
describe "x" do
  let subject = 5
  should m
end
"#,
        "5\n",
        "if x == 1\n      true\n    end",
        &["match", "Bool", "nil"],
    );
    check_failed(
        r#"matcher m(n : Int)
  match do |x|
    assert x == n
    true
  end
end
describe "x" do
  let subject = 5
  should m(4)
end
"#,
        "",
        "x == n",
        &["left:  5", "right: 4"],
    );
}

#[test]
fn wrong_should() {
    check_error(
        &[
            MATCHER,
            r#"describe "x" do
  should have_balance(50)
end
"#,
        ]
        .concat(),
        "should",
        &["let subject"],
    );
    check_error(
        &[
            MATCHER,
            r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balanc(50)
end
"#,
        ]
        .concat(),
        "have_balanc",
        &["matcher", "have_balance"],
    );
    check_error(
        &[
            MATCHER,
            r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balance
end
"#,
        ]
        .concat(),
        "should have_balance",
        &["amount"],
    );
    check_error(
        &[
            MATCHER,
            r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balance("a")
end
"#,
        ]
        .concat(),
        "\"a\"",
        &["Int", "String"],
    );
    check_error(
        &[
            MATCHER,
            r#"describe Account do
  let subject = Account.new(balance: 50)
  should have_balance(1, 2)
end
"#,
        ]
        .concat(),
        "2",
        &["extra"],
    );
}

#[test]
fn wrong_matcher() {
    check_error(
        r#"matcher m
  match do |x|
    zed
  end
end
"#,
        "zed",
        &["unknown name"],
    );
    check_error(
        r#"matcher m
  match do |x|
    return true
  end
end
"#,
        "return true",
        &["match"],
    );
    check_error(
        r#"matcher m
  match do |x|
    true
  end
end
matcher m
  match do |x|
    true
  end
end
"#,
        "m",
        &["already exists"],
    );
    check_error(
        r#"matcher m
  match do |x|
    x.balance == 1
  end
end
describe "x" do
  let subject = 5
  should m
  should m()
end
"#,
        "x.balance",
        &["balance", "Used at: a.dzg:8"],
    );
}

#[test]
fn matcher_in_another_file() {
    let files = [
        ("matchers.dzg", MATCHER),
        (
            "a.dzg",
            "describe Account do\n  let subject = Account.new(balance: 5)\n  should have_balance(5)\nend\n",
        ),
    ];
    check_files(&files, Ok(&[""]));
}

#[test]
fn own_functions_with_these_names() {
    check(
        r#"def matcher(x : Int) : Int
  x
end
def should(x : Int) : Int
  x + 1
end
matcher(5)
should(5)
test "a" do
  puts matcher(5), should(5)
end
"#,
        &["5\n6\n"],
    );
}

/// The type of a `let` from a dynamic file is checked when an ordinary mixin reads it.
#[test]
fn helpers_and_dynamic_files() {
    let mixin = "mixin Page\n  abstract def path : String\n  let size = 5\n  def show : Int\n    \
                 puts path\n    size + 1\n  end\nend\n";
    let group = |lets: &str| {
        format!(
            "# dynamic\ndescribe \"x\" do\n  include Page\n{lets}  it \"a\" do\n    puts show\n  end\nend\n"
        )
    };
    let good = group("  let path = \"p\"\n  let size = 7\n");
    check_files(&[("m.dzg", mixin), ("a.dzg", &good)], Ok(&["p\n8\n"]));
    for (lets, name, needs) in [
        ("  let path = 5\n", "let path", "String"),
        (
            "  let path = \"p\"\n  let size = \"s\"\n",
            "let size",
            "Int",
        ),
    ] {
        let source = group(lets);
        let stop = std::panic::catch_unwind(|| {
            check_files(&[("m.dzg", mixin), ("a.dzg", &source)], Ok(&[""]));
        });
        let text = stop.expect_err("the type of `let` is wrong");
        let text = text.downcast_ref::<String>().unwrap();
        assert!(text.contains(name) && text.contains(needs), "{text}");
    }
    let dynamic = "# dynamic\nmatcher m(n : Int)\n  match do |x|\n    x.balance == n\n  end\nend\n";
    let test = "class A\n  balance : Int = 0\nend\ndescribe A do\n  let subject = A.new\n  should m(0)\nend\n";
    check_files(&[("m.dzg", dynamic), ("a.dzg", test)], Ok(&[""]));
}

/// A group inside gets the mixin by its tag and still sees `let` of the group around.
#[test]
fn tag_of_an_inner_group() {
    check(
        &[
            API,
            r#"test_setup do
  include Api, tag: :api
  before tag: :api do
    puts "before #{token}"
  end
end
describe "x" do
  let size = 5
  context "in", tags: [:api] do
    let own = size + 1
    it "a" do
      puts login, size, own
    end
  end
  it "b" do
    puts size
  end
end
"#,
        ]
        .concat(),
        &["before t\nlogin t\n5\n6\n", "5\n"],
    );
}

#[test]
fn abstract_def_for_a_tag() {
    let mixin = r#"mixin Page
  abstract def path : String
  def show : String
    "page #{path}"
  end
end
test_setup do
  include Page, tag: :page
end
"#;
    let good = "describe \"x\", tags: [:page] do\n  let path = \"/a\"\n  it \"a\" do\n    puts show\n  end\nend\n";
    check(&[mixin, good].concat(), &["page /a\n"]);
    let bad = "describe \"x\", tags: [:page] do\n  it \"a\" do\n    puts show\n  end\nend\n";
    check_error(&[mixin, bad].concat(), "Page", &["path"]);
}

#[test]
fn mixin_in_a_module() {
    check(
        r#"module Shop
  def price : Int
    7
  end
  mixin Prices
    let total = price() * 2
    def twice : Int
      total * price()
    end
  end
end
describe "x" do
  include Shop::Prices
  it "a" do
    puts total, twice
  end
end
"#,
        &["14\n98\n"],
    );
}

#[test]
fn variables_of_the_file_stay_after_shared_examples() {
    check(
        "total = 5\nshared_examples \"a\" do\n  it \"b\" do\n    puts 1\n  end\nend\nputs total\n\
         describe \"c\" do\n  it_behaves_like \"a\"\nend\n",
        &["1\n"],
    );
    check_error(
        "total = 5\nshared_examples \"a\" do\n  it \"b\" do\n    puts total\n  end\nend\n\
         describe \"c\" do\n  it_behaves_like \"a\"\nend\n",
        "total",
        &["there is no variable or function called that"],
    );
}
