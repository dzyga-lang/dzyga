//! `error` and what is seen before the run in programs that have it.

use dzyga_ir::{Lowered, lower, lower_files};
use dzyga_syntax::{Sources, parse, parse_one};

/// The code each error points to, its place and its text.
fn errors(source: &str) -> Vec<(usize, &str, String)> {
    errors_of(source, lower(&parse(source).unwrap()))
}

fn errors_of(source: &str, lowered: Lowered) -> Vec<(usize, &str, String)> {
    let errors = lowered.program.err();
    let errors = errors.unwrap_or_else(|| panic!("no errors:\n{source}"));
    errors
        .into_iter()
        .map(|e| (e.span.start, &source[e.span.start..e.span.end], e.message))
        .collect()
}

/// The program as if it had the line `# dynamic`.
fn lower_dynamic(source: &str) -> Lowered {
    let tree = parse_one(source, 0).unwrap();
    lower_files(&[tree], 0, &Sources::one("a.dzg", "# dynamic\n"))
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    check_one(source, &errors(source), place, message);
}

#[track_caller]
fn check_one(source: &str, errors: &[(usize, &str, String)], place: &str, message: &str) {
    let found: Vec<_> = errors.iter().map(|(_, p, m)| (*p, m.as_str())).collect();
    assert_eq!(found, [(place, message)], "{source}");
}

const NOT_FOUND: &str = "error NotFound\n  id : Int\nend\n";

// Declaration

#[test]
fn name_is_taken() {
    for (first, message) in [
        ("error NotFound\nend\n", "error `NotFound` already exists"),
        ("class NotFound\nend\n", "class `NotFound` already exists"),
        ("module NotFound\nend\n", "module `NotFound` already exists"),
        (
            "NotFound = 5\n",
            "`NotFound` is already a constant, choose another name for the error",
        ),
    ] {
        let source = format!("{first}error NotFound\nend");
        check_error(&source, "NotFound", message);
        assert_eq!(errors(&source)[0].0, first.len() + "error ".len());
    }
}

#[test]
fn name_of_a_builtin_type() {
    check_error(
        "error String\nend",
        "String",
        "`String` is a built-in type, choose another name for the error",
    );
}

#[test]
fn error_is_not_a_value() {
    check_error(
        &format!("{NOT_FOUND}x = NotFound"),
        "NotFound",
        "`NotFound` is an error, not a value. Create a new one like this: `NotFound.new(...)`",
    );
}

#[test]
fn error_is_not_a_parent() {
    check_error(
        &format!("{NOT_FOUND}class A < NotFound\nend"),
        "NotFound",
        "`NotFound` is an error, only a class can be inherited from",
    );
}

// `Error`

#[test]
fn error_type_is_taken() {
    for (kind, what) in [
        ("class", "the class"),
        ("struct", "the struct"),
        ("enum", "the `enum`"),
        ("module", "the module"),
        ("error", "the error"),
    ] {
        let body = if kind == "enum" { "  ok\n" } else { "" };
        let message = format!("`Error` is a built-in type, choose another name for {what}");
        let declared = format!("{kind} Error\n{body}end");
        check_error(&declared, "Error", &message);
        check_error(&format!("module Shop\n{declared}\nend"), "Error", &message);
    }
}

#[test]
fn error_constant_is_taken() {
    let message = "`Error` is a built-in type, choose another name for the constant";
    check_error("Error = 5", "Error", message);
    check_error("module Shop\n  Error = 5\nend", "Error", message);
}

#[test]
fn error_type_has_no_values() {
    let message = "`Error` is any error, it cannot be created. Declare your own, for example \
                   `error NotFound`, and create `NotFound.new(...)`";
    check_error("Error.new(message: \"no\")", "Error", message);
    check_error("x = Error", "Error", message);
}

// Creation

