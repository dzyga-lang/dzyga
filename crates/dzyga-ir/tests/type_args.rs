//! `Type(T)`: a type as an argument.

use dzyga_ir::lower;
use dzyga_syntax::{Error, parse};

const START: &str = "\
class User
  include Json
  id : Int
end
class Admin < User
end
class Point
  x : Int
end
def none_of(type : Type(T)) : Array(T) forall T
  []
end
def pick(type : Type(T), a : T) : T forall T
  a
end
def load(text : String, type : Type(T)) : T raises JsonError forall T
  try JSON.parse(text, type)
end
def through(text : String, type : Type(T)) : T raises JsonError forall T
  try load(text, type)
end
";

const NOT_A_VALUE: &[&str] = &["`type` is a type, not a value"];
const WHOLE: &[&str] = &["`Type(T)` can only be the whole type of a parameter"];

/// The code after `START` has only these errors: the place and the words in the text.
#[track_caller]
fn wrong(code: &str, want: &[(&str, &[&str])]) {
    let source = format!("{START}{code}\n");
    let lowered = lower(&parse(&source).unwrap_or_else(|e| panic!("{code}\n{e:?}")));
    let errors: Vec<Error> = match lowered.program {
        Ok(_) => lowered.type_errors,
        Err(errors) => errors,
    };
    let is_same = errors.len() == want.len()
        && errors.iter().zip(want).all(|(error, (place, words))| {
            source[error.span.start..error.span.end] == **place
                && words.iter().all(|word| error.message.contains(word))
        });
    assert!(is_same, "{code}\nerrors: {errors:#?}");
}

#[track_caller]
fn fine(code: &str) {
    wrong(code, &[]);
}

/// The line stands in a function with `type : Type(T)`.
#[track_caller]
fn wrong_inside(line: &str, want: &[(&str, &[&str])]) {
    let code = format!("def f(text : String, type : Type(T)) forall T\n  {line}\nend");
    wrong(&code, want);
}

/// Scenario "Тип на месте параметра"
#[test]
fn type_as_an_argument() {
    fine(
        "x = none_of(Int)\ny = none_of(type: Array(String))\nz = none_of(User?)\n\
         a : Array(Int) = x\nb : Array(Array(String)) = y\nc : Array(User?) = z",
    );
    let words: &[&str] = &["`Int`", "`Array(Int)`"];
    wrong("x = none_of(Int)\ny : Int = x", &[("x", words)]);
}

/// Scenario "Тип главнее других аргументов"
#[test]
fn type_is_stronger_than_other_arguments() {
    fine("a : Float = pick(Float, 1)");
    fine("a = pick(User, Admin.new(id: 1))\nb : Array(User) = [a]");
    fine("def last(a : T, type : Type(T)) : T forall T\n  a\nend\na : Float = last(1, Float)");
    let words: &[&str] = &["`Int`", "`String`"];
    wrong("pick(Int, \"a\")", &[("\"a\"", words)]);
    let words: &[&str] = &["`Admin`", "`User`"];
    wrong("u = User.new(id: 1)\npick(Admin, u)", &[("u", words)]);
}

/// Scenario "Функция модуля и `def self.`"
#[test]
fn modules_and_classes() {
    let find = "find(type : Type(T), id : Int) : T? forall T\n    nil\n  end\nend";
    fine(&format!(
        "module Repo\n  def {find}\na : User? = Repo.find(User, 5)"
    ));
    fine(&format!(
        "class Repo\n  def self.{find}\na : User? = Repo.find(User, 5)"
    ));
    fine(&format!(
        "class Repo\n  def {find}\na : User? = Repo.new.find(User, 5)"
    ));
}

/// Scenario "Значение вместо типа"
#[test]
fn value_instead_of_a_type() {
    let words: &[&str] = &["a type is needed here"];
    wrong("none_of(5)", &[("5", words)]);
    wrong("none_of(User.new(id: 1))", &[("User.new(id: 1)", words)]);
    wrong("n = 4\nnone_of(n)", &[("n", words)]);
    wrong("none_of(nil)", &[("nil", words)]);
}

/// Scenario "Опечатка в типе"
#[test]
fn unknown_type() {
    wrong(
        "none_of(Usr)",
        &[("Usr", &["`Usr`", "maybe you meant `User`"])],
    );
    wrong("none_of(Array(Usr))", &[("Usr", &["`Usr`", "`User`"])]);
}

/// Scenario "Тип вместо значения"
#[test]
fn type_instead_of_a_value() {
    let words: &[&str] = &["`User` is a class, not a value"];
    wrong("def f(x : Int)\nend\nf(User)", &[("User", words)]);
}

