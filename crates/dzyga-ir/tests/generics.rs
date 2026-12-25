//! Types with parameters: `class Stack(T)`, `Stack(Int).new` and `forall T`.

use dzyga_ir::{Console, lower, lower_files};
use dzyga_syntax::{Error, Sources, parse, parse_one, parse_part};

const START: &str = "\
class Animal
end
class Dog < Animal
end
class User
end
class Admin < User
end
enum Status
  ok
  bad
end
class Stack(T)
  private items : Array(T) = []
  def push(item : T)
    items << item
  end
  def top : T?
    items.last
  end
  def all : Array(T)
    items
  end
  def self.load : Stack(T)
    new
  end
end
class Names < Stack(String)
end
class Named(T) < Stack(T)
end
struct Pair(A, B)
  left : A
  right : B
  def swap : Pair(B, A)
    Pair(B, A).new(left: right, right: left)
  end
end
class Box(T)
  value : T
end
class Counter(T)
  counts : Hash(T, Int) = {}
end
enum Option(T)
  none
  some(value : T)
end
def second(items : Array(T)) : T? forall T
  items[1]
end
def convert(items : Array(T), &block : T -> U) : Array(U) forall T, U
  result : Array(U) = []
  try items.each { |item| result << (try block.call(item)) }
  result
end
def pick(a : T, b : T) : T forall T
  a
end
def put(items : Array(T), x : T) forall T
end
def apply(f : T -> U, x : T) : U forall T, U
  f.call(x)
end
def none : Array(T) forall T
  []
end
def uniq(items : Array(T)) : Array(T) forall T
  seen : Set(T) = Set[]
  items
end
def again(items : Array(U)) : Array(U) forall U
  uniq(items)
end
def animals(stack : Stack(Animal))
end
def names(stack : Stack(String))
end
def show(option : Option(Int))
end
status : Status = :ok
dogs : Array(Dog) = []
nums : Array(Int) = [1]
";

type Found = Vec<(String, String)>;

fn found(source: &str) -> Found {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{e:?}")));
    let text = |e: Error| (source[e.span.start..e.span.end].to_string(), e.message);
    if let Err(e) = lowered.program {
        return e.into_iter().map(text).collect();
    }
    lowered.type_errors.into_iter().map(text).collect()
}

#[track_caller]
fn same_errors(got: &Found, want: &[(&str, &[&str])], code: &str) {
    let is_same = got.len() == want.len()
        && got.iter().zip(want).all(|((place, text), (at, words))| {
            place == at && words.iter().all(|word| text.contains(word))
        });
    assert!(is_same, "{code}\nerrors: {got:#?}");
}

/// The code after `START` has only these errors: the place and the words in the text.
#[track_caller]
fn wrong(code: &str, want: &[(&str, &[&str])]) {
    same_errors(&found(&format!("{START}{code}\n")), want, code);
}

#[track_caller]
fn fine(code: &str) {
    wrong(code, &[]);
}

/// The same for a whole program.
#[track_caller]
fn wrong_alone(code: &str, want: &[(&str, &[&str])]) {
    same_errors(&found(code), want, code);
}

/// The lines are in a method of `class Stack(T)`.
#[track_caller]
fn wrong_inside(line: &str, want: &[(&str, &[&str])]) {
    let code = format!(
        "class Stack(T)\n  private items : Array(T) = []\n  def f(item : T, maybe : T?)\n    {line}\n  end\nend\n"
    );
    wrong_alone(&code, want);
}

