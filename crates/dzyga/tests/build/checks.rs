//! What the build checks before it compiles anything.

use super::*;

#[test]
fn string_repeated_in_the_wrong_order() {
    let folder = save("repeat_order", "puts 2 * \"a\"");
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    let expected = "a.dzg:1:6: `*` does not work with `Int` and `String`";
    assert!(errors.contains(expected), "{errors}");
}

#[test]
fn not_supported_yet() {
    for (i, (source, place, what)) in [
        ("names = [\"a\", \"b\"]", "1:10", "a string in an array"),
        ("name = \"a\"", "1:1", "a string"),
        ("LIMIT = \"a\"\nputs LIMIT", "1:1", "constant `LIMIT`"),
        ("x : String? = nil", "1:5", "type `String?`"),
        ("exit 1", "1:1", "`exit`"),
        ("puts ARGS", "1:6", "`ARGS`"),
        ("loop do\n  break\nend", "1:1", "a call with a block"),
        ("f = ->(x) { 1 }", "1:5", "a lambda"),
        ("puts \"a\".size", "1:6", "method `size` of a string"),
        ("puts \"abc\"[0]", "1:6", "`[ ]` here"),
        (
            "puts \"a,b\".split(\",\")",
            "1:6",
            "method `split` of a string",
        ),
        ("puts \"a\" * 2", "1:6", "an operation with a string"),
        ("puts 5.to_s", "1:6", "method `to_s`"),
        ("puts (1, \"a\")", "1:10", "a string in a tuple"),
        ("puts gets()", "1:6", "`gets`"),
        ("puts dbg(1)", "1:6", "`dbg`"),
        ("Log.info(\"a\")", "1:1", "`Log`"),
        ("puts JSON.parse!(\"1\", Int)", "1:6", "`JSON`"),
        // Its text is in the library, so the place is the call.
        ("puts 5.seconds.seconds", "1:6", "`Duration`"),
        ("puts 5.seconds < 9.seconds", "1:6", "`Duration`"),
        ("def f : Duration\n  5.seconds\nend\nf", "2:3", "`Duration`"),
        ("a, b = nil", "1:1", "unpacking"),
        ("puts nil.to_s", "1:6", "a method of `nil`"),
        ("x = 1\nx.name = 2", "2:1", "changing a field"),
        ("x = [*5]", "1:6", "`*` before a value"),
        (
            "case \"a\"\nin \"a\"\n  puts 1\nin _\n  puts 2\nend",
            "2:4",
            "a string in a branch",
        ),
        ("begin\nrescue e : Error\nend", "", "handling errors here"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("unsupported_{i}"), source);
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{source}");
        let found = errors.lines().any(|line| {
            line.starts_with(&format!("a.dzg:{place}"))
                && line.contains(&format!(": not supported yet: {what}"))
        });
        assert!(found, "{source}\n{errors}");
    }
}

