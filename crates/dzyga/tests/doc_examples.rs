//! `dzyga test` runs examples from comments.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("doc_{name}"));
    let _ = fs::remove_dir_all(&folder);
    for (name, text) in files {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    folder
}

fn dzyga(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    command.env_remove("DZYGA_ENV");
    let out = command.args(args).current_dir(folder).output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

/// The line with the column and words that must be in the text.
type Failure<'a> = (&'a str, &'a [&'a str]);

/// What `dzyga test` says about each test of the file: its name and what is wrong.
#[track_caller]
fn check(name: &str, source: &str, expected: &[(&str, Option<Failure>)]) {
    let folder = save(name, &[("a.dzg", source)]);
    let (code, out, errors) = dzyga(&folder, &["test", "a.dzg"]);
    assert_eq!(errors, "", "{out}");
    let marked = |line: &str| {
        let rest = line.strip_prefix("✓ ").map(|name| (name.to_string(), true));
        rest.or_else(|| Some((line.strip_prefix("✗ ")?.to_string(), false)))
    };
    let tests: Vec<(String, bool)> = out.lines().filter_map(marked).collect();
    let needed = expected
        .iter()
        .map(|(name, failure)| (name.to_string(), failure.is_none()));
    assert_eq!(tests, needed.collect::<Vec<_>>(), "{out}");
    let failures = out.split_once("\nFailed:\n").map_or("", |(_, rest)| rest);
    let mut rest = failures;
    for (number, (name, failure)) in expected
        .iter()
        .filter_map(|(name, failure)| Some((name, failure.as_ref()?)))
        .enumerate()
    {
        let (place, words) = failure;
        let title = format!("\n{}. {name} (a.dzg:", number + 1);
        let start = rest
            .find(&title)
            .unwrap_or_else(|| panic!("no {title}: {out}"));
        rest = &rest[start + title.len()..];
        let end = rest.find("\n\n").unwrap_or(rest.len());
        let text = &rest[..end];
        assert!(
            text.contains(&format!("a.dzg:{place}: ")),
            "{place}: {text}"
        );
        for word in *words {
            assert!(text.contains(word), "no {word}: {text}");
        }
    }
    let failed = expected.iter().any(|(_, failure)| failure.is_some());
    assert_eq!(code, Some(i32::from(failed)));
}

/// One example above a function in a file with an error and a function that can raise it. The
/// example starts in the line 9, column 5.
#[track_caller]
fn check_one(name: &str, example: &str, failure: Option<Failure>) {
    let start = "error Bad\n  code : Int\nend\ndef load(x : Int) : Int raises Bad\n  \
                 raise Bad.new(code: x) if x > 5\n  x\nend\n\n";
    let example: String = example
        .lines()
        .map(|line| format!("#   {line}\n"))
        .collect();
    let end = "def last\nend\ntest \"good\" do\n  assert 1 == 1\nend\n";
    let source = [start, &example, end].concat();
    check(name, &source, &[("doc last", failure), ("good", None)]);
}

#[test]
fn good_examples() {
    for (i, example) in [
        "x = 5\nx + 1  # => 6",
        "\"a#{1}\"  # => \"a1\"\n[1, nil]  # => [1, nil]\n2 / 2.0  # => 1.0",
        "[1, 2].map do |n|\n  n * 2\nend  # => [2, 4]",
        "x = load!(5)  #=>   5  \nx  # five, => 6",
        "x = 1\nx = try load(6)  # => raises Bad\nx  # => 1",
        "load!(1) if false  # => nil\nx = 5  # => 5\nputs x  # => nil",
        "e = assert_raises(Bad) { try load(6) }\ne.code  # => 6",
        "try load(6)\nrescue Bad\nputs 5  # a comment",
        "raise Bad.new(code: 1)  # => raises Bad\ntry load(6)  # => raises Error",
        "1 / 0  # => raises ZeroDivisionError\n[1][5]  # => raises CodeError",
        "text = \"\"\"\n  a\n\n    b\n  \"\"\"\ntext  # => \"a\\n\\n  b\\n\"",
        "Bad.new(code: 5).code  # => 5\n\nputs \"# => 6\"",
        "f = ->(x : Int) { x + 1 }\nf.call(1)  # => 2",
    ]
    .iter()
    .enumerate()
    {
        check_one(&format!("good_{i}"), example, None);
    }
}

