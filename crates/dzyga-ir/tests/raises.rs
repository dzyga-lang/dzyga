//! Errors before the run: `raises`, and `rescue` that has nothing to catch. The word `try` is
//! allowed and changes nothing, so every piece of code here is also checked without it.

use dzyga_ir::{Console, lower, lower_files, lower_project_tests};
use dzyga_syntax::{Error, Sources, parse, parse_one, parse_part};

const START: &str = "\
error NotFound
  id : Int = 0
end
error Timeout
  seconds : Int = 0
end
error Invalid
  id : Int = 0
end
class User
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id:) if id > 2
  \"user\"
end
def find_number(id : Int) : Int raises NotFound
  raise NotFound.new(id:) if id > 2
  id
end
def load(id : Int) : String raises NotFound, Invalid
  raise Invalid if id == 0
  try find(id)
end
def any(id : Int) : String raises Error
  try load(id)
end
def add(a : Int, b : Int) : Int
  a + b
end
def show(text : String) : String
  text
end
struct Vec
  x : Int = 0
  def +(other : Vec) : Vec raises Invalid
    raise Invalid if x > 100
    Vec.new(x: x + other.x)
  end
  def [](i : Int) : Int raises NotFound
    raise NotFound if i > 0
    x
  end
  def []=(i : Int, value : Int)
  end
end
class Box
  writable n : Int = 0
  def n : Int raises NotFound
    raise NotFound if true
    1
  end
end
ids = [1, 5]
";

type Found = Vec<(String, String)>;

/// Type errors: the place in the code and the text.
fn found(source: &str) -> Found {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{e:?}")));
    if let Err(e) = lowered.program {
        panic!("{e:?}");
    }
    let text = |e: Error| (source[e.span.start..e.span.end].to_string(), e.message);
    lowered.type_errors.into_iter().map(text).collect()
}

/// The same code without the word `try`.
fn no_try(code: &str) -> String {
    code.replace("try ", "")
}

/// The code has only these errors: the place and the words in the text.
#[track_caller]
fn all_wrong(code: &str, expected: &[(&str, &[&str])]) {
    wrong_as_written(code, expected);
    if code.contains("try ") {
        let places: Vec<String> = expected.iter().map(|(place, _)| no_try(place)).collect();
        let words = expected.iter().map(|(_, words)| *words);
        let expected: Vec<_> = places.iter().map(String::as_str).zip(words).collect();
        wrong_as_written(&no_try(code), &expected);
    }
}

#[track_caller]
fn wrong_as_written(code: &str, expected: &[(&str, &[&str])]) {
    let found = found(&format!("{START}{code}"));
    let places: Vec<&str> = found.iter().map(|(place, _)| place.as_str()).collect();
    let wanted: Vec<&str> = expected.iter().map(|(place, _)| *place).collect();
    assert_eq!(places, wanted, "{code}: {found:?}");
    for ((_, message), (_, words)) in found.iter().zip(expected) {
        for word in *words {
            assert!(message.contains(word), "{code}: {message}");
        }
    }
    // The same code in a dynamic file.
    let source = format!("# dynamic\n{START}{code}");
    let tree = parse_one(&source, 0).unwrap();
    let lowered = lower_files(&[tree], 0, &Sources::one("a.dzg", &source));
    assert_eq!(lowered.type_errors, [], "{code}");
}

#[track_caller]
fn wrong(code: &str, place: &str, words: &[&str]) {
    all_wrong(code, &[(place, words)]);
}

#[track_caller]
fn right(code: &str) {
    for code in [code.to_string(), no_try(code)] {
        let source = format!("{START}{code}");
        assert_eq!(found(&source), [], "{code}");
    }
}

/// The code as the body of a function without `raises`.
fn in_function(body: &str) -> String {
    format!("def outer\n  {}\nend", body.replace('\n', "\n  "))
}

/// Directly in a file the error may go further, and in a function without `raises` it may not.
#[track_caller]
fn wrong_in_function(start: &str, body: &str, place: &str, words: &[&str]) {
    right(&format!("{start}{body}"));
    let mut all = vec!["`outer` does not say so"];
    all.extend(words);
    wrong(&format!("{start}{}", in_function(body)), place, &all);
}

// Calls that can raise

#[test]
fn call_that_can_raise() {
    wrong_in_function("", "puts find(1)", "find(1)", &["`raises NotFound`"]);
    let words = &["`load` can raise `NotFound`, `Invalid`"];
    wrong_in_function("", "load(1)", "load(1)", words);
    wrong_in_function("", "puts any(1)", "any(1)", &["`raises Error`"]);
    for code in ["x = find(1) rescue \"guest\"", "find!(1)"] {
        right(code);
        right(&in_function(code));
    }
}

#[test]
fn argument_that_can_raise() {
    wrong_in_function("", "show(try find(1))", "find(1)", &["`find`"]);
    wrong_in_function("", "try show(find(1))", "find(1)", &["`find`"]);
    wrong_in_function("", "puts \"#{try find(1)}\"", "find(1)", &["`find`"]);
    // The `!` is about the call, not about the argument.
    let code = "find!(find_number(1))";
    wrong_in_function("", code, "find_number(1)", &["`find_number`"]);
}

