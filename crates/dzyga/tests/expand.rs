//! `dzyga expand`.

mod common;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use common::*;

fn dzyga(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .env_remove("DZYGA_ENV")
        .args(args)
        .output()
        .unwrap()
}

/// Exit code, output and errors of the command in this folder.
fn dzyga_in(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.env_remove("DZYGA_ENV");
    let out = command.args(args).current_dir(folder).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

/// What the command prints for `a.dzg` with this text.
#[track_caller]
fn expand(name: &str, source: &str) -> String {
    let folder = save_project(&format!("expand_{name}"), &[("a.dzg", source.as_bytes())]);
    let (code, output, errors) = dzyga_in(&folder, &["expand", "a.dzg"]);
    assert_eq!((code, &*errors), (Some(0), ""), "{output}");
    output
}

const TWICE: &str = "macro twice(x)\n  quote\n    $x * 2\n  end\nend\n\n";

const SQUARE: &str = "macro square(x)\n  quote\n    y = $x\n    y * y\n  end\nend\n";

/// The code after the macro and what is shown instead of it.
#[track_caller]
fn shows(name: &str, macros: &str, cases: &[(&str, &str)]) {
    for (i, (code, expected)) in cases.iter().enumerate() {
        let output = expand(&format!("{name}_{i}"), &format!("{macros}{code}\n"));
        assert_eq!(output, format!("{expected}\n"), "{code}");
    }
}

#[test]
fn methods_from_a_list() {
    let source = "# Orders.\nmacro status_methods(names)\n  names.value.map do |name|\n    quote\n      \
                  def $(\"#{name}?\") : Bool\n        status == $name\n      end\n    end\n  end\nend\n\n\
                  class Order\n  status : Symbol = :draft # new\n  status_methods [:draft, :paid]\n\n  \
                  def a : Int\n    1\n  end\nend\n";
    let expected = "# Orders.\n\nclass Order\n  status : Symbol = :draft # new\n  \
                    def draft? : Bool\n    status == :draft\n  end\n  \
                    def paid? : Bool\n    status == :paid\n  end\n\n  \
                    def a : Int\n    1\n  end\nend\n";
    assert_eq!(expand("methods", source), expected);
}

#[test]
fn expression() {
    shows(
        "expression",
        TWICE,
        &[
            ("y = twice(1 + 2)", "y = (1 + 2) * 2"),
            ("y = twice(4) - 1", "y = (4 * 2) - 1"),
            ("puts twice(4) # c", "puts (4 * 2) # c"),
            ("puts [twice(1), twice(2)]", "puts [1 * 2, 2 * 2]"),
            ("puts \"a #{twice(1)}\"", "puts \"a #{1 * 2}\""),
            ("y = twice(twice(1))", "y = (1 * 2) * 2"),
        ],
    );
}

#[test]
fn several_commands_in_an_expression() {
    let square = [
        ("z = square(3) + 1", "z = begin\n  y = 3\n  y * y\nend + 1"),
        (
            "def f : Int\n  square(3) + 1\nend",
            "def f : Int\n  begin\n    y = 3\n    y * y\n  end + 1\nend",
        ),
        ("square(2)", "y = 2\ny * y"),
    ];
    shows("several", SQUARE, &square);
}

#[test]
fn block_and_nested_macros() {
    let both = "macro both(&body)\n  quote\n    if true\n      $body\n      twice(3)\n    end\n  end\nend\n";
    shows(
        "block",
        &format!("{both}{TWICE}"),
        &[(
            "both do\n  if a\n    puts \"b\"\n\n    # c\n    f\n  end\nend",
            "if true\n  if a\n    puts \"b\"\n\n    # c\n    f\n  end\n  3 * 2\nend",
        )],
    );
}

#[test]
fn nothing_instead_of_a_call() {
    let nothing = "macro nothing(x)\n  nil\nend\n";
    let cases = [
        ("a = 1\nnothing 5\nb = 2", "a = 1\nb = 2"),
        ("a = 1\nnothing 5 # why\nb = 2", "a = 1\n # why\nb = 2"),
    ];
    shows("nothing", nothing, &cases);
}

#[test]
fn no_macros() {
    let source = "#!/usr/bin/env dzyga\r\n# é\n\n\nputs   \"a\"  \n\tx = 1 # c";
    assert_eq!(expand("none", source), source);
}

#[test]
fn commands_do_not_run() {
    assert_eq!(
        expand("not_run", "puts \"a\"\nexit 5\n"),
        "puts \"a\"\nexit 5\n"
    );
}

#[test]
fn unknown_names_are_shown() {
    let source = "macro m()\n  quote\n    oops(1)\n  end\nend\nm()\nalso 2\n";
    assert_eq!(expand("unknown", source), "oops(1)\nalso 2\n");
}

#[test]
fn macro_from_the_project() {
    let folder = save_project(
        "expand_project",
        &[
            ("Spinfile", b""),
            ("lib/m.dzg", TWICE.as_bytes()),
            ("a.dzg", b"puts twice(1)\n"),
        ],
    );
    let (code, output, errors) = dzyga_in(&folder, &["expand", "a.dzg"]);
    assert_eq!((code, &*output, &*errors), (Some(0), "puts (1 * 2)\n", ""));
    let (_, output, _) = dzyga_in(&folder, &["expand", "lib/m.dzg"]);
    assert_eq!(output, "");
}

#[test]
fn wrong_arguments() {
    for (args, problem) in [
        (&["expand"][..], "no file given"),
        (&["expand", "a.dzg", "b.dzg"], "`b.dzg` is extra"),
        (&["expand", "--all"], "unknown option `--all`"),
    ] {
        let out = dzyga(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let errors = String::from_utf8(out.stderr).unwrap();
        assert!(errors.contains(problem), "{errors}");
        assert!(errors.contains("dzyga expand FILE.dzg"), "{errors}");
    }
}

#[test]
fn errors() {
    let bad = "macro m()\n  compile_error \"bad\"\nend\nputs 1\nm()\n";
    let cases = [
        (bad, "a.dzg:5:1: bad\nm()\n^^^\n"),
        ("x = (1\n", "a.dzg:2:1: "),
    ];
    for (source, expected) in cases {
        let folder = save_project("expand_errors", &[("a.dzg", source.as_bytes())]);
        let (code, output, errors) = dzyga_in(&folder, &["expand", "a.dzg"]);
        assert_eq!((code, &*output), (Some(1), ""));
        assert!(errors.starts_with(expected), "{errors}");
        let (_, _, same) = dzyga_in(&folder, &["run", "a.dzg"]);
        assert_eq!(errors, same);
    }
    let folder = save_project("expand_no_file", &[("b.dzg", b"")]);
    let (code, output, errors) = dzyga_in(&folder, &["expand", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.contains("no such file"), "{errors}");
}

#[test]
fn dbg_writes_once() {
    let source = "macro m(x)\n  dbg x.value\n  quote\n    1\n  end\nend\nputs m(5)\n";
    let folder = save_project("expand_dbg", &[("a.dzg", source.as_bytes())]);
    let (_, output, errors) = dzyga_in(&folder, &["expand", "a.dzg"]);
    assert_eq!(
        (&*output, &*errors),
        ("puts 1\n", "a.dzg:2:3: x.value = 5\n")
    );
}

/// Every example with macros gives a program that can be read.
#[test]
fn example() {
    let source = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../examples/macros.dzg"
    ))
    .unwrap();
    let output = expand("example", &source);
    assert!(!output.contains("\nmacro "), "{output}");
    assert!(!output.contains("quote"), "{output}");
}

#[test]
fn name_from_the_top() {
    let source = "module Http\n  MAX = 1\nend\nmacro max\n  quote\n    ::Http::MAX\n  end\nend\n\
                  module Shop\n  module Http\n    MAX = 2\n  end\n  def show\n    puts max\n  end\n\
                  end\nShop.show\n";
    let output = expand("top", source);
    assert!(output.contains("puts ::Http::MAX\n"), "{output}");
    let folder = save_project("expand_top_run", &[("a.dzg", source.as_bytes())]);
    let done = (Some(0), "1\n".to_string(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "a.dzg"]), done);
}

#[test]
fn mixin_from_the_top() {
    let source = "module Http\n  mixin Named\n    macro named(x)\n      quote\n        def title : \
                  String\n          $x\n        end\n      end\n    end\n  end\nend\nmodule Shop\n  \
                  module Http\n  end\n  class Item\n    include ::Http::Named\n    named \"tea\"\n  \
                  end\nend\nputs Shop::Item.new.title\n";
    let folder = save_project("expand_top_mixin", &[("a.dzg", source.as_bytes())]);
    let done = (Some(0), "tea\n".to_string(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "a.dzg"]), done);
}

/// Scenario "Возврат каретки в строке от макроса"
#[test]
fn carriage_return_in_a_string() {
    let source = "macro ending(x)\n  text = \"a\\r\\n\"\n  quote\n    $text + $x\n  end\nend\n\n\
                  puts ending(\"b\")\n";
    let output = expand("carriage_return", source);
    assert!(output.contains(r#""a\r\n" + "b""#), "{output}");
    assert!(!output.contains('\r'), "{output:?}");
}