#[test]
fn symbol_waits_for_other_arguments() {
    let get = "def get(o : Option(T), other : T) : T forall T\n  other\nend\n";
    let one = "def one(o : Option(T)) : Int forall T\n  1\nend\n";
    let maybe = "def maybe(o : Option(T)?, other : T) : T forall T\n  other\nend\n";
    fine(&format!("{get}a : Int = get(:none, 5)"));
    fine(&format!("{get}a : String = get(:none, \"a\")"));
    fine(&format!("{get}a : Int = get(other: 5, o: :none)"));
    fine(&format!("{get}a : Int = get(dbg(:none), 5)"));
    fine(&format!("{maybe}a : Int = maybe(:none, 5)"));
    fine(&format!("{one}one(Option(Int).none)"));
    let words: &[&str] = &["`:none`", "`Option(Int).none`"];
    wrong(&format!("{one}one(:none)"), &[(":none", words)]);
    wrong(&format!("{one}one(dbg(:none))"), &[("dbg(:none)", words)]);
}

#[test]
fn the_beginning_has_no_errors() {
    fine("");
}

#[test]
fn how_many_types_are_in_parentheses() {
    let need: &[&str] = &["`Pair`", "2", "`Pair(Int, String)`"];
    wrong("x : Pair(Int) = nil", &[("Pair(Int)", need)]);
    wrong("x : Pair = nil", &[("Pair", need)]);
    wrong(
        "x : User(Int) = nil",
        &[("User(Int)", &["`User`", "no types"])],
    );
    wrong("x : Stack = nil", &[("Stack", &["1 type", "`Stack(Int)`"])]);
    wrong("x : Option = nil", &[("Option", &["`Option(Int)`"])]);
    wrong("x : Stack(Nope)? = nil", &[("Nope", &["no type `Nope`"])]);
    wrong("User(Int).new", &[("User(Int)", &["`User`", "no types"])]);
}

#[test]
fn a_parameter_has_a_free_name() {
    wrong_alone("class Box(T, T)\nend\n", &[("T", &["already"])]);
    wrong_alone(
        "class User\nend\nclass Box(User)\nend\n",
        &[("User", &["already a type `User`"])],
    );
    wrong_alone(
        "struct Box(Int)\nend\n",
        &[("Int", &["already a type `Int`"])],
    );
    wrong_alone("enum Box(Box)\n  a\nend\n", &[("Box", &["already"])]);
}

#[test]
fn a_parameter_is_not_visible_in_a_constant_and_a_nested_class() {
    wrong_alone(
        "class Stack(T)\n  EMPTY : Array(T) = []\nend\n",
        &[("T", &["constant is one for all `Stack`"])],
    );
    wrong_alone(
        "class Stack(T)\n  class Node\n    value : T\n  end\nend\n",
        &[("T", &["`Stack`", "nested class"])],
    );
}

#[test]
fn a_type_is_given_to_new() {
    let start = "stack = Stack(Int).new\n";
    wrong(
        &format!("{start}stack.push(\"a\")"),
        &[("\"a\"", &["`Int`", "`String`"])],
    );
    fine(&format!("{start}stack.push(1)\nn = (stack.top ?? 0) + 1"));
    wrong(
        &format!("{start}s : String = stack.top ?? 1"),
        &[("stack.top ?? 1", &["`String`", "`Int`"])],
    );
    wrong("Stack.new", &[("Stack", &["`Stack(Int).new`"])]);
    wrong(
        "Pair.new(left: 1, right: 2)",
        &[("Pair", &["`Pair(Int, String).new`"])],
    );
    wrong("Option.none", &[("Option", &["`Option(Int).none`"])]);
    fine("s : Stack(Int) = Stack(Int).load");
    wrong(
        "s : Stack(String) = Stack(Int).load",
        &[("Stack(Int).load", &["`Stack(String)`", "`Stack(Int)`"])],
    );
    fine("o : Option(Int) = Option(Int).some(5)");
    wrong(
        "Option(Int).some(\"a\")",
        &[("\"a\"", &["`Int`", "`String`"])],
    );
    fine("show(:none)\nshow(Option(Int).some(4))");
    wrong(
        "show(Option(String).none)",
        &[(
            "Option(String).none",
            &["`Option(Int)`", "`Option(String)`"],
        )],
    );
    fine("p = Pair(Int, String).new(left: 1, right: \"a\")\nn : Int = p.swap.right");
    wrong(
        "p = Pair(Int, String).new(left: 1, right: \"a\")\nn : Int = p.swap.left",
        &[("p.swap.left", &["`Int`", "`String`"])],
    );
}