#[test]
fn call_of_a_lambda() {
    let f = "f = ->(id : Int) { try find(id) }\n";
    let words = &["`call` can raise `NotFound`"];
    wrong_in_function("", &format!("{f}f.call(1)"), "f.call(1)", words);
    right(&in_function(&format!("{f}f.call(1) rescue \"a\"")));
    let two = "f = ->(a : Int, b : Int) { try find(a + b) }\nx = (1, 2)\n";
    wrong_in_function("", &format!("{two}puts f.call(*x)"), "f.call(*x)", words);
    let g = "g = ->(id : Int) { find(id) rescue \"a\" }\n";
    right(&in_function(&format!("{g}g.call(1)")));
    right(&in_function(&format!("{g}try g.call(1)")));
}

#[test]
fn call_with_an_ampersand() {
    let code = |raises: &str, call: &str| {
        format!(
            "def all(ids : Array(Int)) : Array(String){raises}\n  \
             f = ->(id : Int) {{ try find(id) }}\n  {call}\nend"
        )
    };
    for call in ["ids.map(&f)", "try ids.map(&f)"] {
        right(&code(" raises NotFound", call));
        let words = &["`map` can raise `NotFound`", "`raises NotFound`"];
        wrong(&code("", call), "ids.map(&f)", words);
    }
    let method = "class Page\n  def text : String raises NotFound\n    raise NotFound if true\n    \
                  \"\"\n  end\nend\n";
    let all = "def all(pages : Array(Page)) : Array(String)";
    let code = format!("{method}{all} raises NotFound\n  pages.map(&:text)\nend");
    right(&code);
    let code = format!("{method}{all}\n  pages.map(&:text)\nend");
    wrong(&code, "pages.map(&:text)", &["`raises NotFound`"]);
}

#[test]
fn every_kind_of_call() {
    let shop = "module Shop\n  def open raises Timeout\n    raise Timeout\n  end\nend\n";
    wrong_in_function(shop, "Shop.open", "Shop.open", &["`Timeout`"]);
    let class = "class A\n  def self.make raises Timeout\n    raise Timeout\n  end\n  \
                 def go raises Timeout\n    raise Timeout\n  end\nend\n";
    wrong_in_function(class, "A.make", "A.make", &["`make`"]);
    wrong_in_function(class, "A.new.go", "A.new.go", &["`go`"]);
    let own = |raises: &str, call: &str| {
        format!("{class}class B < A\n  def run{raises}\n    {call}\n  end\nend")
    };
    for call in ["go", "self.go"] {
        wrong(&own("", call), call, &["`go`", "`run`"]);
        right(&own(" raises Timeout", call));
        right(&own(" raises Timeout", &format!("try {call}")));
    }
    let heir = |raises: &str| own(raises, "super").replace("def run", "def go");
    wrong(&heir(""), "super", &["`Timeout`"]);
    right(&heir(" raises Timeout"));
    wrong_in_function("", "a = Vec.new\nputs a[0]", "a[0]", &["`[]`"]);
    wrong_in_function("", "a = Vec.new\nb = a + a", "a + a", &["`+`"]);
    wrong_in_function("", "b = Box.new\nputs b.n", "b.n", &["`n`"]);
    wrong_in_function("", "b = Box.new\nputs b.n.to_s", "b.n", &["`n`"]);
    let two = "def two(a : Int, b : Int) raises Timeout\nend\n";
    wrong_in_function(two, "x = (1, 2)\ntwo(*x)", "two(*x)", &["`two`"]);
    let safe = "b : Box? = Box.new\nputs b?.n";
    wrong_in_function("", safe, "b?.n", &["`n`"]);
}

// `raises`

#[test]
fn error_is_not_declared() {
    let code = |raises: &str, body: &str| format!("def title(id : Int){raises}\n  {body}\nend");
    let words = &[
        "`find` can raise `NotFound`",
        "`title`",
        "`raises NotFound`",
    ];
    wrong(&code("", "try find(id)"), "find(id)", words);
    right(&code(" raises NotFound", "try find(id)"));
    right(&code(" raises Error", "try find(id)"));
    let words = &["`Timeout` is raised here", "`raises NotFound, Timeout`"];
    let body = "try find(id)\n  raise Timeout if id > 5";
    wrong(&code(" raises NotFound", body), "raise Timeout", words);
    // Only one message about one place.
    wrong(&code("", "find(id)"), "find(id)", &["`raises NotFound`"]);
    let words = &["`any` can raise `Error`", "`raises Error`"];
    wrong(&code("", "try any(id)"), "any(id)", words);
    wrong(&code(" raises NotFound", "try any(id)"), "any(id)", words);
    right(&code("", "x = find(id) rescue \"a\""));
    right(&code("", "find!(id)"));
    let method = "class A\n  def go(id : Int)\n    try find(id)\n  end\nend";
    wrong(method, "find(id)", &["`go`", "`raises NotFound`"]);
}

