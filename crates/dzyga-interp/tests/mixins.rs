//! Mixins: what methods are called and what an object has.

mod common;

use common::{check_dynamic, check_dynamic_panic};
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// The output of an ordinary program: there are no errors of types in it.
#[track_caller]
fn check(source: &str, expected: &str) {
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert!(errors.is_empty(), "{errors:?}\n{source}");
    common::check(source, expected);
}

const NAMED: &str = "mixin Named\n  def hello : String\n    \"hi\"\n  end\nend\n";

/// A mixin, a class or a struct with `hello`. `head` is its first line, `lines` are below it.
fn with_hello(head: &str, lines: &str, value: &str) -> String {
    format!("{head}\n{lines}\ndef hello : String\n  {value}\nend\nend\n")
}

// `include`

#[test]
fn class_and_struct() {
    let source = format!(
        "{NAMED}class User\n  include Named\nend\nstruct Point\n  include Named\n  x : Int\nend\n\
         puts User.new.hello, Point.new(x: 1).hello"
    );
    check(&source, "hi\nhi\n");
}

#[test]
fn mixin_in_a_mixin() {
    let source = format!(
        "{NAMED}mixin Audited\n  include Named\n  def twice : String\n    \"#{{hello}}#{{self.hello}}\"\n  end\nend\n\
         class User\n  include Audited\nend\nputs User.new.hello, User.new.twice"
    );
    check(&source, "hi\nhihi\n");
}

#[test]
fn one_mixin_several_times() {
    let named = "mixin Named\n  name : String = \"?\"\nend\n";
    let source = format!(
        "{named}mixin Audited\n  include Named\nend\nmixin Tagged\n  include Named\nend\n\
         class User\n  include Audited\n  include Tagged\nend\nputs User.new(name: \"a\")"
    );
    check(&source, "User(name: \"a\")\n");
    let source = format!(
        "{named}class User\n  include Named\nend\nclass Admin < User\n  include Named\nend\n\
         puts Admin.new(name: \"a\")"
    );
    check(&source, "Admin(name: \"a\")\n");
}

#[test]
fn mixin_is_declared_below() {
    check(
        "class User\n  include A\nend\nputs User.new\nmixin A\n  include B\nend\n\
         mixin B\n  x : Int = 1\nend",
        "User(x: 1)\n",
    );
}

#[test]
fn names_around_the_mixin() {
    check(
        "module Shop\n  def format(n : Int) : String\n    \"shop #{n}\"\n  end\n  mixin Priced\n    \
         def price : String\n      format(5)\n    end\n  end\nend\n\
         def format(n : Int) : String\n  \"file #{n}\"\nend\n\
         class Item\n  include Shop::Priced\nend\nputs Item.new.price",
        "shop 5\n",
    );
}

// Fields

#[test]
fn order_of_fields() {
    check(
        "class Base\n  id : Int\nend\nmixin Tagged\n  tag : String = \"x\"\nend\n\
         class User < Base\n  name : String\n  include Tagged\nend\nputs User.new(name: \"Anya\", id: 1)",
        "User(id: 1, tag: \"x\", name: \"Anya\")\n",
    );
    check(
        "mixin A\n  a : Int = 1\nend\nmixin B\n  include A\n  b : Int = 2\nend\n\
         mixin C\n  c : Int = 3\nend\nstruct S\n  include C\n  include B\n  s : Int = 4\nend\nputs S.new",
        "S(c: 3, a: 1, b: 2, s: 4)\n",
    );
}

#[test]
fn write_in_a_mixin() {
    check(
        "mixin Counted\n  count : Int = 0\n  def add\n    count += 1\n    self.count += 1\n  end\nend\n\
         class User\n  id : Int = 9\n  include Counted\n  def reset\n    self.count = 0\n  end\nend\n\
         user = User.new\nuser.add\nuser.add\nputs user\nuser.reset\nputs user.count",
        "User(count: 4, id: 9)\n0\n",
    );
}

#[test]
fn another_value_of_a_field() {
    check(
        "mixin A\n  pool : Int = 5\n  def size : Int\n    pool\n  end\nend\n\
         class User\n  include A\n  pool : Int = 20\nend\nputs User.new.pool, User.new.size",
        "20\n20\n",
    );
}

