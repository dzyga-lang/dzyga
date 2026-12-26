//! Scenarios of the `format` spec about the text itself.

use std::collections::HashSet;

use dzyga_fmt::{Formatted, format, format_spinfile};
use dzyga_syntax::{Style, macro_names};

const USUAL: Style = Style {
    indent: 2,
    indent_branches: true,
    max_blank_lines: 1,
    hash_spaces: false,
    align_columns: true,
};

fn text(result: Result<Formatted, Vec<dzyga_syntax::Error>>, source: &str) -> String {
    match result {
        Ok(Formatted::Text(text)) => text,
        other => panic!("{source}\n{other:?}"),
    }
}

#[track_caller]
fn check_style(style: Style, source: &str, expected: &str) {
    let macros = macro_names(source);
    let once = text(format(source, &style, &macros), source);
    assert_eq!(once, expected, "from:\n{source}");
    let twice = text(format(&once, &style, &macros), &once);
    assert_eq!(twice, once, "the second time");
}

#[track_caller]
fn check(source: &str, expected: &str) {
    check_style(USUAL, source, expected);
}

#[track_caller]
fn check_same(source: &str) {
    check(source, source);
}

// The meaning does not change

#[test]
fn spaces_with_a_meaning_stay() {
    for line in [
        "foo [1]",
        "foo[1]",
        "foo (1)",
        "foo(1)",
        "puts(-x)",
        "a ? b : c",
    ] {
        check_same(&format!("{line}\n"));
    }
    check("x = 5\nputs(x -1)\n", "x = 5\nputs(x - 1)\n");
}

#[test]
fn paths_from_the_top() {
    check_same("puts ::Http::MAX\nputs(::Http)\nx = [::A, 1..::B]\n");
    check("x=::A\ny = 1+::B\n", "x = ::A\ny = 1 + ::B\n");
    check(
        "extend ::Shop::Cart\ndef f\n1\nend\nend\n",
        "extend ::Shop::Cart\n  def f\n    1\n  end\nend\n",
    );
    check(
        "test \"a\" do\nstub ::Http.get(url)\n1\nend\nputs 1\nend\n",
        "test \"a\" do\n  stub ::Http.get(url)\n    1\n  end\n  puts 1\nend\n",
    );
}

#[test]
fn broken_code_is_an_error() {
    let errors = format("def f\n  1\n", &USUAL, &HashSet::new()).unwrap_err();
    assert_eq!(errors.len(), 1);
}

#[test]
fn macros_of_other_files() {
    let macros = HashSet::from(["twice".to_string()]);
    let source = "class A\ntwice   :a\nend\n";
    let new = text(format(source, &USUAL, &macros), source);
    assert_eq!(new, "class A\n  twice :a\nend\n");
}

// Indents

#[test]
fn bodies() {
    check(
        "\
class A
def f(x : Int) : Int
if x > 1
1
elsif x > 0
2
else
3
end
end
end
[1].each do |n|
case n
in 1
puts 1
in _ then puts 2
end
begin
puts 1
rescue e : Error
puts 2
finally
puts 3
end
end
",
        "\
class A
  def f(x : Int) : Int
    if x > 1
      1
    elsif x > 0
      2
    else
      3
    end
  end
end
[1].each do |n|
  case n
    in 1
      puts 1
    in _ then puts 2
  end
  begin
    puts 1
  rescue e : Error
    puts 2
  finally
    puts 3
  end
end
",
    );
}

/// What is under `struct OrderId(Int)` without a deeper indent is not its body.
#[test]
fn structs_of_one_value() {
    check(
        "struct OrderId(Int)\nstruct Email( String )\n    def domain : String\n    \
         value\n    end\nend\ndef show(id : OrderId) : String\nid.to_s\nend\n",
        "struct OrderId(Int)\nstruct Email(String)\n  def domain : String\n    value\n  \
         end\nend\ndef show(id : OrderId) : String\n  id.to_s\nend\n",
    );
    check(
        "module Shop\nstruct OrderId(Int)\n\ndef a : Int\n5\nend\nend\n",
        "module Shop\n  struct OrderId(Int)\n\n  def a : Int\n    5\n  end\nend\n",
    );
    check_same("struct Box(T)\n  item : T\nend\n");
    check(
        "struct Box(T)\nitem : T\nend\n",
        "struct Box(T)\n  item : T\nend\n",
    );
}