#[test]
fn a_type_with_parameters_fits_only_the_same() {
    wrong(
        "animals(Stack(Dog).new)",
        &[("Stack(Dog).new", &["`Stack(Animal)`", "`Stack(Dog)`"])],
    );
    fine("names(Names.new)\nnames(Named(String).new)");
    wrong(
        "names(Named(Int).new)",
        &[("Named(Int).new", &["`Stack(String)`", "`Named(Int)`"])],
    );
}

#[test]
fn a_parent_gets_types() {
    let stack = "class Stack(T)\n  def push(item : T)\n  end\nend\n";
    wrong_alone(
        &format!("{stack}class Names < Stack\nend\n"),
        &[("Stack", &["`Stack(Int)`"])],
    );
    wrong_alone(
        &format!("{stack}class Names < Stack(Nope)\nend\n"),
        &[("Nope", &["no type"])],
    );
    let names =
        |ty| format!("{stack}class Names < Stack(String)\n  def push(item : {ty})\n  end\nend\n");
    wrong_alone(&names("String"), &[]);
    wrong_alone(
        &names("Int"),
        &[("Int", &["`item`", "item : T", "`T` is `String`"])],
    );
    let named = |ty| {
        format!("{stack}class Named(U) < Stack(Array(U))\n  def push(item : {ty})\n  end\nend\n")
    };
    wrong_alone(&named("Array(U)"), &[]);
    wrong_alone(&named("U"), &[("U", &["`T` is `Array(U)`"])]);
    // Names of parameters may be the same.
    let same = |ty| {
        format!("{stack}class Named(T) < Stack(Array(T))\n  def push(item : {ty})\n  end\nend\n")
    };
    wrong_alone(&same("Array(T)"), &[]);
    wrong_alone(&same("T"), &[("T", &["`T` is `Array(T)`"])]);
}

#[test]
fn a_parent_method_knows_the_type_of_the_subclass() {
    fine("s : String? = Names.new.top");
    wrong("Names.new.push(1)", &[("1", &["`String`", "`Int`"])]);
    let code = "class Last < Named(Int)\n  def f : Int?\n    top\n  end\n  def g : String?\n    top\n  end\nend";
    wrong(code, &[("top", &["`String?`", "`Int?`"])]);
    let code =
        "class Loud < Stack(Int)\n  def push(item : Int)\n    super(\"a\")\n    super\n  end\nend";
    wrong(code, &[("\"a\"", &["`Int`", "`String`"])]);
}

#[test]
fn any_type_has_no_methods() {
    wrong_inside(
        "items[0].size",
        &[("items[0].size", &["`T`", "any type", "`size`"])],
    );
    wrong_inside("items[0] + 1", &[("items[0] + 1", &["`T`", "any type"])]);
    wrong_inside("items.sum", &[("items.sum", &["`T`", "any type"])]);
    wrong_inside("items.sort", &[("items.sort", &["`T`", "any type"])]);
    wrong_inside("-item", &[("-item", &["`T`", "any type"])]);
    wrong_inside("item < item", &[("item < item", &["`T`", "any type"])]);
    wrong_inside("1 if items[0]", &[("items[0]", &["`T`", "any type"])]);
    wrong_inside("item[0]", &[("item[0]", &["`T`"])]);
    wrong_inside("item == 1", &[("item == 1", &["`T`", "`Int`"])]);
    wrong_inside("items << 5", &[("5", &["`T`", "`Int`"])]);
}

