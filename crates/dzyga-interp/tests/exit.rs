//! Scenarios of the `exit` spec. `cli.rs` checks the codes that the system sees.

mod common;

use common::{check, check_exit, check_panic, execute, launch_in};
use dzyga_interp::Stop;

const START: &str = "error NotFound
  id : Int
end
error Invalid
  field : String
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id)
end
";

#[track_caller]
fn exits(code: &str, expected: &str, status: u8) {
    check_exit(&format!("{START}{code}"), expected, status);
}

/// `panic` is stronger than `exit`: the output, the place and the text.
#[track_caller]
fn panics(code: &str, expected: &str, place: &str, text: &str) {
    let source = format!("{START}{code}");
    let panic = Some((place, text.to_string()));
    assert_eq!(execute(&source), (expected.to_string(), panic));
}

// Ending the program and the exit code

#[test]
fn stops_the_program() {
    check_exit("puts \"a\"\nexit 3\nputs \"b\"", "a\n", 3);
    check_exit("puts \"a\"\nexit\nputs \"b\"", "a\n", 0);
    check_exit("exit()\nputs \"b\"", "", 0);
    check_exit("codes = [4]\nexit codes[0] + 1", "", 5);
}

#[test]
fn with_a_condition() {
    check("bad = 0\nexit 1 if bad > 0\nputs \"next\"", "next\n");
    check_exit("bad = 1\nexit 1 if bad > 0\nputs \"next\"", "", 1);
}

#[test]
fn inside_an_expression() {
    check_exit("name = nil ?? exit(2)\nputs name", "", 2);
    check("name = \"Anya\" ?? exit(2)\nputs name", "Anya\n");
    check_exit("puts true && exit(2)", "", 2);
    check_exit("puts 1, exit(2)", "", 2);
    check_exit("x = true ? exit(2) : 1", "", 2);
}

#[test]
fn only_lower_bits_of_the_code() {
    for (code, status) in [
        ("300", 44),
        ("256", 0),
        ("255", 255),
        ("-1", 255),
        ("-9223372036854775808", 0),
        ("9223372036854775807", 255),
    ] {
        check_exit(&format!("exit({code})"), "", status);
    }
}

#[test]
fn code_is_a_number() {
    for (code, ty) in [
        ("\"1\"", "String"),
        ("false", "Bool"),
        ("nil", "nil"),
        ("1.0", "Float"),
    ] {
        check_panic(
            &format!("exit {code}"),
            &format!("exit {code}"),
            &format!("TypeError: expected `Int` as the code in `exit`, found `{ty}`"),
        );
    }
}

// `exit` runs `finally`

#[test]
fn runs_finally_and_skips_rescue() {
    exits(
        "def f
  exit 3
rescue Error
  puts \"caught inside\"
finally
  puts \"inside\"
end
begin
  f
  puts \"next\"
rescue Error
  puts \"caught\"
finally
  puts \"outside\"
end
puts \"end\"",
        "inside\noutside\n",
        3,
    );
    exits("exit(3) rescue puts(\"caught\")", "", 3);
}

#[test]
fn call_inside_finally() {
    let find = "def stop(id : Int) : String raises NotFound
  exit 3 if id == 1
  find(id)
end\n";
    exits(&format!("{find}puts stop(1)"), "", 3);
    exits(
        &format!("{find}begin\n  stop(1)\nfinally\n  puts \"end\"\nend"),
        "end\n",
        3,
    );
    let find = "def find!(id : Int) : Int raises NotFound\n  exit 3 if id == 1\n  id\nend\n";
    exits(&format!("{find}find!(1) rescue nil\nputs 1"), "", 3);
}

/// The iterations of the interrupted code end before `finally`.
#[test]
fn collections_are_free_in_finally() {
    exits(
        "items = [1, 2]
begin
  items.each { |n| exit 3 }
finally
  items << 3
  puts items
end",
        "[1, 2, 3]\n",
        3,
    );
}