#[test]
fn some_errors_are_caught() {
    let code = |raises: &str, rescue: &str| {
        format!("def f(id : Int){raises}\n  try load(id)\nrescue {rescue}\n  puts 1\nend")
    };
    let words = &["can raise `Invalid`", "`raises Invalid`"];
    wrong(&code("", "NotFound"), "load(id)", words);
    right(&code(" raises Invalid", "NotFound"));
    right(&code("", "NotFound, Invalid"));
    right(&code("", "Error"));
    // The parts of `begin` can raise too.
    let body = "def f(id : Int)\n  begin\n    try find(id)\n  rescue NotFound\n    PART\n  \
                finally\n    LAST\n  end\nend";
    let body = |part: &str, last: &str| body.replace("PART", part).replace("LAST", last);
    let one = body("raise Timeout", "puts 1");
    wrong(&one, "raise Timeout", &["`raises Timeout`"]);
    let one = body("puts 1", "raise Timeout if id > 1");
    wrong(&one, "raise Timeout", &["`raises Timeout`"]);
    right("def f\n  begin\n    raise Timeout\n  rescue Timeout\n  end\nend");
}

#[test]
fn uncaught_errors_are_allowed_at_the_top() {
    right("puts try find(5)\nraise Timeout");
    right("[1].each { |n| find(n) rescue \"\" }\ntry ids.each { |n| try find(n) }");
}

#[test]
fn uncaught_errors_in_tests() {
    let code = "describe \"a\" do\n  let user = try find(5)\n  before do\n    try find(5)\n  end\n  \
                after do\n    try find(5)\n  end\n  it \"b\" do\n    try find(5)\n    raise Timeout\n  end\nend\n\
                test \"c\" do\n  try find(5)\nend";
    let source = format!("{START}{code}");
    let tree = parse_one(&source, 0).unwrap();
    let lowered = lower_project_tests(&[tree], &Sources::one("a.dzg", &source));
    assert!(lowered.program.is_ok());
    assert_eq!(lowered.type_errors, []);
}

#[test]
fn uncaught_errors_in_the_console() {
    let mut sources = Sources::default();
    let mut console = Console::open(&[], &sources).console.unwrap();
    for (input, errors) in [
        (START, 0),
        ("try find(5)", 0),
        ("find(5)", 0),
        ("try add(1, 2)", 0),
        ("def f\n  try find(5)\nend", 1),
        ("def g\n  find(5)\nend", 1),
    ] {
        let start = sources.next_start();
        sources.add("(console)", input);
        let tree = parse_part(input, start, &console.vars()).unwrap();
        let added = console.add(&tree);
        let count = added.func.map_or_else(|e| e.len(), |_| 0);
        assert_eq!(count, errors, "{input}");
    }
}

#[test]
fn wrong_names_in_raises() {
    let code = |name: &str| format!("def f raises {name}\nend");
    wrong(&code("Nope"), "Nope", &["no error `Nope`"]);
    wrong(&code("User"), "User", &["is a class"]);
    wrong(&code("Vec"), "Vec", &["is a struct"]);
    wrong(&code("Int"), "Int", &["is a built-in type"]);
    wrong(&code("NotFound, Nope"), "Nope", &["`Nope`"]);
    let method = "class A\n  def f raises Nope\n  end\nend";
    wrong(method, "Nope", &["no error `Nope`"]);
    let lambda = "def f(g : Int -> Int raises Nope)\nend";
    wrong(lambda, "Nope", &["no error `Nope`"]);
    let block = "def f(&g : Int -> Int raises User)\nend";
    wrong(block, "User", &["is a class"]);
    // What follows from the wrong name is not reported.
    wrong(
        "def f raises Nope\n  raise Timeout\nend\ntry f",
        "Nope",
        &["`Nope`"],
    );
}

#[test]
fn declared_but_never_raised() {
    right("def two : Int raises NotFound\n  2\nend\nputs try two");
}

// Nothing to catch

#[test]
fn needless_try_is_allowed() {
    for code in [
        "try add(1, 2)",
        "puts try add(1, 2)",
        "x = [1]\nputs (try x[0])",
        "try find!(1)",
        "puts try find(add(1, try add(1, 2)))",
        "x = try (find(1) rescue \"a\")",
        "def f : Int\n  return 1\n  try add(1, 2)\nend",
    ] {
        right(code);
    }
    wrong("try add(1, \"a\")", "\"a\"", &["`Int`"]);
    for body in [
        "assert try add(1, 2) == 3\n  assert try find_number(1) == 1",
        "assert add(1, 2) == 3\n  assert find_number(1) == 1",
    ] {
        let source = format!("{START}test \"a\" do\n  {body}\nend");
        let tree = parse_one(&source, 0).unwrap();
        let lowered = lower_project_tests(&[tree], &Sources::one("a.dzg", &source));
        assert_eq!(lowered.type_errors, []);
    }
}

#[test]
fn nothing_to_catch() {
    let code = |rescue: &str| format!("begin\n  x = 1\nrescue {rescue}\n  puts 1\nend");
    wrong(&code("NotFound"), "rescue NotFound", &["nothing to catch"]);
    for name in ["Error", "CodeError", "IndexError", "ActorDown"] {
        right(&code(name));
    }
    let code =
        |body: &str, rescue: &str| format!("begin\n  {body}\nrescue {rescue}\n  puts 1\nend");
    let words = &["nothing to catch", "`Timeout`"];
    wrong(&code("try find(1)", "Timeout"), "rescue Timeout", words);
    wrong(&code("try find(1)", "NotFound, Timeout"), "Timeout", words);
    right(&code("try find(1)", "NotFound"));
    // After `!` it is another error.
    right(&code("find!(1)", "PanicError"));
    let words = &["nothing to catch"];
    wrong(&code("find!(1)", "NotFound"), "rescue NotFound", words);
}

