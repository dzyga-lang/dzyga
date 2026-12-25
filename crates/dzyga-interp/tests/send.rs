//! `send` and `respond_to?` in dynamic files.

mod common;

use common::{check_dynamic, check_dynamic_panic};
use dzyga_ir::{Ty, Types, block_methods, builtin_methods, lower_files};
use dzyga_syntax::{Sources, parse_one};

const CLASSES: &str = "\
error Oops
end
class Calc
  name : String
  private code : Int = 4
  def add(a : Int, b : Int = 2) : Int
    a + b
  end
  def half(x : Float) : Float
    x / 2
  end
  def none : Int?
    nil
  end
  def bad : Int raises Oops
    raise Oops.new(message: \"x\")
  end
  def twice(&block : Int -> Int) : Int?
    try block.call(2)
  end
  def +(other : Int) : Int
    other
  end
  def label=(text : String)
  end
  private def secret : Int
    7
  end
  def inside
    puts self.send(:secret), self.respond_to?(:secret), self.send(\"code\")
  end
end
calc = Calc.new(name: \"Anya\")
";

#[track_caller]
fn prints(code: &str, expected: &str) {
    check_dynamic(&format!("{CLASSES}{code}"), expected);
}

/// The `panic` of the last line has all these parts.
#[track_caller]
fn stops(code: &str, parts: &[&str]) {
    check_dynamic_panic(&format!("{CLASSES}{code}"), code, parts);
}

/// The errors before the run. Whether the file is dynamic is decided by its first line.
fn errors(source: &str) -> String {
    let sources = Sources::one("a.dzg", source);
    let lowered = lower_files(&[parse_one(source, 0).unwrap()], 0, &sources);
    let errors = lowered.program.err().unwrap_or_default();
    let errors = errors.iter().chain(&lowered.type_errors);
    errors.map(|error| error.render(&sources)).collect()
}

#[test]
fn symbol_and_string() {
    prints("puts \"A\".send(:downcase)", "a\n");
    prints("puts \"A\".send(\"down#{\"case\"}\")", "a\n");
}

#[test]
fn arguments_and_a_block() {
    prints("puts calc.send(:add, 1, b: 5)", "6\n");
    prints("puts calc.send(:add, 1)", "3\n");
    prints("puts [1, 2].send(:map) { |n| n * 2 }", "[2, 4]\n");
    prints("puts calc.send(*[\"add\", 1, 4])", "5\n");
    prints("puts calc.send(:add, *[1, 4])", "5\n");
    prints("puts ->(x : Int) { x + 1 }.send(:call, 3)", "4\n");
    prints("puts calc.send(:send, :add, 1)", "3\n");
    stops("calc.send(:add)", &["`add`", "`a`"]);
}

#[test]
fn number_in_an_argument() {
    prints("puts calc.send(:half, 3)", "1.5\n");
    prints("puts calc.send(:send, :half, 3)", "1.5\n");
}

#[test]
fn operator_and_setter() {
    stops("5.send(\"+\", 1)", &["`Int` has no method `+`"]);
    stops("calc.send(\"+\", 1)", &["`Calc` has no method `+`"]);
    stops("calc.send(\"label=\", \"a\")", &["no method `label=`"]);
    stops("calc.send(\"name=\", \"a\")", &["no method `name=`"]);
    let asked = "puts 5.respond_to?(\"+\"), calc.respond_to?(\"+\"), \
                 calc.respond_to?(\"label=\"), calc.respond_to?(\"name=\")";
    prints(asked, "false\nfalse\nfalse\nfalse\n");
}

#[test]
fn field() {
    prints("puts calc.send(:name)", "Anya\n");
    prints("puts calc.send(:name).size", "4\n");
}

#[test]
fn name_with_a_bang() {
    prints("puts \"5\".send(:to_i!)", "5\n");
    stops("\"a\".send(:to_i!)", &["`to_i!` got `nil`"]);
    stops("calc.send(:none!)", &["`none!` got `nil`"]);
    stops("calc.send(:bad!)", &["PanicError: Oops: x"]);
    stops(
        "calc.send(:twice!) { |n| break nil }",
        &["`twice!` got `nil`"],
    );
    stops("calc.send(:add!, 1)", &["`!` after `add` changes nothing"]);
    stops("calc.send!(:none)", &["`send!` got `nil`"]);
    prints("puts calc.send(:twice!) { |n| n + 1 }", "3\n");
    prints("x = try calc.send(:bad) rescue 5\nputs x", "5\n");
}

#[test]
fn no_such_method() {
    stops("calc.send(:nmae)", &["nmae", "Calc"]);
    stops("nil.send(:nmae)", &["nmae", "nil"]);
}

#[test]
fn private_method() {
    stops("calc.send(:secret)", &["`secret`", "`private`"]);
    stops("calc.send(:code)", &["`code`", "`private`"]);
    prints("calc.inside", "7\ntrue\n4\n");
}

#[test]
fn wrong_name() {
    let need = "the first argument of `send` must be the name of a method";
    for call in [
        "calc.send(5)",
        "calc.send",
        "calc.send(a: 5)",
        "calc.send(*[])",
    ] {
        stops(call, &[need]);
    }
}

#[test]
fn a_changed_struct() {
    let point = "struct Point\n  x : Int\n  def move\n    self.x += 1\n  end\nend\n";
    check_dynamic(
        &format!("{point}p = Point.new(x: 1)\np.send(:move)\nputs p.x"),
        "2\n",
    );
    let source = format!("{point}P = Point.new(x: 1)\nP.send(:move)");
    check_dynamic_panic(&source, "self.x", &["P"]);
}

#[test]
fn there_is_a_method_or_not() {
    prints("puts 5.respond_to?(:to_f)", "true\n");
    prints("puts 5.respond_to?(\"nope\")", "false\n");
    prints("puts nil.respond_to?(:to_s)", "true\n");
    prints("puts calc.respond_to?(:name)", "true\n");
    prints("puts calc.respond_to?(:add)", "true\n");
    prints(
        "puts calc.respond_to?(:send), calc.respond_to?(:respond_to?)",
        "true\ntrue\n",
    );
    stops("calc.respond_to?(5)", &["`respond_to?` needs one argument"]);
    stops("calc.respond_to?", &["`respond_to?` needs one argument"]);
}

#[test]
fn hidden_method_is_not_there() {
    prints("puts calc.respond_to?(:secret)", "false\n");
    prints("puts calc.respond_to?(:code)", "false\n");
}

#[test]
fn question_about_a_name_with_a_bang() {
    prints("puts \"a\".respond_to?(:to_i!)", "true\n");
    prints("puts \"a\".respond_to?(:size!)", "false\n");
    prints(
        "puts calc.respond_to?(:none!), calc.respond_to?(:add!)",
        "true\nfalse\n",
    );
}

#[test]
fn every_built_in_method_is_there() {
    let types = Types::default();
    for (value, ty) in [
        ("5", Ty::Int),
        ("1.5", Ty::Float),
        ("\"a\"", Ty::Text),
        ("[1]", types.array(Ty::Int)),
        ("{1 => 2}", types.hash(Ty::Int, Ty::Int)),
        ("Set[1]", types.set(Ty::Int)),
        ("(1..2)", Ty::Range),
    ] {
        let names = builtin_methods(ty).into_iter().chain(block_methods(ty));
        let names: Vec<_> = names.chain(["to_s", "hash"]).collect();
        assert!(names.len() > 2, "{value}");
        for name in names {
            check_dynamic(
                &format!("x = {value}\nputs x.respond_to?(:{name})"),
                "true\n",
            );
        }
    }
}

#[test]
fn result_remembers_its_type() {
    let source = "def same(items : Array(Int)) : Array(Int)\n  items\nend\n\
                  items = same([2, 1].to(Array(Int)))\n\
                  puts items.send(:sort).as(Array(Int)), {1 => 2}.send(:keys)";
    check_dynamic(source, "[1, 2]\n[1]\n");
}

#[test]
fn ordinary_file() {
    let user = "class User\n  name : String\nend\nuser = User.new(name: \"Anya\")\n";
    for (code, name) in [
        ("user.send(:name)", "send"),
        ("user.respond_to?(:name)", "respond_to?"),
        ("user.send(*[:name])", "send"),
        ("5.send(:to_f)", "send"),
        ("nil.send(:to_s)", "send"),
        ("d : Dynamic = 5\nd.send(:to_f)", "send"),
    ] {
        let error = errors(&format!("{user}{code}"));
        let message = format!("`{name}` is only allowed in a file that starts with `# dynamic`");
        assert!(error.contains(&message), "{error}");
    }
    let error = errors("class A\n  def f : Int\n    self.send(:g)\n  end\nend");
    assert!(error.contains("`# dynamic`"), "{error}");
}

#[test]
fn without_a_dot() {
    let source = "# dynamic\nclass A\n  def f\n    send(:g)\n  end\nend";
    let error = errors(source);
    assert!(error.contains("write `self.send(...)`"), "{error}");
}

#[test]
fn own_method() {
    let mail = "class Mail\n  def send(to : String) : String\n    \"to #{to}\"\n  end\nend\n\
                mail = Mail.new\nputs mail.send(\"Anya\")";
    assert_eq!(errors(mail), "");
    common::check(mail, "to Anya\n");
    check_dynamic(mail, "to Anya\n");
}