// Where the program can exit from

#[test]
fn from_a_block() {
    exits(
        "[1, 2, 3].each do |n|\n  puts n\n  exit 3 if n == 2\nend",
        "1\n2\n",
        3,
    );
    exits("loop { exit 3 }", "", 3);
    exits("puts [1].map { |n| exit 3 }", "", 3);
}

#[test]
fn from_a_block_of_another_function_and_a_lambda() {
    exits(
        "def with(&block : () -> nil)
  block.call
finally
  puts \"closed\"
end
with { exit 3 }
puts \"next\"",
        "closed\n",
        3,
    );
    exits(
        "def with(f : () -> nil)
  f.call
finally
  puts \"closed\"
end
with(->() { exit 3 })
puts \"next\"",
        "closed\n",
        3,
    );
}

const USER: &str = "class User
  id : Int
  def to_s : String
    exit 3
  end
  def ==(other : User) : Bool
    exit 4
  end
  def <=>(other : User) : Int
    exit 5
  end
  def hash : Int
    exit 6
  end
  def name : String
    exit 7
  end
  def stop
    exit 8
  end
  def self.stop
    exit 9
  end
end
a = User.new(id: 1)
b = User.new(id: 2)
";

#[test]
fn from_methods() {
    for (code, expected, status) in [
        ("puts \"a\", a", "a\n", 3),
        ("puts [a]", "", 3),
        ("puts \"#{a}\"", "", 3),
        ("puts a == b", "", 4),
        ("puts [a] == [b]", "", 4),
        ("puts [a].include?(b)", "", 4),
        ("puts a <=> b", "", 5),
        ("puts a < b", "", 5),
        ("puts a.hash", "", 6),
        ("puts Set[a]", "", 6),
        ("puts({a => 1})", "", 6),
        ("a.stop", "", 8),
        ("User.stop", "", 9),
    ] {
        let source = format!("{USER}begin\n  {code}\nfinally\n  puts \"end\"\nend");
        exits(&source, &format!("{expected}end\n"), status);
    }
}

#[test]
fn from_getters_setters_and_new() {
    let user = "class User
  age : Int
  name : String = \"Anya\"
  def age=(value : Int)
    exit 3 if value < 0
    age = value
  end
  def name : String
    exit 4
  end
end\n";
    exits(&format!("{user}User.new(age: -1)"), "", 3);
    exits(
        &format!("{user}user = User.new(age: 1)\nuser.age = -1"),
        "",
        3,
    );
    exits(&format!("{user}puts User.new(age: 1).name"), "", 4);
}

#[test]
fn from_values() {
    exits("A = exit(3)", "", 3);
    exits("module Shop\n  A = exit(3)\nend\nputs 1", "", 3);
    exits("class A\n  x : Int = exit(3)\nend\nputs 1\nA.new", "1\n", 3);
    exits("def f(x : Int = exit(3))\nend\nputs 1\nf", "1\n", 3);
    exits(
        "class A\n  def f(x : Int = exit(3))\n  end\nend\nputs 1\nA.new.f",
        "1\n",
        3,
    );
}

#[test]
fn from_lazy() {
    exits(
        "class A\n  lazy total : Int = exit(3)\nend\nputs 1\nputs A.new.total",
        "1\n",
        3,
    );
}

/// An interrupted computation is not remembered: `finally` computes the field again.
#[test]
fn lazy_stays_empty() {
    exits(
        "class Order
  tries : Array(Int) = []
  lazy total : Int = count
  def count : Int
    tries << 1
    exit 3 if tries.size == 1
    5
  end
end
order = Order.new
begin
  order.total
finally
  puts order
  puts order.total, order.total
  puts order
end",
        "Order(tries: [1])\n5\n5\nOrder(tries: [1, 1], total: 5)\n",
        3,
    );
}