#[test]
fn caught_above() {
    let code = |body: &str, parts: &[&str]| {
        let parts = parts.iter().enumerate();
        let parts = parts.map(|(i, part)| format!("rescue {part}\n  puts {i}\n"));
        format!("begin\n  {body}\n{}end", parts.collect::<String>())
    };
    let above = &["already been caught above"];
    for body in ["try load(1)", "try any(1)"] {
        let one = code(body, &["Error", "NotFound"]);
        wrong(&one, "rescue NotFound", above);
        let one = code(body, &["e : NotFound", "NotFound"]);
        wrong(&one, "rescue NotFound", above);
        right(&code(body, &["NotFound", "Error"]));
    }
    right(&code("try find(1)", &["NotFound", "Error"]));
    for (parent, heir) in [
        ("MathError", "ZeroDivisionError"),
        ("ActorError", "ActorDown"),
        ("CodeError", "PanicError"),
    ] {
        let place = format!("rescue {heir}");
        wrong(&code("puts 1", &[parent, heir]), &place, above);
        right(&code("puts 1", &[heir, parent]));
    }
}

#[test]
fn extra_type_in_one_rescue() {
    let code = |types: &str| format!("begin\n  try load(1)\nrescue {types}\n  puts 1\nend");
    let words = &["`Error` catches any error"];
    wrong(&code("NotFound, Error"), "NotFound", words);
    wrong(&code("Error, NotFound"), "NotFound", words);
    let source = format!("{START}{}", code("NotFound, NotFound"));
    let tree = parse(&source).unwrap();
    let errors = lower(&tree).type_errors;
    let last = source.rfind("NotFound").unwrap();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].span.start, last);
}

#[test]
fn any_error_in_the_body() {
    let code = "begin\n  try any(1)\nrescue NotFound\n  puts 1\nrescue Error\n  puts 2\nend";
    right(code);
    // Only `NotFound` is taken away.
    let code = "def f raises NotFound\n  try any(1)\nrescue NotFound\n  puts 1\nend";
    wrong(code, "any(1)", &["`Error`"]);
}

#[test]
fn rescue_in_one_line() {
    right("left = try find(10) rescue \"a\"");
    right("left = find(10) rescue \"a\"");
    right("add(1, 2) rescue 0");
    right("x = find!(1) rescue \"\"");
    // The right part can raise too.
    let code = "def f : String\n  find(1) rescue try find(2)\nend";
    wrong(code, "find(2)", &["`raises NotFound`"]);
}

// Blocks

#[test]
fn block_catches_not_everything() {
    let block = "do |id|\n  try load(id)\nrescue NotFound\n  \"a\"\nend";
    let call = format!("ids.map {block}");
    right(&call);
    wrong(
        &format!("def f(ids : Array(Int))\n  try {call}\nend"),
        "load(id)",
        &["`raises Invalid`"],
    );
}

#[test]
fn block_catches_everything() {
    let start = "ids = [1]\n";
    right(&in_function(&format!(
        "{start}try ids.map {{ |id| find(id) rescue \"guest\" }}"
    )));
    let code = format!("{start}ids.map {{ |id| find(id) }}");
    wrong_in_function("", &code, "find(id)", &["`find` can raise"]);
    right("try loop do\n  try find(1)\n  break\nend");
}

const REPEAT: &str = "def repeat(n : Int, &block : Int -> Int) : Int\n  try block.call(n)\nend\n";

#[test]
fn own_function_with_a_block() {
    let call = "try repeat(1) { |x| try find_number(x) }";
    right(&format!("{REPEAT}{call}"));
    right(&format!("{REPEAT}puts repeat(1) {{ |x| x + 1 }}"));
    let code = format!("{REPEAT}def f : Int\n  {call}\nend");
    wrong(&code, "find_number(x)", &["`raises NotFound`"]);
    let code = format!("{REPEAT}def f : Int raises NotFound\n  {call}\nend");
    right(&code);
    let code = format!("{REPEAT}def f : Int\n  {call}\nrescue NotFound\n  1\nend");
    right(&code);
    // Through several functions.
    let deep = "def deep(&block : Int -> Int) : Array(Int)\n  \
                try [1].map { |n| try block.call(n) }\nend\n";
    right(deep);
    right(&deep.replace("try [1].map { |n| try block.call(n) }", "[1].map(&block)"));
}