#[test]
fn what_any_type_has() {
    for line in [
        "items[0] == items[1]",
        "items[0] != item",
        "puts items[0]",
        "puts \"#{items[0]}\"",
        "items.include?(item)",
        "item.to_s.size + item.hash",
        "[item, items[0]].size",
        "maybe == nil",
        "maybe == item",
        "x : T = maybe ?? item",
        "f(item, nil)",
        "f(item, item)",
    ] {
        wrong_inside(line, &[]);
    }
}

#[test]
fn a_condition_with_nil_or_any_type() {
    let any: &[&str] = &["`T?`", "`items.last != nil`"];
    wrong_inside("1 if items.last", &[("items.last", any)]);
    wrong_inside("1 if items.last != nil", &[]);
    wrong_inside("while maybe\n    end", &[("maybe", &["`maybe != nil`"])]);
    wrong_inside("return if maybe == nil\n    x : T = maybe", &[]);
}

#[test]
fn a_key_is_checked_where_the_type_is_given() {
    wrong(
        "Counter(Array(Int)).new",
        &[("Array(Int)", &["`Array(Int)`", "key"])],
    );
    fine("Counter(String).new");
    wrong(
        "x : Counter(Array(Int))? = nil",
        &[("Array(Int)", &["`Array(Int)`", "key"])],
    );
    let bad: &[&str] = &["`Array(Int)`", "key"];
    wrong("uniq([[1], [1]])", &[("uniq([[1], [1]])", bad)]);
    fine("uniq([1, 1])");
    wrong("again([[1], [1]])", &[("again([[1], [1]])", bad)]);
    wrong(
        "class Lists < Counter(Array(Int))\nend",
        &[("Array(Int)", bad)],
    );
    wrong(
        "class Count(U)\n  inner : Counter(U) = Counter(U).new\nend\nCount(Array(Int)).new",
        &[("Array(Int)", bad)],
    );
    wrong(
        "def code(x : T) : Int forall T\n  x.hash\nend\ncode([1])",
        &[("code([1])", bad)],
    );
    wrong(
        "def count(x : T) : Int forall T\n  {x => 1}.size\nend\ncount([1])",
        &[("count([1])", bad)],
    );
}

#[test]
fn types_are_found_by_arguments() {
    wrong(
        "x : String = second([1, 2]) ?? 0",
        &[("second([1, 2]) ?? 0", &["`String`", "`Int`"])],
    );
    wrong(
        "convert([1]) { |n| \"a\" }.sum",
        &[("convert([1]) { |n| \"a\" }.sum", &["`sum`", "`String`"])],
    );
    fine("x : Int = convert([1]) { |n| n + 1 }.sum");
    wrong(
        "convert([\"a\"]) { |s| s + 1 }",
        &[("s + 1", &["`String`"])],
    );
}

#[test]
fn arguments_give_one_type() {
    wrong("pick(1, \"a\")", &[("1", &["`T`", "`Int`", "`String`"])]);
    fine("u : User = pick(Admin.new, User.new)");
    fine("u : User = pick(User.new, Admin.new)");
    wrong(
        "a : Admin = pick(Admin.new, User.new)",
        &[("pick(Admin.new, User.new)", &["`Admin`", "`User`"])],
    );
    fine("x : Float = pick(1.5, 2)");
    fine("x : Float = pick(2, 1.5)");
    fine("x : Int = pick(1, 2)");
    fine("x : Int? = pick(1, nil)");
}

#[test]
fn an_array_does_not_become_wider() {
    wrong(
        "put(dogs, Animal.new)",
        &[("Animal.new", &["`T` is `Dog`", "`Animal`"])],
    );
    wrong("put(nums, nil)", &[("nil", &["`Int`", "`nil`"])]);
    fine("put([Animal.new], Dog.new)");
}

