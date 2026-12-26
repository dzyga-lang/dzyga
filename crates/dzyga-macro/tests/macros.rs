mod common;

use common::{check, check_error, check_errors, check_files, check_line, check_panic, launch};

/// `macro twice(&body)` that puts the block two times.
const TWICE: &str = "macro twice(&body)\n  quote\n    $body\n    $body\n  end\nend\n";

fn with(declared: &str, code: &str) -> String {
    format!("{declared}{code}")
}

// Where macros are and who sees them

#[test]
fn macro_below_its_call() {
    check(&with("twice do\n  puts 1\nend\n", TWICE), "1\n1\n");
}

#[test]
fn taken_names() {
    for name in [
        "puts",
        "dbg",
        "loop",
        "assert",
        "test",
        "compile_error",
        "private",
    ] {
        let source = format!("macro {name}(x)\nend");
        check_error(&source, name, &[name, "word of the language"]);
    }
    let audited = "macro audited(x)\nend\n";
    let source = with(audited, "def audited : Int\n  1\nend");
    check_error(&source, "audited", &["`audited` already exists"]);
    for (code, what) in [
        ("class A\n  audited : Int\nend", "field"),
        ("audited = 1", "variable"),
        ("audited : Int = 1", "variable"),
        ("audited += 1", "variable"),
        ("class A\n  def audited : Int\n    1\n  end\nend", "method"),
        ("[1].each { |audited| puts 1 }", "variable"),
    ] {
        check_error(&with(audited, code), "audited", &["is a macro", what]);
    }
    let source = with(TWICE, "macro twice(x)\nend");
    check_error(&source, "twice", &["macro `twice` already exists"]);
    let mixin = "mixin A\n  macro m(x)\n  end\n  macro m(y)\n  end\nend";
    check_error(mixin, "m", &["already exists in this mixin"]);
    // The file and mixins have their own macros.
    let source =
        "macro m()\nend\nmixin A\n  macro m()\n  end\nend\nmixin B\n  macro m()\n  end\nend";
    check(source, "");
}

#[test]
fn method_with_the_name_of_a_macro_after_a_dot() {
    check("macro size(x)\nend\nputs [1].size", "1\n");
}

#[test]
fn macro_is_not_a_value() {
    check_error(
        &with(TWICE, "[1].each(&twice)"),
        "twice",
        &["is a macro", "not a value"],
    );
}

#[test]
fn macros_of_mixins() {
    let mixin = "mixin Auditable\n  macro audited(name)\n    quote\n      \
                 def $(\"#{name.value}_log\") : Int\n        7\n      end\n    end\n  end\nend\n";
    for body in [
        "  audited :theme\n  include Auditable\n",
        "  include Auditable\n  audited(:theme)\n",
    ] {
        let source = format!("{mixin}class A\n{body}end\nputs A.new.theme_log");
        check(&source, "7\n");
    }
    // Through another mixin and in the mixin itself.
    let source = format!(
        "{mixin}mixin Tracked\n  include Auditable\n  audited :a\nend\n\
         class A\n  include Tracked\n  audited :b\nend\nputs A.new.a_log + A.new.b_log"
    );
    check(&source, "14\n");
    let source = format!("{mixin}class A\n  audited :theme\nend");
    check_error(&source, "audited", &["directly in a class"]);
    let source = format!("{mixin}audited :theme");
    check_error(&source, "audited :theme", &["no function `audited`"]);
    // A child does not see it.
    let source =
        format!("{mixin}class A\n  include Auditable\nend\nclass B < A\n  audited :theme\nend");
    check_error(&source, "audited", &["directly in a class"]);
}

#[test]
fn macro_of_a_mixin_in_methods() {
    let mixin = "mixin Mac\n  macro double(x)\n    quote\n      $x * 2\n    end\n  end\n\
                 \x20 def of_mixin : Int\n    double(4)\n  end\nend\n";
    let source = format!(
        "{mixin}class A\n  include Mac\n  def own : Int\n    double(3)\n  end\nend\n\
         puts A.new.own, A.new.of_mixin"
    );
    check(&source, "6\n8\n");
}

