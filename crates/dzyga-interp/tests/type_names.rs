//! `type Rows = Hash(String, Array(Row))`: a second name of a type.

mod common;

use common::check;
use dzyga_ir::lower;
use dzyga_syntax::parse;

const ROWS: &str = "type Rows = Array(Int)\n";
const PAIRS: &str = "type Pairs(T) = Array((T, T))\n";
const ORDER: &str = "struct OrderId(Int)\ntype Code = OrderId\n";
const SHOP: &str = "module Shop\n  class User\n    name : String\n    class Address\n      \
                    city : String\n    end\n    def self.guest : User\n      \
                    User.new(name: \"guest\")\n    end\n  end\n  error Lost\n  end\nend\n";
const STACK: &str = "class Stack(T)\n  items : Array(T) = []\n  def push(x : T)\n    items << x\n  \
                     end\nend\ntype Ints = Stack(Int)\n";

/// Every error of the program: its place in the text and the message.
fn errors(source: &str) -> Vec<(String, String)> {
    let errors = match parse(source) {
        Err(errors) => errors,
        Ok(body) => {
            let lowered = lower(&body);
            lowered.program.err().unwrap_or(lowered.type_errors)
        }
    };
    let place = |error: &dzyga_syntax::Error| source[error.span.start..error.span.end].to_string();
    let errors = errors.iter();
    let errors = errors.map(|error| (place(error), dzyga_syntax::plain_names(&error.message)));
    errors
        .map(|(place, message)| (place, message.to_string()))
        .collect()
}

/// There is only one error, it is at `place` and has all these `words`.
#[track_caller]
fn wrong(source: &str, place: &str, words: &[&str]) {
    let errors = errors(source);
    let [(at, message)] = &errors[..] else {
        panic!("{source}: {errors:?}");
    };
    assert_eq!(at, place, "{source}: {message}");
    for word in words {
        assert!(message.contains(word), "{source}: {message}");
    }
}

// Declaring

#[test]
fn declaration() {
    check(
        "type Rows = Hash(String, Array(Int))\ndef total(rows : Rows) : Int\n  \
         rows.values.flat_map { |x| x }.sum\nend\nputs total({\"a\" => [5]})",
        "5\n",
    );
    check(
        "type Rows =\n  Array(Int)\nrows : Rows = [1]\nputs rows",
        "[1]\n",
    );
}

#[test]
fn usual_name() {
    check(
        "class User\nend\nstruct Kind\n  type : String\nend\n\
         def name(type : Type(T)) : Int forall T\n  1\nend\ndef type(x : Int) : Int\n  x\nend\n\
         puts name(User)\nputs type(3)\ntype = 5\nputs type, Kind.new(type: \"a\").type",
        "1\n3\n5\na\n",
    );
    let errors = errors("def type(x : Type(T)) forall T\nend\nclass User\nend\ntype User\n");
    assert_eq!(errors, []);
}

#[test]
fn wrong_place() {
    for around in [
        "def f\n  type Rows = Array(Int)\nend",
        "if true\n  type Rows = Array(Int)\nend",
        "mixin A\n  type Rows = Array(Int)\nend",
        "enum A\n  one\n  type Rows = Array(Int)\nend",
        "[1].each do |x|\n  type Rows = Array(Int)\nend",
    ] {
        wrong(around, "type", &[]);
    }
}

#[test]
fn small_letter() {
    wrong("type rows = Array(Int)", "rows", &["`type Rows = "]);
}

#[test]
fn several_types() {
    wrong("type Id = Int | String", "|", &["`enum Id`"]);
}

// The same type

#[test]
fn there_and_back() {
    check(
        &format!(
            "{ROWS}a : Rows = [1]\nb : Array(Int) = a\ndef size(rows : Rows) : Int\n  \
             rows.size\nend\nputs size(b), a, a == b\ndbg a"
        ),
        "1\n[1]\ntrue\n",
    );
}

