//! `@memoized`: when the method runs and when the remembered result is returned.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::lower_files;
use dzyga_syntax::{Sources, check_together, parse_one};

/// The errors before the run, each with its code, or the output and why the program stopped.
#[derive(Debug, PartialEq)]
enum End {
    Errors(Vec<(String, String)>),
    Output(String, Option<(String, String)>),
}

/// Runs `main.dzg` together with other files of the project.
#[track_caller]
fn launch(others: &[&str], main: &str) -> End {
    let mut sources = Sources::default();
    for (i, text) in others.iter().enumerate() {
        sources.add(format!("lib{i}.dzg"), *text);
    }
    sources.add("main.dzg", main);
    let trees = sources.files().iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    let show =
        |error: &dzyga_syntax::Error| (sources.text(error.span).to_string(), error.message.clone());
    if let Err(errors) = check_together(&trees) {
        return End::Errors(errors.iter().map(show).collect());
    }
    let lowered = lower_files(&trees, others.len(), &sources);
    let program = match lowered.program {
        Ok(program) if lowered.type_errors.is_empty() => program,
        Ok(_) => return End::Errors(lowered.type_errors.iter().map(show).collect()),
        Err(errors) => return End::Errors(errors.iter().map(show).collect()),
    };
    let mut out = Vec::new();
    let env = Env {
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    let stop = run(&program, env).err().map(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => show(&error),
        stop => panic!("{stop:?}"),
    });
    End::Output(String::from_utf8(out).unwrap(), stop)
}

#[track_caller]
fn check_files(others: &[&str], main: &str, expected: &str) {
    let end = launch(others, main);
    assert_eq!(end, End::Output(expected.into(), None), "{main}");
}

#[track_caller]
fn check(source: &str, expected: &str) {
    check_files(&[], source, expected);
}

/// The errors before the run: each points at this code and has these words.
#[track_caller]
fn check_errors(others: &[&str], main: &str, expected: &[(&str, &[&str])]) {
    let End::Errors(errors) = launch(others, main) else {
        panic!("there are no errors: {main}");
    };
    assert_eq!(errors.len(), expected.len(), "{errors:?}\n{main}");
    for ((code, message), (place, words)) in errors.iter().zip(expected) {
        assert_eq!(code, place, "{message}\n{main}");
        for word in *words {
            assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
        }
    }
}

#[track_caller]
fn check_error(source: &str, code: &str, words: &[&str]) {
    check_errors(&[], source, &[(code, words)]);
}

/// The program stops here.
#[track_caller]
fn check_panic(main: &str, output: &str, code: &str, words: &[&str]) {
    let end = launch(&[], main);
    let End::Output(out, Some((place, message))) = end else {
        panic!("no panic: {end:?}\n{main}");
    };
    assert_eq!((&*out, &*place), (output, code), "{message}\n{main}");
    for word in words {
        assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
    }
}

/// Runs `code` with a class `A` that has these methods, and `a` is its object.
fn class(methods: &str, code: &str) -> String {
    format!("class A\n  items : Array(Int) = []\n{methods}\nend\na = A.new\n{code}")
}

/// A method with `@memoized` that prints `computing`.
fn memoized(head: &str, body: &str) -> String {
    format!("@memoized\ndef {head}\n  puts \"computing\"\n  {body}\nend\n")
}

const LOGGED: &str = "decorator logged\n  around do |call|\n    puts \"log\"\n    try call.run\n  \
                      end\nend\n";

// The result is remembered

#[test]
fn two_calls() {
    let price = memoized("price_in(currency : String) : Int", "currency.size");
    let call = "puts a.price_in(\"UAH\")\n";
    check(
        &class(&price, &format!("{call}{call}")),
        "computing\n3\n3\n",
    );
    check(
        &class(&price, &format!("{call}puts A.new.price_in(\"UAH\")")),
        "computing\n3\ncomputing\n3\n",
    );
}

#[test]
fn nil_and_false() {
    check(
        &class(&memoized("find : Int?", "nil"), "puts a.find\nputs a.find"),
        "computing\n\n\n",
    );
    check(
        &class(&memoized("ok : Bool", "false"), "puts a.ok\nputs a.ok"),
        "computing\nfalse\nfalse\n",
    );
}