#[test]
fn which_macro_is_more_important() {
    let give = |name: &str, number: u8| {
        format!("mixin {name}\n  macro number()\n    quote\n      {number}\n    end\n  end\nend\n")
    };
    let file = "macro number()\n  quote\n    0\n  end\nend\n";
    let source = format!(
        "{file}{}{}class C\n  include A\n  include B\n  def n : Int\n    number\n  end\nend\n\
         class D\n  include B\n  include A\n  def n : Int\n    number\n  end\nend\n\
         puts number, C.new.n, D.new.n",
        give("A", 1),
        give("B", 2),
    );
    check(&source, "0\n2\n1\n");
}

#[test]
fn macro_of_a_mixin_from_extend() {
    let source = "mixin Aud\n  macro audited(n)\n  end\n  def hi : Int\n    3\n  end\nend\n\
                  class User\nCODEend\nextend User\n  include Aud\nend\nputs User.new.hi";
    check(&source.replace("CODE", ""), "3\n");
    let used = source.replace("CODE", "  def q\n    audited 1\n  end\n");
    check_error(&used, "audited 1", &["no function `audited`"]);
}

#[test]
fn macro_of_a_mixin_from_another_macro() {
    let source = "mixin Aud\n  macro audited(n)\n  end\nend\n\
                  macro inside()\n  quote\n    include Aud\n  end\nend\n\
                  class A\n  inside()\n  audited 1\nend";
    check_error(source, "audited", &["directly in a class"]);
}

// Calls

#[test]
fn argument_is_not_evaluated() {
    let skip = "macro skip(x)\n  quote\n  end\nend\n";
    check(&with(skip, "skip(panic(\"no\"))\nputs \"on\""), "on\n");
}

#[test]
fn wrong_arguments() {
    let audited = "macro audited(name, type)\nend\n";
    for (call, code, word) in [
        ("audited :theme", "audited :theme", "needs argument `type`"),
        (
            "audited :theme, String, 1",
            "1",
            "takes 2 arguments, 3 given",
        ),
        ("audited :theme, typ: String", "typ", "no parameter `typ`"),
        (
            "audited :theme, name: 1",
            "name: 1",
            "`name` is given twice",
        ),
    ] {
        let outcome = launch(&[("main.dzg", &with(audited, call))]);
        let [error] = &outcome.errors[..] else {
            panic!("{call}");
        };
        assert!(error.message.contains(word), "{}", error.message);
        let found = outcome.sources.text(error.span);
        assert!(code.contains(found), "{call}: {found}");
    }
    let pair = "macro pair(a, b)\n  quote\n    puts $a, $b\n  end\nend\n";
    check(
        &with(pair, "pair b: 1, a: 2\npair(3, b: 4)"),
        "2\n1\n3\n4\n",
    );
}

#[test]
fn block_of_a_call() {
    check_error(
        &with(TWICE, "twice"),
        "twice",
        &["needs a block", "twice do"],
    );
    check_error(
        &with(TWICE, "twice { puts 1 }"),
        "{",
        &["`twice do ... end`"],
    );
    let source = with(TWICE, "twice do |x|\n  puts 1\nend");
    check_error(&source, "|", &["not supported yet", "parameters"]);
    let source = "macro m()\nend\nm do\nend";
    check_error(source, "m", &["takes no block"]);
}

#[test]
fn return_from_a_block() {
    let source = "macro if_feature(name, &body)\n  quote\n    if $name == :a\n      $body\n    end\n  end\nend\n\
                  def f(x : Symbol) : Int\n  if_feature x do\n    return 5\n  end\n  6\nend\nputs f(:a), f(:b)";
    check(source, "5\n6\n");
}

// The code of a macro

#[test]
fn condition_in_a_macro() {
    let source = "macro m(flag)\n  if flag.value\n    quote\n      puts \"yes\"\n    end\n  end\nend\n\
                  m true\nputs \"-\"\nm false";
    check(source, "yes\n-\n");
}