#[test]
fn raises_in_the_type_of_a_block() {
    let code = |body: &str, block: &str| {
        format!(
            "def f(&block : Int -> Int raises NotFound) : Int raises NotFound\n  {body}\nend\n\
             try f {{ |x| {block} }}"
        )
    };
    let body = "try block.call(1)\nrescue Invalid\n  1";
    all_wrong(
        &code(body, "raise Invalid"),
        &[
            ("rescue Invalid", &["nothing to catch"]),
            ("raise Invalid", &["can only raise `NotFound`"]),
        ],
    );
    right(&code("try block.call(1)", "try find_number(x)"));
    let one = code("try block.call(1)", "x").replace(": Int raises NotFound\n", ": Int\n");
    let one = one.replace("try f {", "f {");
    wrong(&one, "block.call(1)", &["`raises NotFound`"]);
    let lambda = "g = ->(x : Int) { raise Invalid if x > 1\n x }\n";
    let one = format!("{lambda}{}", code("try block.call(1)", "x"));
    wrong(&one.replace("f { |x| x }", "f(&g)"), "g", &["`Invalid`"]);
}

#[test]
fn function_catches_errors_of_its_block() {
    let code = "def f(&block : Int -> Int) : Int\n  try block.call(1)\nrescue NotFound\n  1\nend\n";
    right(code);
    // The signature does not say that everything is caught.
    let code = "def f(&block : Int -> Int) : Int\n  try block.call(1)\nrescue Error\n  1\nend\n";
    let call = "f { |x| try find_number(x) }";
    wrong_in_function(code, call, "find_number(x)", &["`find_number`"]);
}

// The variable after `rescue`

#[test]
fn raise_again() {
    let code = |raises: &str, last: &str| {
        format!("def f{raises}\n  try find(1)\nrescue e : Error\n  {last}\nend")
    };
    right(&code(" raises NotFound", "raise e"));
    right(&code(" raises NotFound", "raise e if e.message == \"\""));
    let words = &["`NotFound` is raised here"];
    wrong(&code("", "raise e"), "raise e", words);
    // In another variable only the type is left.
    let words = &["`Error` is raised here"];
    let one = code(" raises NotFound", "x = e\n  raise x");
    wrong(&one, "raise x", words);
    let one = code(" raises NotFound", "e = Timeout.new if true\n  raise e");
    wrong(&one, "raise e", words);
    // From a block and from a lambda.
    let one = code(" raises NotFound", "try loop { raise e }");
    right(&one);
    let one = code("", "g = ->() { raise e }\n  g.call rescue nil");
    right(&one);
    // An error of the block is not named.
    right("def f(&b : Int -> Int) : Int\n  try b.call(1)\nrescue e : Error\n  raise e\nend");
    // `rescue e : NotFound` where any error can come.
    let one = "def f raises NotFound\n  begin\n    try any(1)\n  rescue e : NotFound\n    \
               raise e\n  rescue Error\n  end\nend";
    right(one);
}

#[test]
fn fields_of_several_errors() {
    let start = "def both raises NotFound, Timeout, Invalid\nend\n";
    let code = |types: &str, last: &str| {
        format!("{start}begin\n  try both\nrescue e : {types}\n  puts {last}\nend")
    };
    let words = &["`id`", "`Timeout`"];
    wrong(&code("NotFound, Timeout", "e.id"), "e.id", words);
    right(&code("NotFound, Timeout", "e.message"));
    right(&code("NotFound, Invalid", "e.id + 1"));
    right(&code("NotFound, Invalid", "e.id.to_s"));
    right(&code("NotFound", "e.id + 1"));
    right(&code("NotFound, Invalid", "[1].map { |x| x + e.id }"));
    right(&code("NotFound, Invalid", "->() { e.id }.call"));
    wrong(&code("Error", "e.id"), "e.id", &["`Error`", "`id`"]);
    let types = "error A\n  x : Int = 1\nend\nerror B\n  x : String = \"\"\nend\n\
                 def ab raises A, B\nend\nbegin\n  try ab\nrescue e : A, B\n  puts e.x\nend";
    wrong(types, "e.x", &["`Int` in `A`", "`String` in `B`"]);
}

#[test]
fn raise_of_another_value() {
    wrong("x : Int = 5\nraise x", "x", &["`Int`"]);
    wrong(
        "def f(x : NotFound?) raises NotFound\n  raise x\nend",
        "x",
        &["`nil`"],
    );
    right("x = NotFound.new\nraise x");
}

// Where no error can leave

#[test]
fn methods_that_cannot_have_raises() {
    let code = |def: &str| format!("class A\n  writable n : Int = 0\n  {def}\n  end\nend");
    for def in [
        "def to_s : String raises NotFound\n    \"\"",
        "def ==(other : A) : Bool raises NotFound\n    true\n  end\n  def hash : Int\n    1",
        "def hash : Int raises NotFound\n    1",
        "def <=>(other : A) : Int raises NotFound\n    1",
        "def []=(i : Int, value : Int) raises NotFound",
        "def total=(value : Int) raises NotFound",
    ] {
        wrong(&code(def), "NotFound", &["cannot have `raises`"]);
    }
    let body = "def to_s : String\n    try find(1)";
    wrong(&code(body), "find(1)", &["`find` can raise"]);
    right(&code("def to_s : String\n    find(1) rescue \"\""));
    right(&code("def <<(n : Int) raises NotFound"));
    // On the class these are ordinary names.
    right(&code("def self.hash : Int raises NotFound\n    1"));
}