#[test]
fn wrong_new() {
    for (call, place, message) in [
        (
            "NotFound.new",
            "NotFound.new",
            "missing field `id` in the call to `NotFound.new`",
        ),
        (
            "NotFound.new(idd: 1)",
            "1",
            "error `NotFound` has no field `idd`",
        ),
        (
            "NotFound.new(1)",
            "1",
            "`NotFound.new` needs the name of a field: `name: value`",
        ),
    ] {
        check_error(&format!("{NOT_FOUND}{call}"), place, message);
    }
    let twice = format!("{NOT_FOUND}NotFound.new(id: 1, id: 2)");
    assert_eq!(
        parse(&twice).unwrap_err()[0].message,
        "argument `id` is given twice"
    );
}

#[test]
fn defaults_see_only_fields_above() {
    check_error(
        "error A\n  first : Int = second\n  second : Int = 1\nend",
        "second",
        "field `second` has no value here yet: only fields declared above are visible",
    );
}

// `message`

#[test]
fn message_without_default() {
    check_error(
        "error A\n  message : String\nend\nA.new",
        "A.new",
        "missing field `message` in the call to `A.new`",
    );
}

#[test]
fn message_of_another_type() {
    let message = "`message` is the text of the error, write `message : String`";
    for (field, place) in [
        ("message : Int = 5", "Int"),
        ("message : String? = nil", "String?"),
    ] {
        let source = format!("error A\n  {field}\nend\nputs A.new.message");
        check_error(&source, place, message);
    }
}

// What does not exist yet

#[test]
fn errors_in_patterns() {
    let message = "not supported yet: checking an error in an `in` branch";
    for (pattern, place) in [
        ("e : NotFound", "NotFound"),
        ("e : Error", "Error"),
        ("NotFound(id: 7)", "NotFound"),
        ("NotFound(idd: 7)", "NotFound"),
        ("NotFound", "NotFound"),
        ("1 | NotFound", "NotFound"),
        ("Error", "Error"),
    ] {
        let source = format!("{NOT_FOUND}x = 1\ncase x\nin {pattern} then 1\nend");
        check_error(&source, place, message);
    }
}

// `raise` and `rescue`

#[test]
fn raise_without_new() {
    check_error(
        &format!("{NOT_FOUND}raise NotFound"),
        "NotFound",
        "not all fields of `NotFound` have values, write `raise NotFound.new(id: ...)`",
    );
    // In `??` it is no longer a name right after `raise`.
    check_error(
        &format!("{NOT_FOUND}x = nil\nraise x ?? NotFound"),
        "NotFound",
        "`NotFound` is an error, not a value. Create a new one like this: `NotFound.new(...)`",
    );
}

#[test]
fn wrong_type_in_rescue() {
    for (name, message) in [
        ("NotFuond", "there is no error `NotFuond`"),
        (
            "User",
            "`User` is a class, but a valid error name is needed here",
        ),
        (
            "Point",
            "`Point` is a struct, but a valid error name is needed here",
        ),
        (
            "Status",
            "`Status` is an `enum`, but a valid error name is needed here",
        ),
        (
            "Shop",
            "`Shop` is a module, but a valid error name is needed here",
        ),
        (
            "LIMIT",
            "`LIMIT` is a constant, but a valid error name is needed here",
        ),
        (
            "String",
            "`String` is a built-in type, but a valid error name is needed here",
        ),
        (
            "Shop::NotFound",
            "there is no name `NotFound` in module `Shop`",
        ),
    ] {
        let source = format!(
            "class User\nend\nstruct Point\n  x : Int\nend\nenum Status\n  ok\nend\nmodule Shop\nend\n\
             LIMIT = 1\nbegin\n  1\nrescue e : {name}\n  puts e\nend"
        );
        check_error(&source, name, message);
    }
}

#[test]
fn raise_of_another_type() {
    for (name, what) in [
        ("User", "a class"),
        ("Point", "a struct"),
        ("Status", "an `enum`"),
        ("Shop", "a module"),
        ("Error", "any error, not a specific one"),
        ("String", "a built-in type"),
    ] {
        let source = format!(
            "class User\nend\nstruct Point\n  x : Int\nend\nenum Status\n  ok\nend\nmodule Shop\nend\nraise {name}"
        );
        let message = format!(
            "`{name}` is {what}, only your own error can be raised: declare `error NotFound` and \
             write `raise NotFound`"
        );
        check_error(&source, name, &message);
    }
    check_error(
        "raise NotFuond",
        "NotFuond",
        "there is no constant `NotFuond`",
    );
}