#[test]
fn call_chain() {
    check(
        "\
def f
names
    .map { |n| n }
      .select do |n|
n.size > 1
    end
.first
end
",
        "\
def f
  names
    .map { |n| n }
    .select do |n|
      n.size > 1
    end
    .first
end
",
    );
}

#[test]
fn brackets_on_several_lines() {
    check(
        "\
x = [
1,
    2,
]
f(
a: 1,
b: {
\"c\" => 2,
},
)
y = 1 +
2 +
3
",
        "\
x = [
  1,
  2,
]
f(
  a: 1,
  b: {
    \"c\" => 2,
  },
)
y = 1 +
  2 +
  3
",
    );
}

#[test]
fn indent_of_the_style() {
    let style = Style { indent: 4, ..USUAL };
    check_style(
        style,
        "def f\n  if true\n    1\n  end\nend\n",
        "def f\n    if true\n        1\n    end\nend\n",
    );
}

#[test]
fn flat_branches() {
    let style = Style {
        indent_branches: false,
        ..USUAL
    };
    check_style(
        style,
        "case 1\n  in 1\n    puts 1\n  in _\n    puts 2\nend\n",
        "case 1\nin 1\n  puts 1\nin _\n  puts 2\nend\n",
    );
}

// Spaces

#[test]
fn signs() {
    for (source, expected) in [
        ("b = 2\na=1+2 *b", "b = 2\na = 1 + 2 * b"),
        ("f( 1,2 )", "f(1, 2)"),
        ("x = [ 1 ]", "x = [1]"),
        ("x = 1 .. 5", "x = 1..5"),
        ("x.map{|n|n+1}", "x.map { |n| n + 1 }"),
        ("! ok", "!ok"),
        ("f(* items)", "f(*items)"),
        ("f(& block)", "f(&block)"),
        ("x = - 1", "x = -1"),
        ("f = ->( n : Int ){n}", "f = ->(n : Int) { n }"),
        ("x   =   1   ", "x = 1"),
        ("a . b", "a.b"),
        ("puts 1   if   true", "puts 1 if true"),
    ] {
        check(&format!("{source}\n"), &format!("{expected}\n"));
    }
}

#[test]
fn colon_before_a_type() {
    for (source, expected) in [
        (
            "def a(n:Int, m: Int, k : Int):Int",
            "def a(n : Int, m : Int, k : Int) : Int",
        ),
        ("def a:Int", "def a : Int"),
        ("def a: Int?", "def a : Int?"),
        (
            "def a(*xs:Int, &f:(Int)->Int)",
            "def a(*xs : Int, &f : (Int) -> Int)",
        ),
        (
            "def a(x: borrow Array(Int))",
            "def a(x : borrow Array(Int))",
        ),
        ("def a(x:T?):T? forall T", "def a(x : T?) : T? forall T"),
        ("def if:Int", "def if : Int"),
        ("def end(n:Int):Int", "def end(n : Int) : Int"),
        // Names of arguments and conditions in default values.
        (
            "def a(n: Int = b(c: 1), m:Int = x ? 1 : 2)",
            "def a(n : Int = b(c: 1), m : Int = x ? 1 : 2)",
        ),
        (
            "def a(\nn:Int,\nlong: Int\n):Int",
            "def a(\n  n : Int,\n  long : Int\n) : Int",
        ),
    ] {
        check(&format!("{source}\nend\n"), &format!("{expected}\nend\n"));
    }
    check(
        "class A\n  def ==(o:A):Bool\n    true\n  end\n  def x=(v:Int)\n  end\n  \
         def [](i:Int):Int\n    i\n  end\n  def self.b:Int\n    1\n  end\n  \
         def ok?:Bool\n    b(n: 1)\n  end\nend\n",
        "class A\n  def ==(o : A) : Bool\n    true\n  end\n  def x=(v : Int)\n  end\n  \
         def [](i : Int) : Int\n    i\n  end\n  def self.b : Int\n    1\n  end\n  \
         def ok? : Bool\n    b(n: 1)\n  end\nend\n",
    );
    check(
        "mixin M\n  abstract def a(n:Int):Int\n  abstract def b: Int\nend\n",
        "mixin M\n  abstract def a(n : Int) : Int\n  abstract def b : Int\nend\n",
    );
    check(
        "f = ->(n:Int, m: Int) { g(n: m) }\n",
        "f = ->(n : Int, m : Int) { g(n: m) }\n",
    );
    check(
        "enum S\n  circle(r:Float, name: String)\n  dot\nend\n",
        "enum S\n  circle(r : Float, name : String)\n  dot\nend\n",
    );
    check(
        "shared Hits: Table(String, Int)\n",
        "shared Hits : Table(String, Int)\n",
    );
    check(
        "decorator d(n:Int)\n  around do |call|\n    call.run\n  end\nend\n",
        "decorator d(n : Int)\n  around do |call|\n    call.run\n  end\nend\n",
    );
    check(
        "matcher near(n:Int)\n  match do |v|\n    true\n  end\nend\n",
        "matcher near(n : Int)\n  match do |v|\n    true\n  end\nend\n",
    );
    check(
        "test \"a\" do\n  stub Http.get(url:String):String\n    \"a\"\n  end\nend\n",
        "test \"a\" do\n  stub Http.get(url : String) : String\n    \"a\"\n  end\nend\n",
    );
    check(
        "macro m(name)\n  quote\n    def $name(n:Int): Int\n      f(a: 1)\n    end\n  end\nend\n",
        "macro m(name)\n  quote\n    def $name(n : Int) : Int\n      f(a: 1)\n    end\n  end\nend\n",
    );
}

