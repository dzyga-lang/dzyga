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
