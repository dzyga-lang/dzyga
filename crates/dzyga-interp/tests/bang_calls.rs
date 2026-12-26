//! The `bang-calls` spec: names with `!`. The comments have the names of scenarios.

mod common;

use common::{check, check_panic, execute};

/// The end of an error about an unknown name with `!`.
fn hint(name: &str) -> String {
    format!(
        ", `!` does not come by itself: write `{name} ?? panic(\"...\")`, and an error from \
         `raises` goes further without it"
    )
}

// `!` is a part of a name

// Both functions.
#[test]
fn both_functions() {
    let both = "def save : Int\n  1\nend\ndef save! : Int\n  2\nend\n";
    check(&format!("{both}puts save, save!, save! + 1"), "1\n2\n3\n");
    // The same in a module, on a class and in an object.
    check(
        &format!("module Shop\n{both}end\nputs Shop.save, Shop.save!"),
        "1\n2\n",
    );
    check(
        "class A\n  def save : Int\n    1\n  end\n  def save! : Int\n    save + 1\n  end\n  \
         def self.save! : Int\n    3\n  end\nend\nputs A.new.save, A.new.save!, A.save!",
        "1\n2\n3\n",
    );
}

// An abstract method, an extension and an actor.
#[test]
fn everywhere_a_method_can_be() {
    check(
        "mixin Saved\n  abstract def save! : Int\n  def twice! : Int\n    save! * 2\n  end\nend\n\
         class A\n  include Saved\n  def save! : Int\n    4\n  end\nend\nputs A.new.twice!",
        "8\n",
    );
    check(
        "extend Int\n  def half! : Int\n    self / 2\n  end\nend\nputs 8.half!",
        "4\n",
    );
    check(
        "actor A\n  def add!(n : Int) : Int\n    n + 1\n  end\nend\na = A.spawn\n\
         puts a.add!(1), a.async.add!(2).await",
        "2\n3\n",
    );
}

// A method with arguments and a block.
#[test]
fn arguments_and_block() {
    check(
        "class Repo
  def each_id!(from : Int, step : Int = 1, &block : Int -> nil)
    puts step
    block.call(from)
  end
end
repo = Repo.new
repo.each_id!(5) { |id| puts id }
repo.each_id! 6, step: 2 do |id|
  puts id
end",
        "1\n5\n2\n6\n",
    );
}

// A subclass.
#[test]
fn subclass() {
    check(
        "class Repo
  def find! : Int
    5
  end
  def bare : Int
    find!
  end
end
class Cache < Repo
  def find! : Int
    super + 1
  end
end
puts Cache.new.find!, Cache.new.bare, Repo.new.find!",
        "6\n6\n5\n",
    );
}

// A symbol.
#[test]
fn symbol() {
    check(
        "class Order\n  paid : Bool\n  def paid! : Bool\n    paid\n  end\nend\n\
         orders = [Order.new(paid: true), Order.new(paid: false)]\nputs orders.map(&:paid!)",
        "[true, false]\n",
    );
}

// `find!` does not come from `find` by itself

// Built-in method.
#[test]
fn builtin_method() {
    for (source, call, ty, name) in [
        (
            "[1].find! { |n| puts n > 0 }",
            "[1].find! { |n| puts n > 0 }",
            "Array",
            "find",
        ),
        (
            "\"a=b\".index!(\"=\")",
            "\"a=b\".index!(\"=\")",
            "String",
            "index",
        ),
        (
            "ages = {\"Anya\" => 5}\nages.delete!(\"Anya\")",
            "ages.delete!(\"Anya\")",
            "Hash",
            "delete",
        ),
        ("5.to_s!", "5.to_s!", "Int", "to_s"),
        ("[1].size!", "[1].size!", "Array", "size"),
    ] {
        assert_eq!(execute(source).0, "", "{source}");
        let message = format!(
            "NoMethodError: `{ty}` has no method `{name}!`{}",
            hint(name)
        );
        check_panic(source, call, &message);
    }
}

/// An own method and a field in dynamic code.
#[test]
fn own_method_and_field() {
    let source =
        "class A\n  city : String? = nil\n  def load : Int?\n    1\n  end\nend\na = A.new\n";
    for (call, name) in [("a.load!", "load"), ("a.city!", "city")] {
        let message = format!("NoMethodError: `A` has no method `{name}!`{}", hint(name));
        check_panic(&format!("{source}{call}"), call, &message);
    }
    check_panic(
        "handlers = [->(x : Int) { puts x }]\nhandlers[0].call!(1)",
        "handlers[0].call!(1)",
        &format!(
            "NoMethodError: `lambda` has no method `call!`{}",
            hint("call")
        ),
    );
}

