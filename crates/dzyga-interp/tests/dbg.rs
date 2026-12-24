//! Scenarios of the `dbg` spec. `cli.rs` checks the order with the ordinary output in one file.

mod common;

use std::io::{self, Write};

use common::{check, launch_in};
use dzyga_interp::Stop;

/// The output of the program, the error stream and why it stopped.
fn debug(source: &str) -> (String, String, Option<Stop>) {
    let (mut out, mut errors) = (Vec::new(), Vec::new());
    let stop = launch_in(source, &[], &mut io::empty(), &mut out, &mut errors);
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (text(out), text(errors), stop)
}

/// The program reached the end with this output and these `dbg` records.
#[track_caller]
fn shows(source: &str, out: &str, errors: &str) {
    let (actual_out, actual_errors, stop) = debug(source);
    assert!(stop.is_none(), "{stop:?}");
    assert_eq!((actual_out.as_str(), actual_errors.as_str()), (out, errors));
}

// What `dbg` prints

#[test]
fn place_code_and_value() {
    shows(
        "x = 5\ny = dbg(x * 2)\nputs y",
        "10\n",
        "a.dzg:2:5: x * 2 = 10\n",
    );
    shows("x = 5\ndbg x + 1", "", "a.dzg:2:1: x + 1 = 6\n");
    // The parentheses around a part stay, the column is counted in characters.
    shows(
        "x = 5\nputs \"éé\", dbg((x + 1) * 2)",
        "éé\n12\n",
        "a.dzg:2:12: (x + 1) * 2 = 12\n",
    );
}