#[test]
fn a_lambda_and_a_symbol_wait() {
    fine("n : Int = apply(->(x) { x + 1 }, 2)");
    fine("s : Status = pick(:ok, status)");
    fine("s : Status = pick(status, :ok)");
    fine("x : Array(Int) = pick([], [1])");
    wrong(
        "apply(->(x) { x.size }, 2)",
        &[("x.size", &["`Int`", "`size`"])],
    );
}

#[test]
fn a_number_after_nil_gets_the_found_type() {
    fine("x : Float = second([1.5]) ?? 0");
    fine("x : Float = Stack(Float).new.top ?? 0");
    fine("x : Float = Stack(Float).load.top ?? 0");
}

#[test]
fn a_struct_does_not_lie_inside_itself() {
    let boxed = "struct Box(T)\n  value : T?\nend\nstruct Lots(T)\n  values : Array(T) = []\nend\n";
    wrong_alone(
        &format!("{boxed}struct A\n  inner : Box(A)\nend\n"),
        &[("Box(A)", &["`A`", "inside itself"])],
    );
    wrong_alone(&format!("{boxed}struct A\n  inner : Lots(A)\nend\n"), &[]);
    wrong_alone(
        &format!(
            "{boxed}struct Two(T)\n  a : Box(T)\nend\nstruct A\n  inner : Two((Int, A))\nend\n"
        ),
        &[("Two((Int, A))", &["`A`", "inside itself"])],
    );
}

#[test]
fn the_place_tells_the_rest() {
    fine("x : Array(Int) = none");
    fine("x : Array(Int) = none()");
    wrong(
        "y = none",
        &[("none", &["cannot tell", "`T`", "x : Array(Int)"])],
    );
    fine("def f : Array(String)\n  none\nend");
    fine("def f(x : Array(Int))\nend\nf(none)");
}

#[test]
fn forall_is_forgotten_or_extra() {
    wrong_alone(
        "def second(items : Array(T)) : Int\n  1\nend\n",
        &[("T", &["`forall T`"])],
    );
    let extra = "def f(x : Int) : Int forall T\n  x\nend\n";
    wrong_alone(extra, &[("T", &["`T`", "`f`"])]);
    wrong_alone(
        "class Stack(T)\n  def f(x : T) forall T\n  end\nend\n",
        &[("T", &["already"])],
    );
    wrong_alone("def f(x : T) forall T, T\nend\n", &[("T", &["already"])]);
}

#[test]
fn methods_have_forall_too() {
    let class = "class Tool\n  def same(x : T, y : T) : T forall T\n    x\n  end\n  def go : String\n    same(1, 2)\n  end\nend\n";
    wrong(
        &format!("{class}x : String = Tool.new.same(1, 2)\nn : Int = Tool.new.same(1, 2)"),
        &[
            ("same(1, 2)", &["`String`", "`Int`"]),
            ("Tool.new.same(1, 2)", &["`String`", "`Int`"]),
        ],
    );
    wrong(
        &format!(
            "{}Tool.new.same(1, \"a\")",
            class.replace(": String", ": Int")
        ),
        &[("1", &["`T`", "`Int`", "`String`"])],
    );
    let map = "class List(T)\n  items : Array(T) = []\n  def map(&block : T -> U) : Array(U) forall U\n    result : Array(U) = []\n    try items.each { |item| result << (try block.call(item)) }\n    result\n  end\nend\n";
    fine(&format!(
        "{map}x : Array(String) = List(Int).new.map {{ |n| (n + 1).to_s }}"
    ));
    wrong(
        &format!("{map}x : Array(Int) = List(Int).new.map {{ |n| n.to_s }}"),
        &[(
            "List(Int).new.map { |n| n.to_s }",
            &["`Array(Int)`", "`Array(String)`"],
        )],
    );
}

