//! Types of blocks, lambdas, `&` and `let`.

use std::time::{Duration, Instant};

use dzyga_ir::{Lowered, lower, lower_tests};
use dzyga_syntax::parse;

const START: &str = "\
class User
  name : String
  email : String? = nil
  def rename(value : String)
    puts value
  end
  def each_letter(&block : String -> nil)
    block.call(name)
  end
end
class Job
  load : (() -> Int?)
end
def repeat(times : Int, start : Int, &block : Int -> Int) : Int
  block.call(start + times)
end
def each_id(&block : Int -> nil)
  block.call(1)
end
def apply_twice(x : Int, change : Int -> Int) : Int
  change.call(change.call(x))
end
users = [User.new(name: \"Anya\")]
ages : Hash(String, Int) = {\"Anya\" => 30}
ids = Set[1]
half = ->(x : Float) { x / 2 }
double = ->(x : Int) { x * 2 }
";

/// Type errors: the code each one points at and its text.
fn found(source: &str, lowered: Lowered) -> Vec<(String, String)> {
    if let Err(e) = lowered.program {
        panic!("{source}: {e:?}");
    }
    let errors = lowered.type_errors.into_iter();
    let errors = errors.map(|e| (source[e.span.start..e.span.end].to_string(), e.message));
    errors.collect()
}

fn errors(source: &str) -> Vec<(String, String)> {
    let tree = parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    found(source, lower(&tree))
}

#[track_caller]
fn only(errors: &[(String, String)], code: &str, place: &str, words: &[&str]) {
    let [(at, message)] = errors else {
        panic!("{code}: {errors:?}");
    };
    assert_eq!(at, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

/// The code has the only error, it points at `place`, and its text has all the `words`.
#[track_caller]
fn wrong(code: &str, place: &str, words: &[&str]) {
    only(&errors(&format!("{START}{code}")), code, place, words);
}

#[track_caller]
fn right(code: &str) {
    assert_eq!(errors(&format!("{START}{code}")), [], "{code}");
}

// Types in a block

#[test]
fn parameters_of_a_block() {
    let name = "`User` has no method `nmae`";
    wrong("users.map { |u| u.nmae }", "u.nmae", &[name]);
    wrong("users.map { |u| u.name + 1 }", "u.name + 1", &["`String`"]);
    wrong("users[0].each_letter { |c| c + 1 }", "c + 1", &["`String`"]);
    wrong("repeat(1, 2) { |n| n.size }", "n.size", &["`Int`"]);
    wrong("ages.each { |k, v| v.size }", "v.size", &["`Int`"]);
    wrong(
        "[(1, \"a\")].each { |(n, s)| n.size }",
        "n.size",
        &["`Int`"],
    );
    right("ages.each { |k, v| puts k.size, v + 1 }");
}

#[test]
fn result_of_a_block() {
    let words = ["`Int`", "`String`"];
    wrong("repeat(3, 1) { |x| \"a\" }", "\"a\"", &words);
    wrong("repeat(3, 1) { |x| puts x }", "puts x", &["`Int`", "`nil`"]);
    wrong("repeat(3, 1) { |x| }", "{ |x| }", &["`Int`", "`nil`"]);
    wrong(
        "repeat(3, 1) do |x|\n  next \"a\" if x > 1\n  x\nend",
        "\"a\"",
        &words,
    );
    wrong(
        "repeat(3, 1) do |x|\n  next if x > 1\n  x\nend",
        "next",
        &["`Int`", "`nil`"],
    );
    wrong("repeat(3, 1) { |x| x > 1 ? 1 : \"a\" }", "\"a\"", &words);
    right("repeat(3, 1) { |x| x * 2 }");
    right("each_id { |id| id * 2 }");
    right("each_id { |id| id > 1 ? 1 : \"a\" }");
    right("each_id do |id|\n  next 5 if id > 1\n  \"a\"\nend");
}

#[test]
fn return_from_a_block() {
    let body = |value: &str| {
        format!("def f : Int\n  [User.new(name: \"a\")].each {{ |u| return {value} }}\n  1\nend")
    };
    right(&body("u.name.size"));
    wrong(&body("u.name"), "u.name", &["`Int`", "`String`"]);
}

#[test]
fn call_of_a_block() {
    let body = |code: &str| format!("def f(&block : Int -> Int)\n  {code}\nend");
    let words = ["`Int`", "`String`"];
    wrong(&body("block.call(\"a\")"), "\"a\"", &words);
    let code = "x : String = block.call(1)";
    wrong(&body(code), "block.call(1)", &words);
    wrong(&body("block.call(*(1, 2))"), "*(1, 2)", &["1", "2"]);
    wrong(&body("block.call(*[\"a\"])"), "*[\"a\"]", &words);
    right(&body("x : Int = block.call(*[1])"));
    let code = "def f(&block)\n  block.call(1)\nend";
    wrong(code, "&block", &["`block`", "write it"]);
}

// Built-in methods

#[test]
fn map_and_select() {
    let code = "names = users.map { |u| u.name }\nnames.sum";
    wrong(code, "names.sum", &["`sum`", "`String`"]);
    wrong("[1, 2].select { |n| n }", "n", &["`Bool`", "`Int`"]);
    wrong("[1].select { |n| }", "{ |n| }", &["`Bool`", "`nil`"]);
    right("found : Array(User) = users.select { |u| u.email }");
    right("found : Array(User) = users.select(&:email)");
    right("found : Array(Int) = (1..3).select { |n| n > 1 }");
    right("sizes : Array(Int) = users.map { |u| u.name.size }");
    right("nothing : Array(nil) = [1].map { |n| puts n }");
    right("same : Array(User) = users.each { |u| puts u.name }");
    right("same : Set(Int) = ids.each { |id| puts id }");
    right("same : Hash(String, Int) = ages.each { |k, v| puts k }");
    right("same : Range = (1..3).each { |n| puts n }");
    let code = "[1, 2].map do |n|\n  next \"a\" if n > 1\n  n\nend";
    wrong(code, "n", &["`String`", "`Int`"]);
    let code = "[1].map { |n| [] }";
    wrong(code, "[]", &["write it"]);
}

/// The place of `map` helps where the block alone does not say enough.
#[test]
fn map_for_a_place_with_a_type() {
    right("rows : Array(Int?) = [1].map { |n| nil }");
    right("rows : Array(Float) = [1].map { |n| 0 }");
    right("rows : Array(Array(Int)) = [1].map { |n| [] }");
    let code = "rows : Array(Int) = [1].map { |n| \"a\" }";
    let words = ["`Array(Int)`", "`Array(String)`"];
    wrong(code, "[1].map { |n| \"a\" }", &words);
}

#[test]
fn wrong_call_with_a_block() {
    for (code, place, name) in [
        ("[1].map", "[1].map", "`map`"),
        ("[1].map { |a, b| a }", "{ |a, b| a }", "`map`"),
        ("[1].each { puts 1 }", "{ puts 1 }", "`each`"),
        ("[1].size { |n| n }", "[1].size { |n| n }", "`size`"),
        ("[1].each(5) { |n| n }", "[1].each(5) { |n| n }", "`each`"),
        ("[1].sort_all", "[1].sort_all", "`sort_all`"),
        ("ages.each { |x| x }", "{ |x| x }", "`each`"),
        ("ages.each(&:size)", "&:size", "`each`"),
        ("ages.map { |k, v| v }", "ages.map { |k, v| v }", "`map`"),
        ("ids.map { |a, b| a }", "{ |a, b| a }", "`map`"),
        ("ids.each", "ids.each", "`each`"),
        ("(1..3).map", "(1..3).map", "`map`"),
        ("(1..3).each { |a, b| a }", "{ |a, b| a }", "`each`"),
        ("(1..3).size { |n| n }", "(1..3).size { |n| n }", "`size`"),
        (
            "users[0].each_letter",
            "users[0].each_letter",
            "each_letter",
        ),
        (
            "users[0].each_letter { puts 1 }",
            "{ puts 1 }",
            "each_letter",
        ),
        (
            "double.call(1) { |n| n }",
            "double.call(1) { |n| n }",
            "`call`",
        ),
    ] {
        wrong(code, place, &[name]);
    }
}

/// In a dynamic file each of these is a `panic`.
#[test]
fn wrong_operation_with_a_collection() {
    for (code, place, words) in [
        (
            "[1].sort_all",
            "[1].sort_all",
            ["`sort_all`", "`Array(Int)`"],
        ),
        ("ages.frst", "ages.frst", ["`frst`", "`Hash(String, Int)`"]),
        ("ages.key?", "ages.key?", ["`key?`", "one argument"]),
        ("ages.size(1)", "ages.size(1)", ["`size`", "no arguments"]),
        ("ages << 5", "ages << 5", ["`<<`", "`Hash(String, Int)`"]),
        ("ids.last", "ids.last", ["`last`", "`Set(Int)`"]),
        ("ids[0]", "ids[0]", ["`[]`", "`Set(Int)`"]),
        ("ids[0] = 5", "ids[0]", ["`[]=`", "`Set(Int)`"]),
        (
            "ids.include?",
            "ids.include?",
            ["`include?`", "one argument"],
        ),
        ("ids.size(1)", "ids.size(1)", ["`size`", "no arguments"]),
        (
            "ids.delete!(2)",
            "ids.delete!(2)",
            ["`delete!`", "`delete ?? raise ..."],
        ),
        (
            "(1..3).sort_in_place",
            "(1..3).sort_in_place",
            ["`sort_in_place`", "`Range`"],
        ),
        ("r = 1..3\nr[0]", "r[0]", ["`[]`", "`Range`"]),
        ("r = 1..3\nr[0] = 5", "r[0]", ["`[]=`", "`Range`"]),
        ("r = 1..3\nr << 4", "r << 4", ["`<<`", "`Range`"]),
        ("1..3.size", "3.size", ["`size`", "`Int`"]),
    ] {
        wrong(code, place, &words);
    }
}

// `break`

#[test]
fn value_of_break() {
    let call = "[1, 2].each { |n| break n * 5 if n == 2 }";
    wrong(&format!("x = {call}"), "n * 5", &["`Array(Int)`", "`Int`"]);
    right(call);
    right(&format!("def f\n  {call}\nend"));
    right(&format!("[1].each {{ |a| {call} }}"));
    right(&format!("begin\n  {call}\nend"));
    // The array can be empty, so `each` can also give the array itself.
    let code = "x = [1, 2].each { |n| break n }";
    wrong(code, "n", &["`Array(Int)`", "`Int`"]);
    wrong(
        "items = [1]\nx = items.each { |n| break 5 }",
        "5",
        &["`Array(Int)`", "`Int`"],
    );
    right("x : Array(Int) = [1].each { |n| break [] }");
    right("x : Array(Int)? = [1].map { |n| break if n > 1\n n }");
    let code = "x : Array(Int) = [1].each { |n| break }";
    wrong(code, "break", &["`nil`", "`break`"]);
    right("x = [1].map { |n| break }\nputs x == nil");
}

#[test]
fn break_from_an_endless_call() {
    right("found = (1..).each { |n| break n if n * n > 50 }\nputs found + 1");
    right("x : Int = loop do\n  break 5\nend");
    let code = "x = loop do\n  break 5 if users.empty?\n  break \"a\"\nend";
    wrong(code, "\"a\"", &["`Int`", "`String`"]);
    let body = |call: &str| {
        format!("def f : Int\n  n = 0\n  {call}\n    n += 1\n    return n if n > 5\n  end\nend")
    };
    right(&body("loop do"));
    right(&body("(1..).each do |_|"));
    wrong(
        &body("(1..9).each do |_|"),
        &errors_place(&body("(1..9).each do |_|")),
        &["`Int`"],
    );
    // The end of a range in a variable is not seen.
    let code = "r = 1..\nx = r.each { |n| break n }";
    wrong(code, "n", &["`Range`", "`Int`"]);
}

/// The call that ends the body of `f`.
fn errors_place(code: &str) -> String {
    let start = code.find("(1..9)").unwrap();
    code[start..code.len() - "\nend".len()].to_string()
}

// Lambdas

#[test]
fn type_of_a_lambda() {
    wrong("d = ->(x) { x * 2 }", "x", &["`x`", "write it"]);
    right("apply_twice(5, ->(x) { x + 1 })");
    right("apply_twice(5, double)");
    let words = ["`Int`", "`String`"];
    wrong("apply_twice(5, ->(x) { \"a\" })", "\"a\"", &words);
    let code = "other = ->(x : Int) { 1.5 }\napply_twice(1, other)";
    wrong(code, "other", &["`Int -> Int`", "`Int -> Float`"]);
    let code = "apply_twice(1, ->(x : String) { 1 })";
    let words = ["`Int -> Int`", "`String -> Int`"];
    wrong(code, "->(x : String) { 1 }", &words);
    wrong("double.size", "double.size", &["`Int -> Int`", "`size`"]);
    right("puts double == double, [double].include?(double)");
    let code = "handlers = [double]\nothers : Array(Int -> nil) = handlers";
    let words = ["`Array(Int -> nil)`", "`Array(Int -> Int)`"];
    wrong(code, "handlers", &words);
    right("others : Array(Int -> nil) = [double]");
}

#[test]
fn call_of_a_lambda() {
    wrong("half.call(\"a\")", "\"a\"", &["`Float`", "`String`"]);
    wrong("half.call(1, 2)", "half.call(1, 2)", &["1", "2"]);
    wrong("half.call", "half.call", &["1", "0"]);
    wrong("half.call(x: 1)", "half.call(x: 1)", &["named"]);
    wrong("n = 3\nhalf.call(n)", "n", &["`Float`", "`.to_f`"]);
    wrong("half.call(*(1.5, 2.5))", "*(1.5, 2.5)", &["1", "2"]);
    let number = "9007199254740993";
    wrong(&format!("half.call({number})"), number, &["`Float`"]);
    wrong("x : String = double.call(1)", "double.call(1)", &["`Int`"]);
    right("x : Float = half.call(3)\nhalf.call(*[1.5])");
}

#[test]
fn lambda_that_can_be_nil() {
    let body = |code: &str| format!("def f(change : (Int -> Int)?)\n  {code}\nend");
    let call = "change.call(1)";
    wrong(
        &body(call),
        "change",
        &["`change`", "`nil`", "`(Int -> Int)?`"],
    );
    right(&body(&format!("if change\n    {call}\n  end")));
    right(&body("change?.call(1)"));
    let code = body("[1].map(&change)");
    wrong(&code, "change", &["`nil`", "`(Int -> Int)?`"]);
    right(&body("if change\n    [1].map(&change)\n  end"));
}

#[test]
fn return_from_a_lambda() {
    let code =
        |first: &str| format!("limit = ->(x : Int) do\n  return {first} if x > 100\n  x\nend\n");
    right(&format!("{}apply_twice(5, limit)", code("100")));
    wrong(&code("\"a\""), "x", &["`Int`", "`String`"]);
    let code = "g = ->() { users.each { |u| return u.name }\n 5 }";
    wrong(code, "5", &["`Int`", "`String`"]);
}

#[test]
fn call_of_a_lambda_with_bang() {
    let code = "job = Job.new(load: ->() { 1 })\njob.load.call!";
    wrong(code, "job.load.call!", &["`call!`", "`call ?? raise ..."]);
    let code = "handlers = [->(x : Int) { puts x }]\nhandlers[0].call!(1)";
    wrong(code, "handlers[0].call!(1)", &["`call!`", "?? raise ..."]);
}

// `&`

#[test]
fn method_after_an_ampersand() {
    wrong("users.map(&:nmae)", "&:nmae", &["`nmae`", "`User`"]);
    wrong("users.map(&:rename)", "&:rename", &["`rename`"]);
    wrong("[1].map(&:nope)", "&:nope", &["`nope`", "`Int`"]);
    let code = "class U\n  private def secret : Int\n    1\n  end\nend\n[U.new].map(&:secret)";
    wrong(code, "&:secret", &["`secret`", "`private`"]);
    wrong("[[1]].map(&:include?)", "&:include?", &["`include?`"]);
    right("[\"1\", \"20\"].map(&:to_i!).sum");
    let code = "[\"1\", \"20\"].map(&:to_i).sum";
    wrong(code, code, &["`sum`", "`Int?`"]);
    wrong("[\"a\", nil].map(&:size)", "&:size", &["`nil`", "x?.size"]);
}

#[test]
fn value_after_an_ampersand() {
    right("sizes : Array(Int) = [1].map(&double)");
    let code = "f = ->(x : String) { x }\n[1].map(&f)";
    wrong(code, "f", &["`Int`", "`String`"]);
    let code = "f = ->(a : Int, b : Int) { a }\n[1].map(&f)";
    wrong(code, "f", &["`map`", "1", "2"]);
    wrong("s = :name\nusers.map(&s)", "s", &["`Symbol`"]);
    wrong(
        "[1].select(&double)",
        "double",
        &["`select`", "`Bool`", "`Int`"],
    );
    let code = "f = ->(x : Int) { \"a\" }\nrepeat(1, 2, &f)";
    wrong(code, "f", &["`repeat`", "`Int`", "`String`"]);
    right("each_id(&double)");
    let body = |code: &str| format!("def f(&block : Int -> Int)\n  {code}\nend");
    right(&body("x : Array(Int) = [1].map(&block)"));
    wrong(
        &body("[\"a\"].map(&block)"),
        "&block",
        &["`String`", "`Int`"],
    );
    wrong(&body("[1].select(&block)"), "&block", &["`Bool`", "`Int`"]);
}

// `let`

fn group_errors(code: &str) -> Vec<(String, String)> {
    let tree = parse(code).unwrap_or_else(|e| panic!("{code}: {e:?}"));
    found(code, lower_tests(&tree))
}

#[track_caller]
fn wrong_group(code: &str, place: &str, words: &[&str]) {
    let code = format!("describe \"group\" do\n{code}\nend\n");
    only(&group_errors(&code), &code, place, words);
}

#[track_caller]
fn right_group(code: &str) {
    let code = format!("describe \"group\" do\n{code}\nend\n");
    assert_eq!(group_errors(&code), [], "{code}");
}

#[test]
fn type_of_a_let() {
    let words = ["`Int`", "`String`"];
    let code = "let balance = 100\nit \"a\" do\n  assert balance == \"100\"\nend";
    wrong_group(code, "balance == \"100\"", &words);
    let code = "let balance = 100\nbefore do\n  balance.zero\nend";
    wrong_group(code, "balance.zero", &["`Int`", "`zero`"]);
    let code = "let balance = 100\nafter do\n  balance.zero\nend";
    wrong_group(code, "balance.zero", &["`Int`", "`zero`"]);
    let code = "let balance = 100\nlet text = balance.zero";
    wrong_group(code, "balance.zero", &["`Int`", "`zero`"]);
    wrong_group(
        "let speed : Float = \"a\"",
        "\"a\"",
        &["`Float`", "`String`"],
    );
}

#[test]
fn let_in_an_inner_group() {
    let inner = |outer: &str, inner: &str| {
        let test = "it \"a\" do\n  assert x == 1\nend";
        format!("let x{outer}\ncontext \"inner\" do\nlet x{inner}\n{test}\nend")
    };
    right_group(&inner(" = 100", " = 0"));
    right_group(&inner(" = 1.5", " = 3"));
    right_group(&inner(" : Int? = nil", " = 3"));
    wrong_group(
        &inner(" = 100", " = \"0\""),
        "\"0\"",
        &["`Int`", "`String`"],
    );
    let code = inner(" = 100", " : Float = 1");
    wrong_group(&code, "x", &["`Int`", "`Float`"]);
}

#[test]
fn let_in_any_order() {
    let test = "it \"a\" do\n  assert a == 2\nend";
    right_group(&format!("let a = b + 1\nlet b = 1\n{test}"));
    let code = format!("let a = b\nlet b = a\n{test}");
    let code = format!("describe \"group\" do\n{code}\nend\n");
    let errors = group_errors(&code);
    let [(_, message)] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert!(message.contains("depends on") && message.contains("write it: `let "));
}

#[test]
fn block_that_never_runs() {
    for code in [
        "exit.b { |x| x }",
        "panic(\"a\").b { |x, y| y }",
        "x = exit\nx.each { |a| puts a }",
        "[exit].each { |a| puts a }",
        "exit.a { |x| x.b { |y| y } }",
        "x = exit\nf = ->() { x.each { |a| puts a } }",
    ] {
        right(code);
    }
}

// Time

/// The parser allows no more blocks inside each other.
const DEEPEST: usize = 60;

#[test]
fn nested_blocks_are_fast() {
    let start = Instant::now();
    for (open, close) in [
        ("[1].each do |nN|", "end\n"),
        ("xN = [1].map do |nN|", "nM\nend\n"),
        ("xN = ->(nN : Int) do", "nM\nend\n"),
    ] {
        let mut code = String::new();
        for _ in 0..4 {
            let line = |text: &str, i: usize| text.replace('N', &i.to_string());
            let opened = (0..DEEPEST).map(|i| line(open, i) + "\n");
            code.extend(opened);
            code += "puts n0\n";
            code.extend(
                (0..DEEPEST)
                    .rev()
                    .map(|i| line(&close.replace('M', &i.to_string()), i)),
            );
        }
        assert_eq!(errors(&code), []);
    }
    let took = start.elapsed();
    assert!(took < Duration::from_secs(1), "{took:?}");
}
