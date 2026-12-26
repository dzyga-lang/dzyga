mod common;

use common::{check, execute, launch};
use dzyga_interp::Stop;

/// `assert` failed: the place, the lines after `assert failed` and the output of the program.
#[track_caller]
fn check_failed(source: &str, place: &str, lines: &[&str], expected: &str) {
    let mut message = "assert failed".to_string();
    for line in lines {
        message += &format!("\n  {line}");
    }
    let failed = Some((place, message));
    assert_eq!(execute(source), (expected.to_string(), failed), "{source}");
}

/// The line about the difference between these values. `None` if there is none.
#[track_caller]
fn difference(before: &str, left: &str, right: &str) -> Option<String> {
    let source = format!("{before}\nassert {left} == {right}");
    let (out, failed) = execute(&source);
    assert_eq!(out, "", "{source}");
    let (place, message) = failed.expect("the check must not pass");
    assert_eq!(place, format!("{left} == {right}"));
    let last = message.lines().last().unwrap();
    last.strip_prefix("  difference: ").map(String::from)
}

#[track_caller]
fn check_difference(before: &str, left: &str, right: &str, expected: &str) {
    let found = difference(before, left, right);
    assert_eq!(found.as_deref(), Some(expected), "{left} == {right}");
}

// What it checks

#[test]
fn passed_assert_is_silent() {
    check(
        "assert 1 == 1\nassert 0\nassert \"a\"\nputs \"next\"",
        "next\n",
    );
    check("assert 1 == 2 if false\nputs 1", "1\n");
    check("assert = 1\nputs assert + 1", "2\n");
}

#[test]
fn condition_is_evaluated_once() {
    let next_id = "class Ids\n  id : Int = 0\n  def next_id : Int\n    puts \"call\"\n    \
                   id += 1\n    id\n  end\nend\nids = Ids.new\n";
    check(&format!("{next_id}assert ids.next_id == 1"), "call\n");
    check_failed(
        &format!("{next_id}assert ids.next_id == 5"),
        "ids.next_id == 5",
        &["left:  1", "right: 5"],
        "call\n",
    );
    check_failed(
        &format!("{next_id}assert !ids.next_id"),
        "!ids.next_id",
        &["got: false"],
        "call\n",
    );
}

#[test]
fn assert_gives_nil() {
    check(
        "def f(n : Int) : Int?\n  assert n == 1\nend\nputs f(1) == nil\n\
         puts [1].map { |n| assert n == 1 }",
        "true\n[nil]\n",
    );
}

#[test]
fn breakage_in_the_condition() {
    let (out, failed) = execute("assert 1 / 0 == 1");
    let (place, message) = failed.unwrap();
    assert_eq!((out.as_str(), place), ("", "1 / 0"));
    assert_eq!(message, "ZeroDivisionError: division by zero");
    let (_, stop) = launch("def f : Bool\n  exit 3\nend\nassert f");
    assert!(matches!(stop, Some(Stop::Exit { code: 3, .. })), "{stop:?}");
    let (_, stop) = launch("error A\nend\ndef f : Bool raises A\n  raise A\nend\nassert try f");
    assert!(matches!(stop, Some(Stop::Raised(_))), "{stop:?}");
}

// Failed

#[test]
fn rescue_does_not_catch_it() {
    check_failed(
        "begin\n  assert 1 == 2\n  puts 1\nrescue Error\n  puts \"caught\"\nfinally\n  \
         puts \"closed\"\nend\nputs 2",
        "1 == 2",
        &["left:  1", "right: 2"],
        "closed\n",
    );
    check_failed(
        "def f : Bool\n  assert nil\n  true\nend\nputs f rescue 5",
        "nil",
        &["got: nil"],
        "",
    );
}

// The sides

#[test]
fn both_sides() {
    let cart = "class Cart\n  total : Int\nend\ncart = Cart.new(total: 250)\n";
    check_failed(
        &format!("{cart}assert cart.total == 300"),
        "cart.total == 300",
        &["left:  250", "right: 300"],
        "",
    );
    let same = ["left:  \"1\"", "right: \"1\""];
    check_failed("assert \"1\" != \"1\"", "\"1\" != \"1\"", &same, "");
    let five = ["left:  5", "right: 5"];
    check_failed("price = 5\nassert price > 5", "price > 5", &five, "");
    check_failed("assert 5 < 5", "5 < 5", &five, "");
    let sides = ["left:  6", "right: 5"];
    check_failed("assert 6 <= 5", "6 <= 5", &sides, "");
    let sides = ["left:  5", "right: 6"];
    check_failed("assert 5 >= 6", "5 >= 6", &sides, "");
}

