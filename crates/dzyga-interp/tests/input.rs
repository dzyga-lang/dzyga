//! Scenarios of the `input` spec: `ARGS` and `gets`. The command line and input failures are
//! checked by `cli.rs`.

mod common;

use std::io::{self, Write};

use common::{check, check_exit, check_panic, execute_with, launch_in, launch_with};
use dzyga_interp::Stop;
use dzyga_ir::lower;
use dzyga_syntax::{Error, parse};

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

/// The only error before the run: its code and all these words.
#[track_caller]
fn wrong(source: &str, place: &str, words: &[&str]) {
    let lowered = lower(&parse(source).unwrap());
    let [Error { span, message }] = &lowered.type_errors[..] else {
        panic!("{source}: {:?}", lowered.type_errors);
    };
    assert_eq!(&source[span.start..span.end], place, "{source}");
    for word in words {
        assert!(message.contains(word), "{source}: {message}");
    }
}

/// The same for bytes, and the program has no errors before the run.
#[track_caller]
fn with_bytes(source: &str, input: &[u8], expected: &str) {
    let lowered = lower(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    let result = execute_with(source, &[], input);
    assert_eq!(result, (expected.to_string(), None), "{source}");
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
        "IndexError: there is no element with index 0, the array size is 0",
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
    with_input("puts [gets()]", "a\r\r\n", "[\"a\\r\"]\n");
    with_input("puts [gets]", "a\r", "[\"a\\r\"]\n");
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
fn from_functions_blocks_and_values() {
    with_input(
        "def ask : String? raises InputError
  gets
end
f = ->() { gets }
class A
  lazy line : String? = gets rescue nil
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
    let (out, error) = execute_with("puts gets\nx = gets", &[], b"a\nb\xFF\nc\n");
    assert_eq!(out, "a\n");
    let message = "InputError: the input line is not UTF-8 text";
    assert_eq!(error, Some(("gets", message.into())));
}

#[test]
fn with_a_bang() {
    let errors = lower(&parse("name = gets!").unwrap()).checked().err();
    let errors = errors.unwrap();
    let [Error { span, message }] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!((span.start, span.end), (7, 12));
    assert!(message.contains("write `gets ?? panic"), "{message}");
    for code in ["gets rescue nil", "gets rescue panic(\"no input\")"] {
        let source = format!("def ask\n  line = {code}\n  puts line\nend\nask");
        with_input(&source, "a\n", "a\n");
    }
    let number = "(gets ?? \"0\").to_i!";
    let source = format!("begin\n  puts {number}\nrescue Error\n  puts 1\nend");
    assert_eq!(execute_with(&source, &[], b"\xFF\n"), ("1\n".into(), None));
    let (_, panic) = execute_with(number, &[], b"\xFF\n");
    let message = "InputError: the input line is not UTF-8 text";
    assert_eq!(panic, Some(("gets", message.into())));
}

#[test]
fn wrong_line_that_nobody_caught() {
    let (out, panic) = execute_with("puts gets\nputs gets", &[], b"a\n\xFF\n");
    assert_eq!(out, "a\n");
    let message = "InputError: the input line is not UTF-8 text";
    assert_eq!(panic, Some(("gets", message.into())));
    let source = "begin\n  puts gets\nrescue Error\n  puts 1\nend";
    assert_eq!(execute_with(source, &[], b"\xFF\n"), ("1\n".into(), None));
}

/// The wrong line has been read, so the next `gets` gives the line after it.
#[test]
fn caught() {
    with_bytes(
        "for _ in 1..3
  begin
    puts gets
  rescue e : InputError
    puts e.message
  end
end",
        b"a\nb\xFF\nc\n",
        "a\nthe input line is not UTF-8 text\nc\n",
    );
    with_bytes(
        "for _ in 1..2\n  puts [(gets rescue \"bad\")]\nend",
        b"\xFF",
        "[\"bad\"]\n[nil]\n",
    );
}

#[test]
fn caught_around_blocks_and_actors() {
    with_bytes(
        "begin\n  puts [1, 2].map { |n| gets }\nrescue InputError\n  puts \"bad\"\nend\n\
         puts gets",
        b"a\n\xFF\nb\n",
        "bad\nb\n",
    );
    with_bytes(
        "actor Reader
  count : Int = 0
  def read : String? raises InputError
    self.count += 1
    gets
  end
  def count : Int
    count
  end
end
reader = Reader.spawn
begin
  puts reader.read
rescue InputError
  puts \"bad\"
end
puts reader.read
puts reader.count",
        b"\xFF\na\n",
        "bad\na\n2\n",
    );
}

/// Every block of `parallel_map` reads its own line.
#[test]
fn parallel_map() {
    with_bytes(
        "puts [1, 2, 3].parallel_map(limit: 1) { |n| gets rescue \"bad\" }",
        b"a\n\xFF\nb\n",
        "[\"a\", \"bad\", \"b\"]\n",
    );
    with_bytes(
        "puts ([1, 2].parallel_map(limit: 1) { |n| gets }) rescue \"bad\"",
        b"a\n\xFF\n",
        "",
    );
}

/// Nobody can catch an error of a timer, so its actor falls, and the program goes on.
#[test]
fn in_a_timer() {
    let code =
        |line: &str| format!("actor A\n  after 0.seconds do\n    puts {line}\n  end\nend\nA.spawn");
    with_bytes(&code("(gets rescue \"bad\")"), b"\xFF\n", "bad\n");
    with_bytes(&code("gets"), b"\xFF\na\n", "a\n");
}

// Errors

#[test]
fn error_of_gets_is_not_named() {
    let words = ["`gets` can raise", "`raises InputError`", "`f`"];
    for body in [
        "line = gets",
        "puts gets ?? \"a\"",
        "puts gets?.to_i",
        "5\n  x = gets",
    ] {
        wrong(&format!("def f\n  {body}\nend"), "gets", &words);
    }
}

#[test]
fn gets_where_errors_are_allowed() {
    for source in [
        "line = gets",
        "puts gets?.to_i",
        "f = ->() { gets }",
        "line = gets rescue nil",
        "puts [gets, gets]",
        "puts \"#{gets}\"",
        "while gets\nend",
        "begin\n  puts gets\nrescue Error\nend",
        "e = assert_raises(InputError) { gets }",
    ] {
        let lowered = lower(&parse(source).unwrap());
        assert_eq!(lowered.type_errors, [], "{source}");
    }
}

#[test]
fn in_a_function() {
    wrong(
        "def ask : String?\n  gets\nend",
        "gets",
        &["`raises InputError`"],
    );
    with_bytes(
        "def ask : String? raises InputError\n  gets\nend\nputs ask",
        b"a",
        "a\n",
    );
}

#[test]
fn in_a_field() {
    for field in ["lazy line", "line"] {
        let class =
            |value: &str| format!("class A\n  {field} : String? = {value}\nend\nputs A.new.line");
        wrong(&class("gets"), "gets", &["`InputError`"]);
        with_bytes(&class("gets rescue nil"), b"a", "a\n");
    }
}

#[test]
fn in_a_dynamic_file() {
    let run = |source: &str| {
        let mut out = Vec::new();
        let input = &mut &b"a\n\xFF\nb\n"[..];
        let program = common::dynamic(source);
        let stop = common::launch_program(&program, source, &[], input, &mut out, &mut io::sink());
        (String::from_utf8(out).unwrap(), stop)
    };
    let (out, stop) = run(
        "puts gets\nbegin\n  puts gets\nrescue InputError\n  puts \"bad\"\n\
                           end\nputs gets",
    );
    assert_eq!(out, "a\nbad\nb\n");
    assert!(stop.is_none(), "{stop:?}");
    let (out, stop) = run("puts gets\nputs gets");
    assert_eq!(out, "a\n");
    assert!(matches!(stop, Some(Stop::Raised(_))), "{stop:?}");
}

// `InputError`

#[test]
fn heir() {
    with_bytes(
        "error Empty < InputError
end
def ask : String? raises InputError
  line = gets
  raise Empty.new if line == \"\"
  line
end
for _ in 1..3
  begin
    puts ask
  rescue e : InputError
    puts e.message
  end
end",
        b"\n\xFF\na\n",
        "Empty\nthe input line is not UTF-8 text\na\n",
    );
}

#[test]
fn own_error() {
    wrong(
        "error InputError\nend\nbegin\n  puts gets\nrescue InputError\n  puts 1\nend",
        "rescue InputError",
        &["cannot come from here"],
    );
    // The language still raises its own error.
    with_bytes(
        "error InputError\nend\nbegin\n  puts gets\nrescue e : Error\n  puts e.message\nend",
        b"\xFF",
        "the input line is not UTF-8 text\n",
    );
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
    let Some(Stop::Raised(error)) = stop else {
        panic!("a failure of input is an `InputError`");
    };
    assert_eq!(
        error.message,
        "InputError: could not read the input: the wire is cut"
    );
    assert_eq!(out, b"1\n");
}

/// A failure is not the end of input: the next `gets` tries again.
#[test]
fn read_after_a_failure() {
    struct Once(bool);
    impl io::Read for Once {
        fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
            if !std::mem::replace(&mut self.0, true) {
                return Err(io::Error::other("the wire is cut"));
            }
            to[..2].copy_from_slice(b"a\n");
            Ok(2)
        }
    }
    let source = "puts (gets rescue \"bad\")\nputs gets";
    let mut out = Vec::new();
    let input = &mut Once(false);
    let stop = launch_in(source, &[], input, &mut out, &mut io::sink());
    assert!(stop.is_none(), "{stop:?}");
    assert_eq!(out, b"bad\na\n");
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