#[test]
fn every_place_of_a_type() {
    check(
        &format!(
            "{ROWS}type Text = String\ntype Maybe = Int?\n\
             class Box\n  rows : Rows\n  lazy more : Rows = [2]\nend\n\
             enum Answer\n  some(rows : Rows)\n  none\nend\n\
             LIMITS : Rows = [3]\n\
             def all(*parts : Rows) : Array(Rows)\n  parts\nend\n\
             def fill(rows : borrow mut Rows)\n  rows << 9\nend\n\
             def pick(text : Text = \"a\") : Maybe\n  text == \"a\" ? 1 : nil\nend\n\
             show = ->(rows : Rows) {{ rows.size }}\n\
             box = Box.new(rows: [1])\nputs box.rows, box.more, LIMITS, all([1], [2]).size\n\
             rows : Rows = []\nfill(rows)\nputs rows, pick, show.call([1, 2])\n\
             answer : Answer = Answer.some([4])\ncase answer\nin :some(rows) then puts rows\n\
             in :none then puts 0\nend"
        ),
        "[1]\n[2]\n[3]\n2\n[9]\n1\n2\n[4]\n",
    );
}

#[test]
fn block_and_lambda() {
    check(
        "type Handler = Int -> Int\ndef run(&block : Handler) : Int\n  block.call(1)\nend\n\
         class Box\n  handler : Handler\nend\nputs run { |x| x + 1 }\n\
         box = Box.new(handler: ->(x : Int) { x * 2 })\nputs box.handler.call(4)",
        "2\n8\n",
    );
    wrong(
        "type Handler = Int -> Int\ndef run(&block : Handler) : Int\n  block.call(1)\nend\n\
         run { |x| x.size }",
        "x.size",
        &["`Int`"],
    );
}

#[test]
fn error_after_raises() {
    check(
        &format!(
            "{SHOP}type Lost = Shop::Lost\ndef f raises Lost\n  raise Lost\nend\nbegin\n  f\n\
             rescue e : Lost\n  puts \"caught\"\nend"
        ),
        "caught\n",
    );
    wrong(
        &format!("{ROWS}def f raises Rows\nend"),
        "Rows",
        &[
            "second name of `Array(Int)`",
            "a valid error name is needed here",
        ],
    );
}

#[test]
fn struct_inside_itself() {
    let errors = errors("struct Item\n  pair : Pair\nend\ntype Pair = (Item, Item)");
    assert!(
        errors[0].1.contains("struct `Item` ends up inside itself"),
        "{errors:?}"
    );
}

#[test]
fn json() {
    check(
        "type Names = Array(String)\nstruct User\n  include Json\n  names : Names\nend\n\
         user = User.new(names: [\"a\"])\nputs user.to_json\n\
         puts JSON.parse(\"{\\\"names\\\":[\\\"b\\\"]}\", User).names",
        "{\"names\":[\"a\"]}\n[\"b\"]\n",
    );
}

#[test]
fn messages_of_actors() {
    check(
        &format!(
            "{ROWS}actor Counter\n  rows : Rows = []\n  def add(more : Rows) : Rows\n    \
             self.rows = more\n    rows\n  end\nend\ntype Tally = Counter\n\
             counter = Tally.spawn\nputs counter.add([1, 2])"
        ),
        "[1, 2]\n",
    );
}

#[test]
fn shared_table() {
    check(
        &format!(
            "type Name = String\n{ROWS}shared Lists : Table(Name, Rows)\nLists[\"a\"] = [1]\n\
             puts Lists[\"a\"]"
        ),
        "[1]\n",
    );
}

#[test]
fn key_and_sorting() {
    check(
        "type Point = (Int, Int)\nnames : Hash(Point, String) = {(1, 2) => \"a\"}\n\
         puts names[(1, 2)]",
        "a\n",
    );
    wrong(
        "type Act = Int -> Int\nnames : Hash(Act, String) = {}",
        "Act",
        &["Int -> Int"],
    );
}

// Where it is visible

#[test]
fn module_and_class() {
    check(
        "module Shop\n  class Row\n    n : Int\n  end\n  type Rows = Array(Row)\nend\n\
         class Row\nend\ndef show(rows : Shop::Rows) : Int\n  rows[0].n\nend\n\
         def top(rows : ::Shop::Rows) : Int\n  rows.size\nend\n\
         puts show([Shop::Row.new(n: 5)]), top([])",
        "5\n0\n",
    );
    check(
        "class Base\n  type Rows = Array(Int)\n  LIMIT : Rows = [1]\nend\nclass Late < Base\n  \
         def rows : Rows\n    [2]\n  end\nend\nmodule Own\n  type Rows = String\n  \
         def text(x : Rows) : Rows\n    x\n  end\nend\nrows : Base::Rows = Late.new.rows\n\
         puts rows, Base::LIMIT, Own.text(\"a\")",
        "[2]\n[1]\na\n",
    );
}