#[test]
fn values_no_error_can_leave() {
    let field = |field: &str| format!("class A\n  {field}\nend");
    let words = &["`load` can raise `NotFound`, `Invalid`", "`lazy`"];
    let code = field("lazy page : String = try load(1)");
    wrong(&code, "load(1)", words);
    right(&field("lazy page : String = load(1) rescue \"\""));
    let words = &["`find_number` can raise", "field"];
    let code = field("x : Int = try find_number(1)");
    wrong(&code, "find_number(1)", words);
    right(&field("x : Int = find_number(1) rescue 0"));
    let code = "def f(x : Int = try find_number(1)) raises NotFound\nend";
    wrong(code, "find_number(1)", &["parameter"]);
    right("def f(x : Int = (find_number(1) rescue 0))\nend");
}

#[test]
fn constants_can_fail() {
    right("module Shop\n  RATE = try load(1)\nend\nputs Shop::RATE");
    right("RATE = try load(1)\nputs RATE");
    let mut sources = Sources::default();
    let mut trees = Vec::new();
    let other = "PRICE = try load(1)\nmodule Shop\n  RATE = try load(1)\nend";
    for (name, text) in [("main.dzg", START), ("lib/a.dzg", other)] {
        let start = sources.next_start();
        sources.add(name, text);
        trees.push(parse_one(text, start).unwrap());
    }
    let lowered = lower_files(&trees, 0, &sources);
    assert!(lowered.program.is_ok());
    assert_eq!(lowered.type_errors, []);
}

#[test]
fn compound_assignment() {
    let start = "a = Vec.new\nb = Vec.new\nbox = Box.new\n";
    let check = |code: &str, place: &str, words: &[&str]| {
        wrong_in_function("", &format!("{start}{code}"), place, words);
    };
    check("a += b", "a += b", &["`+` can raise `Invalid`"]);
    check("a[0] += 1", "a[0]", &["`[]` can raise `NotFound`"]);
    check("box.n += 1", "box.n", &["`n` can raise `NotFound`"]);
    check("a = try a + b", "a + b", &["`+`"]);
    check("x = 1\nx += try find_number(1)", "find_number(1)", &[]);
    let caught = format!("{start}a += b\nrescue Invalid\n  puts 1");
    right(&in_function(&caught).replace("\n  rescue", "\nrescue"));
}

#[test]
fn getter_in_a_pattern() {
    let start = "struct P\n  x : Int = 0\n  def x : Int raises NotFound\n    \
                 raise NotFound if true\n    1\n  end\nend\n";
    let case = "case P.new\n  in P(x: 0) then puts 1\n  in _ then puts 2\nend";
    wrong_in_function(start, case, "x", &["`x` can raise `NotFound`"]);
    right(&format!(
        "{start}begin\n  {case}\nrescue NotFound\n  puts 3\nend"
    ));
}

// Types of lambdas and subclasses

#[test]
fn raises_in_the_type_of_a_lambda() {
    let code = |raises: &str, value: &str| {
        format!("def run(load : Int -> String{raises})\nend\nrun({value})")
    };
    let lambda = "->(id) { try find(id) }";
    let words = &["`Int -> String raises NotFound`", "Catch `NotFound`"];
    wrong(&code("", lambda), lambda, words);
    right(&code(" raises NotFound", lambda));
    right(&code(" raises NotFound, Timeout", lambda));
    right(&code(" raises Error", lambda));
    right(&code(" raises NotFound", "->(id) { \"a\" }"));
    let any = "->(id) { try any(id) }";
    wrong(&code(" raises NotFound", any), any, &["raises Error`"]);
    // The order and repeats do not matter.
    let code = "f : Int -> String raises Invalid, NotFound = ->(id) { try load(id) }\n\
                g : Int -> String raises NotFound, Invalid, NotFound = f\n\
                x = [f]\nx << g\nputs try x[0].call(1)";
    right(code);
    let code = "x : Array(Int -> String) = []\ny : Array(Int -> String raises Invalid) = x";
    wrong(code, "x", &["`Array(Int -> String raises Invalid)`"]);
    right(
        "f = add(1, 2) > 2 ? ->(id : Int) { try find(id) } : ->(id : Int) { \"\" }\ntry f.call(1)",
    );
}

#[test]
fn raises_of_a_subclass() {
    let code = |raises: &str| {
        format!(
            "class A\n  def go raises NotFound\n  end\nend\n\
             class B < A\n  def go{raises}\n  end\nend"
        )
    };
    let words = &["`Invalid`", "`go`", "`A`"];
    wrong(&code(" raises Invalid"), "Invalid", words);
    right(&code(""));
    right(&code(" raises NotFound"));
    wrong(&code(" raises Error"), "Error", &["`Error`"]);
    // The method of the class and the getter of a field.
    let on_class = code(" raises Invalid").replace("def go", "def self.go");
    wrong(&on_class, "Invalid", words);
    let getter = "class A\n  n : Int = 0\nend\nclass B < A\n  \
                  def n : Int raises NotFound\n    1\n  end\nend";
    wrong(getter, "NotFound", &["getter", "`n`"]);
}

// The type of `rescue` in one line