#[test]
fn wrong_examples() {
    let own_line = "`# =>` is written at the end of the last line of a command";
    let cases: &[(&str, &str, &[&str])] = &[
        ("1 + 1  # => 3", "9:12", &["expected: 3", "got:      2"]),
        ("1 / 1.0  # => 1", "9:14", &["got:      1.0"]),
        (
            "x = [\n  1\n]  # => [2]\npanic(\"no\")",
            "11:8",
            &["got:      [1]"],
        ),
        ("1 + 1\n# => 2", "10:5", &[own_line]),
        ("# => 2\n1 + 1", "9:5", &[own_line]),
        ("[1].each do |x|\n  x  # => 1\nend", "10:10", &[own_line]),
        ("1  # =>", "9:8", &["write the value after `# =>`"]),
        (
            "try load(1)  # => raises Bad",
            "9:18",
            &["raises Bad", "got:      1"],
        ),
        ("error_name()  # => raises Bad", "9:5", &["error_name"]),
        (
            "1 / 0  # => raises Bad",
            "9:5",
            &["ZeroDivisionError", "zero"],
        ),
        ("load(6)  # => raises Bad", "9:5", &["write `try` before"]),
        ("try load(6)  # => raises Nope", "9:30", &["Nope"]),
        (
            "try load(6)  # => raises bad",
            "9:30",
            &["one name of an error"],
        ),
        (
            "try load(6)  # => raises",
            "9:29",
            &["one name of an error"],
        ),
        ("[1].first(5, 6)  # => raises Bad", "9:5", &["first"]),
        (
            "y = try load(6)  # => raises Bad\ny",
            "10:5",
            &["`# => raises`"],
        ),
        ("try load(6)", "5:3", &["Bad"]),
        ("class Order\nend", "9:5", &["class"]),
        ("def order\nend", "9:5", &["def"]),
        ("test \"a\" do\nend", "9:5", &["test"]),
        ("lst()", "9:5", &["lst"]),
        ("1 + \"a\"", "9:5", &["String"]),
        ("| name | age |", "9:5", &["|"]),
        ("x = \"abc", "9:9", &["string"]),
        ("puts (1", "9:12", &["`)`"]),
        ("x = 5\nend", "10:5", &["`end`"]),
    ];
    for (i, (example, place, words)) in cases.iter().enumerate() {
        check_one(&format!("wrong_{i}"), example, Some((place, words)));
    }
}

/// An error raised instead of the expected one is named together with its line.
#[test]
fn another_error() {
    let source = "error A\nend\nerror B\nend\n\n#   raise A.new  # => raises B\ndef f\nend\n";
    let words: &[&str] = &["expected: raises B", "got:      A", "line:     6"];
    check("another_error", source, &[("doc f", Some(("6:18", words)))]);
}

#[test]
fn names_and_order() {
    let source = "test \"first\" do\nend\nmodule Bank\n  # An account.\n  #\n  #   Bank::Account.open.sum  \
                  # => 5\n  class Account\n    sum : Int = 0\n    #   Bank::Account.open.sum  # => 5\n    \
                  def self.open : Account\n      new(sum: 5)\n    end\n    #   \
                  Bank::Account.new.open  # => 0\n    #\n    # Or:\n    #\n    #   x = 5\n    \
                  def open : Int\n      sum\n    end\n    #   panic(\"private\")\n    \
                  private def pin\n    end\n    private\n    #   panic(\"private\")\n    def code\n    \
                  end\n  end\n  #   LIMIT\n  LIMIT = 5\nend\ntest \"doc Bank::Account.open\" do\nend\n\
                  #   5.twice  # => 10\nextend Int\n  #   5.twice  # => 10\n  def twice : Int\n    \
                  self * 2\n  end\nend\n";
    let limit: (&str, &[&str]) = ("29:7", &["LIMIT"]);
    let expected = [
        ("first", None),
        ("doc Bank::Account", None),
        ("doc Bank::Account.open", None),
        ("doc Bank::Account.open 2", None),
        ("doc Bank::Account.open 3", None),
        ("doc Bank::LIMIT", Some(limit)),
        ("doc Bank::Account.open", None),
        ("doc Int.twice", None),
    ];
    // The comment of `extend` itself is not a description.
    check("names_and_order", source, &expected);
}

#[test]
fn without_name_of_the_module() {
    let source = "module Http\n  #   join(\"a\", \"b\")\n  def join(a : String, b : String) : String\n    \
                  \"#{a}#{b}\"\n  end\nend\n";
    let words: &[&str] = &["join"];
    check("module", source, &[("doc Http.join", Some(("2:7", words)))]);
}