#[test]
fn colon_after_the_name_of_an_argument() {
    for line in [
        "a(n: 1, m: X)",
        "a n: 1",
        "User.new(name: \"a\", role: :guest)",
        "x = a(b: c(d: 1))",
        "x = y ? A : B",
        "f = ->() { a(n: X) }",
        "raise Failed.new(code: 1) if x",
    ] {
        check_same(&format!("{line}\n"));
    }
    check_same("def f\n  a(n: 1)\nend\n");
    // Words of declarations can be ordinary names.
    check_same("matcher = 1\nstub = 2\na(matcher: 1, stub: 2)\n");
}

#[test]
fn types_in_a_column() {
    check_same("def a(\n  n    : Int,\n  long : Int\n)\nend\n");
}

#[test]
fn hash() {
    let source = "x = { \"a\"=>1 }\n";
    check(source, "x = {\"a\" => 1}\n");
    let style = Style {
        hash_spaces: true,
        ..USUAL
    };
    check_style(style, source, "x = { \"a\" => 1 }\n");
    check_style(style, "x = {\"a\" => 1}\n", "x = { \"a\" => 1 }\n");
    // An empty one and a block are the same in both styles.
    check_style(style, "x = { }\nf {1}\n", "x = {}\nf { 1 }\n");
}

// Columns

#[test]
fn branches_in_columns() {
    let source = "\
case n
  in 0       then \"empty\"
  in 1 | 2   then \"few\"
  in _
    \"many\"
end
";
    check_same(source);
    let style = Style {
        align_columns: false,
        ..USUAL
    };
    check_style(
        style,
        source,
        "\
case n
  in 0 then \"empty\"
  in 1 | 2 then \"few\"
  in _
    \"many\"
end
",
    );
}

#[test]
fn comments_in_columns() {
    let source = "x = 1      # one\nlong = 22  # two\n";
    check_same(source);
    let style = Style {
        align_columns: false,
        ..USUAL
    };
    check_style(style, source, "x = 1  # one\nlong = 22  # two\n");
    check_same("x = 1      # one\ny = 2\nputs 1     # two\n");
    check(
        "x = 1      # one\n\nputs 1     # two\n",
        "x = 1  # one\n\nputs 1  # two\n",
    );
    // The column moves together with the code.
    check(
        "x=1        # one\nlong=22    # two\n",
        "x = 1        # one\nlong = 22    # two\n",
    );
}

// Empty lines and the end of the file

#[test]
fn extra_empty_lines() {
    let source = "\n\ndef a\n  1\nend\n\n\n\ndef b\n  2\nend";
    check(source, "def a\n  1\nend\n\ndef b\n  2\nend\n");
    let style = Style {
        max_blank_lines: 2,
        ..USUAL
    };
    check_style(style, source, "def a\n  1\nend\n\n\ndef b\n  2\nend\n");
    check("x = 1\n\n\n", "x = 1\n");
}

#[test]
fn empty_file() {
    for source in ["", "\n", "\n  \n\n", "\r\n"] {
        check(source, "");
    }
}

#[test]
fn windows_file() {
    check(
        "def f\r\nx=1\r\n\r\n\r\n\r\nx\r\nend",
        "def f\r\n  x = 1\r\n\r\n  x\r\nend\r\n",
    );
    // The first line decides.
    check("x = 1\ny = 2\r\n", "x = 1\ny = 2\n");
}

