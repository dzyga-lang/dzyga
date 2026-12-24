//! `error` и то, что в программах с ней видно до запуска.

use dzyga_ir::lower;
use dzyga_syntax::parse;

/// Код, на который указывает каждая ошибка, его место и её текст.
fn errors(source: &str) -> Vec<(usize, &str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
    errors
        .into_iter()
        .map(|e| (e.span.start, &source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let errors = errors(source);
    let found: Vec<_> = errors.iter().map(|(_, p, m)| (*p, m.as_str())).collect();
    assert_eq!(found, [(place, message)], "{source}");
}

const NOT_FOUND: &str = "error NotFound\n  id : Int\nend\n";

// Объявление

#[test]
fn name_is_taken() {
    for (first, message) in [
        ("error NotFound\nend\n", "ошибка `NotFound` уже есть"),
        ("class NotFound\nend\n", "класс `NotFound` уже есть"),
        ("module NotFound\nend\n", "модуль `NotFound` уже есть"),
        (
            "NotFound = 5\n",
            "`NotFound` это уже константа, назови ошибку иначе",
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
        "`String` это встроенный тип, назови ошибку иначе",
    );
}

#[test]
fn error_is_not_a_value() {
    check_error(
        &format!("{NOT_FOUND}x = NotFound"),
        "NotFound",
        "`NotFound` это ошибка, а не значение. Новую создают так: `NotFound.new(...)`",
    );
}

#[test]
fn error_is_not_a_parent() {
    check_error(
        &format!("{NOT_FOUND}class A < NotFound\nend"),
        "NotFound",
        "`NotFound` это ошибка, наследовать можно только класс",
    );
}

// `Error`

#[test]
fn error_type_is_taken() {
    for (kind, what) in [
        ("class", "класс"),
        ("struct", "структуру"),
        ("enum", "`enum`"),
        ("module", "модуль"),
        ("error", "ошибку"),
    ] {
        let body = if kind == "enum" { "  ok\n" } else { "" };
        let message = format!("`Error` это встроенный тип, назови {what} иначе");
        let declared = format!("{kind} Error\n{body}end");
        check_error(&declared, "Error", &message);
        check_error(&format!("module Shop\n{declared}\nend"), "Error", &message);
    }
}

#[test]
fn error_constant_is_taken() {
    let message = "`Error` это встроенный тип, назови константу иначе";
    check_error("Error = 5", "Error", message);
    check_error("module Shop\n  Error = 5\nend", "Error", message);
}

#[test]
fn error_type_has_no_values() {
    let message = "`Error` это любая ошибка, создать её нельзя. Объяви свою, например \
                   `error NotFound`, и создай `NotFound.new(...)`";
    check_error("Error.new(message: \"нет\")", "Error", message);
    check_error("x = Error", "Error", message);
}

// Создание

#[test]
fn wrong_new() {
    for (call, place, message) in [
        (
            "NotFound.new",
            "NotFound.new",
            "в вызове `NotFound.new` не хватает поля `id`",
        ),
        (
            "NotFound.new(idd: 1)",
            "1",
            "у ошибки `NotFound` нет поля `idd`",
        ),
        (
            "NotFound.new(1)",
            "1",
            "в `NotFound.new` нужно имя поля: `имя: значение`",
        ),
    ] {
        check_error(&format!("{NOT_FOUND}{call}"), place, message);
    }
    let twice = format!("{NOT_FOUND}NotFound.new(id: 1, id: 2)");
    assert_eq!(
        parse(&twice).unwrap_err()[0].message,
        "аргумент `id` уже есть"
    );
}

#[test]
fn defaults_see_only_fields_above() {
    check_error(
        "error A\n  first : Int = second\n  second : Int = 1\nend",
        "second",
        "у поля `second` здесь ещё нет значения: видны только поля, объявленные выше",
    );
}

// `message`

#[test]
fn message_without_default() {
    check_error(
        "error A\n  message : String\nend\nA.new",
        "A.new",
        "в вызове `A.new` не хватает поля `message`",
    );
}

#[test]
fn message_of_another_type() {
    let message = "`message` это текст ошибки, напиши `message : String`";
    for (field, place) in [
        ("message : Int = 5", "Int"),
        ("message : String? = nil", "String?"),
    ] {
        let source = format!("error A\n  {field}\nend\nputs A.new.message");
        check_error(&source, place, message);
    }
}

// То, чего ещё нет

#[test]
fn errors_in_patterns() {
    let message = "пока не умею проверять ошибку в ветке `in`";
    for (pattern, place) in [
        ("e : NotFound", "NotFound"),
        ("e : Error", "Error"),
        ("NotFound(id: 7)", "NotFound"),
        ("NotFound(idd: 7)", "NotFound"),
    ] {
        let source = format!("{NOT_FOUND}x = 1\ncase x\nin {pattern} then 1\nend");
        check_error(&source, place, message);
    }
}

// `raise` и `rescue`

#[test]
fn raise_without_new() {
    check_error(
        &format!("{NOT_FOUND}raise NotFound"),
        "NotFound",
        "у `NotFound` не у всех полей есть значения, пиши `raise NotFound.new(id: ...)`",
    );
    // В `??` это уже не имя сразу после `raise`.
    check_error(
        &format!("{NOT_FOUND}x = nil\nraise x ?? NotFound"),
        "NotFound",
        "`NotFound` это ошибка, а не значение. Новую создают так: `NotFound.new(...)`",
    );
}

#[test]
fn wrong_type_in_rescue() {
    for (name, message) in [
        ("NotFuond", "ошибки `NotFuond` нет"),
        ("User", "`User` это класс, а здесь нужно имя ошибки"),
        ("Point", "`Point` это структура, а здесь нужно имя ошибки"),
        ("Status", "`Status` это `enum`, а здесь нужно имя ошибки"),
        ("Shop", "`Shop` это модуль, а здесь нужно имя ошибки"),
        ("LIMIT", "`LIMIT` это константа, а здесь нужно имя ошибки"),
        (
            "String",
            "`String` это встроенный тип, а здесь нужно имя ошибки",
        ),
        ("Shop::NotFound", "в модуле `Shop` нет имени `NotFound`"),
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
        ("User", "класс"),
        ("Point", "структура"),
        ("Status", "`enum`"),
        ("Shop", "модуль"),
        ("Error", "любая ошибка, а не какая-то одна"),
        ("String", "встроенный тип"),
    ] {
        let source = format!(
            "class User\nend\nstruct Point\n  x : Int\nend\nenum Status\n  ok\nend\nmodule Shop\nend\nraise {name}"
        );
        let message = format!(
            "`{name}` это {what}, бросить можно только свою ошибку: объяви `error NotFound` и \
             пиши `raise NotFound`"
        );
        check_error(&source, name, &message);
    }
    check_error("raise NotFuond", "NotFuond", "константы `NotFuond` нет");
}

#[test]
fn wrong_second_type_in_rescue() {
    for (name, message) in [
        ("Timeuot", "ошибки `Timeuot` нет"),
        ("User", "`User` это класс, а здесь нужно имя ошибки"),
    ] {
        let source =
            format!("{NOT_FOUND}class User\nend\nbegin\n  1\nrescue NotFound, {name}\n  2\nend");
        check_error(&source, name, message);
    }
}

/// Для внешнего `try` это такой же `raise`, как отдельной строкой.
#[test]
fn raise_after_coalesce_needs_an_outer_try() {
    let code = "def find(id : Int) : String?\n  nil\nend\nids = [1]\n";
    let map = "ids.map { |id| find(id) ?? raise NotFound.new(id: id) }";
    check_error(
        &format!("{NOT_FOUND}{code}{map}"),
        map,
        "ошибка из блока прервёт и `map`, перед вызовом нужен `try`: `try ids.map`",
    );
    let ternary = "ids.map { |id| id > 1 ? \"\" : (nil ?? raise NotFound.new(id: id)) }";
    check_error(
        &format!("{NOT_FOUND}{code}{ternary}"),
        ternary,
        "ошибка из блока прервёт и `map`, перед вызовом нужен `try`: `try ids.map`",
    );
    let source = format!("{NOT_FOUND}{code}try {map}");
    assert!(lower(&parse(&source).unwrap()).program.is_ok());
}

#[test]
fn raise_after_logic_needs_an_outer_try() {
    for value in [
        "id > 0 || raise NotFound.new(id: id)",
        "id > 0 && raise NotFound.new(id: id)",
        "id > 0 ? 1 : raise NotFound.new(id: id)",
    ] {
        let each = format!("ids.each {{ |id| {value} }}");
        check_error(
            &format!("{NOT_FOUND}ids = [1]\n{each}"),
            &each,
            "ошибка из блока прервёт и `each`, перед вызовом нужен `try`: `try ids.each`",
        );
        let source = format!("{NOT_FOUND}ids = [1]\ntry {each}");
        assert!(lower(&parse(&source).unwrap()).program.is_ok());
    }
}

// Слова из Ruby

/// Все ошибки стоят на этих местах, и в каждой есть совет.
#[track_caller]
fn check_hints(source: &str, places: &[&str], advice: &str) {
    let errors = errors(source);
    let found: Vec<_> = errors.iter().map(|(_, place, _)| *place).collect();
    assert_eq!(found, places, "{source}");
    for (_, _, message) in &errors {
        assert!(message.starts_with("слова `"), "{source}: {message}");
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
        check_hints(&source, &places, "`try block.call(...)`");
    }
    let ready = "ready = true\n";
    check_hints(&format!("{ready}if not ready\nend"), &["not ready"], "`!`");
    check_hints(&format!("{ready}x = not(ready)"), &["not(ready)"], "`!`");
    check_hints("if unless\nend", &["unless"], "`if !(...)`");
    check_hints("puts until", &["until"], "`while !(...)`");
    check_hints("puts when", &["when"], "`in 1`");
    check_hints("puts and", &["and"], "`&&`");
    check_hints("puts or", &["or"], "`||`");
}

/// Имя закрывает внешнюю переменную без предупреждения.
#[test]
fn name_in_rescue_does_not_warn() {
    let source = format!("{NOT_FOUND}e = 5\nbegin\n  1\nrescue e : NotFound\n  puts e.id\nend");
    let lowered = lower(&parse(&source).unwrap());
    assert!(lowered.program.is_ok());
    assert!(lowered.warnings.is_empty());
}

#[test]
fn right_side_of_rescue_needs_its_own_try() {
    let f = |code: &str| format!("def f(&block : Int -> Int) : Int\n  {code}\nend");
    assert!(
        lower(&parse(&f("block.call(1) rescue 0")).unwrap())
            .program
            .is_ok()
    );
    check_error(
        &f("1 rescue block.call(1)"),
        "block.call(1)",
        "перед `block.call` нужен `try`: `try block.call(...)`",
    );
}

/// Обычный ход не меняется: области видны только в списке и у блоков.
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

/// Тело `finally` в IR одно, сколько бы из кода ни было выходов.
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
    // Каждый уровень добавляет одинаковое число блоков, а не удваивает их.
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

// Спека `blocks`: `try` перед вызовом с блоком

/// `code` в функции с блоком и массивом `ids`, рядом есть `find` и `Invalid`.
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

fn outer_try(name: &str, written: &str) -> String {
    format!("ошибка из блока прервёт и `{name}`, перед вызовом нужен `try`: `try {written}`")
}

#[test]
fn call_with_a_raising_block_needs_try() {
    for (code, call, name, written) in [
        // Нет `try`.
        (
            "ids.map { |id| try find(id) }",
            "ids.map { |id| try find(id) }",
            "map",
            "ids.map",
        ),
        (
            "puts ids.map { |id| try find(id) }",
            "ids.map { |id| try find(id) }",
            "map",
            "ids.map",
        ),
        // `raise` в блоке.
        (
            "ids.each { |n| raise Invalid.new(field: \"n\") if n < 0 }",
            "ids.each { |n| raise Invalid.new(field: \"n\") if n < 0 }",
            "each",
            "ids.each",
        ),
        // Блок в блоке.
        (
            "rows.each { |row| try row.each { |id| try find(id) } }",
            "rows.each { |row| try row.each { |id| try find(id) } }",
            "each",
            "rows.each",
        ),
        (
            "try rows.each { |row| row.each { |id| try find(id) } }",
            "row.each { |id| try find(id) }",
            "each",
            "row.each",
        ),
        // `loop`.
        (
            "loop do\n    try step()\n  end",
            "loop do\n    try step()\n  end",
            "loop",
            "loop",
        ),
        // Блок внутри блока.
        (
            "ids.each { |n| try block.call(n) }",
            "ids.each { |n| try block.call(n) }",
            "each",
            "ids.each",
        ),
        // Функция, модуль, `def self.` и `?.`.
        (
            "each_id { |id| try find(id) }",
            "each_id { |id| try find(id) }",
            "each_id",
            "each_id",
        ),
        (
            "Shop.each_id { |id| try find(id) }",
            "Shop.each_id { |id| try find(id) }",
            "each_id",
            "Shop.each_id",
        ),
        (
            "Repo.all { |id| try find(id) }",
            "Repo.all { |id| try find(id) }",
            "all",
            "Repo.all",
        ),
        (
            "ids?.map { |id| try find(id) }",
            "ids?.map { |id| try find(id) }",
            "map",
            "ids?.map",
        ),
        // Аргумент вызова с `!` этот `!` не прикрывает.
        (
            "find!(ids.map { |id| try find(id) }.size)",
            "ids.map { |id| try find(id) }",
            "map",
            "ids.map",
        ),
        // `rescue` вокруг вызова `try` не заменяет.
        (
            "begin\n    ids.map { |id| try find(id) }\n  rescue Error\n  end",
            "ids.map { |id| try find(id) }",
            "map",
            "ids.map",
        ),
    ] {
        check_error(&with_find(code), call, &outer_try(name, written));
    }
    // Как написать сложное выражение перед точкой, не повторяем.
    check_error(
        &with_find("[1, 5].map { |id| try find(id) }"),
        "[1, 5].map { |id| try find(id) }",
        "ошибка из блока прервёт и `map`, перед вызовом нужен `try`",
    );
}

#[test]
fn call_of_an_own_method_or_super_needs_try() {
    for (written, call, code, name) in [
        (
            "super",
            "super() { |id| try find(id) }",
            "super() {",
            "super",
        ),
        ("each", "each { |id| try find(id) }", "each {", "each"),
        (
            "self.each",
            "self.each { |id| try find(id) }",
            "self.each {",
            "each",
        ),
    ] {
        let place = if name == "super" {
            "try super() {"
        } else {
            "try each {"
        };
        let source = with_find("nil").replace(place, code);
        check_error(&source, call, &outer_try(name, written));
    }
}

// `try` в `rescue` блока.
#[test]
fn rescue_and_finally_of_a_block_are_not_caught() {
    for call in [
        "ids.each do |id|\n    1\n  rescue NotFound\n    try find(id)\n  end",
        "ids.each do |id|\n    1\n  rescue NotFound\n    2\n  finally\n    try find(id)\n  end",
        "ids.each do |id|\n    try find(id)\n  finally\n    2\n  end",
        "ids.each do |id|\n    find(id) rescue try find(1)\n  end",
        "ids.each do |id|\n    1\n  rescue e : NotFound\n    raise e\n  end",
    ] {
        check_error(&with_find(call), call, &outer_try("each", "ids.each"));
    }
}

#[test]
fn outer_try_is_not_needed() {
    for code in [
        // Есть `try`.
        "puts try ids.map { |id| try find(id) }",
        "try ids.each do |id|\n    puts try find(id)\n  end",
        "x = 1 + (try ids.map { |id| try find(id) }.size)",
        "try rows.each { |row| try row.each { |id| try find(id) } }",
        "try loop do\n    try step()\n  end",
        "try ids.each { |n| try block.call(n) }",
        // `rescue` после вызова.
        "names = ids.map { |id| try find(id) } rescue []",
        // Обработано в блоке.
        "ids.map { |id| find(id) rescue \"гость\" }",
        "ids.map { |id| (try find(id)) rescue \"гость\" }",
        "ids.map do |id|\n    try find(id)\n  rescue NotFound\n    \"никто\"\n  end",
        "ids.each do |id|\n    begin\n      try find(id)\n    rescue NotFound\n    end\n  end",
        "ids.each do |id|\n    begin\n      1\n    finally\n      try find(id)\n    end\n  rescue NotFound\n  end",
        // Лямбда внутри блока.
        "ids.each { |id| f = ->() { try find(id) } }",
        // Вызов с `!`.
        "each_id! { |id| try find(id) }",
        // Лямбда.
        "f = ->(id : Int) { try find(id) }\n  f.call(1)\n  ids.map(&f)",
        "ids.map(&->(id : Int) { try find(id) })",
        "ids.map(&block)",
    ] {
        let source = with_find(code);
        let errors = lower(&parse(&source).unwrap()).program.err();
        assert_eq!(errors, None, "{code}");
    }
}

/// Когда блок не нужен вовсе, о `try` не говорим.
#[test]
fn block_that_is_not_accepted_does_not_need_try() {
    check_error(
        &with_find("find(1) { |id| try find(id) }"),
        "{ |id| try find(id) }",
        "`find` блок не принимает",
    );
}

// `assert_raises`

#[test]
fn wrong_assert_raises() {
    let no_type = "после `assert_raises` нужно имя ошибки: `assert_raises(NotFound) { ... }`. \
                   Для любой ошибки пиши `assert_raises(Error)`";
    let no_block = "`assert_raises` нужен блок: `{ ... }` или `do ... end` после вызова";
    let not_a_name = "в скобках `assert_raises` нужно имя ошибки: `assert_raises(NotFound)`";
    let no_params = "у блока `assert_raises` нет параметров, ошибку он возвращает: \
                     `e = assert_raises(...) { ... }`";
    let no_value = "напиши здесь сам блок: `assert_raises(...) { ... }`";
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
            "`User` это класс, а здесь нужно имя ошибки",
        ),
        (
            "assert_raises(String) { 1 }",
            "String",
            "`String` это встроенный тип, а здесь нужно имя ошибки",
        ),
        (
            "assert_raises(NotFuond) { 1 }",
            "NotFuond",
            "ошибки `NotFuond` нет",
        ),
        (
            "assert_raises(NotFound.new(id: 8)) { 1 }",
            "NotFound.new(id: 8)",
            not_a_name,
        ),
        ("assert_raises(\"текст\") { 1 }", "\"текст\"", not_a_name),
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
            "`!` после `assert_raises` ничего не меняет: тип там не `T?`. Пиши `assert_raises`",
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
        format!("`{word}` в блоке `assert_raises` нельзя: он вышел бы раньше самой проверки")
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
    // Вне функции о `return` говорим как обычно.
    let source = format!("{NOT_FOUND}assert_raises(NotFound) {{ return }}");
    check_error(&source, "return", "`return` вне функции и лямбды");
}

#[test]
fn try_in_the_assert_raises_block() {
    for before in ["", "try "] {
        let source = format!(
            "{NOT_FOUND}def f(&block : () -> nil)\n  {before}assert_raises(NotFound) \
             {{ block.call }}\nend"
        );
        let message = "перед `block.call` нужен `try`: `try block.call(...)`";
        check_error(&source, "block.call", message);
    }
    let source = format!(
        "{NOT_FOUND}assert_raises(NotFound) {{ [1].each {{ |n| raise NotFound.new(id: n) }} }}"
    );
    let message = "ошибка из блока прервёт и `each`, перед вызовом нужен `try`";
    assert_eq!(errors(&source)[0].2.split(": ").next(), Some(message));
}

#[test]
fn own_assert_raises_anywhere() {
    let source = format!(
        "{NOT_FOUND}class A\n  def assert_raises : Int\n    5\n  end\nend\n\
         assert_raises(5)"
    );
    check_error(&source, "assert_raises(5)", "функции `assert_raises` нет");
}