#[test]
fn type_of_rescue_in_one_line() {
    let words = &["`Int`", "`String`"];
    wrong("x = find_number(1) rescue \"a\"", "\"a\"", words);
    right("y = find_number(1) rescue nil\nz : Int? = y\nputs (y ?? 1) + 1");
    wrong("x : Int = find_number(1) rescue nil", "nil", &["`rescue`"]);
    let float = "enum Color\n  red\n  green\nend\ndef price(n : Int) : Float raises NotFound\n  \
                 1.5\nend\ndef color(n : Int) : Color raises NotFound\n  :red\nend\n";
    right(&format!("{float}x = price(1) rescue 0\ny : Float = x"));
    right(&format!("{float}x = color(1) rescue :green\ny : Color = x"));
    right(&format!("{float}x : Float = price(1) rescue 0"));
    right("def f(x : Int) : Int\n  find_number(x) rescue add(x, 1)\nend");
}

// `assert_raises`

#[test]
fn errors_in_assert_raises() {
    let load = "try load(1)";
    let code = |types: &str, body: &str, last: &str| {
        format!("def f\n  e = assert_raises({types}) {{ {body} }}\n  puts {last}\nend")
    };
    right(&code("NotFound", load, "e.id"));
    right(&code("NotFound", load, "e.id + 1"));
    right(&code("NotFound", "add(1, 2)", "e.id"));
    right(&code("NotFound, Invalid", load, "e.id + 1"));
    right(&code("Error", load, "e.message"));
    let words = &["`seconds`", "`NotFound`"];
    let one = code("NotFound, Timeout", load, "e.seconds");
    wrong(&one, "e.seconds", words);
    right("try assert_raises(NotFound) { try load(1) }");
}

// Other specs

#[test]
fn extra_words_are_allowed_in_a_dynamic_file() {
    // `wrong` checks the dynamic file too.
    let code = "begin\n  puts 1 / 0\nrescue NotFound\n  puts 1\nend";
    wrong(code, "rescue NotFound", &["nothing to catch"]);
}

/// What we do not know from a dynamic file can be caught, but this is not required.
#[test]
fn calls_into_a_dynamic_file() {
    let main = "error Bad\nend\nbegin\n  try risky(1)\nrescue Bad\n  puts 1\nend\nrisky(2)\n\
                x = try risky(3)\nputs try Thing.new.go\ny = Thing.new.go rescue nil\n\
                def f\n  try risky(1)\nend";
    let other = "# dynamic\ndef risky(x : Int) : Int\n  raise Bad if x > 1\n  1\nend\n\
                 class Thing\n  def go : Int\n    raise Bad\n  end\nend";
    let mut sources = Sources::default();
    let mut trees = Vec::new();
    for (name, text) in [("main.dzg", main), ("lib/a.dzg", other)] {
        let start = sources.next_start();
        sources.add(name, text);
        trees.push(parse_one(text, start).unwrap());
    }
    let lowered = lower_files(&trees, 0, &sources);
    assert!(lowered.program.is_ok(), "{:?}", lowered.program.err());
    let found = lowered.type_errors.iter();
    let found: Vec<_> = found.map(|e| (sources.text(e.span), &*e.message)).collect();
    let undeclared = "`risky` can raise `Error`, but `f` does not say so. Catch the error with \
                      `rescue` or add it to the first line: `raises Error`";
    assert_eq!(found, [("risky(1)", undeclared),]);
}

// Calls of actors

const ACTOR: &str = "\
actor Account
  n : Int = 1
  def total : Int
    n
  end
  def find(id : Int) : Int raises NotFound
    raise NotFound if id > n
    id
  end
  def to_s : String
    \"a\"
  end
end
acc = Account.spawn
";

fn with_actor(code: &str) -> String {
    format!("{ACTOR}{code}")
}

#[test]
fn rescue_around_a_call_of_an_actor() {
    for call in [
        "acc.total",
        "try acc.total",
        "Account.spawn",
        "try Account.spawn",
    ] {
        for class in ["ActorDown", "Error", "e : ActorDown", "e : Error"] {
            right(&with_actor(&format!(
                "begin\n  {call}\nrescue {class}\n  puts 1\nend"
            )));
        }
        let other = if call.contains("spawn") { "acc" } else { "0" };
        right(&with_actor(&format!("{call} rescue {other}")));
        wrong(
            &with_actor(&format!(
                "begin\n  {}\nrescue NotFound\n  puts 1\nend",
                &call.replace("try ", "")
            )),
            "rescue NotFound",
            &["NotFound"],
        );
    }
    right(&with_actor("text = \"#{acc}\" rescue \"\""));
    right(&with_actor(
        "begin\n  [1].each { |n| acc.total }\nrescue ActorDown\n  puts 1\nend",
    ));
}

#[test]
fn fall_of_an_actor_can_go_on() {
    for class in ["ActorDown", "ActorTimeout", "Error"] {
        let start = format!("def sum(acc : Account) : Int raises {class}\n  ");
        right(&with_actor(&format!("{start}try acc.total\nend")));
        right(&with_actor(&format!("{start}acc.total rescue 0\nend")));
        let inside = format!("begin\n    acc.total\n  rescue {class}\n    0\n  end\nend");
        right(&with_actor(&format!("{start}{inside}")));
    }
}