#[test]
fn changed_field() {
    let size = memoized("size : Int", "items.size");
    check(
        &class(
            &size,
            "puts a.size\na.items << 1\nputs a.size, a.items.size",
        ),
        "computing\n0\n0\n1\n",
    );
}

#[test]
fn same_array_and_a_copy_of_a_struct() {
    check(
        &class(
            &memoized("list : Array(Int)", "[1]"),
            "a.list << 5\nputs a.list",
        ),
        "computing\n[1, 5]\n",
    );
    let point = memoized("point : P", "P.new(x: 1)");
    let main = class(&point, "p = a.point\np.x = 5\nputs a.point, p");
    check(
        &format!("struct P\n  x : Int\nend\n{main}"),
        "computing\nP(x: 1)\nP(x: 5)\n",
    );
}

// Equal arguments

#[test]
fn default_and_named_arguments() {
    let load = memoized("load(id : Int, full : Bool = false) : Bool", "full");
    check(
        &class(
            &load,
            "puts a.load(1), a.load(1, false), a.load(full: false, id: 1)\nputs a.load(1, true)",
        ),
        "computing\nfalse\nfalse\nfalse\ncomputing\ntrue\n",
    );
}

#[test]
fn structs_and_own_equality() {
    // The method changes its own copy, the key stays.
    let point = memoized("moved(p : P) : Int", "p.x += 1\n  p.x");
    let main = class(
        &point,
        "p = P.new(x: 1)\nputs a.moved(p), a.moved(P.new(x: 1)), a.moved(p)\nputs a.moved(P.new(x: 2))",
    );
    check(
        &format!("struct P\n  x : Int\nend\n{main}"),
        "computing\n2\n2\n2\ncomputing\n3\n",
    );
    let user = "class User\n  id : Int\n  name : String\n  def ==(other : User) : Bool\n    id == \
                other.id\n  end\n  def hash : Int\n    id\n  end\nend\n";
    let main = class(
        &memoized("name_of(user : User, n : Int) : String", "user.name"),
        "puts a.name_of(User.new(id: 1, name: \"a\"), 1)\nputs a.name_of(User.new(id: 1, name: \
         \"b\"), 1)",
    );
    check(&format!("{user}{main}"), "computing\na\na\n");
    // Without own `==` it is another object.
    let main = class(
        &memoized("same(other : A) : Int", "1"),
        "puts a.same(a), a.same(a)\nputs a.same(A.new)",
    );
    check(&main, "computing\n1\n1\ncomputing\n1\n");
}

#[test]
fn arguments_that_are_not_keys() {
    let total = memoized("total(ids : Array(Int)) : Int", "1");
    let main = class(&total, "a.total([1, 2])");
    check_error(
        &main,
        "@memoized",
        &["`total`", "`ids`", "`Array(Int)` cannot be a key"],
    );
    let dynamic = "class A\n  @memoized\n  def total(ids) : Int\n    puts \"computing\"\n    1\n  \
                   end\nend\n";
    for args in ["[1, 2]", "(1, [2])"] {
        check_panic(
            &format!("# dynamic\n{dynamic}A.new.total({args})"),
            "",
            "@memoized",
            &["`total`", "`ids`", "no `hash`"],
        );
    }
    check_panic(
        &format!(
            "# dynamic\n{dynamic}a = A.new\na.total(nil)\na.total(1)\na.total(2.5)\na.total(\"a\")"
        ),
        "computing\ncomputing\ncomputing\n",
        "@memoized",
        &["`total`", "`ids`", "`Int`", "`String`"],
    );
}

#[test]
fn types_with_parameters() {
    let class = "class Box(T)\n  @memoized\n  def same(value : T) : T\n    puts \"computing\"\n    \
                 value\n  end\nend\n";
    check(
        &format!("{class}b = Box(Int).new\nputs b.same(1) + b.same(1)"),
        "computing\n2\n",
    );
    check_error(
        &format!("{class}Box(Array(Int)).new"),
        "Array(Int)",
        &["cannot be a key", "`T` is such a key"],
    );
}

// What is not remembered