#[test]
fn values_of_fields_and_params() {
    check(
        "mixin A\n  a : Int = 1\n  b : Int = a + 1\n  lazy c : Int = b + 1\n  \
         def f(n : Int = c + 1) : Int\n    n\n  end\nend\n\
         class User\n  include A\nend\nclass Other\n  z : Int = 0\n  include A\nend\n\
         puts User.new(a: 5).f, Other.new.f, Other.new.f(1)",
        "8\n4\n1\n",
    );
}

// Order of methods

#[test]
fn own_method_goes_first() {
    let source = format!(
        "mixin Named\n  def hello : String\n    \"hi\"\n  end\n  def twice : String\n    \
         \"#{{hello}}#{{self.hello}}\"\n  end\nend\n{}puts User.new.hello, User.new.twice",
        with_hello("class User", "include Named", "\"user\"")
    );
    check(&source, "user\nuseruser\n");
    let source = source.replace("class User", "struct User");
    check(&source, "user\nuseruser\n");
}

#[test]
fn last_mixin_goes_first() {
    let source = format!(
        "{NAMED}{}class User\n  include Named\n  include Polite\nend\nputs User.new.hello",
        with_hello("mixin Polite", "", "\"polite\"")
    );
    check(&source, "polite\n");
}

#[test]
fn mixin_goes_before_the_parent() {
    let source = format!(
        "{NAMED}{}class User < Base\n  include Named\nend\nclass Admin < User\nend\n\
         puts User.new.hello, Admin.new.hello, Base.new.hello",
        with_hello("class Base", "", "\"base\"")
    );
    check(&source, "hi\nhi\nbase\n");
}

#[test]
fn code_of_the_parent_calls_the_mixin() {
    check(
        "class Base\n  def hello : String\n    \"base\"\n  end\n  def twice : String\n    \
         \"#{hello}#{hello}\"\n  end\nend\nmixin A\n  def hello : String\n    \"a\"\n  end\nend\n\
         class User < Base\n  include A\nend\nputs User.new.twice, Base.new.twice",
        "aa\nbasebase\n",
    );
}

#[test]
fn shared_mixin() {
    let source = [
        with_hello("mixin Named", "", "\"n\""),
        with_hello("mixin Audited", "include Named", "\"a #{super}\""),
        with_hello("mixin Tagged", "include Named", "\"t #{super}\""),
        "class User\n  include Audited\n  include Tagged\nend\nputs User.new.hello".into(),
    ];
    check(&source.concat(), "t a n\n");
    let source = [
        with_hello("mixin Named", "", "\"n\""),
        with_hello("class Base", "include Named", "\"b #{super}\""),
        with_hello("class User < Base", "include Named", "\"u #{super}\""),
        "puts User.new.hello".into(),
    ];
    check(&source.concat(), "u b n\n");
}

// `private`

#[test]
fn private_method() {
    check(
        "mixin Safe\n  private token : Int = 5\n  def open : Int\n    secret + self.secret + token\n  end\n  \
         private def secret : Int\n    token\n  end\nend\n\
         class User\n  include Safe\nend\nstruct Box\n  include Safe\nend\n\
         puts User.new.open, Box.new.open\nputs User.new",
        "15\n15\nUser()\n",
    );
}

#[test]
fn private_from_outside_in_a_dynamic_file() {
    check_dynamic_panic(
        "mixin Safe\n  private def secret : Int\n    1\n  end\nend\nclass User\n  include Safe\nend\n\
         puts User.new.secret",
        "User.new.secret",
        &["mixin `Safe`", "`private`"],
    );
}

// `abstract def`

#[test]
fn abstract_method() {
    check(
        "mixin Shape\n  abstract def area : Int\n  def twice : Int\n    area + self.area\n  end\nend\n\
         class Room\n  include Shape\n  def area : Int\n    3\n  end\nend\n\
         class Hall < Room\n  def area : Int\n    4\n  end\nend\n\
         struct Square\n  include Shape\n  area : Int\nend\n\
         class Lazy\n  include Shape\n  lazy area : Int = 7\nend\n\
         puts Room.new.twice, Hall.new.twice, Square.new(area: 5).twice, Lazy.new.twice",
        "6\n8\n10\n14\n",
    );
}