// Who wins when leaving `finally`: the `exit` row of the table in `design.md`

#[test]
fn return_and_raise_do_not_cancel_exit() {
    for leave in [
        "return 5",
        "[1].each { |n| return n }",
        "raise Invalid.new(field: \"a\")",
        "find(7)",
    ] {
        exits(
            &format!(
                "def f : Int
  exit 3
  1
finally
  puts \"f\"
  {leave}
end
begin
  puts f
rescue Error
  puts \"caught\"
finally
  puts \"outside\"
end
puts \"next\""
            ),
            "f\noutside\n",
            3,
        );
    }
}

#[test]
fn break_and_next_do_not_cancel_exit() {
    for leave in ["break", "next"] {
        for start in ["for n in [1, 2]", "[1, 2].each do |n|"] {
            exits(
                &format!(
                    "{start}
  begin
    exit 3
  finally
    puts n
    {leave}
  end
end
puts 5"
                ),
                "1\n",
                3,
            );
        }
    }
    exits(
        "while true\n  begin\n    exit 3\n  finally\n    break\n  end\nend\nputs 5",
        "",
        3,
    );
}

/// Jumps inside `finally` itself and an error caught there do not affect `exit`.
#[test]
fn finally_may_do_anything_inside() {
    exits(
        "begin
  exit 3
finally
  for n in [1, 2, 3]
    next if n == 1
    puts n
    break
  end
  find(7) rescue puts(\"caught\")
end",
        "2\ncaught\n",
        3,
    );
}

#[test]
fn panic_replaces_exit() {
    panics(
        "begin
  begin
    exit 0
  finally
    1 / 0
  end
rescue Error
  puts \"caught\"
finally
  puts \"outside\"
end",
        "outside\n",
        "1 / 0",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn second_exit_replaces_the_first() {
    exits("begin\n  exit 1\nfinally\n  exit 2\nend", "", 2);
    // The replacement goes on as an ordinary `exit`.
    exits(
        "def f
  begin
    exit 1
  finally
    exit 2
  end
finally
  puts \"f\"
  return
end
f
puts 5",
        "f\n",
        2,
    );
}

// The `exit` column of the same table

#[test]
fn exit_replaces_a_result() {
    exits("def f : Int\n  5\nfinally\n  exit 4\nend\nputs f", "", 4);
    exits(
        "def f : Int\n  return 5\nfinally\n  exit 4\nend\nputs f",
        "",
        4,
    );
    for leave in ["break", "next"] {
        exits(
            &format!(
                "for n in [1, 2]\n  begin\n    {leave}\n  finally\n    exit 4\n  end\nend\nputs 5"
            ),
            "",
            4,
        );
    }
}

#[test]
fn exit_replaces_an_error() {
    exits(
        "begin
  begin
    find(7)
  finally
    exit 4
  end
rescue Error
  puts \"caught\"
finally
  puts \"outside\"
end",
        "outside\n",
        4,
    );
}

#[test]
fn exit_does_not_cancel_panic() {
    panics(
        "begin
  begin
    1 / 0
  finally
    exit 0
  end
rescue Error
  puts \"caught\"
finally
  puts \"outside\"
end",
        "outside\n",
        "1 / 0",
        "ZeroDivisionError: division by zero",
    );
}

#[test]
fn from_rescue() {
    exits(
        "begin\n  find(7)\nrescue e : NotFound\n  exit e.id\nfinally\n  puts \"end\"\nend",
        "end\n",
        7,
    );
}

/// Output that could not be written is more important than the code: `exit 0` does not hide it.
#[test]
fn lost_output_is_not_a_success() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::other("disk is full"))
        }
    }
    let (input, errors) = (&mut std::io::empty(), &mut std::io::sink());
    let stop = launch_in("puts 1\nexit 0", &[], input, &mut Full, errors);
    assert!(matches!(stop, Some(Stop::Output(_))), "{stop:?}");
}