/// Scenario "Передать дальше"
#[test]
fn passed_on() {
    fine("def all_of(type : Type(T)) : Array(Array(T)) forall T\n  [none_of(type)]\nend");
    fine("def deep(type : Type(T)) : Array(Array(T)) forall T\n  none_of(Array(T))\nend");
    let words: &[&str] = &["`T`", "`type : Type(T)`"];
    wrong(
        "def f(one : T) : Array(T) forall T\n  none_of(T)\nend",
        &[("T", words)],
    );
}

/// Scenario "Не значение"
#[test]
fn not_a_value() {
    for line in ["puts type", "x = type", "[type]", "type.table", "type[0]"] {
        wrong_inside(line, &[("type", NOT_A_VALUE)]);
    }
    wrong_inside(
        "type == type",
        &[("type", NOT_A_VALUE), ("type", NOT_A_VALUE)],
    );
    wrong_inside("puts \"#{type}\"", &[("type", NOT_A_VALUE)]);
    wrong_inside("[1].each { |x| puts type }", &[("type", NOT_A_VALUE)]);
    wrong_inside("f = ->() { type }", &[("type", NOT_A_VALUE)]);
}

/// Scenario "Не то место"
#[test]
fn wrong_place() {
    wrong("class A(T)\n  kind : Type(T)\nend", &[("Type(T)", WHOLE)]);
    wrong(
        "def f(x : T) : Type(T) forall T\nend",
        &[("Type(T)", WHOLE)],
    );
    wrong(
        "def f(x : Array(Type(T))) forall T\nend",
        &[("Type(T)", WHOLE)],
    );
    wrong(
        "def f(x : T, &block : Type(T) -> Int) forall T\nend",
        &[("Type(T)", WHOLE)],
    );
    wrong(
        "def f(*types : Type(T)) forall T\nend",
        &[("Type(T)", WHOLE)],
    );
    wrong("x : Type(Int)? = nil", &[("Type(Int)", WHOLE)]);
    let actor = "actor Acc\n  def f(type : Type(T)) forall T\n  end\nend";
    wrong(actor, &[("Type(T)", &["a method of an actor"])]);
    let default = "def f(type : Type(T) = 5) forall T\nend";
    wrong(default, &[("Type(T)", &["cannot have a default value"])]);
}

/// Scenario "Не параметр `forall`"
#[test]
fn only_a_parameter_of_forall() {
    let words: &[&str] = &["a parameter from `forall`"];
    wrong("def f(t : Type(User))\nend", &[("Type(User)", words)]);
    wrong(
        "class Stock(T)\n  def f(t : Type(T))\n  end\nend",
        &[("Type(T)", words)],
    );
}

/// Scenario "Занятое имя `Type`"
#[test]
fn taken_name() {
    wrong(
        "class Type\nend",
        &[("Type", &["`Type` is a built-in type"])],
    );
    wrong(
        "struct Type(T)\n  a : T\nend",
        &[("Type", &["`Type` is a built-in type"])],
    );
}

/// Scenario "Тип без JSON"
#[test]
fn type_without_json() {
    let words: &[&str] = &["`Point` has no JSON"];
    wrong("load!(\"\", Point)", &[("load!(\"\", Point)", words)]);
    wrong("through!(\"\", Point)", &[("through!(\"\", Point)", words)]);
    wrong(
        "load!(\"\", Array(Point?))",
        &[("load!(\"\", Array(Point?))", words)],
    );
    let keys: &[&str] = &["keys in JSON are strings"];
    wrong(
        "load!(\"\", Hash(Int, Int))",
        &[("load!(\"\", Hash(Int, Int))", keys)],
    );
    fine("load!(\"\", User)\nthrough!(\"\", Hash(String, Array(User)))");
}

/// A subclass reads the type from JSON, and the call sees only its parent.
#[test]
fn json_only_in_a_subclass() {
    let read = "  def read(text : String, type : Type(T)) : T? raises JsonError forall T\n";
    let code = format!(
        "class Base\n{read}    nil\n  end\nend\nclass Child < Base\n{read}    \
         try JSON.parse(text, type)\n  end\nend\nb : Base = Child.new\n"
    );
    fine(&format!("{code}b.read!(\"\", User)"));
    let words: &[&str] = &["`Point` has no JSON"];
    wrong(
        &format!("{code}b.read!(\"\", Point)"),
        &[("b.read!(\"\", Point)", words)],
    );
}

/// Scenario "Без `Type(T)`"
#[test]
fn json_without_a_type() {
    let code = "def l(text : String, one : T) : Array(T) raises JsonError forall T\n  \
                try JSON.parse(text, Array(T))\nend";
    wrong(code, &[("T", &["`T`", "add a parameter `type : Type(T)`"])]);
}
