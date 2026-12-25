//! Scenarios of the `log` spec. Where the records go is checked in `cli.rs` and `console.rs`.

mod common;

use std::io;

use common::{check, dynamic, launch_program};
use dzyga_interp::Stop;
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// The output of the program and its log.
#[track_caller]
fn logs(source: &str, out: &str, log: &str) {
    let lowered = lower(&parse(source).unwrap());
    let program = lowered.checked().unwrap();
    let (mut output, mut errors) = (Vec::new(), Vec::new());
    let input = &mut io::empty();
    let stop = launch_program(&program, source, &[], input, &mut output, &mut errors);
    assert!(stop.is_none(), "{stop:?}");
    assert_eq!(String::from_utf8(errors).unwrap(), log);
    assert_eq!(String::from_utf8(output).unwrap(), out);
}

/// The only error before the run and the code it points at.
#[track_caller]
fn wrong(source: &str, code: &str, words: &[&str]) {
    let errors = lower(&parse(source).unwrap()).checked().err();
    let errors = errors.unwrap_or_else(|| panic!("no error:\n{source}"));
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    assert_eq!(&source[error.span.start..error.span.end], code, "{error:?}");
    for word in words {
        assert!(error.message.contains(word), "no {word:?}: {error:?}");
    }
}

// Records

#[test]
fn text_and_values() {
    logs(
        "Log.info(\"paid\", sum: 100, by: \"Anya\", status: :ok)",
        "",
        "[info] paid sum=100 by=\"Anya\" status=:ok\n",
    );
    logs(
        "n = 5\nLog.info \"n is #{n}\", n:, text: nil if n > 1",
        "",
        "[info] n is 5 n=5 text=nil\n",
    );
}

#[test]
fn levels() {
    logs(
        "Log.debug(\"a\")\nLog.warn(\"b\")\nLog.error(\"c\")",
        "",
        "[debug] a\n[warn] b\n[error] c\n",
    );
}

#[test]
fn line_break() {
    logs(
        "Log.info(\"a\\nb\", c: \"d\\ne\")",
        "",
        "[info] a\\nb c=\"d\\ne\"\n",
    );
    // `to_s` can give several lines too.
    let source =
        "class A\n  def to_s : String\n    \"1\\n2\"\n  end\nend\nLog.info(\"a\", x: A.new)";
    logs(source, "", "[info] a x=1\\n2\n");
}

#[test]
fn object() {
    logs(
        "class User\n  name : String\nend\nuser = User.new(name: \"Anya\")\nLog.info(\"login\", user: user)",
        "",
        "[info] login user=User(name: \"Anya\")\n",
    );
}

#[test]
fn result_is_nil() {
    logs(
        "x = Log.info(\"a\")\nputs x == nil\ndef f : nil\n  Log.info(\"b\")\nend\nputs f == nil",
        "true\ntrue\n",
        "[info] a\n[info] b\n",
    );
}

/// The arguments are counted from left to right and before the record.
#[test]
fn order_of_arguments() {
    logs(
        "def f(n : Int) : String\n  Log.debug(\"f\", n:)\n  \"f#{n}\"\nend\nLog.info(f(1), a: f(2), b: f(3))",
        "",
        "[debug] f n=1\n[debug] f n=2\n[debug] f n=3\n[info] f1 a=\"f2\" b=\"f3\"\n",
    );
}

// Wrong calls

#[test]
fn wrong_arguments() {
    for (call, words) in [
        ("Log.info()", &["needs a text"][..]),
        ("Log.info", &["needs a text"]),
        ("Log.info(sum: 1)", &["needs a text"]),
        ("Log.info(\"a\", \"b\")", &["one text", "names"]),
        ("Log.info!(\"a\")", &["`!`", "`Log.info`"]),
        ("Log.print(\"a\")", &["no method `print`", "`warn`"]),
        ("Log.print", &["no method `print`"]),
    ] {
        wrong(call, call, words);
    }
    wrong(
        "items = [\"a\"]\nLog.info(*items)",
        "*items",
        &["`Log.info`"],
    );
    wrong("Log.info(\"a\") { 1 }", "{ 1 }", &["`Log.info`", "block"]);
}

#[test]
fn text_is_not_a_string() {
    for text in ["5", ":a", "nil", "[\"a\"]"] {
        let source = format!("Log.info({text})");
        wrong(&source, text, &["`Log.info`", "`String`"]);
    }
    wrong(
        "x : String? = nil\nLog.warn(x)",
        "x",
        &["`Log.warn`", "nil"],
    );
}

#[test]
fn text_is_not_a_string_in_a_dynamic_file() {
    let source = "Log.info(5)";
    let (mut out, mut log) = (Vec::new(), Vec::new());
    let program = dynamic(source);
    let stop = launch_program(&program, source, &[], &mut io::empty(), &mut out, &mut log);
    let Some(Stop::Panic(error)) = stop else {
        panic!("{stop:?}");
    };
    assert!(error.message.contains("`Log.info`"), "{error:?}");
    assert!(error.message.contains("`String`"), "{error:?}");
    assert!(log.is_empty());
}

#[test]
fn name_is_not_a_value() {
    for source in ["x = Log", "puts [Log]", "Log", "Log == nil"] {
        wrong(source, "Log", &["not a value", "`Log.info`"]);
    }
}

#[test]
fn log_in_a_condition_of_a_branch() {
    wrong(
        "x = case 5\n  in n if Log.info(\"a\") == nil then 1\n  in _ then 2\nend",
        "Log.info(\"a\")",
        &["writes to the log"],
    );
}

// An own name

#[test]
fn own_module() {
    let source =
        "module Log\n  def info(text : String)\n    puts \"mine\"\n  end\nend\nLog.info(\"a\")";
    check(source, "mine\n");
    assert_eq!(lower(&parse(source).unwrap()).warnings, []);
}

#[test]
fn own_class_and_constant() {
    let class = "class Log\n  def self.info : Int\n    1\n  end\nend\nputs Log.info, Log.new";
    check(class, "1\nLog()\n");
    check("Log = 5\nputs Log + 1", "6\n");
    wrong("Log = 5\nLog.info(\"a\")", "Log.info(\"a\")", &["`info`"]);
}

#[test]
fn name_inside_a_module() {
    logs(
        "module Shop\n  class Log\n    a : Int = 1\n  end\n  def show\n    puts Log.new\n  end\nend\n\
         Shop.show\nLog.info(\"a\")",
        "Shop::Log(a: 1)\n",
        "[info] a\n",
    );
}