#[test]
fn fall_of_an_actor_is_not_named() {
    for start in [
        "",
        "def sum(acc : Account) : Int\n",
        "def sum(acc : Account) : Int raises NotFound\n",
    ] {
        let end = if start.is_empty() { "" } else { "\nend" };
        right(&with_actor(&format!("{start}try acc.total{end}")));
    }
    // Only the errors of the method have to be named.
    let start = "def get(acc : Account) : Int";
    wrong(
        &with_actor(&format!("{start}\n  try acc.find(1)\nend")),
        "acc.find(1)",
        &["raises NotFound"],
    );
    right(&with_actor(&format!(
        "{start} raises NotFound\n  try acc.find(1)\nend"
    )));
}

#[test]
fn raise_after_rescue_of_a_fall() {
    let code = "def get(acc : Account) : Int raises NotFound\n  begin\n    acc.total\n  \
                rescue e : Error\n    raise e\n  end\nend";
    right(&with_actor(code));
    let code = |call: &str| {
        with_actor(&format!(
            "def direct(acc : Account) : Int\n  acc.total\nend\n\
             def named(acc : Account) : Int raises ActorDown\n  acc.total\nend\n\
             def get(acc : Account) : Int\n  {call}\nrescue e : ActorDown\n  raise e\nend"
        ))
    };
    // It does not matter where the actor is called.
    right(&code("acc.total"));
    right(&code("direct(acc)"));
    // The function has named the error itself, so it is as any other.
    let named = code("named(acc)");
    wrong(&named, "raise e", &["`ActorDown`", "`get`"]);
    right(&named.replace("Int\n  named", "Int raises ActorDown\n  named"));
    let created = "def get\n  raise ActorDown.new(message: \"x\")\nend";
    let place = "raise ActorDown.new(message: \"x\")";
    wrong(created, place, &["`raises ActorDown`"]);
}

#[test]
fn own_method_of_an_actor() {
    for call in ["total", "self.total", "A.spawn.total"] {
        for code in [
            format!("try {call}"),
            format!("[1].map {{ |n| try {call} }}.size"),
        ] {
            right(&format!(
                "actor A\n  def total : Int\n    1\n  end\n  def go : Int\n    {code}\n  \
                 rescue Error\n    0\n  end\nend"
            ));
        }
    }
}

#[test]
fn own_actor_down() {
    let code = "error ActorDown\nend\nbegin\n  acc.total\nrescue ActorDown\n  puts 1\nend";
    wrong(&with_actor(code), "rescue ActorDown", &["ActorDown"]);
}

#[test]
fn error_can_leave_on_start() {
    let code = "actor A\n  def on_start\n    puts try find(1)\n  end\nend";
    right(code);
}

#[test]
fn actor_timeout() {
    right(&with_actor(
        "begin\n  acc.total\nrescue ActorTimeout\n  puts 1\nend\nbegin\n  try acc.total\nrescue \
         ActorTimeout\n  puts 1\nend",
    ));
    // It can come from a function inside, so nobody looks at the body.
    right(&with_actor(
        "begin\n  Account.spawn\nrescue ActorTimeout\n  puts 1\nend",
    ));
    let code = "def sum(acc : Account) : Int raises ActorTimeout\n  try acc.total\nend";
    right(&with_actor(code));
    let code = "error ActorTimeout\nend\nbegin\n  acc.total\nrescue ActorTimeout\n  puts 1\nend";
    wrong(&with_actor(code), "rescue ActorTimeout", &["ActorTimeout"]);
}

// `rust def`

#[test]
fn rust_def() {
    let first = |source: &str| {
        let sources = Sources::one("a.dzg", source);
        let tree = parse(source).unwrap();
        let lowered = lower(&tree);
        let mut errors = lowered.type_errors;
        errors.extend(lowered.program.err().unwrap_or_default());
        assert!(!errors.is_empty(), "{source}");
        let (line, column) = sources.line_col(errors[0].span.start);
        (format!("{line}:{column}"), errors[0].message.clone())
    };
    for (source, place, words) in [
        (
            "class User\nend\nrust def f(a : User)",
            "3:16",
            "`User` cannot be passed to Rust",
        ),
        (
            "rust def f(a : Hash(String, Int))",
            "1:16",
            "`Array(T)`, `T?` and tuples",
        ),
        (
            "rust def f(a : Array(Symbol))",
            "1:22",
            "`Symbol` cannot be passed",
        ),
        ("rust def f(a : (Int -> Int))", "1:17", "cannot be passed"),
        ("rust def f : Set(Int)", "1:14", "cannot be passed"),
        (
            "# dynamic\nrust def f(a : Symbol)",
            "2:16",
            "cannot be passed",
        ),
        (
            "error NotFound\nend\nrust def f : Int raises NotFound",
            "3:25",
            "`raises RustError`",
        ),
        (
            "rust def f : Int raises Error",
            "1:25",
            "`raises RustError`",
        ),
        ("error RustError\nend", "1:7", "`RustError`"),
        ("class RustError\nend", "1:7", "`RustError`"),
        (
            "rust def f : Int raises RustError\ndef g : Int\n  f\nend",
            "3:3",
            "`g` does not say so",
        ),
    ] {
        let (found, message) = first(source);
        assert_eq!(found, place, "{source}: {message}");
        assert!(message.contains(words), "{source}: {message}");
    }
}