// Methods of the library with `!`

// There is a value.
#[test]
fn there_is_a_value() {
    check(
        "puts [3, 4].first!, [3, 4].last!, [3, 1].max!, [3, 1].min!, \"42\".to_i!, \"1.5\".to_f!",
        "3\n4\n3\n1\n42\n1.5\n",
    );
}

const BAG: &str = "class Bag
  include Enumerable(Int)
  items : Array(Int)
  def each(&block : Int -> nil)
    items.each { |item| block.call(item) }
  end
end
";

// `Set`, a range and an own type.
#[test]
fn set_range_and_own_type() {
    check(
        "puts Set[5].first!, (1..3).max!, (1..3).min!, (1..3).first!, (1..).first!, Set[2, 7].max!",
        "5\n3\n1\n1\n1\n7\n",
    );
    check(
        &format!("{BAG}bag = Bag.new(items: [4, 9])\nputs bag.first!, bag.max!, bag.min!"),
        "4\n9\n4\n",
    );
    for (items, name) in [
        ("(3...3)", "min!"),
        ("(3...3)", "max!"),
        ("(3...3)", "first!"),
        ("Bag.new(items: [])", "first!"),
        ("Bag.new(items: [])", "min!"),
    ] {
        let call = format!("{items}.{name}");
        check_panic(&format!("{BAG}{call}"), &call, &none(name));
    }
    check_panic(
        "(1..).max!",
        "(1..).max!",
        "CallError: `max!`: range `1..` has no end",
    );
}

/// The same `<=>` is called as in `max`.
#[test]
fn own_order() {
    check(
        "struct Money
  cents : Int
  def <=>(other : Money) : Int
    puts \"#{cents} #{other.cents}\"
    cents <=> other.cents
  end
end
all = [Money.new(cents: 4), Money.new(cents: 7)]
puts all.max!.cents
puts all.min!.cents",
        "7 4\n7\n7 4\n4\n",
    );
}

// An element `nil`.
#[test]
fn nil_as_an_element() {
    check(
        "items : Array(Int?) = [nil]\nputs items.first! == nil, items.last! == nil",
        "true\ntrue\n",
    );
}

// After `?.`.
#[test]
fn after_a_safe_dot() {
    check("items : Array(Int)? = nil\nputs [items?.first!]", "[nil]\n");
    check_panic(
        "items : Array(Int)? = []\nputs [items?.first!]",
        "items?.first!",
        &none("first!"),
    );
}

// Extra arguments.
#[test]
fn extra_arguments() {
    for (call, name) in [
        ("[1].first!(2)", "first!"),
        ("[1].last!(2)", "last!"),
        ("[1].max!(2)", "max!"),
        ("\"1\".to_i!(2)", "to_i!"),
    ] {
        let message = format!("CallError: method `{name}` takes no arguments");
        check_panic(call, call, &message);
    }
}

// An own method.
#[test]
fn own_method() {
    check(
        "extend Array\n  def second! : Dynamic\n    self[1]\n  end\nend\nputs [1, 2].second!",
        "2\n",
    );
    check(
        &format!(
            "{}\n  def first! : Int\n    100\n  end\nend\n\
             puts Bag.new(items: [1]).first!, Bag.new(items: [1]).max!",
            BAG.strip_suffix("end\n").unwrap()
        ),
        "100\n1\n",
    );
}

// An error of a method of the library with `!`

fn none(name: &str) -> String {
    format!("EmptyError: `{name}` needs at least one element, and there are none")
}

// Empty.
#[test]
fn empty() {
    for name in ["first!", "last!", "max!", "min!"] {
        let call = format!("items.{name}");
        let source = format!("items : Array(Int) = []\n{call}");
        check_panic(&source, &call, &none(name));
    }
}

// Not a number.
#[test]
fn not_a_number() {
    for (name, wanted) in [("to_i!", "Int"), ("to_f!", "Float")] {
        let call = format!("\"abc\".{name}");
        let message = format!("ParseError: `{name}` needs a text with `{wanted}`, found \"abc\"");
        check_panic(&call, &call, &message);
    }
}

// Catch it.
#[test]
fn catch_it() {
    check(
        "def read(text : String) : Int\n  n = text.to_i! rescue 0\n  n\nend\nputs read(\"a\"), read(\"5\")",
        "0\n5\n",
    );
    check(
        "items : Array(Int) = []\nbegin\n  items.max!\nrescue e : EmptyError\n  puts \"caught\"\nend",
        "caught\n",
    );
}