#[test]
fn macros_in_examples() {
    let source = "# Three times.\n#\n#   three(4)  # => 12\n#   x = three(2)  # => 6\n#   \
                  [three(1)]  # => [3]\n#\n# Wrong:\n#\n#   three(1, 2)\n#\n# And:\n#\n#   \
                  three(\"a\")\nmacro three(x)\n  quote\n    $x * 3 + 0\n  end\nend\nmacro made\n  \
                  quote\n    #   panic(\"no\")\n    def in_macro : Int\n      5\n    end\n  end\nend\n\
                  #   panic(\"no\")\nmade()\n#   in_macro()  # => 5\ndef f\nend\n";
    let count: (&str, &[&str]) = ("9:14", &["three"]);
    let ty: (&str, &[&str]) = ("13:5", &["three"]);
    let expected = [
        ("doc three", None),
        ("doc three 2", Some(count)),
        ("doc three 3", Some(ty)),
        ("doc f", None),
    ];
    check("macros", source, &expected);
}

/// Other commands do not look at examples.
#[test]
fn only_in_tests() {
    let source = "#   nope(  # => 5\ndef f\nend\nputs 5\n";
    let folder = save("only_in_tests", &[("a.dzg", source)]);
    let run = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!(run, (Some(0), "5\n".into(), String::new()));
    let checked = dzyga(&folder, &["check", "a.dzg"]);
    assert_eq!(checked, (Some(0), String::new(), String::new()));
}

/// The setup works for examples, and `use` of the file is seen in them.
#[test]
fn in_a_project() {
    let files = [
        ("Spinfile", "dzyga \"0.1\"\n"),
        (
            "lib/a.dzg",
            "use Twice\nadd_limit()\n# Go.\n#\n#   5.twice  # => 10\n#   puts go(LIMIT)\ndef go(x : \
             Int) : Int\n  x\nend\ntest \"a\", tags: [:db] do\nend\n",
        ),
        (
            "lib/b.dzg",
            "extend Int as Twice\n  def twice : Int\n    self * 2\n  end\nend\nmacro add_limit\n  \
             quote\n    LIMIT = 5\n  end\nend\n#   go(1)  # => 1\n#   lost()\ndef b\nend\n",
        ),
        (
            "tests/setup.dzg",
            "test_setup do\n  before do\n    puts \"before\"\n  end\n  before tag: :db do\n    \
             puts \"db\"\n  end\nend\n",
        ),
    ];
    let folder = save("in_a_project", &files);
    let all = "lib/a.dzg\n  ✓ doc go\n    | before\n    | 5\n  ✓ a\n    | before\n    | db\n\
               lib/b.dzg\n  ✗ doc b\n\nFailed:\n\n1. doc b (lib/b.dzg:11)\nlib/b.dzg:12:5: there is \
               no function `lost`\n#   lost()\n    ^^^^^^\n\nTests: 3, failed: 1\n";
    let done = |code, out: &str| (Some(code), out.to_string(), String::new());
    assert_eq!(dzyga(&folder, &["test"]), done(1, all));
    let one = "✓ doc go\n  | before\n  | 5\n✓ a\n  | before\n  | db\n\nTests: 2, all passed\n";
    assert_eq!(dzyga(&folder, &["test", "lib/a.dzg"]), done(0, one));
    let tagged = "lib/a.dzg\n  ✓ a\n    | before\n    | db\n\nTests: 1, all passed\n";
    assert_eq!(dzyga(&folder, &["test", "--tag", "db"]), done(0, tagged));
}

/// Warnings and errors of the program itself are shown once.
#[test]
fn the_program_is_wrong() {
    let source = "#   nope()\n#\n# A\n#\n#   1  # => 1\ndef f\n  lost()\nend\n";
    let folder = save("program_is_wrong", &[("a.dzg", source)]);
    let (code, out, errors) = dzyga(&folder, &["test", "a.dzg"]);
    assert_eq!((code, &*out), (Some(1), ""));
    assert_eq!(
        errors,
        "a.dzg:7:3: there is no function `lost`\n  lost()\n  ^^^^^^\n"
    );
    // The first error hides the one in types until the example is thrown away.
    let source = "#   nope()\ndef f : Int\n  \"a\"\nend\n";
    let folder = save("program_is_wrong", &[("a.dzg", source)]);
    let (code, out, errors) = dzyga(&folder, &["test", "a.dzg"]);
    assert_eq!((code, &*out), (Some(1), ""));
    assert!(errors.starts_with("a.dzg:3:3: "), "{errors}");
    assert_eq!(errors.matches("a.dzg:").count(), 1, "{errors}");
}

#[test]
fn the_example_file() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read_to_string(examples.join("doc_examples.out")).unwrap();
    let out = dzyga(&examples.join(".."), &["test", "examples/doc_examples.dzg"]);
    assert_eq!(out, (Some(0), expected, String::new()));
}
