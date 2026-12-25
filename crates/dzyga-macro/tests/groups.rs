//! Macros that make tests. `test-helpers`, `macros`.

mod common;

use common::*;
use dzyga_macro::{Env, Files, parse_files};
use dzyga_syntax::Sources;

const LOGIN: &str = r#"mixin Login
  macro it_requires_login(path)
    quote
      it "requires login: #{$path}" do
        puts $path
      end
    end
  end
end
"#;

/// Full names of the tests and the lines where they are.
#[track_caller]
fn check_tests(source: &str, expected: &[(&str, usize)]) {
    let mut sources = Sources::one("a.dzg", source);
    let env = &mut Env {
        log: &mut std::io::sink(),
        files: &Files::default(),
    };
    let trees = parse_files(&mut sources, 0, env);
    let trees = trees.unwrap_or_else(|errors| panic!("{source}\n{errors:?}"));
    let program = dzyga_ir::lower_project_tests(&trees, &sources).checked();
    let program = program.unwrap_or_else(|errors| panic!("{source}\n{errors:?}"));
    let tests = program.tests.iter().map(|test| {
        let (line, _) = sources.line_col(test.span.start);
        (program.full_name(test), line)
    });
    let expected = expected
        .iter()
        .map(|(name, line)| (name.to_string(), *line));
    assert_eq!(tests.collect::<Vec<_>>(), expected.collect::<Vec<_>>());
}

#[test]
fn several_tests() {
    let source = r#"describe "o" do
  include Login
  it "first" do
  end
  it_requires_login "/orders"
  context "in" do
    it_requires_login "/cart"
  end
end
"#;
    let expected = [
        ("o first", 12),
        ("o requires login: /orders", 14),
        ("o in requires login: /cart", 16),
    ];
    check_tests(&[LOGIN, source].concat(), &expected);
}

#[test]
fn repeated_name() {
    let source = "describe \"o\" do\n  include Login\n  it_requires_login \"/a\"\n  \
                  it_requires_login \"/a\"\nend\n";
    check_line(&[LOGIN, source].concat(), 13, &["already exists"]);
}

#[test]
fn only_where_the_mixin_is() {
    let source = "describe \"o\" do\n  include Login\nend\ndescribe \"p\" do\n  \
                  it_requires_login \"/a\"\nend\n";
    check_line(&[LOGIN, source].concat(), 14, &["there can only be"]);
    // An `include` from another macro shows nothing.
    let source = "macro login\n  quote\n    include Login\n  end\nend\ndescribe \"o\" do\n  \
                  login()\n  it_requires_login \"/a\"\nend\n";
    check_line(&[LOGIN, source].concat(), 17, &["there can only be"]);
}

#[test]
fn macro_from_test_setup() {
    let setup = r#"mixin Say
  macro say(x)
    quote
      puts $x
    end
  end
end
test_setup do
  include Login, tag: :api
  include Say
  before tag: :api do
    say 1
  end
end
"#;
    let tests = r#"describe "o", tags: [:api] do
  it_requires_login "/a"
end
test "top" do
  say 2
end
"#;
    let expected = [("o requires login: /a", 25), ("top", 27)];
    check_tests(&[LOGIN, setup, tests].concat(), &expected);
    let source = "describe \"o\" do\n  it_requires_login \"/a\"\nend\n";
    check_line(&[LOGIN, setup, source].concat(), 25, &["there can only be"]);
}

/// The macro of the closest mixin is used.
#[test]
fn macros_with_the_same_name() {
    let mixin = |name: &str| {
        format!(
            "mixin {name}\n  macro make\n    quote\n      it \"{name}\" do\n      end\n    end\n  \
             end\nend\n"
        )
    };
    let source = r#"test_setup do
  include A
end
describe "a" do
  make()
  context "b" do
    include B
    make()
    context "c" do
      make()
    end
  end
end
describe "d" do
  include B
  include C
  make()
end
"#;
    let source = [&mixin("A"), &mixin("B"), &mixin("C"), source].concat();
    let expected = [("a A", 29), ("a b B", 32), ("a b c B", 34), ("d C", 41)];
    check_tests(&source, &expected);
}

#[test]
fn everything_in_a_group() {
    let source = r#"macro kit(n)
  quote
    let one = $n
    before do
      puts one
    end
    context "made #{$n}" do
      it "in" do
        x = one + 1
        puts x
      end
      should be($n)
    end
    it_behaves_like "set" do
      let two = 7
    end
  end
end
matcher be(n : Int)
  match do |x|
    x == n
  end
end
shared_examples "set" do
  it "two" do
    puts two
  end
end
describe "o" do
  let subject = 6
  kit 5
  it "own" do
    puts one
  end
end
"#;
    let expected = [
        ("o made 5 in", 31),
        ("o made 5 should be(5)", 31),
        ("o behaves like set two", 25),
        ("o own", 32),
    ];
    check_tests(source, &expected);
}

#[test]
fn macro_in_shared_examples() {
    let source = "shared_examples \"set\" do\n  include Login\n  it_requires_login \"/a\"\nend\n\
                  describe \"o\" do\n  it_behaves_like \"set\"\n  it_behaves_like \"set\"\nend\n";
    let expected = [("o behaves like set requires login: /a", 12); 2];
    check_tests(&[LOGIN, source].concat(), &expected);
}

/// A macro makes the whole set of tests, `matcher` and `test_setup` in a file.
#[test]
fn helpers_from_a_macro() {
    let source = r#"macro all(n)
  quote
    matcher be5
      match do |x|
        x == $n
      end
    end
    shared_examples "s" do
      should be5
    end
    test_setup do
      timeout 5
    end
    describe "g" do
      let subject = 5
      it_behaves_like "s"
    end
  end
end
all 5
"#;
    check_tests(source, &[("g behaves like s should be5", 20)]);
}

#[test]
fn words_of_tests_are_taken() {
    for word in [
        "around",
        "before_worker",
        "test_setup",
        "shared_examples",
        "it_behaves_like",
        "should",
        "matcher",
        "factory",
    ] {
        let source = format!("macro {word}(x)\n  quote\n    $x\n  end\nend\n");
        check_error(&source, word, &["word of the language"]);
    }
}

#[test]
fn factory_from_a_macro() {
    let source = r#"macro user(type, name, field)
  quote
    factory $type do
      name = $name
      $field = sequence { |n| twice(n) }
      trait :admin do
        role = :admin
      end
    end
  end
end
macro twice(x)
  quote
    $x * 2
  end
end
class User
  name : String
  number : Int
  role : Symbol = :guest
end
user User, "Anya", number
test "a" do
  assert build(User, :admin).name == "Anya"
end
"#;
    check_tests(source, &[("a", 23)]);
}