#[test]
fn abstract_method_with_a_block_and_errors() {
    check(
        "error Bad\nend\n\
         mixin List\n  abstract def each(&block : Int -> nil)\n  \
         abstract def find(n : Int, step : Int = 1) : Int raises Bad\n  \
         def sum : Int\n    total = 0\n    each { |n| total += n }\n    total\n  end\n  \
         def found : Int\n    find(1) rescue 0\n  end\nend\n\
         class Pair\n  include List\n  def each(&block : Int -> nil)\n    block.call(1)\n    \
         block.call(2)\n  end\n  \
         def find(n : Int, step : Int = 5) : Int\n    n + step\n  end\nend\n\
         puts Pair.new.sum, Pair.new.found, Pair.new.find(2)",
        "3\n6\n7\n",
    );
}

#[test]
fn abstract_setter() {
    check(
        "mixin Named\n  abstract def name=(value : String)\n  abstract def name : String\n  \
         def rename\n    self.name = \"#{name}!\"\n  end\nend\n\
         class User\n  include Named\n  writable name : String\nend\n\
         struct Point\n  include Named\n  name : String\nend\n\
         user = User.new(name: \"a\")\nuser.rename\nuser.rename\nputs user.name\n\
         point = Point.new(name: \"b\")\npoint.rename\nputs point.name",
        "a!!\nb!\n",
    );
}

#[test]
fn abstract_method_from_another_mixin() {
    for order in [
        "include Sized\n  include Shape",
        "include Shape\n  include Sized",
    ] {
        check(
            &format!(
                "mixin Shape\n  abstract def area : Int\n  def twice : Int\n    area * 2\n  end\nend\n\
                 mixin Sized\n  def area : Int\n    21\n  end\nend\n\
                 class Room\n  {order}\nend\nputs Room.new.twice, Room.new.area"
            ),
            "42\n21\n",
        );
    }
}

// `super`

#[test]
fn super_from_the_type() {
    let class = with_hello("class User", "include Named", "\"#{super}!\"");
    check(&format!("{NAMED}{class}puts User.new.hello"), "hi!\n");
}

#[test]
fn super_along_the_line() {
    let source = [
        with_hello("class Base", "", "\"base\""),
        with_hello("mixin A", "", "\"a #{super}\""),
        with_hello("mixin B", "", "\"b #{super}\""),
        "class User < Base\n  include A\n  include B\nend\nputs User.new.hello\n".into(),
        "class Other < Base\n  include B\nend\nputs Other.new.hello".into(),
    ];
    check(&source.concat(), "b a base\nb base\n");
}

#[test]
fn super_with_arguments_in_blocks() {
    check(
        "class Base\n  def add(n : Int, *rest : Int) : Int\n    n + rest.size\n  end\nend\n\
         mixin A\n  def add(n : Int, *rest : Int) : Int\n    \
         [1, 2].map { |_| super }.sum + super(n * 100)\n  end\nend\n\
         class User < Base\n  include A\nend\nputs User.new.add(3, 0, 0)",
        "310\n",
    );
}

#[test]
fn super_of_built_in_methods() {
    check(
        "mixin Loud\n  def to_s : String\n    \"#{super}!\"\n  end\nend\n\
         struct Point\n  include Loud\n  x : Int\nend\nclass User\n  include Loud\nend\n\
         puts Point.new(x: 1), User.new",
        "Point(x: 1)!\nUser()!\n",
    );
    check(
        "mixin Same\n  x : Int\n  def ==(other : Same) : Bool\n    super\n  end\n  \
         def hash : Int\n    super\n  end\nend\nstruct Point\n  include Same\nend\n\
         a = Point.new(x: 1)\nputs a == Point.new(x: 1), a == Point.new(x: 2)\n\
         puts a.hash == Point.new(x: 1).hash",
        "true\nfalse\ntrue\n",
    );
    check(
        "mixin Named\n  name : String\nend\n\
         mixin Loud\n  include Named\n  def name : String\n    \"#{super}!\"\n  end\nend\n\
         class User\n  include Loud\nend\nputs User.new(name: \"a\").name",
        "a!\n",
    );
}

// Structs

const MOVED: &str = "mixin Moved\n  x : Int = 0\n  def move\n    x += 3\n  end\nend\n\
                     struct Point\n  include Moved\nend\n";