#[test]
fn sides_look_like_in_an_array() {
    check_failed(
        "assert nil == :a",
        "nil == :a",
        &["left:  nil", "right: :a"],
        "",
    );
    check_failed(
        "enum Status\n  ok\n  bad(code : Int)\nend\nassert Status.bad(5) == Status.ok",
        "Status.bad(5) == Status.ok",
        &["left:  bad(code: 5)", "right: ok"],
        "",
    );
    check_failed(
        "class A\n  n : Int\n  def to_s : String\n    \"<#{n}>\"\n  end\nend\n\
         a = A.new(n: 1)\nb = A.new(n: 2)\nassert a == b",
        "a == b",
        &["left:  <1>", "right: <2>"],
        "",
    );
}

#[test]
fn not_a_comparison() {
    check_failed(
        "class User\n  active : Bool\n  def active? : Bool\n    active\n  end\nend\n\
         user = User.new(active: false)\nassert user.active?",
        "user.active?",
        &["got: false"],
        "",
    );
    check_failed("assert \"abc\".to_i", "\"abc\".to_i", &["got: nil"], "");
}

#[test]
fn place_without_try() {
    let find = "error Missing\nend\ndef find : Int raises Missing\n  30\nend\n";
    check_failed(
        &format!("{find}assert try find == 20"),
        "find == 20",
        &["left:  30", "right: 20"],
        "",
    );
    check_failed(
        &format!("{find}assert try find > 5 && find < 7"),
        "find < 7",
        &["left:  30", "right: 7"],
        "",
    );
}

#[test]
fn only_the_failed_part_of_and() {
    let start = "a = 1\nb = 5\n";
    check_failed(
        &format!("{start}assert a == 1 && b == 2"),
        "b == 2",
        &["left:  5", "right: 2"],
        "",
    );
    check_failed(
        &format!("{start}assert a == 2 && 1 / 0 == 1"),
        "a == 2",
        &["left:  1", "right: 2"],
        "",
    );
    check_failed(
        &format!("{start}assert a == 2 || b == 2"),
        "a == 2 || b == 2",
        &["got: false"],
        "",
    );
}

// The difference

#[test]
fn difference_in_strings() {
    check_difference("", "\"abc\"", "\"abd\"", "character 3: \"c\" and \"d\"");
    check_difference("", "\"ab\"", "\"abc\"", "character 3: nothing and \"c\"");
    check_difference("", "\"éé\"", "\"é\"", "character 2: \"é\" and nothing");
    check_difference("", "\"\"", "\"a\"", "character 1: nothing and \"a\"");
    check_difference("", "\"a\\nb\"", "\"a\\nc\"", "line 2: \"b\" and \"c\"");
    check_difference("", "\"a\"", "\"a\\n\"", "line 2: nothing and \"\"");
}

#[test]
fn difference_in_arrays() {
    check_difference("", "[1, 2, 3]", "[1, 5, 3]", "[1]: 2 and 5");
    check_difference("", "[1]", "[1, 2]", "[1]: nothing and 2");
    check_difference("", "[1, 2]", "[1]", "[1]: 2 and nothing");
    // For nested ones only the outer place is shown.
    let nested = "[1]: [2, 3] and [2, 4]";
    check_difference("", "[[1], [2, 3]]", "[[1], [2, 4]]", nested);
    // The lengths differ, so it never gets to comparing types.
    check_difference("", "[1, 2]", "[\"a\"]", "[0]: 1 and \"a\"");
}

#[test]
fn difference_in_hashes() {
    let ann = "{\"Anya\" => 30}";
    check_difference("", ann, "{\"Anya\" => 31}", "[\"Anya\"]: 30 and 31");
    check_difference("", ann, "{\"Boris\" => 25}", "[\"Anya\"]: 30 and nothing");
    let both = "{\"Anya\" => 30, \"Boris\" => 25}";
    check_difference("", ann, both, "[\"Boris\"]: nothing and 25");
    check_difference("", "{1 => nil}", "{2 => nil}", "[1]: nil and nothing");
    check_difference("", "{1 => 1, 2 => 2}", "{\"a\" => 1}", "[1]: 1 and nothing");
}

#[test]
fn difference_in_structs() {
    let point = "struct Point\n  x : Int\n  y : Int\nend";
    let (left, right) = ("Point.new(x: 1, y: 2)", "Point.new(x: 1, y: 5)");
    check_difference(point, left, right, "y: 2 and 5");
}

