//! Scenarios of the `input` spec: `ARGS` and `gets`. The command line and input failures are
//! checked by `cli.rs`.

mod common;

use std::io::{self, Write};

use common::{check, check_exit, check_panic, execute_with, launch_in, launch_with};
use dzyga_interp::Stop;

#[track_caller]
fn with_args(source: &str, args: &[&str], expected: &str) {
    let result = execute_with(source, args, b"");
    assert_eq!(result, (expected.to_string(), None));
}

#[track_caller]
fn with_input(source: &str, input: &str, expected: &str) {
    let result = execute_with(source, &[], input.as_bytes());
    assert_eq!(result, (expected.to_string(), None));
}

// Arguments in `ARGS`

#[test]
fn arguments() {
    with_args("puts ARGS", &["x", "y z", ""], "[\"x\", \"y z\", \"\"]\n");
    with_args("puts ARGS", &[], "[]\n");
}

#[test]
fn number_from_an_argument() {
    let source = "puts ARGS.first?.to_i ?? 10";
    with_args(source, &["5"], "5\n");
    with_args(source, &[], "10\n");
}

#[test]
fn missing_argument() {
    check_panic(
        "puts ARGS[0]",
        "ARGS[0]",
        "there is no element with index 0, the array size is 0",
    );
}

#[test]
fn seen_everywhere() {
    with_args(
        "def count : Int
  ARGS.size
end
module Shop
  LAST = ARGS.last
  def count : Int
    ARGS.size
  end
end
class User
  last : String? = ARGS.last
  def self.count : Int
    ARGS.size
  end
  def count : Int
    ARGS.size
  end
end
puts count, Shop.count, Shop::LAST, User.count, User.new.count, User.new.last",
        &["a", "b"],
        "2\n2\nb\n2\n2\nb\n",
    );
}

/// The rules are the same as for any constant with an array.
#[test]
fn contents_are_an_ordinary_array() {
    with_args(
        "for arg in ARGS\n  puts arg\nend\nputs ARGS.map { |arg| \"<#{arg}>\" }",
        &["a", "b"],
        "a\nb\n[\"<a>\", \"<b>\"]\n",
    );
    for name in ["ARGS", "ITEMS"] {
        with_args(
            &format!("ITEMS = [\"a\"]\n{name} << \"b\"\nputs {name}"),
            &["a"],
            "[\"a\", \"b\"]\n",
        );
    }
}

#[test]
fn exit_without_an_argument() {
    let source = "name = ARGS.first ?? exit(2)\nputs name";
    check_exit(source, "", 2);
    with_args(source, &["Anya"], "Anya\n");
    with_args(source, &["τέλος"], "τέλος\n");
}

// Reading a line and the end of input

#[test]
fn lines() {
    with_input(
        "for _ in 1..4\n  puts [gets]\nend",
        "Anya\n\n  42 \r\nend",
        "[\"Anya\"]\n[\"\"]\n[\"  42 \"]\n[\"end\"]\n",
    );
}

/// Only `\n` and `\r\n` end a line.
#[test]
fn only_the_line_break_is_removed() {
    with_input("puts [gets()]", "a\r\r\n", "[\"a\r\"]\n");
    with_input("puts [gets]", "a\r", "[\"a\r\"]\n");
    with_input("puts [gets, gets]", "\r\n", "[\"\", nil]\n");
    with_input("puts [gets, gets]", "éé\nτέλος", "[\"éé\", \"τέλος\"]\n");
}

#[test]
fn number_from_the_input() {
    with_input("puts gets?.to_i", "42\n", "42\n");
    with_input("puts gets?.to_i ?? 5", "", "5\n");
}

#[test]
fn arguments_are_not_files() {
    let result = execute_with("puts gets", &["data.txt"], "Anya".as_bytes());
    assert_eq!(result, ("Anya\n".to_string(), None));
}

#[test]
fn empty_input() {
    check("puts [gets]\nputs [gets]", "[nil]\n[nil]\n");
}

#[test]
fn loop_until_the_end() {
    with_input(
        "count = 0
loop do
  line = gets
  break if line == nil
  count += 1
end
puts count",
        "a\n\nb\n",
        "3\n",
    );
}

