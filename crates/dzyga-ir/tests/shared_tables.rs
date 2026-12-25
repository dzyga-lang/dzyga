//! Shared tables: what is wrong with a program before the run.

use dzyga_ir::lower;
use dzyga_syntax::parse;

const TABLES: &str = "class User
  writable name : String = \"a\"
  writable tags : Array(String) = []
end
struct Point
  x : Int
end
shared Hits : Table(String, Int)
shared Sessions : Table(String, User)
shared Points : Table(String, Point)
shared Tags : Table(String, Array(String))
";

/// Without tables: `code` is the whole program. There is exactly one error, it points to the last
/// `place` in the code and has these words.
#[track_caller]
fn check_program(source: &str, place: &str, words: &[&str]) {
    let lowered = lower(&parse(source).unwrap());
    // As in the command: errors of types are shown when there are no others.
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let start = source.rfind(place).unwrap();
    let span = error.span;
    assert_eq!(
        (span.start, &source[span.start..span.end]),
        (start, place),
        "{source}\n{error:?}"
    );
    for word in words {
        assert!(error.message.contains(word), "{source}\n{error:?}");
    }
}

/// The same with this code after the tables.
#[track_caller]
fn check_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("{TABLES}{code}\n"), place, words);
}

/// The same in a dynamic file.
#[track_caller]
fn check_dynamic_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("# dynamic\n{TABLES}{code}\n"), place, words);
}

#[track_caller]
fn check_ok(source: &str) {
    let lowered = lower(&parse(source).unwrap());
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    assert!(errors.is_empty(), "{source}\n{errors:?}");
}

// Declaration

#[test]
fn taken_name() {
    check_error("class Hits\nend", "Hits", &["`Hits`", "already exists"]);
    check_error("shared Hits : Table(Int, Int)", "Hits", &["`Hits`"]);
    check_error("Hits = 5", "Hits = 5", &["`Hits`", "shared table"]);
    check_program(
        "shared String : Table(Int, Int)",
        "String",
        &["built-in type"],
    );
}

#[test]
fn unknown_type() {
    check_program(
        "shared Users : Table(String, Usr)",
        "Usr",
        &["no type `Usr`"],
    );
}

#[test]
fn table_as_a_type() {
    let words = &["shared Sessions : Table(String, User)", "`Hash`"];
    let table = "Table(String, Int)";
    check_program("def load(users : Table(String, Int))\nend", table, words);
    check_program("x : Table(String, Int) = {}", table, words);
}

#[test]
fn own_type_with_this_name() {
    check_ok(
        "struct Table\n  x : Int\nend\nshared Hits : Table(String, Int)\n\
         def f(t : Table) : Int\n  t.x\nend\nHits[\"a\"] = f(Table.new(x: 1))",
    );
}

// Keys and types

#[test]
fn array_as_a_key() {
    check_program(
        "shared Hits : Table(Array(Int), Int)",
        "Array(Int)",
        &["`Array(Int)`", "cannot be a key"],
    );
}

#[test]
fn object_without_its_own_equality_as_a_key() {
    let words = &["`User`", "def ==", "def hash"];
    let user = "class User\nend\n";
    check_program(
        &format!("{user}shared Hits : Table(User, Int)"),
        "User",
        words,
    );
    check_program(
        &format!("{user}shared Hits : Table((User, Int), Int)"),
        "(User, Int)",
        words,
    );
    check_program(
        &format!("{user}struct Pair\n  user : User\nend\nshared Hits : Table(Pair, Int)"),
        "Pair",
        words,
    );
    check_program(
        "mixin Named\nend\nclass User\n  include Named\nend\nshared Hits : Table(Named, Int)",
        "Named",
        words,
    );
}

#[test]
fn lambda_in_a_type() {
    let words = &["not supported yet", "lambda"];
    check_program(
        "shared Rules : Table(String, (Int) -> Int)",
        "(Int) -> Int",
        words,
    );
    check_program(
        "# dynamic\nshared Rules : Table(String, Array((Int) -> Int))",
        "Array((Int) -> Int)",
        words,
    );
}

// Reading and writing

#[test]
fn what_is_read_can_be_nil() {
    check_error("puts Hits[\"a\"] + 1", "Hits[\"a\"]", &["`Int?`", "`nil`"]);
    check_error(
        "puts Sessions[\"a\"].name",
        "Sessions[\"a\"]",
        &["`User?`", "`nil`"],
    );
}

