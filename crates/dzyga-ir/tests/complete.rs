//! What Tab offers after a dot is exactly what the compiler lets to call.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};

use dzyga_ir::Console;
use dzyga_syntax::{Part, Sources, Tree, parse_spinfile};

/// Each text has its own place, as in the console.
fn parse(text: &str) -> Tree {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let start = NEXT.fetch_add(text.len() + 1, Ordering::Relaxed);
    let read = Part::new(text, start).read();
    read.unwrap_or_else(|broken| panic!("{text}: {:?}", broken.errors))
        .tree
}

const VALUES: [&str; 18] = [
    "1",
    "1.5",
    "true",
    "nil",
    "\"a\"",
    ":a",
    "(1..2)",
    "[1]",
    "[\"a\"]",
    "{\"a\" => 1}",
    "Set[1]",
    "(1, 2)",
    "->(x : Int) { x }",
    "E.one",
    "S.new(x: 1)",
    "C.new",
    "L.new",
    "Metrics",
];

#[test]
fn all_methods_and_only_them() {
    let code = "enum E\n  one\nend\nstruct S\n  x : Int\nend\n\
                class C\n  include Enumerable(Int)\n  def each(&block : Int -> nil)\n    block.call(1)\n  end\n  private def own : Int\n    1\n  end\nend\n\
                error L\n  y : Int = 1\nend\n\
                single actor Metrics\n  def add : Int\n    1\n  end\nend\nextend Int\n  def twice : Int\n    self * 2\n  end\nend\n";
    let mut console = Console::open(&[], &Sources::default()).console.unwrap();
    let added = console.add(&parse(code)).func;
    added.unwrap_or_else(|errors| panic!("{errors:?}"));
    let mut offered = Vec::new();
    for value in VALUES {
        let names = console.members(&parse(value), false, None);
        assert!(names.contains(&"to_s".to_string()), "{value}: {names:?}");
        offered.push(names);
    }
    let all: BTreeSet<String> = offered.iter().flatten().cloned().collect();
    assert!(all.len() > 50 && all.contains("twice"), "{all:?}");
    for (value, names) in VALUES.iter().zip(&offered) {
        for name in &all {
            let tree = parse(&format!("{value}.{name}"));
            let errors = console.add(&tree).func.err().unwrap_or_default();
            let is_missing = errors.iter().any(|error| {
                let message = &error.message;
                message.contains("no method") || message.contains("`private`")
            });
            assert_eq!(
                names.contains(name),
                !is_missing,
                "{value}.{name}: {errors:?}"
            );
        }
    }
}

/// The syntax crate has its own list of these names. A spin with one of them would hide it.
#[test]
fn no_spin_has_a_name_of_the_language() {
    let console = Console::open(&[], &Sources::default()).console.unwrap();
    let names = console.names(None).into_iter();
    let names: Vec<_> = names
        .filter(|name| name.starts_with(char::is_uppercase))
        .collect();
    assert!(names.iter().any(|name| name == "Json"), "{names:?}");
    for name in names {
        let mut spin = String::new();
        for (i, letter) in name.char_indices() {
            if letter.is_uppercase() && i > 0 {
                spin.push('_');
            }
            spin.push(letter.to_ascii_lowercase());
        }
        let source = format!("spin \"{spin}\", path: \"../{spin}\"");
        let errors = parse_spinfile(&source).expect_err(&name);
        let message = format!("already has `{name}`");
        assert!(errors[0].message.contains(&message), "{name}: {errors:?}");
    }
}

#[test]
fn try_is_not_offered() {
    let console = Console::open(&[], &Sources::default()).console.unwrap();
    let names = console.names(None);
    assert!(names.contains(&"rescue".to_string()), "{names:?}");
    assert!(!names.contains(&"try".to_string()), "{names:?}");
}