#[test]
fn several_pieces() {
    let source = "macro m(names)\n  names.value.map do |name|\n    quote\n      puts $name\n    end\n  end\nend\n\
                  m [:a, :b, :c]";
    check(source, "a\nb\nc\n");
}

#[test]
fn wrong_result() {
    let source = "macro m()\n  5\nend\nm";
    check_error(source, "m", &["macro `m` must give `quote`", "`Int`"]);
    let source = "macro m(x)\n  x\nend\nm 1";
    check_error(source, "m 1", &["must give `quote`"]);
}

#[test]
fn names_of_the_program_in_a_macro() {
    let source =
        "def upper(x : String) : String\n  x\nend\nmacro m()\n  upper(\"a\")\n  nil\nend\nm";
    check_error(source, "upper", &["not supported yet", "`upper`"]);
    let source = "class Foo\nend\nLIMIT = 5\nmacro m()\n  a = LIMIT\n  Foo.new\n  nil\nend";
    let limit: &[&str] = &["not supported yet", "`LIMIT`"];
    let foo: &[&str] = &["not supported yet", "`Foo`"];
    check_errors(&[("main.dzg", source)], &[("LIMIT", limit), ("Foo", foo)]);
    for word in ["puts", "gets", "exit", "ARGS", "Log"] {
        let source = format!("macro m()\n  x = {word}\n  nil\nend");
        check_error(&source, word, &["not allowed in a macro", word]);
    }
}

#[test]
fn macros_run_before_the_program() {
    let source = "puts \"start\"\nmacro m()\n  panic \"bad\"\nend\nm";
    check_error(source, "panic \"bad\"", &["bad", "main.dzg:5"]);
}

#[test]
fn dbg_in_a_macro_and_values() {
    let source = "macro m(x)\n  dbg x.value\n  nil\nend\n\
                  m :theme\nm [:a, :b]\nm(-5)\nm \"a b\"\nm nil\nm 1.5\nputs 1";
    let outcome = launch(&[("main.dzg", source)]);
    let values = [":theme", "[:a, :b]", "-5", "\"a b\"", "nil", "1.5"];
    let expected = values.map(|value| format!("main.dzg:2:3: x.value = {value}\n"));
    assert_eq!(outcome.log, expected.concat());
    assert_eq!(outcome.output, "1\n");
}

#[test]
fn argument_that_is_not_a_literal() {
    let macro_m = "macro m(path)\n  x = path.value\n  nil\nend\n";
    let source = with(
        macro_m,
        "def file_name : String\n  \"a\"\nend\nm file_name()",
    );
    check_error(&source, "file_name()", &["needs a literal"]);
    let source = with(macro_m, "a = 1\nm \"#{a}\"");
    check_error(&source, "\"#{a}\"", &["needs a literal"]);
}

#[test]
fn piece_of_code_as_a_string() {
    let source = "macro m(name)\n  x = \"#{name}_id\"\n  nil\nend\nm :a";
    check_error(source, "\"#{name}_id\"", &["`name.value`"]);
    let source = "macro m(name)\n  name.size\n  nil\nend\nm \"a\"";
    check_error(source, "name.size", &["no method `size`", "`value`"]);
}

// What `$` inserts

#[test]
fn piece_is_whole() {
    let double = "macro d(x)\n  quote\n    $x * 2\n  end\nend\n";
    check(&with(double, "puts d(1 + 2)"), "6\n");
    let twice = "macro d(x)\n  quote\n    $x + $x\n  end\nend\n";
    let load = "def load : Int\n  puts \"load\"\n  1\nend\nputs d(load())";
    check(&with(twice, load), "load\nload\n2\n");
}

#[test]
fn quote_from_a_variable() {
    let source = "macro m(x)\n  part = quote\n    $x * 2\n  end\n  quote\n    $part + 1\n  end\nend\nputs m(3)";
    check(source, "7\n");
}