#[test]
fn types_inside_the_type() {
    check(
        &format!(
            "{SHOP}type Member = Shop::User\ntype Home = Member::Address\n\
             home : Member::Address = Home.new(city: \"Kyiv\")\n\
             puts home.city, Member::Address.new(city: \"Lviv\").city"
        ),
        "Kyiv\nLviv\n",
    );
    wrong(
        &format!("{ROWS}x : Rows::Item = 5"),
        "Rows::Item",
        &["`Rows` is a second name of `Array(Int)`"],
    );
}

#[test]
fn taken_name() {
    for (more, place) in [
        ("class Rows\nend", "Rows"),
        ("type Rows = String", "Rows"),
        ("Rows = 5", "Rows"),
        ("module Rows\nend", "Rows"),
        ("enum Rows\n  a\nend", "Rows"),
    ] {
        wrong(&format!("{ROWS}{more}"), place, &["`Rows` ", "already"]);
    }
    wrong("type Int = String", "Int", &["built-in type"]);
}

// Parameters

#[test]
fn with_a_parameter() {
    check(
        &format!(
            "{PAIRS}def first(pairs : Pairs(T)) : Array(T) forall T\n  pairs.map {{ |(a, b)| a }}\n\
             end\nputs first([(1, 2)])\nx : Pairs(Pairs(Int)) = [([(1, 2)], [])]\nputs x"
        ),
        "[1]\n[([(1, 2)], [])]\n",
    );
    check(
        "type By(K) = Hash(K, Int)\ntype Names = By(String)\nx : Names = {\"a\" => 1}\nputs x",
        "{\"a\" => 1}\n",
    );
}

#[test]
fn wrong_number_of_types() {
    let taking = |ty: &str| format!("{PAIRS}{ROWS}def f(x : {ty})\nend");
    for ty in ["Pairs", "Pairs(Int, Int)"] {
        wrong(&taking(ty), ty, &["`Pairs` needs 1 type"]);
    }
    let words = ["`Rows` has no types in parentheses"];
    wrong(&taking("Rows(Int)"), "Rows(Int)", &words);
}

#[test]
fn wrong_parameters() {
    wrong("type Pairs(Int) = Array(Int)", "Int", &["type `Int`"]);
    let twice = "`T` is already in the parentheses";
    wrong("type Two(T, T) = Array(T)", "T", &[twice]);
    wrong("type List = Array(T)", "T", &["`type List(T)`"]);
    let inside = "class Box(T)\n  type List = Array(T)\nend";
    wrong(inside, "T", &["`type List(T)`"]);
}

// Circles and wrong names

#[test]
fn name_of_a_name() {
    check(
        &format!("type Table = Rows\n{ROWS}x : Table = [1]\ny : Rows = x\nputs y"),
        "[1]\n",
    );
}

#[test]
fn circles() {
    let words = ["`struct Tree(Array(Tree))`"];
    wrong("type Tree = Array(Tree)\nx : Tree = []", "Tree", &words);
    let full = ["inside itself", "write the full type"];
    wrong("type A = B\ntype B = A", "A", &full);
    wrong("type A = A", "A", &full);
    wrong("type Tree(T) = Array(Tree(T))", "Tree", &["a `class`"]);
}

#[test]
fn unknown_type() {
    let uses = "def a(rows : Rows)\nend\ndef b(rows : Rows)\nend\nRows.new\n";
    let words = ["there is no type `Rwo`"];
    wrong(&format!("type Rows = Array(Rwo)\n{uses}"), "Rwo", &words);
    wrong("type Rows = Array(Rwo)", "Rwo", &words);
    wrong("module A\nend\ntype B = A", "A", &["is a module"]);
    wrong("type B = Array", "Array", &["`Array` needs the type"]);
    wrong("type B = Type(Int)", "Type(Int)", &["`Type(T)`"]);
}

#[test]
fn too_big() {
    let mut source = "type A0 = Int\n".to_string();
    for i in 1..60 {
        source += &format!("type A{i} = (A{0}, A{0})\n", i - 1);
    }
    let errors_of = errors(&source);
    assert!(errors_of[0].1.contains("is too big"), "{errors_of:?}");
    assert_eq!(errors_of.len(), 1);
    let twice = "type Two(T) = (T, T)\n";
    let ty = format!("{}Int{}", "Two(".repeat(40), ")".repeat(40));
    let errors_of = errors(&format!("{twice}def f(x : {ty})\nend"));
    assert!(errors_of[0].1.contains("is too big"), "{errors_of:?}");
    // From the last to the first.
    let mut source = String::new();
    for i in (1..5000).rev() {
        source += &format!("type A{i} = A{}\n", i - 1);
    }
    let errors_of = errors(&(source + "type A0 = Int\n"));
    assert!(errors_of[0].1.contains("is too big"), "{errors_of:?}");
}

