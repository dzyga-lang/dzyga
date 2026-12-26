//! `error` as a value: creating, `message`, printing, comparing and nesting.

mod common;

use common::{check, check_panic, execute};

const ERRORS: &str = "error NotFound
  id : Int
  message : String = \"no user #{id}\"
end
error Invalid
  field : String
end
error Timeout
end
error Step
  prev : Step?
end
error Holder
  item : Any
end
struct Point
  x : Int
end
";

fn with_errors(code: &str) -> String {
    format!("{ERRORS}{code}")
}

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&with_errors(code), expected);
}

#[track_caller]
fn panics(code: &str, place: &str, message: &str) {
    check_panic(&with_errors(code), place, message);
}

// Declaration

#[test]
fn declared_below() {
    check(
        "puts NotFound.new(id: 7).id\nerror NotFound\n  id : Int\nend",
        "7\n",
    );
}

#[test]
fn declared_in_other_bodies() {
    check(
        "module Shop\n  error NotFound\n    id : Int\n  end\nend\nputs Shop::NotFound.new(id: 7).id",
        "7\n",
    );
    check(
        "class Shop\n  error NotFound\n    id : Int\n  end\n  def find : NotFound\n    NotFound.new(id: 7)\n  end\nend\nputs Shop.new.find.id",
        "7\n",
    );
}

// Creating and `message`

#[test]
fn messages() {
    shows("puts Timeout.new.message", "Timeout\n");
    shows("puts Invalid.new(field: \"name\").message", "Invalid\n");
    shows("puts NotFound.new(id: 7).message", "no user 7\n");
    shows(
        "puts Invalid.new(field: \"name\", message: \"name is empty\").message",
        "name is empty\n",
    );
    check(
        "module Http\n  error Timeout\n  end\nend\nputs Http::Timeout.new.message",
        "Http::Timeout\n",
    );
}

#[test]
fn numbers_and_symbols_in_new() {
    check(
        "enum Status\n  ok\nend\nerror Limit\n  limit : Float\n  status : Status\nend\n\
         e = Limit.new(limit: 2, status: :ok)\nputs e.limit\nputs e.status == Status.ok\n\
         case e.status\nin :ok then puts \"ok\"\nend",
        "2.0\ntrue\nok\n",
    );
}

// It cannot be changed

#[test]
fn fields_are_closed() {
    panics(
        "e = NotFound.new(id: 7)\ne.id = 8",
        "e.id",
        "ReadOnlyError: field `id` of error `NotFound` cannot be changed: errors never change",
    );
    panics(
        "e = NotFound.new(id: 7)\ne.message = \"no\"",
        "e.message",
        "ReadOnlyError: field `message` of error `NotFound` cannot be changed: errors never change",
    );
    panics(
        "e = NotFound.new(id: 7)\ne.code",
        "e.code",
        "NoMethodError: `NotFound` has no method `code`",
    );
}

#[test]
fn structs_inside_are_closed() {
    let message = "ReadOnlyError: field `x` of struct `Point` cannot be changed: the struct is in an error, \
                   and errors never change";
    let new = "e = Holder.new(item: Point.new(x: 1))\n";
    panics(&format!("{new}e.item.x = 5"), "e.item.x", message);
    panics(
        "def e : Holder\n  Holder.new(item: Point.new(x: 1))\nend\ne.item.x = 5",
        "e.item.x",
        message,
    );
    panics(
        "e = Holder.new(item: [Point.new(x: 1)])\ne.item[0].x = 5",
        "e.item[0].x",
        message,
    );
    shows(
        &format!("{new}p = e.item\np.x = 5\nputs p.x\nputs e.item.x"),
        "5\n1\n",
    );
    shows(
        "p = Point.new(x: 1)\ne = Holder.new(item: p)\np.x = 5\nputs e.item.x",
        "1\n",
    );
}