#[test]
fn ready_values() {
    let source = "macro m(x)\n  list = [1, 2]\n  text = \"a\\\"b\\\\ \\#{x}\\n\"\n  quote\n    \
                  puts $list.size, $(\"min\").value\n  end\nend";
    // `$(...)` is a name, and there is no such variable.
    assert!(
        !launch(&[("main.dzg", &with(source, "\nm 1"))])
            .errors
            .is_empty()
    );
    let source = "macro m(x)\n  list = [1, -2]\n  text = \"a\\\"b\\\\ \\#{x}\\tz\"\n  minus = -3\n  quote\n    \
                  puts $list.size, $text, $minus.abs, $(:x), $list\n    puts nil == $x, \"<#{$text}|#{$minus}>\"\n  \
                  end\nend\nx = 9\nm 1";
    check(
        source,
        "2\na\"b\\ #{x}\tz\n3\n9\n[1, -2]\nfalse\n<a\"b\\ #{x}\tz|-3>\n",
    );
    let source = "macro m()\n  x = {\"a\" => 1}\n  quote\n    puts $x\n  end\nend\nm";
    check_error(source, "m", &["`Hash` cannot be inserted", "macro `m`"]);
}

#[test]
fn names_from_values() {
    let source = "macro acc(field, type)\n  field = field.value\n  quote\n    $(field) : $type = \"x\"\n    \
                  def $(\"#{field}=\")(value : String)\n      puts $field\n      \
                  $(field) = value\n    end\n  end\nend\n\
                  class A\n  acc :theme, String\nend\na = A.new\na.theme = \"z\"\nputs a.theme";
    check(source, "theme\ntheme\nz\n");
}

#[test]
fn wrong_names() {
    let macro_m = "macro m(name)\n  name = name.value\n  quote\n    def $(name)\n      1\n    end\n  end\nend\n";
    for (value, shown) in [("\"two words\"", "two words"), ("\"if\"", "if"), ("5", "5")] {
        let call = format!("m {value}");
        check_error(
            &with(macro_m, &call),
            &call,
            &[shown, "cannot be a name", "`m`"],
        );
    }
}

#[test]
fn literal_in_a_string() {
    let source = "macro login(path)\n  quote\n    test \"requires login: #{$path}\" do\n      \
                  assert true\n    end\n    puts \"to #{$path}\"\n  end\nend\nlogin \"/orders\"";
    let outcome = launch(&[("main.dzg", source)]);
    assert_eq!(outcome.output, "to /orders\n");
    let file = outcome.sources.files().last().unwrap();
    assert!(
        file.text.contains("test \"requires login: /orders\" do"),
        "{}",
        file.text
    );
}

#[test]
fn types() {
    let source = "macro m(type)\n  quote\n    x : $type = 2\n    puts x\n  end\nend\nm Float";
    check(source, "2.0\n");
    let source = "macro m(type)\n  quote\n    x : $type = $type.new\n    puts x.y\n  end\nend\n\
                  module Shop\n  class Item\n    y : Int = 4\n  end\nend\nm Shop::Item";
    check(source, "4\n");
}

// Where the result goes

#[test]
fn result_in_an_expression() {
    let square = "macro square(x)\n  quote\n    y = $x\n    y * y\n  end\nend\n";
    check(&with(square, "puts square(3) + 1"), "10\n");
    check(
        &with(square, "puts \"#{square(2)}\", [square(3)]"),
        "4\n[9]\n",
    );
    let nothing = "macro m()\n  quote\n  end\nend\n";
    check_error(
        &with(nothing, "x = m"),
        "m",
        &["a value is needed", "nothing"],
    );
    let several = "macro m()\n  [quote\n    1\n  end, quote\n    2\n  end]\nend\n";
    check_error(
        &with(several, "x = m"),
        "m",
        &["a value is needed", "2 pieces"],
    );
    let nil = "macro m()\n  nil\nend\n";
    check_error(&with(nil, "puts m"), "m", &["a value is needed"]);
}

#[test]
fn result_with_a_condition() {
    let log = "macro log(x)\n  quote\n    puts $x\n    puts $x\n  end\nend\n";
    check(&with(log, "log 1 if false\nlog 2 if true"), "2\n2\n");
    check(
        &with(log, "log 1 unless true\nlog 2 unless false"),
        "2\n2\n",
    );
    check("macro log(x)\nend\nlog 1 if true\nputs 3", "3\n");
}