// In the code

#[test]
fn creating() {
    check(
        &format!(
            "{SHOP}{STACK}{ORDER}type Member = Shop::User\n\
             puts Member.new(name: \"Anya\").name, Member.guest.name\n\
             ints = Ints.new\nints.push(3)\nputs ints.items, Code.new(5)\ndbg Code.new(5)"
        ),
        "Anya\nguest\n[3]\n5\n",
    );
}

#[test]
fn type_as_an_argument() {
    check(
        &format!(
            "{ROWS}def load(text : String, type : Type(T)) : T raises JsonError forall T\n  \
             JSON.parse(text, type)\nend\n\
             puts JSON.parse(\"[1]\", Rows), load(\"[2]\", Rows), load(\"[3]\", type: Rows)\n\
             x : Dynamic = [4]\nputs x.as(Rows)"
        ),
        "[1]\n[2]\n[3]\n[4]\n",
    );
}

#[test]
fn branches() {
    check(
        &format!(
            "{ORDER}class Animal\nend\nclass Dog < Animal\nend\ntype Pet = Dog\n\
             case Code.new(2)\nin Code(n) then puts n\nend\nanimal : Animal = Dog.new\n\
             case animal\nin d : Pet then puts \"dog\"\nin _ then puts \"other\"\nend"
        ),
        "2\ndog\n",
    );
    wrong(
        &format!("{ROWS}case [1]\nin x : Rows then puts 1\nend"),
        "Rows",
        &["`Rows` is a second name of `Array(Int)`"],
    );
}

#[test]
fn parent_and_mixin() {
    check(
        &format!(
            "{STACK}class More < Ints\n  def first : Int?\n    items.first\n  end\nend\n\
             mixin Named\n  def name : String\n    \"named\"\n  end\nend\ntype Called = Named\n\
             class Cat\n  include Called\nend\nmore = More.new\nmore.push(5)\n\
             puts more.first, Cat.new.name"
        ),
        "5\nnamed\n",
    );
    wrong(
        &format!("{ROWS}class A < Rows\nend"),
        "Rows",
        &["`Rows` is a second name of `Array(Int)`"],
    );
    wrong(
        &format!("{ORDER}extend Code\n  def x : Int\n    1\n  end\nend"),
        "Code",
        &["second name", "`extend`"],
    );
}

#[test]
fn hash_has_no_new() {
    let ty = "Hash(String, Int)";
    let errors_of = |source: &str| -> Vec<String> {
        let errors = errors(source).into_iter();
        errors.map(|(_, message)| message).collect()
    };
    assert_eq!(
        errors_of(&format!("type Rows = {ty}\nRows.new")),
        errors_of(&format!("{ty}.new"))
    );
    for ty in ["Int?", "(Int, Int)", "Int -> Int"] {
        let words = ["is a type, not a value"];
        wrong(&format!("type Rows = {ty}\nRows.new"), "Rows", &words);
        wrong(&format!("type Rows = {ty}\nputs Rows"), "Rows", &words);
    }
    wrong(&format!("{PAIRS}Pairs.new"), "Pairs", &["needs 1 type"]);
}

// In errors

#[test]
fn both_names() {
    wrong(
        "type Rows = Hash(String, Int)\ndef f(rows : Rows)\nend\nf(5)",
        "5",
        &["`Rows`", "`Hash(String, Int)`", "`Int`"],
    );
    let words = ["`Pairs(Int)`", "`Array((Int, Int))`"];
    wrong(&format!("{PAIRS}x : Pairs(Int) = 5"), "5", &words);
}

#[test]
fn plain_type() {
    let errors = errors("type Id = Int\ndef f(id : Id)\nend\nf(\"a\")");
    assert_eq!(
        errors[0].1, "expected `Int`, but this is `String`",
        "{errors:?}"
    );
    let source = format!("{SHOP}type Member = Shop::User\nx : Member = 5");
    wrong(&source, "5", &["`Shop::User`"]);
}