#[test]
fn types_in_parentheses_are_not_supported() {
    let class = "class Stack(T)\n  items : Array(T) = []\nend\n";
    let pair =
        "struct Pair(A, B)\n  left : A\n  right : B\n  def self.zero : Int\n    0\n  end\nend\n";
    let id = "def id(x : T) : T forall T\n  x\nend\n";
    for (i, (before, code, place)) in [
        (class, "Stack(Int).new", "4:1"),
        (pair, "Pair(Int, Int).new(left: 1, right: 2)", "8:1"),
        (pair, "puts Pair(Int, Int).zero", "8:6"),
        (id, "puts id(3)", "4:6"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("generic_{i}"), &format!("{before}{code}"));
        let (status, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(status, Some(1), "{code}");
        let place = format!("a.dzg:{place}: not supported yet: ");
        assert!(errors.starts_with(&place), "{code}\n{errors}");
        assert_eq!(errors.matches("not supported yet").count(), 1, "{errors}");
    }
}

#[test]
fn errors_and_objects_are_not_supported() {
    let source = "error Wrong\nend\ndef f : Int raises Wrong\n  raise Wrong.new\nend\n\
                  begin\n  puts try f()\nrescue e : Wrong\n  puts 1\nend";
    let folder = save("raise", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.contains("a.dzg:4:3: not supported yet: "),
        "{errors}"
    );

    let source = "class Point\n  x : Int\nend\npoint = Point.new(x: 1)";
    let folder = save("object", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(
        errors.contains("a.dzg:4:9: not supported yet: "),
        "{errors}"
    );
}

#[test]
fn errors_with_a_parent_are_not_supported() {
    let errors = "error Failed\n  id : Int\nend\nerror Lost < Failed\n  message : String = \"no #{id}\"\nend\n";
    let folder = save(
        "raise_heir",
        &format!("{errors}begin\n  raise Lost.new(id: 1)\nrescue e : Failed\n  puts e.id\nend"),
    );
    let (code, _, text) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{text}");
    assert!(
        text.contains("a.dzg:8:9: not supported yet: an object of `Lost`"),
        "{text}"
    );
    assert!(!text.contains("panicked"), "{text}");
}

/// The body has no place of its own, so the error is about the function.
#[test]
fn type_error_in_an_empty_body() {
    let nil = |ty: &str| format!("expected `{ty}`, but this is `nil`");
    check_errors(
        "empty_function",
        "puts 1\ndef e : Int\nend\nputs e()",
        &[("2:5", &nil("Int"))],
    );
    let source = "struct P
  x : Int
  def size : Int
    # nothing
  end
  def self.zero : Float
  end
  def initialize : Bool
  end
  def +(other : P) : P
  end
  def [](i : Int) : Int
  end
end
p = P.new(x: 1)
puts p.size, P.zero, p.initialize, p[0]
q = p + p";
    let expected = [
        ("3:7", &*nil("Int")),
        ("6:12", &nil("Float")),
        ("8:7", &nil("Bool")),
        ("10:7", &nil("P")),
        ("12:7", &nil("Int")),
    ];
    check_errors("empty_methods", source, &expected);
    let source = "module M\n  def k(n : Int) : Int\n  end\nend\nputs M.k(1)";
    check_errors("empty_in_a_module", source, &[("2:7", &nil("Int"))]);
    // Without a type there is nothing to compare with.
    let output = same_done("empty_without_a_type", "def e\nend\ne\nputs 1");
    assert_eq!(output, "1\n");
}

#[test]
fn type_error_in_an_empty_body_in_a_project() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        ("main.dzg", b"puts 1\nputs e()"),
        ("lib/e.dzg", b"# e\ndef e : Int\nend"),
    ];
    let folder = save_project("empty_body_in_a_project", files);
    let (code, output, errors) = dzyga(&folder, &["build", "main.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    let expected = "lib/e.dzg:2:5: expected `Int`, but this is `nil`";
    assert!(errors.starts_with(expected), "{errors}");
}

#[test]
fn new_of_a_class_is_one_error() {
    let class = "class P\n  writable x : Int\n  y : Int = 2\nend\n";
    let object = ("5:5", "an object of `P`");
    check_errors("one_new", &format!("{class}p = P.new(x: 1)"), &[object]);
    // A change after `new` is a separate one.
    let source = format!("{class}p = P.new(x: 1)\np.x = 5");
    let expected = [object, ("6:1", "changing a field")];
    check_errors("object_and_a_change", &source, &expected);
}

/// The place is `begin`, even if there is no code in it.
#[test]
fn place_of_error_handling() {
    for (i, (source, place)) in [
        ("puts 1\nbegin\n  try l\nrescue Error\nend", "2:1"),
        ("puts 1\nbegin\n  try l\nrescue Error\n  puts 2\nend", "2:1"),
        ("puts 1\nbegin\nfinally\nend", "2:1"),
        ("puts 1\nbegin\nfinally\n  puts 2\nend", "2:1"),
        ("puts 1\nbegin\n  puts try l\nrescue Error\nend", "2:1"),
        (
            "puts 1\nif true\n  begin\n    try l\n  rescue Error\n  end\nend",
            "3:3",
        ),
        (
            "puts 1\nbegin\n  begin\n    try l\n  rescue Error\n  end\nfinally\nend",
            "2:1",
        ),
        // The body of a function has no `begin`.
        ("def f\n  try l\nrescue Error\nend\nputs 1\nf", "2:3"),
        ("def f\nfinally\n  puts 2\nend\nputs 1\nf", "2:1"),
        (
            "def f : Int raises Error\n  5\nend\nputs 1\nx = try f rescue 3",
            "5:5",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let expected = [(place, "handling errors here")];
        let source = format!("{source}\ndef l : Int raises Error\n  5\nend");
        check_errors(&format!("handling_{i}"), &source, &expected);
    }
}

#[test]
fn several_places() {
    let expected = [("1:5", "a hash"), ("2:5", "`ARGS`")];
    check_errors("several", "x = {1 => 2}\ny = ARGS", &expected);
}

#[test]
fn types_in_the_signature() {
    let expected = [("1:14", "type `String`")];
    check_errors(
        "string_param",
        "def f(name : String)\nend\nf(\"a\")",
        &expected,
    );
    let expected = [("1:9", "type `String?`")];
    check_errors(
        "optional_result",
        "def f : String?\n  nil\nend\nputs f() == nil",
        &expected,
    );
}

#[test]
fn dynamic_file() {
    let source = "# dynamic\nputs 1";
    check_errors(
        "dynamic",
        source,
        &[("2:1", "not supported yet: dynamic files")],
    );
}

/// The program is built if it never gets to the dynamic file.
#[test]
fn dynamic_file_of_a_project() {
    let lib = "# dynamic\ndef add(a, b) : Int\n  a + b\nend\nstruct Pair\n  a : Int\nend\n\
               enum Color\n  red\nend\nclass User\n  def self.make : User\n    User.new\n  end\nend";
    let build = |name: &str, lib: &str, main: &str| {
        let files = [
            ("Spinfile", &b"dzyga \"0.1\"\n"[..]),
            ("lib/a.dzg", lib.as_bytes()),
            ("main.dzg", main.as_bytes()),
        ];
        let folder = save_project(&format!("build_mixed_{name}"), &files);
        dzyga(&folder, &["build", "main.dzg"])
    };
    let unused = "def f raises Error\n  puts try add(1, 2)\nend\nputs 1";
    assert_eq!(build("unused", lib, unused), done(""));
    for (i, (main, place)) in [
        ("puts 1\nputs try add(1, 2)", "2:10"),
        ("def f raises Error\n  try add(1, 2)\nend\ntry f", "2:7"),
        ("p = try Pair.new(a: 1)", "1:9"),
        ("c = Color.red", "1:5"),
        ("u = try User.new", "1:9"),
        ("u = try User.make", "1:9"),
    ]
    .into_iter()
    .enumerate()
    {
        let (code, _, errors) = build(&format!("used_{i}"), lib, main);
        let expected = format!("main.dzg:{place}: not supported yet: code from a dynamic file");
        assert_eq!(code, Some(1), "{main}");
        assert!(errors.contains(&expected), "{main}: {errors}");
    }
    // Constants of all files get their values at the start.
    let (code, _, errors) = build("constant", "# dynamic\nLIMIT = 5", "puts 1");
    let expected = "lib/a.dzg:2:1: not supported yet: code from a dynamic file";
    assert_eq!(code, Some(1));
    assert!(errors.contains(expected), "{errors}");
}

#[test]
fn only_reachable_code_matters() {
    let output = |source, name| same(name, source).1;
    let source = "def title : String\n  \"a\"\nend\nputs 1";
    assert_eq!(output(source, "extra_function"), "1\n");
    let source = "test \"list\" do\n  assert {1 => 2}.size == 1\nend\nputs 1";
    assert_eq!(output(source, "with_tests"), "1\n");
    let source = "def a : Int\n  b()\nend\ndef b : Int\n  x = {1 => 2}\n  2\nend\nputs a()";
    check_errors("through_a_function", source, &[("5:7", "a hash")]);
}

#[test]
fn names_are_checked_everywhere() {
    let folder = save("typo", "def extra : Int\n  wrong\nend\nputs 1");
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(errors.starts_with("a.dzg:2:3: "), "{errors}");
    assert_eq!(files(&folder), ["a.dzg"]);
}

#[test]
fn build_and_run_give_the_same_type_error() {
    let source = "x : Float = 1 + 2\nputs x";
    check_errors("same_type_error", source, &[("1:13", "write `.to_f`")]);
    let folder = save("same_type_error", source);
    let run = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!((run.0, &*run.1), (Some(1), ""));
    assert_eq!(run, dzyga(&folder, &["build", "a.dzg"]));
    let expected = [("1:5", "`Int` and `Bool`"), ("2:11", "expected `Int`")];
    check_errors("two_types", "x = 1 + true\ny : Int = 1.5", &expected);
}

#[test]
fn project_of_several_files() {
    let files: &[(&str, &[u8])] = &[
        ("Spinfile", b""),
        (
            "main.dzg",
            b"puts twice(4)\nputs twice(9223372036854775807)",
        ),
        ("lib/twice.dzg", b"def twice(n : Int) : Int\n  n * 2\nend"),
    ];
    let folder = save_project("build_of_a_project", files);
    assert_eq!(dzyga(&folder, &["build", "main.dzg"]), done(""));
    let compiled = program(&folder, "main");
    assert_eq!(compiled, dzyga(&folder, &["run", "main.dzg"]));
    assert_eq!(compiled.1, "8\n");
    assert!(
        compiled.2.starts_with("lib/twice.dzg:2:3: "),
        "{}",
        compiled.2
    );
}
