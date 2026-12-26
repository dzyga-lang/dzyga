//! Scenarios of the `kernel` spec: full names of built-in functions. Commands are checked by
//! `crates/dzyga/tests/kernel.rs`.

mod common;

use common::{check, check_dynamic, check_exit, launch_with};
use dzyga_interp::Stop;
use dzyga_ir::{lower, lower_file_tests, lower_files};
use dzyga_syntax::{Error, Sources, parse, parse_one};

/// All errors before the run: the marked code and the text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    let errors = match lowered.program {
        Ok(_) => lowered.type_errors,
        Err(errors) => errors,
    };
    marked(source, errors)
}

fn marked(source: &str, errors: Vec<Error>) -> Vec<(&str, String)> {
    let errors = errors.into_iter();
    let errors = errors.map(|e| (&source[e.span.start..e.span.end], e.message));
    errors.collect()
}

/// The only error before the run: its code and all these words.
#[track_caller]
fn wrong(source: &str, place: &str, words: &[&str]) {
    let found = errors(source);
    let [(code, message)] = &found[..] else {
        panic!("{source}: {found:?}");
    };
    assert_eq!(*code, place, "{source}: {message}");
    for word in words {
        assert!(message.contains(word), "{source}: {message}");
    }
}

/// The same errors with `Kernel.` and without it.
#[track_caller]
fn same_errors(source: &str) {
    let plain = source.replace("Kernel.", "");
    let texts = |source: &str| -> Vec<String> {
        let found = errors(source).into_iter();
        found.map(|(_, message)| message).collect()
    };
    let expected = texts(&plain);
    assert!(!expected.is_empty(), "{plain}");
    assert_eq!(texts(source), expected, "{source}");
}

// Full names

#[test]
fn own_puts_in_a_module() {
    let log =
        "module Log\n  def puts(text : String)\n    Kernel.puts \"[log] #{text}\"\n  end\nend\n";
    check(&format!("{log}Log.puts(\"a\")\nputs \"b\""), "[log] a\nb\n");
    // Any function of the module, and a class inside it.
    let source = "module Log\n  def puts(text : String)\n    Kernel.puts \"#{text}!\"\n  end\n  \
                  def both\n    puts \"a\"\n    Kernel.puts \"b\"\n  end\n  class A\n    def show\n      \
                  puts \"c\"\n      Kernel.puts \"d\"\n    end\n  end\nend\nLog.both\nLog::A.new.show";
    check(source, "a!\nb\nc!\nd\n");
}

#[test]
fn own_method_and_field() {
    let source = "class Door\n  gets : String = \"field\"\n  def exit(code : Int) : Int\n    code\n  \
                  end\n  def close\n    puts gets, exit(5)\n    puts Kernel.gets rescue nil\n    \
                  Kernel.exit 3\n  end\nend\nDoor.new.close\nputs \"never\"";
    let (out, stop) = launch_with(source, &[], b"line\n");
    assert_eq!(out, "field\n5\nline\n");
    assert!(matches!(stop, Some(Stop::Exit { code: 3, .. })), "{stop:?}");
    // `def self.` and `dbg`.
    let source = "class A\n  def self.dbg(x : Int) : Int\n    Kernel.dbg(x) + 1\n  end\nend\n\
                  puts A.dbg(1)";
    check(source, "2\n");
}

#[test]
fn all_functions() {
    check(
        "Kernel.puts 1, 2\nKernel.puts\nKernel.puts(*[3, 4])",
        "1\n2\n\n3\n4\n",
    );
    check("x = Kernel.dbg(5) + 1\nputs x", "6\n");
    check("puts Kernel.loop { break 7 }", "7\n");
    check(
        "n = 0\nKernel.loop do\n  n += 1\n  break if n > 3\nend\nputs n",
        "4\n",
    );
    check("puts [Kernel.puts(\"a\")]", "a\n[nil]\n");
    check_exit("Kernel.exit", "", 0);
    check_exit("x : Int? = nil\ny = x ?? Kernel.exit(2)\nputs y", "", 2);
    check_dynamic("Kernel.puts \"a\"\nKernel.puts [Kernel.gets]", "a\n[nil]\n");
}