#[test]
fn struct_is_changed_in_place() {
    check(
        &format!("{MOVED}p = Point.new\np.move\nq = p\nq.move\nputs p.x, q.x"),
        "3\n6\n",
    );
    check(
        &format!("{MOVED}puts Point.new.with(x: 5)"),
        "Point(x: 5)\n",
    );
}

#[test]
fn change_of_a_lost_copy() {
    let own = "struct Point\n  x : Int = 0\n  def move\n    x += 3\n  end\nend\n";
    for code in [
        "def make : Point\n  Point.new\nend\nmake().move",
        "ORIGIN = Point.new\nORIGIN.move",
        "module A\n  ORIGIN = Point.new\nend\nA::ORIGIN.move",
    ] {
        let run = |struct_code: &str| {
            let source = format!("{struct_code}{code}");
            let errors = lower(&parse(&source).unwrap()).type_errors;
            let errors: Vec<String> = errors.into_iter().map(|e| e.message).collect();
            let (_, stop) = common::execute(&source);
            let (place, message) = stop.expect("a `panic` in a dynamic file");
            (errors, place.to_string(), message)
        };
        let (mixed, own) = (run(MOVED), run(own));
        assert_eq!(mixed.0.len(), 1, "{mixed:?}");
        assert_eq!(mixed, own);
    }
}

#[test]
fn operator_of_a_mixin_works_with_a_copy() {
    let source = "mixin Moved\n  x : Int = 0\n  def +(n : Int) : Int\n    x += n\n    x\n  end\nend\n\
                  struct Point\n  include Moved\nend\nputs Point.new + 1";
    let errors = lower(&parse(source).unwrap()).type_errors;
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].message.contains("`+` works with a copy"),
        "{errors:?}"
    );
}

#[test]
fn struct_behind_a_mixin() {
    // A struct in a parameter is a copy, like with the type of the struct itself.
    check(
        &format!(
            "{MOVED}def go(m : Moved) : Int\n  m.move\n  m.x\nend\np = Point.new\nputs go(p), p.x"
        ),
        "3\n0\n",
    );
}

// Types

const SHAPES: &str = "mixin Shape\n  abstract def area : Int\n  def to_s : String\n    \
                      \"area #{area}\"\n  end\nend\n\
                      struct Square\n  include Shape\n  side : Int\n  def area : Int\n    side * side\n  \
                      end\nend\n\
                      class Room\n  include Shape\n  area : Int\nend\nclass Hall < Room\nend\n\
                      class Dog\nend\nstruct Point\n  x : Int\nend\n";

#[test]
fn mixin_as_a_type() {
    check(
        &format!(
            "{SHAPES}def total(a : Shape, b : Shape) : Int\n  a.area + b.area\nend\n\
             puts total(Square.new(side: 3), Room.new(area: 20))\n\
             shapes : Array(Shape) = [Square.new(side: 1), Hall.new(area: 2)]\n\
             puts shapes.map(&:area).sum\nputs shapes"
        ),
        "29\n3\n[area 1, area 2]\n",
    );
}

#[test]
fn branch_with_a_mixin() {
    let kind = "def kind(x) : String\n  case x\n    in s : Shape then \"shape #{s.area}\"\n    \
                in _ then \"other\"\n  end\nend\n";
    let calls = "puts kind(Square.new(side: 2)), kind(Hall.new(area: 1)), kind(5), kind(nil)\n\
                 puts kind(Dog.new), kind(Point.new(x: 1)), kind(\"a\")";
    check_dynamic(
        &format!("{SHAPES}{kind}{calls}"),
        "shape 4\nshape 1\nother\nother\nother\nother\nother\n",
    );
    check(
        &format!(
            "{SHAPES}def kind(x : Shape?) : String\n  case x\n    in _ : Hall then \"hall\"\n    \
             in Square(side: s) then \"square #{{s}}\"\n    in s : Shape then \"shape #{{s.area}}\"\n    \
             in nil then \"nil\"\n  end\nend\n\
             puts kind(Square.new(side: 2)), kind(Hall.new(area: 1)), kind(Room.new(area: 7)), kind(nil)"
        ),
        "square 2\nhall\nshape 7\nnil\n",
    );
}

#[test]
fn unfit_values_in_a_dynamic_file() {
    check_dynamic_panic(
        &format!(
            "{SHAPES}def f(x) : Int\n  case x\n    in _ : Dog then 1\n    in _ then 2\n  end\nend\nputs f(5)"
        ),
        "_ : Dog",
        &["`Dog`", "`Int`"],
    );
}