#[test]
fn wrong_second_type_in_rescue() {
    for (name, message) in [
        ("Timeuot", "there is no error `Timeuot`"),
        (
            "User",
            "`User` is a class, but a valid error name is needed here",
        ),
    ] {
        let source =
            format!("{NOT_FOUND}class User\nend\nbegin\n  1\nrescue NotFound, {name}\n  2\nend");
        check_error(&source, name, message);
    }
}

/// `raise` in a block after an operator interrupts the function the block is given to.
#[test]
fn raise_after_an_operator_in_a_block() {
    let start = format!(
        "{NOT_FOUND}def find(id : Int) : String?\n  nil\nend\ndef run(ids : Array(Int))\n  "
    );
    for call in [
        "ids.map { |id| find(id) ?? raise NotFound.new(id: id) }",
        "ids.map { |id| id > 1 ? \"\" : (nil ?? raise NotFound.new(id: id)) }",
        "ids.each { |id| id > 0 || raise NotFound.new(id: id) }",
        "ids.each { |id| id > 0 && raise NotFound.new(id: id) }",
        "ids.each { |id| id > 0 ? 1 : raise NotFound.new(id: id) }",
    ] {
        for before in ["", "try "] {
            let source = format!("{start}{before}{call}\nend");
            assert!(lower_dynamic(&source).program.is_ok(), "{source}");
            let lowered = lower(&parse(&source).unwrap());
            let [error] = &lowered.type_errors[..] else {
                panic!("{source}\n{:?}", lowered.type_errors);
            };
            let place = &source[error.span.start..error.span.end];
            assert_eq!(place, "raise NotFound.new(id: id)", "{source}");
        }
    }
}

// Words from Ruby

/// All errors are in these places, and each one has advice.
#[track_caller]
fn check_hints(source: &str, places: &[&str], advice: &str) {
    let errors = errors(source);
    let found: Vec<_> = errors.iter().map(|(_, place, _)| *place).collect();
    assert_eq!(found, places, "{source}");
    for (_, _, message) in &errors {
        assert!(message.starts_with("there is no `"), "{source}: {message}");
        assert!(message.contains(advice), "{source}: {message}");
    }
}

#[test]
fn ruby_words() {
    check_hints("def f\n  1\nensure\n  2\nend", &["ensure"], "`finally`");
    check_hints("begin\n  1\nensure\n  2\nend", &["ensure"], "`finally`");
    let calls = "yield\n  yield 1\n  x = yield(1)\n  [1].each { |n| yield n }\n  x";
    let places = ["yield", "yield 1", "yield(1)", "yield n"];
    for source in [
        format!("def f : Int\n  {calls}\nend"),
        format!("class A\n  def f : Int\n  {calls}\n  end\nend"),
    ] {
        check_hints(&source, &places, "`&block`");
        check_hints(&source, &places, "`block.call(...)`");
    }
    let ready = "ready = true\n";
    check_hints(&format!("{ready}if not ready\nend"), &["not ready"], "`!`");
    check_hints(&format!("{ready}x = not(ready)"), &["not(ready)"], "`!`");
    check_hints("if until\nend", &["until"], "`while !(...)`");
    check_hints("puts until", &["until"], "`while !(...)`");
    check_hints("puts when", &["when"], "`in 1`");
    check_hints("puts and", &["and"], "`&&`");
    check_hints("puts or", &["or"], "`||`");
}

/// The name hides an outer variable without a warning.
#[test]
fn name_in_rescue_does_not_warn() {
    let source = format!("{NOT_FOUND}e = 5\nbegin\n  1\nrescue e : NotFound\n  puts e.id\nend");
    let lowered = lower(&parse(&source).unwrap());
    assert!(lowered.program.is_ok());
    assert!(lowered.warnings.is_empty());
}

#[test]
fn block_call_around_rescue() {
    for code in ["block.call(1) rescue 0", "1 rescue block.call(1)"] {
        let source = format!("def f(&block : Int -> Int) : Int\n  {code}\nend");
        assert!(lower(&parse(&source).unwrap()).program.is_ok(), "{code}");
    }
}