#[test]
fn wrong_types() {
    check_error("Hits[5] = 1", "Hits[5]", &["`String`", "`Int`"]);
    check_error("Hits[\"a\"] = \"x\"", "Hits[\"a\"]", &["`Int`", "`String`"]);
    check_error("puts Hits[5] ?? 0", "5", &["`String`", "`Int`"]);
}

#[test]
fn compound_assignment() {
    for op in ["+=", "??=", "-=", "&&="] {
        let code = format!("Hits[\"a\"] {op} 1");
        let words = &[
            &*format!("`{op}`"),
            "a read and a write",
            "`old = Hits[key]`",
        ];
        if parse(&code).is_ok() {
            check_error(&code, "Hits[\"a\"]", words);
            check_dynamic_error(&code, "Hits[\"a\"]", words);
        }
    }
}

#[test]
fn change_of_a_copy() {
    let words = &["a copy", "write it back"];
    let cases = [
        "Sessions[\"a\"].name = \"Boris\"",
        "Sessions[\"a\"].name += \"Boris\"",
        "Points[\"a\"].x = 5",
        "Tags[\"a\"] << \"x\"",
        "Tags[\"a\"][0] = \"x\"",
        "Sessions[\"a\"].tags << \"x\"",
        "Sessions[\"a\"].tags[0] = \"x\"",
    ];
    for code in cases {
        let source = format!("# dynamic\n{TABLES}{code}\n");
        let lowered = lower(&parse(&source).unwrap());
        let errors = lowered.program.err().unwrap_or_default();
        let [error] = &errors[..] else {
            panic!("{code}\n{errors:?}");
        };
        let start = source.rfind(code).unwrap();
        assert_eq!(error.span.start, start, "{code}\n{error:?}");
        for word in words {
            assert!(error.message.contains(word), "{code}\n{error:?}");
        }
    }
    let code = "Sessions[\"a\"]?.tags << \"x\"";
    check_error(code, code, words);
}

#[test]
fn change_of_a_copy_in_a_variable() {
    check_ok(&format!(
        "{TABLES}user = Sessions[\"a\"]\nif user\n  user.name = \"b\"\n  user.tags << \"x\"\n  \
         Sessions[\"a\"] = user\nend\nTags[\"a\"] = (Tags[\"a\"] ?? []) << \"x\""
    ));
}

// Methods

#[test]
fn other_method() {
    let cases = [
        ("each", "Hits.each { |k, v| puts k }"),
        ("map", "Hits.map { |k, v| v }"),
        ("sizee", "Hits.sizee"),
        ("to_s", "Hits.to_s"),
        ("clear", "Hits.clear"),
    ];
    for (name, code) in cases {
        let name = format!("`{name}`");
        let words = &["`Hits`", &*name, "`size`", "`keys`", "`delete`"];
        check_error(code, code, words);
        check_dynamic_error(code, code, words);
    }
}

#[test]
fn wrong_call() {
    check_error("Hits.key?", "Hits.key?", &["`key?`", "one argument"]);
    check_error("Hits.size(1)", "Hits.size(1)", &["`size`", "no arguments"]);
    check_error("Hits.keys { 1 }", "Hits.keys { 1 }", &["`keys`", "block"]);
    check_error("Hits.delete(5)", "5", &["`delete`", "`String`", "`Int`"]);
}

// Not a value

#[test]
fn table_is_not_a_value() {
    let cases = [
        "x = Hits",
        "puts Hits",
        "puts \"#{Hits}\"",
        "def save(x)\nend\nsave(Hits)",
        "for key in Hits\n  puts key\nend",
        "Hits << 1",
        "puts [Hits]",
        "puts Hits ?? 1",
        "a, b = Hits",
        "if Hits\n  puts 1\nend",
    ];
    for code in cases {
        check_error(code, "Hits", &["`Hits`", "not a value"]);
        check_dynamic_error(code, "Hits", &["`Hits`", "not a value"]);
    }
}

#[test]
fn assignment_to_a_table() {
    check_error("Hits = {}", "Hits = {}", &["`Hits`", "shared table"]);
}

#[test]
fn table_cannot_be_nil() {
    check_error("Hits?.size", "Hits?.size", &["`Hits`", "cannot be `nil`"]);
}

#[test]
fn delete_in_a_contract() {
    let place = "Hits.delete(\"a\")";
    let code = format!("def f(n : Int) : Int\n  requires {place} == nil\n  n\nend");
    check_error(&code, place, &["`requires` must change nothing"]);
}