#[test]
fn error() {
    let load = "tries : Int = 0\n@memoized\ndef load(id : Int) : Int raises NoConnection\n  puts \
                \"computing\"\n  tries += 1\n  raise NoConnection.new if tries == 1\n  5\nend\n";
    let main = class(
        load,
        "puts (a.load(1) rescue 0)\nputs (a.load(1) rescue 0)\nputs (a.load(1) rescue 0)",
    );
    check(
        &format!("error NoConnection\nend\n{main}"),
        "computing\n0\ncomputing\n5\n5\n",
    );
}

#[test]
fn recursion() {
    let fib = "calls : Int = 0\n@memoized\ndef fib(n : Int) : Int\n  calls += 1\n  if n < 2 then n \
               else fib(n - 1) + fib(n - 2) end\nend\n";
    check(
        &class(fib, "puts a.fib(80), a.calls"),
        "23416728348467685\n81\n",
    );
    let endless = "@memoized\ndef f(n : Int) : Int\n  f(n)\nend\n";
    check_panic(
        &class(endless, "a.f(1)"),
        "",
        "f(n)",
        &["recursion is too deep"],
    );
}

// Where it can be

#[test]
fn no_object_of_a_class() {
    let f = "@memoized\ndef f : Int\n  1\nend\n";
    for code in [
        f.to_string(),
        "class A\n@memoized\ndef self.f : Int\n1\nend\nend".into(),
        format!("struct A\n{f}end"),
        format!("module A\n{f}end"),
        format!("extend Int\n{f}end"),
    ] {
        check_error(&code, "@memoized", &["`f`", "in an object of a class"]);
    }
    let mixin = format!("mixin M\n{f}end\n");
    check(
        &format!("{mixin}class A\n  include M\nend\nputs A.new.f"),
        "1\n",
    );
    check_error(
        &format!("{mixin}struct Point\n  include M\nend"),
        "M",
        &["cannot be included here", "`f`", "struct `Point`"],
    );
}

#[test]
fn wrong_methods() {
    for (head, words) in [
        (
            "each_big(&block : Int -> nil) : Int",
            ["`&block`", "compares arguments"],
        ),
        (
            "sum(*parts : Int) : Int",
            ["`*parts`", "compares arguments"],
        ),
        ("log(text : String)", ["nothing to remember", "`log`"]),
        ("+(n : Int) : Int", ["operators", "setters"]),
        ("size=(n : Int)", ["operators", "setters"]),
    ] {
        check_error(&class(&memoized(head, "1"), ""), "@memoized", &words);
    }
    check_error(
        &class("@memoized(5)\ndef f : Int\n  1\nend", ""),
        "5",
        &["takes no arguments"],
    );
}

#[test]
fn own_decorator_with_this_name() {
    check_error(
        "decorator memoized\n  around do |call|\n  end\nend",
        "memoized",
        &["already exists", "choose another name"],
    );
}

// Together with others

#[test]
fn order_with_a_log() {
    let twice = "a.f\na.f";
    let f = memoized("f : Int", "1");
    let main = class(&format!("@logged\n{f}"), twice);
    check(&format!("{LOGGED}{main}"), "log\ncomputing\nlog\n");
    let main = class(&f.replace("def", "@logged\ndef"), twice);
    check(&format!("{LOGGED}{main}"), "log\ncomputing\n");
}

#[test]
fn child() {
    let child = |mark: &str| {
        format!(
            "class User\n  @memoized\n  def f : Int\n    puts \"User\"\n    1\n  end\nend\nclass \
             Admin < User\n  {mark}\n  def f : Int\n    puts \"Admin\"\n    super + 1\n  \
             end\nend\na = Admin.new\nputs a.f\nputs a.f"
        )
    };
    check(&child(""), "Admin\nUser\n2\nAdmin\n2\n");
    check(&child("@memoized"), "Admin\nUser\n2\n2\n");
}

#[test]
fn hidden_in_an_object() {
    check(
        &class(&memoized("f : Int", "1"), "a.f\nputs a, a == a"),
        "computing\nA(items: [])\ntrue\n",
    );
}

#[test]
fn condition_of_a_branch() {
    let main = "case 1\nin 1 if a.ok(2)\n  puts \"yes\"\nin _\n  puts \"no\"\nend";
    let ok = "@memoized\ndef ok(n : Int) : Bool\n  n == 2\nend";
    check(&class(ok, main), "yes\n");
}