#[test]
fn dbg_does_not_hide_its_value() {
    // The program works with the value the same way as without `dbg`.
    for call in ["dbg", "Kernel.dbg"] {
        check(&format!("x : Float = {call}(2)\nputs x"), "2.0\n");
        let source = format!("enum Side\n  left\n  right\nend\nx : Side = {call}(:left)\nputs x");
        check(&source, "left\n");
    }
}

#[test]
fn input() {
    let words = ["`raises InputError`"];
    let code = "def f\n  line = Kernel.gets\nend";
    wrong(code, "Kernel.gets", &words);
    wrong("def f\n  Kernel.puts gets\nend", "gets", &words);
    for source in [
        "puts [Kernel.gets]",
        "puts [Kernel.gets]",
        "puts [(Kernel.gets rescue nil)]",
    ] {
        let (out, stop) = launch_with(source, &[], b"a\n");
        assert_eq!(out, "[\"a\"]\n", "{source}");
        assert!(stop.is_none(), "{source}: {stop:?}");
    }
}

#[test]
fn wrong_calls() {
    for source in [
        "Kernel.gets(1)",
        "Kernel.gets { 1 }",
        "Kernel.exit 1, 2",
        "Kernel.puts(x: 1)",
        "Kernel.puts(\"a\") { 1 }",
        "Kernel.loop",
        "Kernel.loop(1) { break }",
        "Kernel.dbg",
        "Kernel.dbg(1, 2)",
    ] {
        same_errors(source);
    }
    let words = &[
        "`Kernel` has no function `exit!`",
        "write `exit ?? raise ...",
    ];
    wrong("Kernel.exit!", "Kernel.exit!", words);
}

#[test]
fn from_the_top() {
    let source = "module Log\n  def puts(x : Int)\n    ::Kernel.puts x\n  end\nend\nLog.puts(1)\n\
                  puts ::Kernel.dbg(2)";
    check(source, "1\n2\n");
    wrong("x = ::Kernel", "::Kernel", &["`Kernel` is not a value"]);
    let source = "extend ::Kernel\n  def log(x : Int)\n    puts x\n  end\nend";
    wrong(source, "::Kernel", &["`Kernel` cannot be extended"]);
}

// Names that are not there

#[test]
fn typo() {
    wrong(
        "Kernel.put \"a\"",
        "Kernel.put \"a\"",
        &["`put`", "maybe you meant `Kernel.puts`"],
    );
}

#[test]
fn no_such_function() {
    let all = ["`puts`", "`gets`", "`exit`", "`loop`", "`dbg`", "`marks`"];
    wrong("Kernel.sleep 1", "Kernel.sleep 1", &all);
    // Errors in the arguments are shown too.
    assert_eq!(errors("Kernel.sleep(oops)").len(), 2);
}

#[test]
fn word_of_the_language() {
    for word in [
        "raise",
        "panic",
        "assert",
        "assert_raises",
        "debugger",
        "if",
    ] {
        let source = format!("Kernel.{word}(\"a\")");
        let name = format!("`{word}` is a word of the language");
        wrong(&source, &source, &[&name, "without `Kernel.`"]);
    }
    wrong(
        "Kernel.debugger",
        "Kernel.debugger",
        &["`debugger` is a word"],
    );
}

#[test]
fn dynamic_file() {
    for source in ["Kernel.put \"a\"", "Kernel.send(:puts, \"a\")"] {
        let tree = parse_one(source, 0).unwrap();
        let sources = Sources::one("a.dzg", "# dynamic\n");
        let found = lower_files(&[tree], 0, &sources).program.err();
        assert_eq!(found.map(|errors| errors.len()), Some(1), "{source}");
    }
}

// The name is taken

#[test]
fn own_kernel() {
    for declared in [
        "module Kernel\nend",
        "class Kernel\nend",
        "struct Kernel\n  x : Int\nend",
        "enum Kernel\n  a\nend",
        "mixin Kernel\nend",
        "actor Kernel\nend",
        "error Kernel\nend",
        "config Kernel\n  x : Int = 1\nend",
        "shared Kernel : Table(String, Int)",
        "Kernel = 5",
    ] {
        wrong(declared, "Kernel", &["`Kernel` is the built-in functions"]);
    }
    for inside in ["module Kernel\nend", "Kernel = 5", "class Kernel\nend"] {
        let source = format!("module Shop\n{inside}\nend");
        wrong(&source, "Kernel", &["`Kernel` is the built-in functions"]);
    }
}