/// The normal course does not change: regions are seen only in the list and on blocks.
#[test]
fn regions() {
    let source = format!(
        "{NOT_FOUND}def f(items : Array(Int))
  for n in items
    begin
      raise NotFound.new(id: n)
    rescue e : NotFound
      puts 1 rescue 2
    end
  end
end"
    );
    let ir = lower(&parse(&source).unwrap()).program.unwrap().to_string();
    let f = &ir[ir.find("fn f(").unwrap()..];
    let f = &f[..f.find("\n\n").unwrap_or(f.len())];
    assert_eq!(f.trim(), REGIONS.trim());
}

const REGIONS: &str = r#"
fn f(items.0)
r0 = rescue %7 to b6 walks 1
r1 = rescue %19 to b11 walks 1
b0:
  %1 = items.0
  %2 = walk %1
  %3 = 0
  %4 = %3
  jump b1
b1:
  %5 = %4 < %2
  if %5 then b2 else b4
b2:
  n.6 = item %1 %4
  jump b7
b3:
  %24 = 1
  %4 = %4 + %24
  jump b1
b4:
  %25 = end walk
  %26 = nil
  return %26
b5:
  jump b3
b6:
  %16 = %7 is error NotFound
  if %16 then b9 else b8
b7 in r0:
  %8 = n.6
  %9 = new NotFound
  %10 = %9.@id = %8
  %11 = %9
  %12 = call NotFound.@message(%11)
  %13 = %9.@message = %12
  %14 = ready %9
  %15 = raised %14
  raise %15
b8:
  raise %7
b9:
  e.17 = %7
  jump b12
b10:
  jump b5
b11:
  %23 = 2
  %18 = %23
  jump b10
b12 in r1:
  %20 = 1
  %21 = text %20
  %22 = puts(%21)
  %18 = %22
  jump b10
"#;

/// The IR has one `finally` body, however many exits the code has.
#[test]
fn one_body_of_finally() {
    let source = "def f(n : Int) : Int
  while true
    begin
      return n if n > 1
      next
    finally
      break if n == 0
    end
  end
  1
end";
    let program = lower(&parse(source).unwrap()).program.unwrap();
    assert_eq!(
        program.to_string(),
        "fn <main>()
b0:
  %0 = nil
  return %0

fn f(n.0)
r0 = finally body
r1 = finally to b5
b0:
  jump b1
b1:
  %1 = true
  if %1 then b2 else b3
b2:
  jump b6
b3:
  %9 = 1
  return %9
b4:
  jump b1
b5 in r0:
  %6 = n.0
  %7 = 0
  %8 = %6 == %7 int
  if %8 then b11 else b12
b6 in r1:
  %2 = n.0
  %3 = 1
  %4 = %2 > %3 int
  if %4 then b8 else b9
b7 in r1:
  jump out b1
b8 in r1:
  %5 = n.0
  return out %5
b9 in r1:
  jump b7
b10 in r0:
  resume
b11 in r0:
  jump out b3
b12 in r0:
  jump b10
"
    );
    // Each level adds the same number of blocks and does not double them.
    let blocks = |deep: usize| {
        let (open, close) = (
            "begin\n".repeat(deep),
            "finally\n  puts 1\nend\n".repeat(deep),
        );
        let source = format!("for n in 1..2\n{open}next if n == 1\nbreak\n{close}end");
        let program = lower(&parse(&source).unwrap()).program.unwrap();
        program.functions[0].blocks.len()
    };
    assert_eq!(blocks(40) - blocks(20), blocks(20) - blocks(0));
}

// The `blocks` spec: errors of a block

/// `code` in a function with a block and the array `ids`, with `find` and `Invalid` nearby.
fn with_find(code: &str) -> String {
    format!(
        "{NOT_FOUND}error Invalid
  field : String
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user\"
end
def step raises NotFound
end
def each_id(&block : Int -> nil) raises NotFound
end
module Shop
  def each_id(&block : Int -> nil)
  end
end
class Repo
  def each(&block : Int -> nil)
  end
  def self.all(&block : Int -> nil)
  end
end
class Cache < Repo
  def each(&block : Int -> nil)
    try super() {{ |id| try find(id) }}
  end
  def bare
    try each {{ |id| try find(id) }}
  end
end
def run(ids : Array(Int), rows : Array(Array(Int)), &block : Int -> Int)
  {code}
end"
    )
}