#[test]
fn with_a_bang() {
    let source = "puts gets!\nputs gets!";
    let (out, panic) = execute_with(source, &[], "Anya\n".as_bytes());
    assert_eq!(out, "Anya\n");
    let message = "panic: `gets!` got `nil` instead of a value";
    assert_eq!(panic, Some(("gets!", message.into())));
}

#[test]
fn from_functions_blocks_and_values() {
    with_input(
        "def ask : String?
  gets
end
f = ->() { gets }
class A
  lazy line : String? = gets
end
a = A.new
puts ask, f.call, a.line, a.line, [1].map { |n| gets }",
        "1\n2\n3\n4\n",
        "1\n2\n3\n3\n[\"4\"]\n",
    );
}

/// A terminal can give more lines after the end of input, but `gets` stays at `nil`.
#[test]
fn end_of_input_is_final() {
    struct Terminal(Vec<&'static [u8]>);
    impl io::Read for Terminal {
        fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
            let part = self.0.remove(0);
            to[..part.len()].copy_from_slice(part);
            Ok(part.len())
        }
    }
    for (parts, expected) in [
        (vec![&b"a\n"[..], b"", b"b\n"], "[\"a\", nil, nil]\n"),
        (vec![&b"a"[..], b"", b"b\n"], "[\"a\", nil, nil]\n"),
        (vec![&b"a"[..], b"b\nc", b"\n"], "[\"ab\", \"c\"]\n"),
    ] {
        let source = match parts.len() {
            3 if parts[1].is_empty() => "puts [gets, gets, gets]",
            _ => "puts [gets, gets]",
        };
        let mut out = Vec::new();
        let stop = launch_in(source, &[], &mut Terminal(parts), &mut out, &mut io::sink());
        assert!(stop.is_none(), "{stop:?}");
        assert_eq!(String::from_utf8(out).unwrap(), expected);
    }
}

// The input cannot be read

#[test]
fn not_utf8() {
    let (out, panic) = execute_with("puts gets\nx = gets", &[], b"a\nb\xFF\nc\n");
    assert_eq!(out, "a\n");
    let message = "panic: the input line is not UTF-8 text";
    assert_eq!(panic, Some(("gets", message.into())));
}

#[test]
fn failed_read() {
    struct Broken;
    impl io::Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::other("the wire is cut"))
        }
    }
    let mut out = Vec::new();
    let stop = launch_in("puts 1\ngets", &[], &mut Broken, &mut out, &mut io::sink());
    let Some(Stop::Panic(error)) = stop else {
        panic!("a failure of input is a `panic`");
    };
    assert_eq!(
        error.message,
        "panic: could not read the input: the wire is cut"
    );
    assert_eq!(out, b"1\n");
}

// Output before reading

/// Counts how many times the output was flushed.
#[derive(Default)]
struct Flushes(usize);

impl Write for Flushes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0 += 1;
        Ok(())
    }
}

/// We flush only when the program may wait, not on every line.
#[test]
fn ready_input_does_not_flush_every_line() {
    let input = "123\n".repeat(1000);
    let source = "line = gets\nwhile line\n  puts line\n  line = gets\nend";
    let mut out = Flushes::default();
    let stop = launch_in(
        source,
        &[],
        &mut input.as_bytes(),
        &mut out,
        &mut io::sink(),
    );
    assert!(stop.is_none(), "{stop:?}");
    // Before the first read, before the end of input and at the very end.
    assert_eq!(out.0, 3);
}

#[test]
fn no_flush_without_gets() {
    let mut out = Flushes::default();
    let stop = launch_in(
        "for n in 1..1000\n  puts n\nend",
        &[],
        &mut io::empty(),
        &mut out,
        &mut io::sink(),
    );
    assert!(stop.is_none(), "{stop:?}");
    assert_eq!(out.0, 1);
}

/// The question did not get through, so there is no answer to wait for.
#[test]
fn closed_output_before_reading() {
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let stop = launch_in(
        "puts 1\ngets",
        &[],
        &mut io::empty(),
        &mut Closed,
        &mut io::sink(),
    );
    assert!(matches!(stop, Some(Stop::Output(_))), "{stop:?}");
}

#[test]
fn exit_between_lines() {
    let source = "puts gets\nexit 3\nputs gets";
    let (out, stop) = launch_with(source, &[], b"a\nb\n");
    assert_eq!(out, "a\n");
    assert!(matches!(stop, Some(Stop::Exit { code: 3, .. })), "{stop:?}");
}