#[test]
fn extend_kernel() {
    let source = "extend Kernel\n  def log(x : Int)\n    puts x\n  end\nend";
    wrong(source, "Kernel", &["`Kernel` cannot be extended"]);
}

#[test]
fn extension_and_type_parameter() {
    let source = "extend String as Kernel\n  def a : Int\n    1\n  end\nend";
    wrong(source, "Kernel", &["`Kernel`", "choose another"]);
    let source = "class Box(Kernel)\n  x : Kernel\nend";
    wrong(source, "Kernel", &["`Kernel`", "choose another name"]);
    let source = "def id(x : Kernel) : Kernel forall Kernel\n  x\nend";
    wrong(source, "Kernel", &["`Kernel`", "choose another name"]);
}

#[test]
fn not_a_value() {
    for (source, place) in [
        ("x = Kernel", "Kernel"),
        ("puts Kernel", "Kernel"),
        ("Kernel?.puts(1)", "Kernel"),
    ] {
        wrong(source, place, &["`Kernel` is not a value", "`Kernel.puts"]);
    }
    let message = &parse("x = Kernel::puts").unwrap_err()[0].message;
    assert!(message.contains("`Kernel.puts`"), "{message}");
    assert!(!errors("def f(x : Kernel)\nend").is_empty());
}

#[test]
fn stub() {
    let source = "test \"a\" do\n  stub Kernel.puts(text : String)\n    1\n  end\nend";
    let tree = parse_one(source, 0).unwrap();
    let lowered = lower_file_tests(&tree, &Sources::one("a.dzg", source));
    let found = marked(source, lowered.program.err().unwrap());
    let [("puts", message)] = &found[..] else {
        panic!("{found:?}");
    };
    assert!(message.contains("built into the language"), "{message}");
}

// What is forbidden stays forbidden

#[test]
fn contract_and_condition() {
    same_errors("def f(x : Int)\n  requires Kernel.puts(\"a\") == nil\n  puts x\nend\nf(1)");
    same_errors(
        "def f(x : Int) : Int\n  in n if Kernel.puts(\"a\") == nil\n    1\n  in n\n    2\nend\nputs f(1)",
    );
}

#[test]
fn return_from_parallel_map() {
    same_errors(
        "def f : Int\n  [1].parallel_map(limit: 1) { |x| Kernel.loop { return 1 } }\n  2\nend\nputs f",
    );
}

// A function that only calls itself

#[test]
fn forgotten_kernel() {
    let source = "module Log\n  def puts(text : String)\n    puts \"[log] #{text}\"\n  end\nend";
    wrong(
        source,
        "puts \"[log] #{text}\"",
        &["calls itself", "`Kernel.puts`"],
    );
}

#[test]
fn method_and_result() {
    let source = "class Door\n  def exit\n    exit\n  end\nend";
    wrong(source, "exit", &["calls itself", "`Kernel.exit`"]);
    let source = "class Door\n  def self.exit\n    exit\n  end\nend";
    wrong(source, "exit", &["calls itself", "`Kernel.exit`"]);
    let source = "class A\n  def gets : String\n    line = gets\n    line\n  end\nend";
    wrong(source, "gets", &["calls itself", "`Kernel.gets`"]);
    let source = "module A\n  def gets : String? raises InputError\n    gets\n  end\nend";
    wrong(source, "gets", &["calls itself", "`Kernel.gets`"]);
}

#[test]
fn ordinary_recursion() {
    let source = "module Count\n  def puts(n : Int)\n    return if n == 0\n    Kernel.puts n\n    \
                  puts(n - 1)\n  end\nend\nCount.puts(2)";
    check(source, "2\n1\n");
    // The argument ends the program.
    let source = "module Count\n  def puts(n : Int?)\n    puts(n ?? Kernel.exit(4))\n  end\nend\n\
                  Count.puts(nil)";
    check_exit(source, "", 4);
    // The getter reads the field, and the parameter is not a call.
    let source = "class Door\n  exit : Int = 1\n  def exit : Int\n    exit\n  end\nend\n\
                  puts Door.new.exit";
    check(source, "1\n");
    let source = "module A\n  def gets(gets : Int) : Int\n    gets\n  end\nend\nputs A.gets(5)";
    check(source, "5\n");
}