/// The word `try` is allowed before the call and in the block, and is not needed anywhere.
#[test]
fn call_with_a_raising_block() {
    for code in [
        "ids.map { |id| try find(id) }",
        "puts try ids.map { |id| try find(id) }",
        "[1, 5].map { |id| try find(id) }",
        "ids.each { |n| raise Invalid.new(field: \"n\") if n < 0 }",
        "x = 1 + (try ids.map { |id| try find(id) }.size)",
        "try rows.each { |row| try row.each { |id| try find(id) } }",
        "rows.each { |row| try row.each { |id| try find(id) } }",
        "try loop do\n    try step()\n  end",
        "try ids.each { |n| try block.call(n) }",
        // A function, a module, `def self.` and `?.`.
        "each_id { |id| try find(id) }",
        "Shop.each_id { |id| try find(id) }",
        "Repo.all { |id| try find(id) }",
        "ids?.map { |id| try find(id) }",
        // A call with `!`.
        "find!(ids.map { |id| try find(id) }.size)",
        "each_id! { |id| try find(id) }",
        // `rescue` around the call and after it.
        "begin\n    ids.map { |id| try find(id) }\n  rescue Error\n  end",
        "names = ids.map { |id| try find(id) } rescue []",
        // `rescue` and `finally` of the block.
        "ids.map { |id| (try find(id)) rescue \"guest\" }",
        "ids.map do |id|\n    try find(id)\n  rescue NotFound\n    \"nobody\"\n  end",
        "ids.each do |id|\n    1\n  rescue NotFound\n    try find(id)\n  end",
        "ids.each do |id|\n    1\n  rescue NotFound\n    2\n  finally\n    try find(id)\n  end",
        "ids.each do |id|\n    try find(id)\n  finally\n    2\n  end",
        "ids.each do |id|\n    find(id) rescue try find(1)\n  end",
        "ids.each do |id|\n    1\n  rescue e : NotFound\n    raise e\n  end",
        // A lambda.
        "ids.each { |id| f = ->() { try find(id) } }",
        "f = ->(id : Int) { try find(id) }\n  f.call(1)\n  ids.map(&f)",
        "ids.map(&->(id : Int) { try find(id) })",
        "ids.map(&block)",
    ] {
        // Without `try` in `super() { ... }` and `each { ... }` of `Cache` too.
        for source in [with_find(code), with_find(code).replace("try ", "")] {
            let errors = lower_dynamic(&source).program.err();
            assert_eq!(errors, None, "{source}");
        }
    }
}

#[test]
fn block_that_is_not_accepted() {
    check_error(
        &with_find("find(1) { |id| try find(id) }"),
        "{ |id| try find(id) }",
        "`find` does not take a block",
    );
}

// `assert_raises`

