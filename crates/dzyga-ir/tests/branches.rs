//! `in` branches before the run: types, forgotten values, branches that never run and conditions
//! that change something.

use std::time::{Duration, Instant};

use dzyga_ir::{lower, lower_files};
use dzyga_syntax::{Error, Sources, parse, parse_one};

const START: &str = "\
enum Payment
  pending
  paid(sum : Int)
  failed(reason : String)
end
enum Status
  ok
  error
end
enum Shape
  pair(a : Shape, b : Shape)
  empty
end
class Animal
  def loud? : Bool
    true
  end
end
class Dog < Animal
  def loud? : Bool
    puts \"woof\"
    true
  end
end
class Cat < Animal
end
class Order
end
struct Point
  x : Int = 0
  y : Int = 0
end
";

/// The place in the code and the text.
type Found = Vec<(String, String)>;

/// Type errors and warnings.
fn found(source: &str) -> (Found, Found) {
    let lowered = lower(&parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}")));
    if let Err(e) = lowered.program {
        panic!("{source}: {e:?}");
    }
    let text = |e: Error| (source[e.span.start..e.span.end].to_string(), e.message);
    let errors = lowered.type_errors.into_iter().map(text).collect();
    (errors, lowered.warnings.into_iter().map(text).collect())
}

#[track_caller]
fn only(found: &Found, code: &str, place: &str, words: &[&str]) {
    let [(at, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(at, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

/// The code has the only error, it points at `place`, and its text has all the `words`.
#[track_caller]
fn wrong(code: &str, place: &str, words: &[&str]) {
    only(&found(&format!("{START}{code}")).0, code, place, words);
}

/// No errors and no warnings.
#[track_caller]
fn right(code: &str) {
    let nothing = (Vec::new(), Vec::new());
    assert_eq!(found(&format!("{START}{code}")), nothing, "{code}");
}

/// The only thing about the code is one warning.
#[track_caller]
fn warned(code: &str, place: &str, words: &[&str]) {
    let (errors, warnings) = found(&format!("{START}{code}"));
    assert_eq!(errors, [], "{code}");
    only(&warnings, code, place, words);
}

/// A function with these branches, each one gives `nil`.
fn def(params: &str, branches: &[&str]) -> String {
    let lines = branches.iter().map(|branch| {
        let then = if branch.contains(" then ") {
            ""
        } else {
            " then nil"
        };
        format!("  in {branch}{then}\n")
    });
    let result = if branches[0].contains(" then ") {
        " : Int"
    } else {
        ""
    };
    format!("def f({params}){result}\n{}end", lines.collect::<String>())
}

// Types

#[test]
fn literal_of_another_type() {
    let words = ["`Int`", "`String`"];
    wrong(&def("n : Int", &["\"a\"", "_"]), "\"a\"", &words);
    wrong(&def("n : Int", &["1 | \"a\"", "_"]), "\"a\"", &words);
    wrong(&def("n : Int?", &["\"a\"", "_"]), "\"a\"", &["`Int?`"]);
    wrong(&def("n : Int", &["true", "_"]), "true", &["`Bool`"]);
    wrong(&def("text : String", &["1..3", "_"]), "1..3", &["`String`"]);
    let words = ["`:ok`", "`Int`"];
    wrong(&def("n : Int", &[":ok", "_"]), ":ok", &words);
    right(&def("price : Float", &["1", "2..3", "-1.5", "_"]));
    wrong(&def("n : Int", &["1.0", "_"]), "1.0", &["`Float`", "`Int`"]);
    let words = ["`Int`", "`Status`"];
    wrong(&def("s : Status", &["1", "_"]), "1", &words);
}

#[test]
fn value_from_a_call() {
    let give = "def give : Payment\n  Payment.pending\nend\n";
    let code = format!("{give}case give\n  in :paid(\"a\") then 1\n  in _ then 2\nend");
    wrong(&code, "\"a\"", &["`Int`", "`String`"]);
    let code = "case [Payment.pending][0]\n  in :payd then 1\n  in _ then 2\nend";
    wrong(code, ":payd", &["`payd`", "`enum Payment`"]);
    let code = "case :ok\n  in :ok(_) then 1\n  in _ then 2\nend";
    wrong(code, ":ok(_)", &["symbol", "no data"]);
}

#[test]
fn name_after_nil() {
    let body = "n then n + 1";
    right(&def("number : Int?", &["nil then 0", body]));
    right(&def("number : Int?", &["nil | 5 then 0", body]));
    let words = ["`n`", "`nil`"];
    let code = def("number : Int?", &[body, "nil then 0"]);
    wrong(&code, "n", &words);
    let code = def("number : Int?", &["nil if 1 > 0 then 0", body]);
    wrong(&code, "n", &words);
    // Both branches together take `nil`.
    right(&def(
        "ready : Bool, number : Int?",
        &["true, nil then 0", "false, nil then 1", "_, n then n + 1"],
    ));
    wrong(
        &def(
            "ready : Bool, number : Int?",
            &["true, nil then 0", "_, n then n + 1"],
        ),
        "n",
        &words,
    );
    let code = "enum Box\n  one(value : Int?)\nend\n";
    let branches = [":one(nil) then 0", ":one(n) then n + 1"];
    right(&format!("{code}{}", def("box : Box", &branches)));
    let branches = [":one(n) then n + 1"];
    wrong(
        &format!("{code}{}", def("box : Box", &branches)),
        "n",
        &words,
    );
}

#[test]
fn the_variable_itself() {
    let case = |first: &str, second: &str| {
        format!("def f(x : Int?) : Int\n  case x\n    in {first}\n    in {second}\n  end\nend")
    };
    right(&case("nil then 0", "_ then x + 1"));
    right(&case("n if n then n + 1", "_ then 0"));
    right(&case("5 then x + 1", "_ then 0"));
    wrong(&case("5 then 0", "_ then x + 1"), "x", &["`x`", "`nil`"]);
    right(&def("x : Int?", &["nil then 0", "_ then x + 1"]));
}

#[test]
fn data_of_a_variant() {
    let code = def(
        "p : Payment",
        &[":failed(reason) then reason + 1", "_ then 0"],
    );
    wrong(&code, "reason + 1", &["`String`", "`Int`"]);
    right(&def(
        "p : Payment",
        &[":paid(sum) then sum + 1", "_ then 0"],
    ));
}

#[test]
fn another_class() {
    let code = def("pet : Animal", &["o : Order", "_"]);
    let (errors, _) = found(&format!("{START}{code}"));
    assert!(errors[0].1.contains("`Animal`") && errors[0].1.contains("`Order`"));
    let code = def("n : Int", &["Point(x: 0)", "_"]);
    let (errors, _) = found(&format!("{START}{code}"));
    assert!(errors[0].1.contains("`Point`") && errors[0].1.contains("`Int`"));
    right(&def("dog : Dog", &["a : Animal"]));
}

#[test]
fn result_and_condition() {
    let code = "def text(n : Int) : String\n  in 0 then 5\n  in _ then \"\"\nend";
    wrong(code, "5", &["`String`", "`Int`"]);
    let code = def("n : Int", &["x if x", "_"]);
    let (errors, _) = found(&format!("{START}{code}"));
    assert_eq!(errors.len(), 1);
    assert!(errors[0].1.contains("`Bool`") && errors[0].1.contains("`Int`"));
}

// Forgotten values

#[test]
fn forgotten_values() {
    for (params, branches, example) in [
        ("p : Payment", &[":pending", ":paid(_)"][..], ":failed(_)"),
        (
            "p : Payment",
            &[":pending", ":paid(sum) if sum < 100", ":failed(_)"],
            ":paid(_)",
        ),
        (
            "status : Status, text : String",
            &[":ok, _", ":error, \"network\""],
            ":error, _",
        ),
        ("n : Int", &["..0", "1..99", "101.."], "100"),
        ("n : Int", &["..0", "1...99", "100.."], "99"),
        ("n : Int", &["0.."], "-1"),
        ("n : Int?", &["0", "1.. | ..-1"], "nil"),
        ("ready : Bool", &["true"], "false"),
        ("ready : Bool?", &["true", "nil"], "false"),
        (
            "s : Shape",
            &[":empty", ":pair(:empty, _)"],
            ":pair(:pair(_, _), _)",
        ),
        ("pet : Animal", &["d : Dog", "c : Cat"], "_ : Animal"),
        ("pet : Animal?", &["_ : Animal"], "nil"),
        ("p : Point", &["Point(x: 0)"], "Point(x: 1)"),
        (
            "p : Point",
            &["Point(x: 0, y:)", "Point(x: 1.., y: 0)"],
            "Point(x: 1, y: 1)",
        ),
    ] {
        let add = format!("add `in {example}`");
        let example = format!("`{example}` has no branch");
        wrong(&def(params, branches), "def", &[&example, &add]);
    }
    for params in ["text : String", "price : Float", "s : Symbol"] {
        let first = match params {
            "text : String" => "\"a\"",
            "price : Float" => "..0 | 0..",
            _ => ":ok",
        };
        wrong(&def(params, &[first]), "def", &["add `in _`"]);
    }
    wrong(
        &def("a : String, b : Int", &["\"a\", 1"]),
        "def",
        &["add `in _, _`"],
    );
}

#[test]
fn everything_is_covered() {
    for (params, branches) in [
        ("p : Payment", &[":pending", ":paid(_)", ":failed(_)"][..]),
        (
            "p : Payment",
            &[":pending", ":paid(..5 | 6..)", ":failed(_)"],
        ),
        ("n : Int", &["..0", "1..99", "100.."]),
        ("n : Int", &["...0", "0..."]),
        ("n : Int?", &["nil", "0", "1.. | ..-1"]),
        ("n : Int", &["-9223372036854775808..9223372036854775807"]),
        (
            "s : Shape",
            &[":empty", ":pair(:empty, _)", ":pair(:pair(_, _), _)"],
        ),
        ("pet : Animal", &["d : Dog", "c : Cat", "a : Animal"]),
        ("dog : Dog?", &["_ : Dog", "nil"]),
        ("p : Point", &["Point(x: ..0)", "Point(x: 1..)"]),
        ("p : Point", &["Point(x:, y:)"]),
        (
            "a : Bool, b : Bool",
            &["true, _", "_, true", "false, false"],
        ),
    ] {
        right(&def(params, branches));
    }
    right("ready = 1 > 0\nx = case ready\n  in true then 1\n  in false then 2\nend\nputs x + 1");
}

#[test]
fn command_without_a_value() {
    let code = "status : Status = :ok\ncase status\n  in :ok then puts 1\nend";
    wrong(code, "case", &["`:error`"]);
}

#[test]
fn too_many_cases() {
    let params: Vec<String> = (0..20).map(|i| format!("p{i} : Bool")).collect();
    let params = params.join(", ");
    let row = |ready: usize| {
        let parts = (0..20).map(|i| if i == ready { "true" } else { "_" });
        parts.collect::<Vec<_>>().join(", ")
    };
    let mut rows: Vec<String> = (0..20).map(row).collect();
    let code = |rows: &[String]| {
        let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
        def(&params, &rows)
    };
    let start = Instant::now();
    wrong(&code(&rows), "def", &["too many cases", "add `in _, _"]);
    let took = start.elapsed();
    // Half a second alone, more when all the tests run at once.
    assert!(took < Duration::from_secs(5), "{took:?}");
    rows.push(row(20));
    right(&code(&rows));
}

#[test]
fn long_lists_are_fast() {
    let start = Instant::now();
    let numbers: Vec<String> = (0..3000).map(|n| (n * 2).to_string()).collect();
    let numbers: Vec<&str> = numbers.iter().map(String::as_str).collect();
    wrong(&def("n : Int", &numbers), "def", &["`1` has no branch"]);
    // Columns inside each other take the stack.
    let params: Vec<String> = (0..2000).map(|i| format!("p{i} : Bool")).collect();
    let row = vec!["true"; 2000].join(", ");
    let code = def(&params.join(", "), &[&row]);
    assert_eq!(found(&code).0.len(), 1);
    let took = start.elapsed();
    assert!(took < Duration::from_secs(3), "{took:?}");
}

// Branches that never run

#[test]
fn extra_branches() {
    let above = ["never runs", "above"];
    let none = ["never runs", "no such values"];
    warned(&def("n : Int", &["_", "7"]), "7", &above);
    warned(&def("s : Status", &[":ok", ":ok", ":error"]), ":ok", &above);
    warned(&def("n : Int", &["5..1", "_"]), "5..1", &none);
    warned(&def("n : Int", &["5...5", "_"]), "5...5", &none);
    warned(&def("n : Int", &["nil", "_"]), "nil", &none);
    warned(&def("x : Float", &["5..1", "_"]), "5..1", &none);
    warned(&def("x : Float", &["1", "1.0", "_"]), "1.0", &above);
    warned(
        &def("t : String", &["\"a\"", "\"a\"", "_"]),
        "\"a\"",
        &above,
    );
    warned(
        &def("t : String", &["\"a\" | \"b\"", "\"b\"", "_"]),
        "\"b\"",
        &above,
    );
    warned(
        &def("a : Animal", &["_ : Animal", "d : Dog"]),
        "d : Dog",
        &above,
    );
    warned(
        &def("n : Int", &["1..3", "4..6", "2..5", "_"]),
        "2..5",
        &above,
    );
    warned(&def("n : Int", &["_", "x if x > 1"]), "x", &above);
    warned(
        &def("a : Bool, b : Bool", &["true, _", "true, false", "_, _"]),
        "true, false",
        &above,
    );
    right(&def("n : Int", &["1..5", "3..9", "_"]));
    right(&def("n : Int", &["x if x > 1", "2", "_"]));
}

#[test]
fn one_warning_for_one_branch() {
    let code = "begin\n  puts 1\nfinally\n  case 5\n    in _ then 1\n    in 7 then 2\n  end\nend";
    warned(code, "7", &["never runs"]);
}

#[test]
fn dynamic_file() {
    let source =
        "# dynamic\ndef f(n : Int)\n  in \"a\" then puts 1\n  in x if (puts x) == nil then 2\nend";
    let tree = parse_one(source, 0).unwrap();
    let lowered = lower_files(&[tree], 0, &Sources::one("a.dzg", source));
    assert!(lowered.program.is_ok());
    assert_eq!((lowered.type_errors, lowered.warnings), (vec![], vec![]));
}

// Conditions

#[track_caller]
fn changes(start: &str, params: &str, condition: &str, place: &str, words: &[&str]) {
    let words_of = params.split(' ').collect::<Vec<_>>();
    let names = words_of.windows(2).filter(|pair| pair[1] == ":");
    let names = names.map(|pair| pair[0]).collect::<Vec<_>>().join(", ");
    let any = names
        .split(", ")
        .map(|_| "_")
        .collect::<Vec<_>>()
        .join(", ");
    let first = format!("{names} if {condition}");
    let code = format!("{start}{}", def(params, &[&first, &any]));
    if place.is_empty() {
        right(&code);
    } else {
        wrong(&code, place, words);
    }
}

#[test]
fn condition_prints() {
    let start =
        "def log(n : Int)\n  puts n\nend\ndef check(n : Int) : Bool\n  log(n)\n  n > 1\nend\n";
    changes(
        start,
        "n : Int",
        "check(n)",
        "check(n)",
        &["`check`", "`log`", "prints"],
    );
    changes("", "n : Int", "gets rescue nil", "gets", &["reads input"]);
    let start = "def f1(n : Int) : Bool\n  exit(1) if n > 1\n  f2(n)\nend\n\
                 def f2(n : Int) : Bool\n  n > 5 ? f1(n) : f2(n + 1)\nend\n";
    changes(
        start,
        "n : Int",
        "f2(n)",
        "f2(n)",
        &["`f1`", "ends the program"],
    );
    let code = "[n].each { |x| puts x }.empty?";
    let call = "[n].each { |x| puts x }";
    changes("", "n : Int", code, call, &["it prints"]);
}

#[test]
fn condition_changes_an_object() {
    let class = "class Counter\n  count : Int = 0\n  def up? : Bool\n    count += 1\n    count > 2\n  end\n";
    let branches = "  def run(n : Int) : Int\n    in n if up? then 1\n    in _ then 2\n  end\nend";
    wrong(
        &format!("{class}{branches}"),
        "up?",
        &["`Counter.up?`", "`count`"],
    );
    changes(
        "",
        "pet : Animal",
        "pet.loud?",
        "pet.loud?",
        &["`Dog.loud?`"],
    );
    changes("", "dog : Cat", "dog.loud?", "", &[]);
    // A new object gets its fields.
    let start =
        "class Fresh\n  x : Int\n  items : Array(Int) = []\n  lazy big : Int = x * 2\nend\n";
    changes(start, "n : Int", "Fresh.new(x: n).big > 1", "", &[]);
    let start =
        "class Loud\n  lazy big : Int = show\n  def show : Int\n    puts 1\n    1\n  end\nend\n";
    changes(
        start,
        "l : Loud",
        "l.big > 1",
        "l.big",
        &["`Loud.show`", "prints"],
    );
}

#[test]
fn condition_and_collections() {
    let start = |body: &str| {
        format!("def check(items : Array(Int)) : Bool\n  {body}\n  found.size > 2\nend\n")
    };
    let check = |body: &str, is_right: bool| {
        let place = if is_right { "" } else { "check(items)" };
        changes(
            &start(body),
            "items : Array(Int)",
            "check(items)",
            place,
            &["did not create"],
        );
    };
    check("found : Array(Int) = []\n  found << 1", true);
    check(
        "found = [1]\n  found << items.size\n  found.sort_in_place",
        true,
    );
    check(
        "found : Array(Int) = []\n  items.each { |n| found << n if n > 1 }",
        true,
    );
    check("found = {1 => 2}\n  found[2] = 3\n  found.delete(1)", true);
    check("found = Set[1]\n  found << 2", true);
    check(
        "found : Array(Int) = []\n  found = items\n  found << 1",
        false,
    );
    check("found = items\n  found << 1", false);
    check("found = items\n  found[0] = 1", false);
    check("found = [items]\n  found[0] << 1", false);
    check(
        "found : Array(Int) = []\n  [1].each { |_| found = items }\n  found << 1",
        false,
    );
    changes("", "s : Set(Int)", "s.delete(1)", "s.delete(1)", &["`Set`"]);
    changes("", "s : Set(Int)", "s.include?(1)", "", &[]);
    changes("", "n : Int", "(n << 1) > 5", "", &[]);
}

#[test]
fn condition_and_hidden_calls() {
    let start = "struct Loud\n  x : Int\n  def ==(other : Loud) : Bool\n    puts 1\n    x == other.x\n  end\n  \
                 def hash : Int\n    x\n  end\n  def to_s : String\n    \"\"\n  end\nend\n";
    let words = ["`Loud.==`", "prints"];
    changes(start, "a : Loud, b : Loud", "a == b", "a == b", &words);
    changes(start, "a : (Int, Loud)", "a == a", "a == a", &words);
    changes(
        start,
        "a : Loud",
        "[a].include?(a)",
        "[a].include?(a)",
        &words,
    );
    changes(start, "a : Loud", "\"#{a}\" == \"\"", "", &[]);
    let start = "class Loud\n  def <=>(other : Loud) : Int\n    puts 1\n    0\n  end\nend\n";
    for call in ["items.sort", "items.max", "items.min"] {
        let words = ["`Loud.<=>`", "prints"];
        changes(
            start,
            "items : Array(Loud)",
            &format!("{call} == nil"),
            call,
            &words,
        );
        changes(
            start,
            "items : Array(Int)",
            &format!("{call} == nil"),
            "",
            &[],
        );
    }
    let params = "items : Array(Int), g : Int -> Int";
    let words = ["calls a lambda"];
    changes("", params, "items.map(&g).empty?", "items.map(&g)", &words);
    changes("", params, "g.call(1) > 1", "g.call(1)", &words);
    changes("", params, "items.map(&->(x) { x + 1 }).empty?", "", &[]);
    changes("", params, "items.select { |x| x > 1 }.empty?", "", &[]);
    let start = "def any?(&block : Int -> Bool) : Bool\n  try block.call(1)\nend\n";
    let call = "any? { |x| x > n }";
    changes(start, "n : Int", call, call, &["calls a block"]);
}

#[test]
fn condition_and_errors() {
    let start = "error Bad\nend\ndef check(n : Int) : Bool raises Bad\n  raise Bad.new if n > 1\n  true\nend\n\
                 def safe(n : Int) : Bool\n  begin\n    try check(n)\n  rescue Bad\n    false\n  end\nend\n";
    let words = ["`check` can raise `Bad`", "must change nothing"];
    changes(start, "n : Int", "(try check(n))", "check(n)", &words);
    changes(start, "n : Int", "safe(n)", "", &[]);
    changes(start, "n : Int", "(try check(n) rescue false)", "", &[]);
    changes("", "n : Int", "100 / n > 5", "", &[]);
}

#[test]
fn condition_changes_a_variable() {
    let code =
        "total = 0\ncase 5\n  in x if [x].map { |y| total += y }.empty? then 1\n  in _ then 2\nend";
    wrong(code, "total += y", &["variable `total`"]);
}

#[test]
fn getter_in_a_pattern() {
    let code = |body: &str| {
        format!(
            "class Log\n  count : Int = 0\n  def add : Int\n    count += 1\n    count\n  end\nend\n\
             struct Pair\n  log : Log\n  a : Int\n  def a : Int\n    {body}\n  end\nend\n\
             def f(p : Pair)\n  in Pair(a: 0) then nil\n  in _ then nil\nend"
        )
    };
    wrong(
        &code("log.add"),
        "a",
        &["getter", "`Pair.a`", "`Log.add`", "`count`"],
    );
    right(&code("log.count"));
}