#[test]
fn no_place_in_a_struct_with_its_own_equality() {
    let own = "struct Point\n  x : Int\n  def ==(other : Point) : Bool\n    x + 1 == other.x\n  \
               end\n  def hash : Int\n    1\n  end\nend";
    assert_eq!(difference(own, "Point.new(x: 1)", "Point.new(x: 5)"), None);
}

#[test]
fn private_field_is_not_shown() {
    let user = "struct User\n  private pin : Int\n  name : String\nend";
    let (left, right) = (
        "User.new(pin: 1, name: \"a\")",
        "User.new(pin: 2, name: \"b\")",
    );
    check_difference(user, left, right, "name: \"a\" and \"b\"");
}

#[test]
fn no_difference_for_other_values() {
    assert_eq!(difference("", "1", "2"), None);
    assert_eq!(difference("", "(1, 2)", "(1, 3)"), None);
    assert_eq!(difference("", "Set[1]", "Set[2]"), None);
    assert_eq!(difference("", "nil", "[1]"), None);
    let (_, failed) = execute("assert [1] != [1]");
    assert!(!failed.unwrap().1.contains("difference"));
}

#[test]
fn different_objects_with_one_text() {
    let same = "same text, but the values are not equal";
    let user = "class User\n  name : String\nend";
    let new = "User.new(name: \"Anya\")";
    check_difference(user, new, new, same);
    let source = format!("{user}\nassert {new} == {new}");
    let (_, message) = execute(&source).1.unwrap();
    assert_eq!(message.matches("User(name: \"Anya\")").count(), 2);
    let array = format!("[{new}]");
    check_difference(user, &array, &array, same);
}

#[test]
fn own_code_finds_the_difference() {
    // The own `==` is called in the search too, and the own `to_s` for the key too.
    let id = "class Id\n  n : Int\n  def ==(other : Id) : Bool\n    n == other.n\n  end\n  \
              def hash : Int\n    n\n  end\n  def to_s : String\n    \"id#{n}\"\n  end\nend";
    check_difference(
        id,
        "[Id.new(n: 1), Id.new(n: 2)]",
        "[Id.new(n: 1), Id.new(n: 3)]",
        "[1]: id2 and id3",
    );
    check_difference(
        id,
        "{Id.new(n: 1) => 1, Id.new(n: 2) => 2}",
        "{Id.new(n: 1) => 1, Id.new(n: 2) => 3}",
        "[id2]: 2 and 3",
    );
    check_difference(
        id,
        "{Id.new(n: 1) => 1}",
        "{Id.new(n: 1) => 1, Id.new(n: 2) => 3}",
        "[id2]: nothing and 3",
    );
}

// A failure while showing

#[test]
fn own_to_s_breaks() {
    for (code, reason) in [
        ("1 / 0", "ZeroDivisionError: division by zero"),
        ("exit 0", "`exit 0` was called"),
        ("panic \"τέλος\"", "PanicError: τέλος"),
        ("assert 1 == 2", "assert failed"),
        ("to_s", "RecursionError: recursion is too deep"),
    ] {
        let source = format!(
            "class A\n  n : Int\n  def to_s : String\n    {code}\n    \"a\"\n  end\nend\n\
             a = A.new(n: 1)\nb = A.new(n: 2)\nbegin\n  assert a == b\nfinally\n  puts 1\nend"
        );
        let line = format!("could not show the values: {reason}");
        check_failed(&source, "a == b", &[&line], "1\n");
    }
}

#[test]
fn own_equality_breaks_in_the_search() {
    // The first comparison passes, and `==` is called again while looking for the difference.
    let source = "CALLS = [0]\nclass A\n  n : Int\n  def ==(other : A) : Bool\n    \
                  CALLS[0] += 1\n    1 / 0 if CALLS[0] > 1\n    false\n  end\n  \
                  def hash : Int\n    n\n  end\nend\nassert [A.new(n: 1)] == [A.new(n: 2)]";
    check_failed(
        source,
        "[A.new(n: 1)] == [A.new(n: 2)]",
        &[
            "left:  [A(n: 1)]",
            "right: [A(n: 2)]",
            "could not show the values: ZeroDivisionError: division by zero",
        ],
        "",
    );
}

#[test]
fn failed_deep_in_the_stack() {
    // There is no room for the service call any more, but we still report `assert`.
    for depth in 9_990..10_010 {
        let source =
            format!("def f(n : Int)\n  assert 1 == 2 if n == 0\n  f(n - 1)\nend\nf({depth})");
        let message = execute(&source).1.unwrap().1;
        assert!(
            message.starts_with("assert failed\n  left:  1")
                || message == "RecursionError: recursion is too deep",
            "{message}"
        );
    }
}