#[test]
fn wrong_assert_raises() {
    let no_type = "`assert_raises` needs the name of an error: `assert_raises(NotFound) { ... }`. \
                   For any error write `assert_raises(Error)`";
    let no_block = "`assert_raises` needs a block: `{ ... }` or `do ... end` after the call";
    let not_a_name =
        "`assert_raises` needs the name of an error in parentheses: `assert_raises(NotFound)`";
    let no_params = "the `assert_raises` block has no parameters, the error is returned: `e = \
                     assert_raises(...) { ... }`";
    let no_value = "write the block itself here: `assert_raises(...) { ... }`";
    for (call, place, message) in [
        ("assert_raises { 1 }", "assert_raises { 1 }", no_type),
        ("assert_raises() { 1 }", "assert_raises() { 1 }", no_type),
        ("assert_raises", "assert_raises", no_type),
        (
            "assert_raises(NotFound)",
            "assert_raises(NotFound)",
            no_block,
        ),
        (
            "assert_raises(User) { 1 }",
            "User",
            "`User` is a class, but a valid error name is needed here",
        ),
        (
            "assert_raises(String) { 1 }",
            "String",
            "`String` is a built-in type, but a valid error name is needed here",
        ),
        (
            "assert_raises(NotFuond) { 1 }",
            "NotFuond",
            "there is no error `NotFuond`",
        ),
        (
            "assert_raises(NotFound.new(id: 8)) { 1 }",
            "NotFound.new(id: 8)",
            not_a_name,
        ),
        ("assert_raises(\"text\") { 1 }", "\"text\"", not_a_name),
        (
            "assert_raises(type: NotFound) { 1 }",
            "NotFound",
            not_a_name,
        ),
        (
            "assert_raises(NotFound) { |e| e.id }",
            "{ |e| e.id }",
            no_params,
        ),
        ("assert_raises(NotFound, &check)", "&check", no_value),
        ("assert_raises(NotFound, &:id)", "&:id", no_value),
        (
            "assert_raises!(NotFound) { 1 }",
            "assert_raises!(NotFound) { 1 }",
            "`!` after `assert_raises` changes nothing: the type there is not `T?`. Write \
             `assert_raises`",
        ),
    ] {
        let source = format!("{NOT_FOUND}class User\nend\ncheck = ->() {{ 1 }}\n{call}");
        check_error(&source, place, message);
    }
    let source = format!("{NOT_FOUND}types = [1]\nassert_raises(*types) {{ 1 }}");
    let errors = errors(&source);
    assert_eq!((errors.len(), errors[0].2.as_str()), (1, not_a_name));
}

#[test]
fn variable_from_the_assert_raises_block() {
    let source = format!("{NOT_FOUND}assert_raises(NotFound) {{ left = 1 }}\nputs left");
    let error = match parse(&source) {
        Err(errors) => errors[0].clone(),
        Ok(tree) => lower(&tree).program.unwrap_err()[0].clone(),
    };
    assert_eq!(error.span.start, source.len() - "left".len());
}

#[test]
fn leaving_the_assert_raises_block() {
    let message = |word: &str| {
        format!(
            "`{word}` is not allowed in an `assert_raises` block: it would leave before the check"
        )
    };
    for (code, place) in [
        ("break", "break"),
        ("break 5", "break 5"),
        ("return", "return"),
        ("[1].each { |n| return }", "return"),
        ("while true\n    return\n  end", "return"),
        ("begin\n    1\n  finally\n    return\n  end", "return"),
    ] {
        let word = place.split(' ').next().unwrap();
        let source =
            format!("{NOT_FOUND}def f\n  assert_raises(NotFound) do\n  {code}\n  end\nend");
        check_error(&source, place, &message(word));
    }
    for around in ["while true", "for n in [1]", "[1].each do |n|", "loop do"] {
        let source = format!("{NOT_FOUND}{around}\n  assert_raises(NotFound) {{ break }}\nend");
        check_error(&source, "break", &message("break"));
    }
    // Outside a function `return` is reported as usual.
    let source = format!("{NOT_FOUND}assert_raises(NotFound) {{ return }}");
    check_error(&source, "return", "`return` outside a function or a lambda");
}

#[test]
fn errors_in_the_assert_raises_block() {
    for before in ["", "try "] {
        let source = format!(
            "{NOT_FOUND}def f(&block : () -> nil)\n  {before}assert_raises(NotFound) \
             {{ {before}block.call }}\nend"
        );
        assert!(lower(&parse(&source).unwrap()).program.is_ok());
        let source = format!(
            "{NOT_FOUND}assert_raises(NotFound) {{ {before}[1].each {{ |n| raise \
             NotFound.new(id: n) }} }}"
        );
        assert!(lower_dynamic(&source).program.is_ok());
    }
}

#[test]
fn own_assert_raises_anywhere() {
    let source = format!(
        "{NOT_FOUND}class A\n  def assert_raises : Int\n    5\n  end\nend\n\
         assert_raises(5)"
    );
    check_error(
        &source,
        "assert_raises(5)",
        "there is no function `assert_raises`",
    );
}