#[test]
fn code_in_a_wrong_place() {
    let method = "macro m()\n  quote\n    def z\n      1\n    end\n  end\nend\n";
    let source = with(method, "def f\n  m\nend");
    check_error(&source, "m", &["`def`", "not allowed", "macro `m`"]);
    let puts = "macro m()\n  quote\n    puts 1\n  end\nend\n";
    let source = with(puts, "class A\n  m()\nend");
    check_error(&source, "m()", &["directly in a class", "macro `m`"]);
}

// Variables

#[test]
fn variables_of_a_macro() {
    let double =
        "macro double(value)\n  quote\n    result = $value\n    result + result\n  end\nend\n";
    let source = with(double, "result = 5\nputs double(result + 1)\nputs result");
    check(&source, "12\n5\n");
    let source = "macro m()\n  quote\n    temp = 1\n  end\nend\nm\nputs temp";
    check_error(source, "temp", &["unknown name `temp`"]);
    let source =
        "macro m()\n  quote\n    [1].each do |x|\n      puts x\n    end\n  end\nend\nm\nputs x";
    check_error(source, "x", &["unknown name `x`"]);
}

#[test]
fn variables_in_a_piece() {
    let source = "macro each_twice(&body)\n  quote\n    [1, 2].each do |i|\n      $body\n    end\n  end\nend\n\
                  i = 7\neach_twice do\n  each_twice do\n    puts i\n  end\nend";
    check(source, "7\n7\n7\n7\n");
    let source = "macro m(x)\n  quote\n    f = ->(a : Int) { a + $x }\n    f.call(1)\n  end\nend\na = 10\nputs m(a)";
    check(source, "11\n");
    let source = "macro m(x)\n  quote\n    y = $x\n    Point.new(y:)\n  end\nend\nstruct Point\n  y : Int\nend\nputs m(3)";
    check(source, "Point(y: 3)\n");
}

#[test]
fn macro_changes_a_variable_outside() {
    let source = "macro increase(x)\n  quote\n    $x += 1\n  end\nend\nn = 1\nincrease(n)\nputs n";
    check(source, "2\n");
}

#[test]
fn fields_in_a_macro() {
    let class = "class A\n  count : Int = 7\n  def go : Int\n    m\n  end\nend\na = A.new\nputs a.go, a.count";
    let macro_m = |code: &str| format!("macro m()\n  quote\n    {code}\n  end\nend\n");
    let source = with(&macro_m("count += 1\n    count"), class);
    check(&source, "8\n8\n");
    let source = with(&macro_m("self.count = 5\n    1"), class);
    check(&source, "1\n5\n");
    let source = with(&macro_m("count = 0\n    count + 1"), class);
    check(&source, "1\n7\n");
}

#[test]
fn name_from_a_value_is_written_at_the_call() {
    let source = "macro set(name)\n  quote\n    $(name) = 5\n  end\nend\nset :total\nputs total";
    check(source, "5\n");
}

// Declarations

const STATUS: &str = "macro status_methods(names)\n  names.value.map do |name|\n    quote\n      \
                      def $(\"#{name}?\") : Bool\n        status == $name\n      end\n    end\n  end\nend\n";

#[test]
fn methods_from_a_list() {
    let class = "class Order\n  status : Symbol = :draft\n  status_methods [:draft, :paid]\nend\n";
    let source = format!("{STATUS}{class}o = Order.new\nputs o.draft?, o.paid?");
    check(&source, "true\nfalse\n");
    let source = format!("{STATUS}{class}puts Order.new.sent?");
    check_error(&source, "Order.new.sent?", &["no method `sent?`"]);
}

#[test]
fn method_already_exists() {
    let own = "  def draft? : Bool\n    true\n  end\n";
    let call = "  status_methods [:draft]\n";
    for body in [format!("{own}{call}"), format!("{call}{own}")] {
        let source = format!("{STATUS}class Order\n  status : Symbol = :draft\n{body}end");
        let outcome = launch(&[("main.dzg", &source)]);
        assert_eq!(outcome.errors.len(), 1);
        assert!(outcome.errors[0].message.contains("draft?"));
    }
}