#[test]
fn value_as_inside_an_array() {
    shows(
        "dbg(\"1\")\ndbg(:ok)\ndbg(nil)\ndbg([1, \"a\"])\ndbg(1.0)\ndbg({\"a\" => 1})\ndbg((1, \"b\"))",
        "",
        "a.dzg:1:1: \"1\" = \"1\"
a.dzg:2:1: :ok = :ok
a.dzg:3:1: nil = nil
a.dzg:4:1: [1, \"a\"] = [1, \"a\"]
a.dzg:5:1: 1.0 = 1.0
a.dzg:6:1: {\"a\" => 1} = {\"a\" => 1}
a.dzg:7:1: (1, \"b\") = (1, \"b\")\n",
    );
}

#[test]
fn objects() {
    shows(
        "class Counter
  def to_s : String
    \"Clicks: 5\"
  end
end
class User
  name : String
end
c = Counter.new
user = User.new(name: \"Anya\")
dbg(c)
dbg(user)
dbg([c])",
        "",
        "a.dzg:11:1: c = Clicks: 5
a.dzg:12:1: user = User(name: \"Anya\")
a.dzg:13:1: [c] = [Clicks: 5]\n",
    );
}

#[test]
fn only_the_first_line_of_code() {
    for source in [
        "items = [1, 2]\ny = dbg(items.map do |n|\n  n * 2\nend)\nputs y",
        "items = [1, 2]\r\ny = dbg(items.map do |n|\r\n  n * 2\r\nend)\r\nputs y",
    ] {
        shows(
            source,
            "[2, 4]\n",
            "a.dzg:2:5: items.map do |n| ... = [2, 4]\n",
        );
    }
    // The expression itself is on one line, although the parentheses are on different ones.
    shows("dbg(\n  1 + 1\n)", "", "a.dzg:1:1: 1 + 1 = 2\n");
}

#[test]
fn inside_a_string() {
    shows(
        "total = 5\nputs \"total #{dbg(total)}\"",
        "total 5\n",
        "a.dzg:2:15: total = 5\n",
    );
}

#[test]
fn argument_is_computed_once() {
    shows(
        "def f : Int\n  puts \"f\"\n  5\nend\nputs dbg(f)",
        "f\n5\n",
        "a.dzg:5:6: f = 5\n",
    );
}

// Where `dbg` prints

/// The ordinary output is flushed before every record.
#[test]
fn output_goes_first() {
    use std::cell::RefCell;

    /// The output that reaches its place only after `flush`.
    struct Buffered<'a>(Vec<u8>, &'a RefCell<Vec<u8>>);
    impl Write for Buffered<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.1.borrow_mut().append(&mut self.0);
            Ok(())
        }
    }
    let both = RefCell::new(Vec::new());
    let mut out = Buffered(Vec::new(), &both);
    let mut errors = Buffered(Vec::new(), &both);
    let source = "puts \"a\"\ndbg(1)\nputs \"b\"";
    let stop = launch_in(source, &[], &mut io::empty(), &mut out, &mut errors);
    assert!(stop.is_none(), "{stop:?}");
    let both = String::from_utf8(both.into_inner()).unwrap();
    assert_eq!(both, "a\na.dzg:2:1: 1 = 1\nb\n");
}

/// Without an error stream the program works as usual.
#[test]
fn closed_errors_change_nothing() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let mut out = Vec::new();
    let source = "puts dbg(1) + 1";
    let stop = launch_in(source, &[], &mut io::empty(), &mut out, &mut Closed);
    assert!(stop.is_none(), "{stop:?}");
    assert_eq!(out, b"2\n");
}

// `dbg` returns the value

#[test]
fn inside_an_expression() {
    shows(
        "puts dbg(2) + dbg(3) * 2",
        "8\n",
        "a.dzg:1:6: 2 = 2\na.dzg:1:15: 3 = 3\n",
    );
    shows(
        "puts dbg(dbg(1) + 1)",
        "2\n",
        "a.dzg:1:10: 1 = 1\na.dzg:1:6: dbg(1) + 1 = 2\n",
    );
    shows(
        "x : Int? = nil\nputs dbg(x) ?? 5\nputs dbg(\"a\")?.size",
        "5\n1\n",
        "a.dzg:2:6: x = nil\na.dzg:3:6: \"a\" = \"a\"\n",
    );
}

#[test]
fn same_object() {
    shows(
        "items = [1]\ndbg(items) << 4\nputs items",
        "[1, 4]\n",
        "a.dzg:2:1: items = [1]\n",
    );
}

#[test]
fn structure_is_a_copy() {
    let point = "struct Point\n  x : Int\nend\np = Point.new(x: 1)\n";
    let source = format!("{point}dbg(p).x = 5");
    let (_, errors, stop) = debug(&source);
    assert_eq!(errors, "a.dzg:5:1: p = Point(x: 1)\n");
    let Some(Stop::Panic(error)) = stop else {
        panic!("a copy cannot be changed: {stop:?}");
    };
    assert!(error.message.contains("a copy"), "{}", error.message);
    shows(
        &format!("{point}q = dbg(p)\nq.x = 5\nputs p, q"),
        "Point(x: 1)\nPoint(x: 5)\n",
        "a.dzg:5:5: p = Point(x: 1)\n",
    );
}

#[test]
fn written_type() {
    shows(
        "enum Status
  ok
end
class Calc
  writable speed : Float = 1.0
  def half(x : Float) : Float
    x / 2
  end
  def +(x : Float) : Float
    x / 2
  end
  def [](x : Float) : Float
    x / 2
  end
end
speed : Float = dbg(2)
s : Status = dbg(:ok)
calc = Calc.new
puts speed, s == Status.ok, calc.half(dbg(3)), calc.half(x: dbg(3)), calc.half(-dbg(3))
puts calc + dbg(3), calc[dbg(3)]
calc.speed = dbg(5)
puts calc.speed
f = ->(x : Float) { x / 2 }
puts f.call(dbg(3))",
        "2.0\ntrue\n1.5\n1.5\n-1.5\n1.5\n1.5\n5.0\n1.5\n",
        "a.dzg:16:17: 2 = 2.0
a.dzg:17:14: :ok = ok
a.dzg:19:39: 3 = 3.0
a.dzg:19:61: 3 = 3.0
a.dzg:19:81: 3 = 3.0
a.dzg:20:13: 3 = 3
a.dzg:20:26: 3 = 3
a.dzg:21:14: 5 = 5.0
a.dzg:24:13: 3 = 3.0\n",
    );
}

#[test]
fn own_dbg_method() {
    check(
        "class A\n  def dbg(x : Int) : Int\n    x + 1\n  end\n  def f : Int\n    dbg(1)\n  end\nend\nputs A.new.f",
        "2\n",
    );
}

// Leaving during `dbg`

#[test]
fn nothing_after_a_failure() {
    let class = "class A
  def to_s : String
    exit 3
  end
end
error B
end
def f : Int raises B
  raise B.new
end\n";
    for code in ["dbg(1 / 0)", "dbg(exit(3))", "dbg(A.new)", "dbg(try f)"] {
        let (_, errors, stop) = debug(&format!("{class}{code}"));
        assert_eq!(errors, "", "{code}");
        assert!(stop.is_some(), "{code}");
    }
    // An array that contains itself, as in `puts`.
    let (_, errors, stop) = debug("a = [[1]]\na << a\ndbg(a)");
    assert_eq!(errors, "");
    assert!(matches!(stop, Some(Stop::Panic(_))), "{stop:?}");
}