#[test]
fn output_from_a_mixin() {
    check(&format!("{SHAPES}puts [Square.new(side: 3)]"), "[area 9]\n");
}

const SAME: &str = "mixin Shape\n  abstract def area : Int\n  def ==(other : Shape) : Bool\n    \
                    area == other.area\n  end\n  def hash : Int\n    area.hash\n  end\nend\n\
                    struct Square\n  include Shape\n  area : Int\nend\n\
                    class Room\n  include Shape\n  area : Int\nend\n\
                    struct Point\n  x : Int\nend\n";

#[test]
fn equality_from_a_mixin() {
    check(
        &format!(
            "{SAME}square = Square.new(area: 4)\nroom = Room.new(area: 4)\n\
             puts square == room, room == square, square != Room.new(area: 5)\n\
             puts square == Square.new(area: 4)\n\
             list : Array(Shape) = [room]\nputs list.include?(square)\n\
             prices : Hash(Shape, Int) = {{square => 7}}\nputs prices[room]"
        ),
        "true\ntrue\ntrue\ntrue\ntrue\n7\n",
    );
    for (value, ty) in [("Point.new(x: 4)", "`Point`"), ("5", "`Int`")] {
        check_dynamic_panic(
            &format!("{SAME}puts Square.new(area: 4) == {value}"),
            &format!("Square.new(area: 4) == {value}"),
            &["`Square`", ty],
        );
    }
}

#[test]
fn shared_mixin_without_own_equality() {
    check(
        "mixin A\nend\nclass B\n  include A\nend\nstruct C\n  include A\nend\n\
         b = B.new\nputs b == C.new, C.new == b, b == b, C.new == C.new",
        "false\nfalse\ntrue\ntrue\n",
    );
}

#[test]
fn operators_and_comparison() {
    check(
        "mixin Sized\n  size : Int\n  def +(other : Sized) : Int\n    size + other.size\n  end\n  \
         def <=>(other : Sized) : Int\n    size <=> other.size\n  end\n  \
         def [](n : Int) : Int\n    size * n\n  end\nend\n\
         class A\n  include Sized\nend\nstruct B\n  include Sized\nend\n\
         a = A.new(size: 1)\nb = B.new(size: 2)\nputs a + b, a < b, b[4]",
        "3\ntrue\n8\n",
    );
}

#[test]
fn self_in_a_mixin() {
    check(
        "mixin Linked\n  def me : Linked\n    self\n  end\n  def text : String\n    \
         \"#{self}\"\n  end\nend\nclass A\n  include Linked\nend\n\
         a = A.new\nputs a.me == a, a.text",
        "true\nA()\n",
    );
}

#[test]
fn generic_class_with_a_mixin() {
    check(
        "mixin Counted\n  abstract def size : Int\n  def empty? : Bool\n    size == 0\n  end\nend\n\
         class Base(T)\n  items : Array(T) = []\n  def size : Int\n    items.size\n  end\n  \
         def add(item : T)\n    items << item\n  end\nend\n\
         class Stack(T) < Base(T)\n  include Counted\n  def last : T?\n    items.last\n  end\nend\n\
         stack = Stack(Int).new\nputs stack.empty?\nstack.add(5)\nputs stack.empty?, stack.last\n\
         names = Stack(String).new\nnames.add(\"a\")\ncounted : Counted = names\nputs counted.empty?",
        "true\nfalse\n5\nfalse\n",
    );
}

#[test]
fn lambda_calls_an_abstract_method() {
    check(
        r#"mixin Sized
  abstract def size : Int
  def later : (() -> Int)
    ->() { size }
  end
  def inside : (() -> Int)
    ->() { [1, 2].map { |x| x + size }.sum }
  end
  def local : (() -> Int)
    ->() {
      size = 1
      size
    }
  end
end
class A
  include Sized
  writable count : Int = 0
  def size : Int
    count + 5
  end
end
struct B
  include Sized
  size : Int
end
a = A.new
later = a.later
puts later.call
a.count = 10
puts later.call, a.inside.call, a.local.call, B.new(size: 7).later.call
"#,
        "5\n15\n33\n1\n7\n",
    );
}