#[test]
fn private_method_from_a_macro() {
    let source = "macro m()\n  quote\n    def hid : Int\n      1\n    end\n  end\nend\n\
                  class A\n  private\n  m()\nend\nputs A.new.hid";
    check_error(source, "A.new.hid", &["`hid` is a `private` method"]);
}

#[test]
fn class_from_a_macro() {
    let source = "macro cls(name)\n  quote\n    class $(name.value)\n      x : Int = 1\n    end\n  end\nend\n\
                  puts Point.new.x\ncls :Point\nputs Point.new.x";
    check(source, "1\n1\n");
}

#[test]
fn everything_a_macro_can_declare() {
    let source = "mixin Named\n  def hi : Int\n    8\n  end\nend\n\
                  macro all()\n  quote\n    LIMIT = 3\n    def helper : Int\n      LIMIT\n    end\n    \
                  struct Size\n      w : Int\n    end\n    enum Color\n      red\n    end\n  end\nend\n\
                  macro body()\n  quote\n    include Named\n    MAX = 2\n    name : Int = 1\n  end\nend\n\
                  all\nclass A\n  body()\nend\n\
                  puts helper, Size.new(w: 5), Color.red, A.new.hi, A::MAX, A.new.name";
    check(source, "3\nSize(w: 5)\nred\n8\n2\n1\n");
}

// Macros in macros

#[test]
fn macro_in_a_macro() {
    let source = "macro twice(x)\n  quote\n    $x + $x\n  end\nend\n\
                  macro four(x)\n  quote\n    twice(twice($x))\n  end\nend\nputs four(3)";
    check(source, "12\n");
    let source = with(TWICE, "twice do\n  twice do\n    puts 1\n  end\nend");
    check(&source, "1\n1\n1\n1\n");
}

#[test]
fn macro_without_an_end() {
    let source = "macro again()\n  quote\n    again\n  end\nend\nputs 1\nagain";
    check_line(source, 7, &["`again`", "100"]);
    // Twice as many calls at every step.
    let source = "macro again()\n  quote\n    again\n    again\n  end\nend\nagain";
    check_line(source, 7, &["`again`"]);
}

#[test]
fn text_without_an_end() {
    let source = "macro grow(x)\n  quote\n    grow([$x, $x])\n  end\nend\ngrow(1)";
    check_line(source, 6, &["`grow`"]);
}

// Errors

#[test]
fn unknown_name_in_a_quote() {
    let source = "macro audited(n)\n  quote\n    log_change($n)\n  end\nend\n\n\naudited 1";
    check_line(source, 8, &["`log_change`", "macro `audited`"]);
}

#[test]
fn error_in_a_piece() {
    let source = with(
        TWICE
            .replace("    $body\n    $body\n", "    $body\n")
            .as_str(),
        "twice do\n  putss 1\nend",
    );
    check_error(&source, "putss 1", &["`putss`"]);
    let source = "macro a(x)\n  quote\n    b($x)\n  end\nend\nmacro b(x)\n  quote\n    $x + 1\n  end\nend\nz = a(oops)";
    check_error(source, "oops", &["`oops`"]);
}

#[test]
fn own_error() {
    let source = "macro m(x)\n  compile_error \"name must be a symbol\"\nend\nputs 1\nm 5";
    check_error(source, "m 5", &["name must be a symbol"]);
    check_error(
        "compile_error \"a\"",
        "compile_error \"a\"",
        &["only allowed in `macro`"],
    );
}

#[test]
fn panic_in_a_quote() {
    let source = "macro part(x)\n  quote\n    1 / $x\n  end\nend\nputs part(1)\nputs part(0)";
    check_panic(source, "1\n", "part(0)", &["division by zero"]);
}

#[test]
fn panic_in_a_macro() {
    let source = "macro m(x)\n  y = [1]\n  y[5]\nend\nm 1";
    check_error(
        source,
        "y[5]",
        &["no element with index 5", "`m`", "main.dzg:5"],
    );
}

