mod common;

use common::{check, check_exit, check_panic, execute};

/// `find(8)` raises `NotFound`, `load` raises `Timeout`, other `find` calls give a string.
const ERRORS: &str = "error NotFound
  id : Int = 0
end
error Timeout
  message : String = \"no connection\"
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 7
  \"user#{id}\"
end
def load : String raises Timeout
  raise Timeout
end
";

#[track_caller]
fn check_with_errors(source: &str, expected: &str) {
    check(&format!("{ERRORS}{source}"), expected);
}

/// The check failed: the place, the lines after the title and the output of the program.
#[track_caller]
fn check_failed(source: &str, place: &str, lines: &[&str], expected: &str) {
    let mut message = "assert_raises failed".to_string();
    for line in lines {
        message += &format!("\n  {line}");
    }
    let source = format!("{ERRORS}{source}");
    let failed = Some((place, message));
    assert_eq!(execute(&source), (expected.to_string(), failed), "{source}");
}

const NOTHING: [&str; 2] = ["expected: NotFound", "got:      no error"];

// What it checks

#[test]
fn gives_the_error() {
    check_with_errors(
        "e = assert_raises(NotFound) { try find(8) }\nputs e.id\nputs e.message",
        "8\nNotFound\n",
    );
    check_with_errors("assert_raises(NotFound) { find(8) }\nputs \"end\"", "end\n");
    check_with_errors(
        "def f : Int\n  assert_raises(NotFound) { try find(9) }.id\nend\nputs f",
        "9\n",
    );
}

#[test]
fn rest_of_the_block_is_skipped() {
    check_with_errors(
        "assert_raises(NotFound) do\n  puts \"start\"\n  try find(8)\n  puts \"next\"\nend\n\
         puts \"end\"",
        "start\nend\n",
    );
}

#[test]
fn several_types() {
    for types in ["NotFound, Timeout", "Timeout, NotFound", "NotFound, Error"] {
        let source = format!("puts assert_raises({types}) {{ try load }}.message");
        check_with_errors(&source, "no connection\n");
    }
}

#[test]
fn any_error() {
    check_with_errors("puts assert_raises(Error) { try find(8) }.id", "8\n");
}

#[test]
fn error_from_a_module() {
    let shop = "module Shop\n  error NotFound\n  end\n  def self_check : NotFound\n    \
                assert_raises(NotFound) { raise NotFound }\n  end\nend\n";
    check_with_errors(
        &format!(
            "{shop}assert_raises(Shop::NotFound) {{ raise Shop::NotFound }}\n\
             Shop.self_check\nputs 1"
        ),
        "1\n",
    );
    check_failed(
        &format!("{shop}assert_raises(Shop::NotFound) {{ try find(8) }}"),
        "assert_raises(Shop::NotFound) { try find(8) }",
        &[
            "expected: Shop::NotFound",
            "got:      NotFound",
            "line:     8",
        ],
        "",
    );
}

#[test]
fn inside_an_expression() {
    check_with_errors(
        "assert assert_raises(NotFound) { try find(8) }.id == 8\n\
         puts [assert_raises(NotFound) { find(9) }.id, 1]",
        "[9, 1]\n",
    );
}

#[test]
fn through_functions_and_blocks() {
    check_with_errors(
        "items = [1, 8, 9]\nshow = ->(id : Int) { puts try find(id) }\n\
         assert_raises(NotFound) do\n  try items.each { |id| try show.call(id) }\nend\n\
         items << 5\n\
         assert_raises(NotFound) do\n  for id in items\n    try find(id)\n  end\nend\n\
         items << 6\nputs items",
        "user1\n[1, 8, 9, 5, 6]\n",
    );
}

// The block

#[test]
fn block_changes_outer_variables() {
    check_with_errors(
        "count = 0\nassert_raises(NotFound) do\n  count += 1\n  find(8)\nend\nputs count",
        "1\n",
    );
    // A variable in a cell: a lambda sees it.
    check_with_errors(
        "count = 0\nshow = ->() { count }\n[8, 9].each do |id|\n  \
         assert_raises(NotFound) { count += id\n find(id) }\nend\nputs show.call",
        "17\n",
    );
}

#[test]
fn without_parentheses() {
    check_with_errors(
        "e = assert_raises NotFound do\n  find(8)\nend\nputs e.id",
        "8\n",
    );
}

#[test]
fn finally_in_the_block() {
    check_with_errors(
        "assert_raises(NotFound) do\n  begin\n    find(8)\n  finally\n    puts \"closed\"\n  \
         end\nend\nputs \"end\"",
        "closed\nend\n",
    );
    check_with_errors(
        "assert_raises(NotFound) do\n  find(8)\nfinally\n  puts \"closed\"\nend\nputs \"end\"",
        "closed\nend\n",
    );
}