#[test]
fn a_branch_takes_the_types_of_the_value() {
    let code = "def f(x : Stack(Int)) : Int?\n  case x\n  in n : Named then n.top\n  in _ then nil\n  end\nend\n";
    fine(code);
    wrong(
        &code.replace("Int?", "String?"),
        &[(
            "case x\n  in n : Named then n.top\n  in _ then nil\n  end",
            &["`String?`", "`Int?`"],
        )],
    );
    let class = "class Base\nend\nclass Mine(T) < Base\nend\n";
    wrong(
        &format!(
            "{class}def f(x : Base)\n  case x\n  in b : Mine then puts 1\n  in _ then puts 2\n  end\nend"
        ),
        &[("Mine", &["`T`"])],
    );
    fine(
        "def f(x : Option(Int)) : Int\n  case x\n  in :none then 0\n  in :some(value) then value + 1\n  end\nend",
    );
    fine(
        "def f(x : Pair(Int, String)) : Int\n  case x\n  in Pair(left:, right:) then left + right.size\n  end\nend",
    );
}

#[test]
fn a_type_that_grows_inside_itself() {
    let node = "class Node(T)\n  value : T\n  more : Node(Array(T))? = nil\nend\n";
    wrong_alone(
        &format!("{node}n = Node(Int).new(value: 1)\nputs n\nx : Int = n.more?.more?.value ?? 1\n"),
        &[("1", &["`Int`", "`Array(Array(Int))`"])],
    );
    let field = "struct Node(T)\n  value : T\n  more : Array(Node(Array(T))) = []\nend\n";
    wrong_alone(
        &format!("{field}n = Node(Int).new(value: 1)\nputs n == n\n"),
        &[],
    );
    let of_struct = "struct Node(T)\n  more : Node(Array(T))\nend\n";
    wrong_alone(
        of_struct,
        &[("Node(Array(T))", &["`Node`", "inside itself"])],
    );
    let key = "struct Node(T)\n  value : T\n  more : Array(Node(Array(T))) = []\nend\nx : Hash(Node(Int), Int) = {}\n";
    wrong_alone(key, &[("Node(Int)", &["key"])]);
}

#[test]
fn a_dynamic_file_does_not_need_types() {
    let code = "a = Stack.new\nb = Stack(Int).new\na.push(\"a\")\nb.push(\"a\")\n";
    let source = format!("# dynamic\n{START}{code}");
    let tree = parse_one(&source, 0).unwrap();
    let lowered = lower_files(&[tree], 0, &Sources::one("a.dzg", &source));
    assert!(lowered.program.is_ok());
    assert_eq!(lowered.type_errors, []);
}

#[test]
fn types_in_the_console() {
    let mut sources = Sources::default();
    let mut console = Console::open(&[], &sources).console.unwrap();
    for (input, errors) in [
        (START, 0),
        ("s = Stack(Int).new", 0),
        ("s.push(1)", 0),
        ("s.push(\"a\")", 1),
        ("x : Pair(Nope, Int)? = nil", 1),
        ("p = Pair(String, Int).new(left: \"a\", right: 1)", 0),
        ("n = p.swap.left + 1", 0),
        ("n = p.swap.right + 1", 1),
        ("class Mine(T) < Stack(T)\nend", 0),
        ("m = Mine(String).new", 0),
        ("m.push(1)", 1),
        ("m.push(\"a\")", 0),
        ("uniq([[1]])", 1),
        ("Counter([Int]).new", 1),
        ("Counter(Array(Int)).new", 1),
        (
            "def later(items : Array(T)) : Array(T) forall T\n  uniq(items)\nend",
            0,
        ),
        ("later([[1]])", 1),
        ("later([1])", 0),
    ] {
        let start = sources.next_start();
        sources.add("(console)", input);
        let Ok(tree) = parse_part(input, start, &console.vars()) else {
            assert_eq!(errors, 1, "{input}");
            continue;
        };
        let added = console.add(&tree);
        let found = added.func.map_or_else(|e| e, |_| Vec::new());
        assert_eq!(found.len(), errors, "{input}: {found:?}");
    }
}
