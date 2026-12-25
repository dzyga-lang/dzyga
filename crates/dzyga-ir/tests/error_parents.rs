//! `error Timeout < HttpError` before the run: wrong parents and fields, `raises` and `rescue`.

use dzyga_ir::lower;
use dzyga_syntax::{Error, parse};

/// All errors: the place in the code and the text.
fn found(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{e:?}")));
    let errors = lowered.program.err().unwrap_or_default();
    let text = |e: Error| (&source[e.span.start..e.span.end], e.message);
    errors
        .into_iter()
        .chain(lowered.type_errors)
        .map(text)
        .collect()
}

/// The program has only these errors: the place and the words in the text.
#[track_caller]
fn check(source: &str, errors: &[(&str, &[&str])]) {
    let found = found(source);
    let places: Vec<&str> = found.iter().map(|(place, _)| *place).collect();
    let want: Vec<&str> = errors.iter().map(|(place, _)| *place).collect();
    assert_eq!(places, want, "{found:?}");
    for ((_, text), (_, words)) in found.iter().zip(errors) {
        for word in *words {
            assert!(text.contains(word), "`{word}` is not in: {text}");
        }
    }
}

const ERRORS: &str = "error HttpError
  url : String
end
error Timeout < HttpError
  seconds : Int
end
error SslError < HttpError
end
def load(n : Int) : String raises HttpError
  raise Timeout.new(url: \"/a\", seconds: 5) if n == 1
  raise HttpError.new(url: \"/h\") if n == 3
  \"page\"
end
";

#[track_caller]
fn check_after(code: &str, errors: &[(&str, &[&str])]) {
    check(&format!("{ERRORS}{code}"), errors);
}

// The parent

#[test]
fn wrong_parent() {
    for (parent, words) in [
        ("HttpEror", "there is no error `HttpEror`"),
        ("User", "`User` is a class"),
        ("Loud", "`Loud` is a mixin"),
        ("Http", "`Http` is a module"),
        ("Size", "`Size` is an `enum`"),
        ("Http::Lost", "there is no name `Lost`"),
        ("String", "`String` is a built-in type"),
    ] {
        check(
            &format!(
                "error Timeout < {parent}
end
class User
end
mixin Loud
end
module Http
end
enum Size
  small
end"
            ),
            &[(parent, &[words])],
        );
    }
    check(
        "error Failed\nend\nclass User < Failed\nend",
        &[("Failed", &["only a class can be inherited from"])],
    );
}

#[test]
fn circle() {
    check(
        "error A < B\nend\nerror B < A\nend",
        &[("A", &["error `A` inherits from itself"])],
    );
    check(
        "error A < A\nend",
        &[("A", &["error `A` inherits from itself"])],
    );
}

#[test]
fn errors_of_actors() {
    for name in ["ActorError", "ActorDown", "ActorTimeout"] {
        for parent in [name.to_string(), format!("::{name}")] {
            check(
                &format!("error Lost < {parent}\nend"),
                &[(&parent, &[name, "cannot be inherited from"])],
            );
        }
    }
    check("error Bad < ::MathError\nend\nraise Bad", &[]);
    // The name of the language can be taken.
    check(
        "error ActorDown\nend\nerror Lost < ActorDown\nend\nputs Lost.new",
        &[],
    );
}

// Fields

#[test]
fn missing_field_of_the_parent() {
    let new = "Timeout.new(seconds: 5)";
    check_after(new, &[(new, &["`url`"])]);
}

#[test]
fn field_with_another_type() {
    let start = "error HttpError\n  url : String\nend\nerror Timeout < HttpError\n  ";
    for (field, words) in [
        ("url : Int = 5", ["`HttpError`", "url : String"]),
        ("url : String", ["`HttpError`", "another value"]),
        ("message : String", ["`HttpError`", "another value"]),
    ] {
        check(&format!("{start}{field}\nend"), &[(field, &words)]);
    }
}

#[test]
fn field_of_an_heir_in_a_value() {
    check(
        "error A\n  a : Int = 1\nend\nerror B < A\n  b : Int = 2\n  a : Int = b\nend",
        &[("b", &["parent field `a` gets its value earlier"])],
    );
}

#[test]
fn message_that_another_field_reads() {
    let own = "message : String = \"own\"";
    check(
        &format!(
            "error HttpError
  message : String = \"no\"
  text : String = message
end
error Timeout < HttpError
  {own}
end"
        ),
        &[(own, &["`message`", "`text`"])],
    );
    check(
        &format!("error A\nend\nerror B < A\n  {own}\n  size : Int = message.size\nend"),
        &[(own, &["`message`", "`size`"])],
    );
    // The error itself writes nothing, the text is from its parent.
    check(
        &format!(
            "error A\nend\nerror B < A\n  {own}\nend\nerror C < B\n  text : String = \"#{{message}}\"\nend"
        ),
        &[("message", &["has no value here yet"])],
    );
    check(
        "error A\n  message : String = \"no\"\nend\nerror B < A\n  text : String = message\nend\nputs B.new.text",
        &[],
    );
}

// `raises`

#[test]
fn heir_in_raises() {
    check_after("", &[]);
    check_after(
        "def get : String raises HttpError, Timeout\n  try load(1)\nend",
        &[],
    );
}

#[test]
fn parent_in_raises() {
    let raise = "raise HttpError.new(url: \"/a\")";
    check_after(
        &format!("def get : String raises Timeout\n  {raise}\nend"),
        &[(raise, &["`HttpError` is raised here", "`raises HttpError`"])],
    );
}

#[test]
fn methods_and_lambdas() {
    let classes = |first: &str, second: &str| {
        format!(
            "class A
  def get : Int raises {first}
    1
  end
end
class B < A
  def get : Int raises {second}
    2
  end
end
"
        )
    };
    let lambda = "->(n : Int) do
  raise Timeout.new(url: \"/a\", seconds: 1) if n == 1
  \"\"
end";
    let run = |error: &str| {
        format!(
            "def run(f : Int -> String raises {error}) : String raises {error}
  try f.call(1)
end
puts run({lambda}) rescue \"\"
"
        )
    };
    check_after(&(classes("HttpError", "Timeout") + &run("HttpError")), &[]);
    check_after(
        &classes("Timeout", "HttpError"),
        &[("HttpError", &["`get` cannot raise `HttpError`"])],
    );
    check_after(
        &run("SslError"),
        &[(lambda, &["expected `Int -> String raises SslError`"])],
    );
}

// `rescue`

#[test]
fn only_an_heir_is_caught() {
    check_after(
        "def show\n  puts try load(1)\nrescue Timeout\n  puts 1\nend",
        &[("load(1)", &["`HttpError`"])],
    );
    check_after(
        "def show\n  puts try load(1)\nrescue Timeout\n  puts 1\nrescue HttpError\n  puts 2\nend",
        &[],
    );
}

#[test]
fn heir_below_its_parent() {
    let second = "rescue Timeout\n  puts 2";
    let source =
        format!("{ERRORS}begin\n  puts try load(1)\nrescue HttpError\n  puts 1\n{second}\nend");
    let found = found(&source);
    assert_eq!(found.len(), 1, "{found:?}");
    let (place, text) = &found[0];
    assert!(second.starts_with(place), "{place}");
    assert!(text.contains("`Timeout`") && text.contains("`rescue HttpError`"));
}

#[test]
fn heir_and_its_parent_in_one_list() {
    for list in ["Timeout, HttpError", "HttpError, Timeout"] {
        check_after(
            &format!("begin\n  puts try load(1)\nrescue {list}\n  puts 1\nend"),
            &[("Timeout", &["`HttpError` catches `Timeout` too"])],
        );
    }
    check_after(
        "begin\n  puts try load(1)\nrescue Timeout, SslError\n  puts 1\nrescue HttpError\n  puts 2\nend",
        &[],
    );
}

#[test]
fn nothing_to_catch() {
    check_after(
        "def slow raises Timeout
  raise Timeout.new(url: \"/a\", seconds: 5)
end
begin
  try slow
rescue SslError
  puts 1
rescue HttpError
  puts 2
end",
        &[("rescue SslError", &["`SslError` cannot come from here"])],
    );
}

#[test]
fn field_of_an_heir() {
    check_after(
        "begin\n  puts try load(1)\nrescue e : HttpError\n  puts e.seconds\nend",
        &[("e.seconds", &["`seconds`", "`HttpError`"])],
    );
}

#[test]
fn raised_again() {
    // Only what has come to `rescue` goes on, not the whole group.
    check_after(
        "def slow raises Timeout
  raise Timeout.new(url: \"/a\", seconds: 5)
end
def again raises Timeout
  try slow
rescue e : HttpError
  raise e
end",
        &[],
    );
}

// Types

#[test]
fn heir_where_the_parent_is_written() {
    let start = "def show(e : HttpError)\n  puts e\nend\ndef wait(e : Timeout)\n  puts e\nend\n";
    let wrong = "HttpError.new(url: \"/a\")";
    check_after(
        &format!("{start}show(Timeout.new(url: \"/a\", seconds: 1))\nwait({wrong})"),
        &[(wrong, &["`Timeout`", "`HttpError`"])],
    );
}