#[test]
fn macro_that_never_ends() {
    let words = ["macro `m` was stopped", "10000000 steps"];
    for body in ["while true\n  end", "[1].each { |x| loop { } }"] {
        check_error(&format!("macro m\n  {body}\nend\nputs 1\nm"), "m", &words);
    }
}

#[test]
fn long_macro() {
    let source = "macro m\n  i = 0\n  while i < 1000000\n    i += 1\n  end\n  quote\n    puts 1\n  \
                  end\nend\nm";
    let outcome = launch(&[("main.dzg", source)]);
    assert_eq!(outcome.output, "1\n");
}

#[test]
fn dbg_and_assert_show_names_as_they_are_written() {
    let source =
        "macro m(x)\n  quote\n    result = $x\n    dbg result + 1\n    result.foo\n  end\nend\nm 5";
    check_error(source, "m 5", &["no method `foo`", "macro `m`"]);
    let source = source.replace("    result.foo\n", "");
    let outcome = launch(&[("main.dzg", &source)]);
    assert_eq!(outcome.log, "main.dzg:7:1: result + 1 = 6\n");
}

// Projects

#[test]
fn macro_from_another_file() {
    let main = "twice do\n  puts 1\nend";
    check_files(&[("lib/macros.dzg", TWICE), ("main.dzg", main)], "1\n1\n");
    let main = "\n\ntwice do\n  putss 1\nend";
    let words: &[&str] = &["`putss`"];
    let files = [("lib/macros.dzg", TWICE), ("main.dzg", main)];
    let outcome = launch(&files);
    let shown = outcome.errors[0].render(&outcome.sources);
    assert!(shown.starts_with("main.dzg:4:3: "), "{shown}");
    assert!(shown.contains(words[0]));
}

#[test]
fn commands_of_another_file() {
    let library = "macro make()\n  quote\n    def made : Int\n      4\n    end\n  end\nend\n\
                   macro say()\n  quote\n    puts \"a\"\n  end\nend\nmake\n";
    check_files(
        &[("lib/text.dzg", library), ("main.dzg", "puts made")],
        "4\n",
    );
    let library = with(library, "say\n");
    let words: &[&str] = &["main.dzg"];
    check_errors(
        &[("lib/text.dzg", &library), ("main.dzg", "puts made")],
        &[("say", words)],
    );
}

#[test]
fn macros_in_dynamic_files() {
    let source = with(
        &format!("# dynamic\n{TWICE}"),
        "twice do\n  puts 1.foo\nend",
    );
    check_panic(&source, "", "1.foo", &["`foo`"]);
}

#[test]
fn file_without_macros_stays_as_it_is() {
    let outcome = launch(&[("a.dzg", TWICE), ("b.dzg", "macros = 1\nputs macros")]);
    assert_eq!(outcome.output, "1\n");
    let expanded = outcome
        .sources
        .files()
        .iter()
        .filter(|file| file.expansion.is_some());
    assert_eq!(
        expanded.count(),
        1,
        "only the file with a macro has a new text"
    );
}

#[test]
fn array_of_pieces() {
    let source = "macro m(names)\n  parts = names.value.map do |name|\n    quote\n      puts $name\n    end\n  end\n  \
                  quote\n    puts \"start\"\n    PLACE\n    puts \"end\"\n  end\nend\nm [1, 2]";
    check(&source.replace("PLACE", "$parts"), "start\n1\n2\nend\n");
    // In an expression it is an array.
    let source = source.replace("PLACE", "x = $parts\n    dbg x.size");
    let values = source.replace("puts $name", "$name + 1");
    check(
        &values.replace("dbg x.size", "puts x"),
        "start\n[2, 3]\nend\n",
    );
    let source = source.replace("puts $name", "def f\n      end");
    check_error(&source, "m [1, 2]", &["macro `m`"]);
}

#[test]
fn type_as_an_argument() {
    check(
        "macro field_of(name, type)\n  quote\n    $(name.value) : $type = []\n  end\nend\n\
         class A\n  field_of :tags, Array(String)\n  field_of(:ids, type: Array(Int?))\nend\n\
         a = A.new\na.tags << \"x\"\na.ids << nil\nputs a",
        "A(tags: [\"x\"], ids: [nil])\n",
    );
}