/// The code of a default value sees the error, but cannot change it either.
#[test]
fn defaults_cannot_change_the_error() {
    let (_, panic) = execute(
        "error A\n  id : Int\n  message : String = \"#{[1].map { |n| id = n }}\"\nend\nputs A.new(id: 7)",
    );
    let (_, message) = panic.expect("a field of an error was changed");
    assert!(message.contains("errors never change"), "{message}");
}

// The value

#[test]
fn error_is_a_value() {
    shows(
        "def check(id : Int) : NotFound?\n  NotFound.new(id: id)\nend\nputs check(7)?.id\nputs \"next\"",
        "7\nnext\n",
    );
    shows(
        "MISSING = NotFound.new(id: 0)\nputs MISSING.id\nlist = [MISSING]\nputs list[0].id",
        "0\n0\n",
    );
}

#[test]
fn object_inside_a_constant() {
    let (_, panic) =
        execute("class User\nend\nerror Bad\n  user : User\nend\nBAD = Bad.new(user: User.new)");
    let (_, message) = panic.unwrap();
    assert!(
        message.contains("BAD") && message.contains("User"),
        "{message}"
    );
}

// Printing

#[test]
fn text_is_the_message() {
    shows(
        "e = NotFound.new(id: 7)\nputs e\nputs \"#{e}\"\nputs e.to_s\nputs [e]\nputs({1 => e})\nputs((e, 1))",
        "no user 7\nno user 7\nno user 7\n[no user 7]\n\
         {1 => no user 7}\n(no user 7, 1)\n",
    );
}

#[test]
fn name_and_fields() {
    panics(
        "case Invalid.new(field: \"name\")\nin nil then 1\nend",
        "case",
        "MatchError: no `in` branch matched in `case`: Invalid(field: \"name\", message: \"Invalid\")",
    );
}

// Comparing

#[test]
fn comparison() {
    shows(
        "puts NotFound.new(id: 7) == NotFound.new(id: 7)
puts NotFound.new(id: 7) == NotFound.new(id: 8)
puts NotFound.new(id: 7) != NotFound.new(id: 8)
puts NotFound.new(id: 7) == Timeout.new
puts NotFound.new(id: 7) == nil",
        "true\nfalse\ntrue\nfalse\nfalse\n",
    );
    let source = with_errors("NotFound.new(id: 7) == 7");
    let (_, message) = execute(&source).1.unwrap();
    assert!(
        message.contains("NotFound") && message.contains("Int"),
        "{message}"
    );
}

#[test]
fn keys() {
    shows(
        "puts Set[NotFound.new(id: 7)].include?(NotFound.new(id: 7))
puts Set[NotFound.new(id: 7), Timeout.new].size
puts NotFound.new(id: 7).hash == NotFound.new(id: 7).hash",
        "true\n2\ntrue\n",
    );
    let source = with_errors("Set[Holder.new(item: [1])]");
    let (_, message) = execute(&source).1.unwrap();
    assert!(message.contains("Array"), "{message}");
}

// An error inside an error

#[test]
fn cause() {
    shows(
        "error Failed\n  cause : Error\nend\nputs Failed.new(cause: NotFound.new(id: 7)).cause.id",
        "7\n",
    );
}

const CHAIN: &str = "def chain(count : Int) : Step?
  e = nil
  i = 0
  while i < count
    e = Step.new(prev: e)
    i += 1
  end
  e
end
";

#[test]
fn long_chain() {
    shows(&format!("{CHAIN}e = chain(1_000_000)\nputs 1"), "1\n");
}

#[test]
fn deep_chains() {
    let code = |last: &str| format!("{CHAIN}a = chain(100_000)\nb = chain(100_000)\n{last}");
    let message = "RecursionError: errors nested too deep";
    panics(&code("a == b"), "a == b", message);
    panics(&code("a.hash"), "a.hash", message);
    // In the text for `panic` there is only the name instead of such a chain.
    panics(
        &code("case a\nin nil then 1\nend"),
        "case",
        "MatchError: no `in` branch matched in `case`: `Step`",
    );
    shows(&code("puts a"), "Step\n");
}