#[test]
fn error_rescued_in_the_block() {
    let call = "assert_raises(NotFound) do\n  find(8)\nrescue NotFound\n  puts \"caught\"\nend";
    check_failed(call, call, &NOTHING, "caught\n");
}

// Failed

#[test]
fn nothing_was_raised() {
    let call = "assert_raises(NotFound) { 1 }";
    check_failed(&format!("{call}\nputs 1"), call, &NOTHING, "");
    let call = "assert_raises(NotFound) { }";
    check_failed(call, call, &NOTHING, "");
}

#[test]
fn another_error() {
    let call = "assert_raises(NotFound, Shop) { try load }";
    check_failed(
        &format!("error Shop\nend\n{call}"),
        call,
        &[
            "expected: NotFound, Shop",
            "got:      Timeout: no connection",
            "line:     12",
        ],
        "",
    );
}

#[test]
fn rescue_does_not_catch_it() {
    let call = "assert_raises(NotFound) { try load }";
    check_failed(
        &format!(
            "begin\n  {call}\nrescue Error\n  puts \"caught\"\nfinally\n  puts \"closed\"\nend"
        ),
        call,
        &[
            "expected: NotFound",
            "got:      Timeout: no connection",
            "line:     12",
        ],
        "closed\n",
    );
    let call = "assert_raises(NotFound) { 1 }";
    check_failed(&format!("x = ({call} rescue 5)"), call, &NOTHING, "");
    // The outer check does not catch the inner one either.
    check_failed(
        &format!("assert_raises(Error) {{ {call} }}"),
        call,
        &NOTHING,
        "",
    );
}

#[test]
fn nested_checks() {
    check_with_errors(
        "assert_raises(Timeout) do\n  puts assert_raises(NotFound) { find(8) }.id\n  load\nend\n\
         puts 1",
        "8\n1\n",
    );
}

// A failure inside

#[test]
fn panic_goes_through() {
    let source = "assert_raises(IndexError) { 1 / 0 }";
    check_panic(source, "1 / 0", "ZeroDivisionError: division by zero");
}

#[test]
fn error_in_the_code() {
    for name in ["Error", "MathError", "ZeroDivisionError"] {
        let source = format!("e = assert_raises({name}) {{ 1 / 0 }}\nputs e.message");
        check_with_errors(&source, "division by zero\n");
    }
}

#[test]
fn exit_goes_through() {
    check_exit("assert_raises(Error) { exit 3 }\nputs 1", "", 3);
}

#[test]
fn assert_goes_through() {
    let (out, failed) = execute("assert_raises(Error) { assert 1 == 2 }");
    let message = "assert failed\n  left:  1\n  right: 2".to_string();
    assert_eq!((out.as_str(), failed), ("", Some(("1 == 2", message))));
}

// Leaving the block

#[test]
fn next_ends_the_block() {
    for next in ["next", "next 5", "[1].each { |n| next }\n  next"] {
        let call = format!(
            "assert_raises(NotFound) do\n  puts 1\n  {next} if true\n  raise NotFound\nend"
        );
        check_failed(&call, &call, &NOTHING, "1\n");
    }
    // The value after `next` is computed inside the check.
    check_with_errors(
        "assert_raises(NotFound) do\n  next try find(8)\nend\nputs 1",
        "1\n",
    );
    let call = "assert_raises(NotFound) do\n  begin\n    next\n  finally\n    puts 2\n  end\nend";
    check_failed(call, call, &NOTHING, "2\n");
}

#[test]
fn leaving_what_is_inside() {
    check_with_errors(
        "def f : Int\n  e = assert_raises(NotFound) do\n    while true\n      break\n    end\n    \
         for n in [1, 2]\n      next\n    end\n    [1, 2].each { |n| break }\n    \
         loop { break }\n    five = ->() { return 5 }\n    puts five.call\n    find(8)\n  end\n  \
         return e.id\nend\nputs f",
        "5\n8\n",
    );
}

// Blocks

#[test]
fn inside_another_block() {
    check_with_errors(
        "[8, 9].each { |id| assert_raises(NotFound) { try find(id) } }\nputs 1",
        "1\n",
    );
}

#[test]
fn block_call_in_the_check() {
    check_with_errors(
        "def check(&block : () -> nil) : Int\n  \
         assert_raises(NotFound) { try block.call }.id\nend\nputs try check { try find(8) }",
        "8\n",
    );
}

// The name

#[test]
fn own_function() {
    check(
        "def assert_raises(n : Int) : Int\n  n + 1\nend\nputs assert_raises(1)",
        "2\n",
    );
    check(
        "class A\n  def assert_raises : Int\n    5\n  end\n  def f : Int\n    assert_raises\n  \
         end\nend\nputs A.new.f",
        "5\n",
    );
}

#[test]
fn variable() {
    check("assert_raises = 1\nputs assert_raises + 1", "2\n");
}