/// Names from the library of the language are visible in the code of a macro too.
#[test]
fn json_in_a_macro() {
    check(
        "macro known\n  names = JSON.parse(\"[\\\"a\\\", \\\"b\\\"]\", Array(String))\n  \
         text = names.to_json\n  size = names.size\n  quote\n    puts $size, $text\n  end\nend\nknown\n",
        "2\n[\"a\",\"b\"]\n",
    );
    check_error(
        "macro known\n  x = JSON.parse(\"[\", Int)\n  quote\n    puts $x\n  end\nend\nknown\n",
        "JSON.parse(\"[\", Int)",
        &["JsonError"],
    );
}

#[test]
fn full_names_in_a_macro() {
    for call in ["Kernel.puts 1", "Kernel.gets", "Kernel.exit"] {
        let source = format!("macro m()\n  {call}\n  nil\nend\nm");
        check_error(&source, call, &["not allowed in a macro", "`Kernel."]);
    }
    let source =
        "macro m()\n  n = Kernel.loop { break 2 }\n  quote\n    Kernel.puts $n\n  end\nend\nm";
    check(source, "2\n");
}

/// The line above can go on, `|` can end the parameters of a block, and a call can end with a block.
#[test]
fn piece_is_whole_after_any_sign() {
    let quote =
        |code: &str, call: &str| format!("macro m(x)\n  quote\n    {code}\n  end\nend\n{call}");
    check(&quote("2 *\n      $x", "puts m(2 + 3)"), "10\n");
    let block = quote("[1].map { |v| $x * 2 * v }", "puts m(1 + 2)");
    check(&block, "[6]\n");
    check(&quote("6 | $x", "puts m(1 < 2 ? 1 : 0)"), "7\n");
    check(
        &quote("puts $x", "m([1, 2].map do |v| v + 1 end)"),
        "[2, 3]\n",
    );
    let lines = quote("[1, 2].each do |v|\n      $x\n    end", "m(puts(3))");
    check(&lines, "3\n3\n");
    let pattern = "case 5\n      in 1 | $x then puts \"yes\"\n      in _ then puts \"no\"\n    end";
    check(&quote(pattern, "m(5)"), "yes\n");
}

#[test]
fn struct_of_one_value() {
    let ids = "macro ids(name, type)\n  quote\n    struct $name($type)\n    \
               struct Late($type)\n      def twice : $type\n        value * 2\n      end\n    \
               end\n  end\nend\n";
    check(
        &with(
            ids,
            "ids OrderId, Int\nputs [OrderId.new(5)], Late.new(2).twice",
        ),
        "[OrderId(5)]\n4\n",
    );
}

#[test]
fn second_names_of_types() {
    let named = "macro named(name, item)\n  quote\n    type $name = Array($item)\n  end\nend\n";
    check(
        &with(named, "named Rows, Int\nx : Rows = [1]\nputs x"),
        "[1]\n",
    );
    // `Rows` of the module, where the macro is written.
    let shop = "module Shop\n  type Rows = Array(Int)\n  macro add\n    quote\n      \
                def rows : Rows\n        [1]\n      end\n    end\n  end\nend\n\
                type Rows = String\n";
    check(
        &with(shop, "Shop.add\nx : Array(Int) = rows\nputs x"),
        "[1]\n",
    );
    let taking = "macro m(type)\n  quote\n    x : $type = [2]\n    puts x\n  end\nend\n";
    check(&with(taking, "type Rows = Array(Int)\nm Rows"), "[2]\n");
}

/// `use` is for macros, a second name of a type still needs its module.
#[test]
fn use_does_not_open_second_names() {
    let shop = "module Shop\n  type Rows = Array(Int)\n  macro add\n    quote\n      puts 1\n    \
                end\n  end\nend\nuse Shop\nadd\n";
    check(&with(shop, "x : Shop::Rows = [2]\nputs x"), "1\n[2]\n");
    check_error(
        &with(shop, "x : Rows = [2]"),
        "Rows",
        &["there is no type `Rows`"],
    );
}