// Comments

#[test]
fn description_with_an_example() {
    check(
        "\
class A
# Adds.   Two   numbers
#
#     add( 1,2 )  # => 3
def add(a : Int, b : Int) : Int
a + b
end
end
",
        "\
class A
  # Adds.   Two   numbers
  #
  #     add( 1,2 )  # => 3
  def add(a : Int, b : Int) : Int
    a + b
  end
end
",
    );
}

#[test]
fn comment_after_code() {
    check("x = 1 # one\n", "x = 1  # one\n");
    check("f(1)      # => 3\n", "f(1)  # => 3\n");
}

#[test]
fn comment_at_the_end_of_a_body() {
    check(
        "def f\n1\n# last\nend\n\n# after\n",
        "def f\n  1\n  # last\nend\n\n# after\n",
    );
    check(
        "if true\n1\n  # in the body\nelse\n2\nend\n",
        "if true\n  1\n  # in the body\nelse\n  2\nend\n",
    );
    check_same("if true\n  1\n# about else\nelse\n  2\nend\n");
}

#[test]
fn only_comments() {
    check("  # a\n    # b\n", "# a\n# b\n");
}

#[test]
fn dynamic_mark() {
    check("# dynamic\nx=1\n", "# dynamic\nx = 1\n");
    // It does nothing in the second line, and that has to stay so.
    check("\n# dynamic\nx=1\n", "\n# dynamic\nx = 1\n");
    check("\n\n\n# dynamic\nx=1\n", "\n# dynamic\nx = 1\n");
    // `#!` stays first.
    let script = "#!/usr/bin/env dzyga run\n";
    let source = format!("{script}  # dynamic\nputs 1\n");
    check(&source, &format!("{script}\n# dynamic\nputs 1\n"));
}

// Strings

#[test]
fn code_in_a_string() {
    check(
        "x = 1\nputs \"a  b #{ x+1 }\"\n",
        "x = 1\nputs \"a  b #{x + 1}\"\n",
    );
    check(
        "x = 1\nputs \"#{ \"in  #{ x*2 }\" }\"\n",
        "x = 1\nputs \"#{\"in  #{x * 2}\"}\"\n",
    );
}

#[test]
fn long_string() {
    check(
        "def f\nputs \"\"\"\n  one\n\n    two   #{ 1+1 }\n  \"\"\"\nend\n",
        "def f\n  puts \"\"\"\n    one\n\n      two   #{1 + 1}\n    \"\"\"\nend\n",
    );
    check(
        "    puts \"\"\"\n      one\n    \"\"\"\n",
        "puts \"\"\"\n  one\n\"\"\"\n",
    );
}

// What stays as it is

#[test]
fn code_of_a_macro() {
    check(
        "macro m\nquote\nx=1\ny  =  2\nend\nend\n",
        "macro m\n  quote\n    x=1\n    y = 2\n  end\nend\n",
    );
}

#[test]
fn name_of_a_test() {
    check(
        "describe \"a\" do\nshould have_balance( 50 )\nend\n",
        "describe \"a\" do\n  should have_balance( 50 )\nend\n",
    );
}

#[test]
fn spinfile() {
    let source = "# Shop\ndzyga   \"0.1\"\n\n\nenvironments :development,:test,\n:production";
    let new = text(format_spinfile(source, &USUAL), source);
    assert_eq!(
        new,
        "# Shop\ndzyga \"0.1\"\n\nenvironments :development, :test,\n  :production\n"
    );
}

#[test]
fn rust_def() {
    check(
        "module A\nrust def   f( a : Int ) : Int\n    internal rust def g\ndef h\n1\nend\nend\n",
        "module A\n  rust def f(a : Int) : Int\n  internal rust def g\n  def h\n    1\n  end\nend\n",
    );
}

#[test]
fn second_names_of_types() {
    check(
        "type  Rows=Array( Int )\ninternal   type Pairs( T )=Array((T,T))\nmodule A\n\
         type Act=Int->Int\nend\ntype=5\n",
        "type Rows = Array(Int)\ninternal type Pairs(T) = Array((T, T))\nmodule A\n  \
         type Act = Int -> Int\nend\ntype = 5\n",
    );
    check_same("type Rows =\n  Array(Int)\nputs 1\n");
}
