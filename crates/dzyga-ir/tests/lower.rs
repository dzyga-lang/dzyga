use dzyga_ir::lower;
use dzyga_syntax::{Error, parse};

/// Текстовый IR программы.
fn ir(source: &str) -> String {
    let lowered = lower(&parse(source).unwrap());
    lowered.program.unwrap().to_string()
}

/// Ошибки: код, на который указывает каждая, и её текст.
fn errors(source: &str) -> Vec<(&str, String)> {
    describe(
        source,
        lower(&parse(source).unwrap()).program.err().unwrap(),
    )
}

fn describe(source: &str, errors: Vec<Error>) -> Vec<(&str, String)> {
    errors
        .into_iter()
        .map(|e| (&source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check(source: &str, expected: &str) {
    let actual = ir(source);
    assert_eq!(actual.trim(), expected.trim(), "\n{actual}");
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    assert_eq!(errors(source), [(place, message.to_string())]);
}

#[test]
fn small_function() {
    check(
        "def add(a : Int, b : Int) : Int\n  a + b\nend",
        r#"
fn <main>()
b0:
  %0 = nil
  return %0

fn add(a.0, b.1)
b0:
  %2 = a.0
  %3 = b.1
  %4 = %2 + %3
  return %4
"#,
    );
}

#[test]
fn values_and_operators() {
    check(
        "puts(nil, true, -5, 1.5, :ok, \"\", \"a#{1}\", !nil, 2.to_f)",
        r#"
fn <main>()
b0:
  %0 = nil
  %1 = true
  %2 = -5
  %3 = 1.5
  %4 = :ok
  %5 = ""
  %6 = "a"
  %7 = 1
  %8 = text %7
  %9 = concat %6, %8
  %10 = nil
  %11 = !%10
  %12 = 2
  %13 = %12.to_f()
  %14 = text %0
  %15 = puts(%14)
  %16 = text %1
  %17 = puts(%16)
  %18 = text %2
  %19 = puts(%18)
  %20 = text %3
  %21 = puts(%20)
  %22 = text %4
  %23 = puts(%22)
  %24 = text %5
  %25 = puts(%24)
  %26 = text %9
  %27 = puts(%26)
  %28 = text %11
  %29 = puts(%28)
  %30 = text %13
  %31 = puts(%30)
  %32 = nil
  return %32
"#,
    );
}

#[test]
fn variables_and_constants() {
    check(
        "MAX = 5\nx = MAX\nx += 1",
        r#"
fn <main>()
b0:
  %0 = 5
  %1 = MAX = %0
  %2 = MAX
  x.3 = %2
  %4 = x.3
  %5 = 1
  %6 = %4 + %5 int
  x.3 = %6
  %7 = nil
  return %7
"#,
    );
}

#[test]
fn assignment_later_in_the_line_does_not_change_the_left_side() {
    check(
        "x = 1\nputs(x, if true then x = 2 end)",
        r#"
fn <main>()
b0:
  %0 = 1
  x.1 = %0
  %2 = x.1
  %4 = true
  if %4 then b2 else b3
b1:
  %8 = text %2
  %9 = puts(%8)
  %10 = text %3
  %11 = puts(%10)
  %12 = nil
  return %12
b2:
  %5 = 2
  x.1 = %5
  %6 = %5
  %3 = %6
  jump b1
b3:
  %7 = nil
  %3 = %7
  jump b1
"#,
    );
}

#[test]
fn if_with_value() {
    check(
        "size = if 3 > 2 then \"много\" elsif nil then \"средне\" end",
        r#"
fn <main>()
b0:
  %1 = 3
  %2 = 2
  %3 = %1 > %2 int
  if %3 then b2 else b3
b1:
  size.8 = %0
  %9 = nil
  return %9
b2:
  %4 = "много"
  %0 = %4
  jump b1
b3:
  %5 = nil
  if %5 then b4 else b5
b4:
  %6 = "средне"
  %0 = %6
  jump b1
b5:
  %7 = nil
  %0 = %7
  jump b1
"#,
    );
}

#[test]
fn if_without_value() {
    check(
        "puts 1 if true",
        r#"
fn <main>()
b0:
  %0 = true
  if %0 then b2 else b3
b1:
  %4 = nil
  return %4
b2:
  %1 = 1
  %2 = text %1
  %3 = puts(%2)
  jump b1
b3:
  jump b1
"#,
    );
}

#[test]
fn logic() {
    check(
        "a = 1 && 2",
        r#"
fn <main>()
b0:
  %1 = 1
  %0 = bool %1
  if %0 then b1 else b2
b1:
  %2 = 2
  %0 = bool %2
  jump b2
b2:
  a.3 = %0
  %4 = nil
  return %4
"#,
    );
}

#[test]
fn while_with_break_and_next() {
    check(
        "while true\n  next if 1\n  break\n  puts 2\nend",
        r#"
fn <main>()
b0:
  jump b1
b1:
  %0 = true
  if %0 then b2 else b3
b2:
  %1 = 1
  if %1 then b5 else b6
b3:
  %5 = nil
  return %5
b4:
  jump b3
b5:
  jump b1
b6:
  jump b4
"#,
    );
}

#[test]
fn for_with_end() {
    check(
        "for n in 1..3\n  next\nend",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = bound %0
  %2 = 3
  %3 = bound %2
  %4 = %1
  jump b1
b1:
  %5 = %4 <= %3
  if %5 then b2 else b4
b2:
  n.6 = %4
  jump b3
b3:
  %7 = %4 == %3
  if %7 then b4 else b5
b4:
  %9 = nil
  return %9
b5:
  %8 = 1
  %4 = %4 + %8
  jump b1
"#,
    );
}

#[test]
fn for_without_last_number() {
    check(
        "for n in 1...3\n  puts n\nend",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = bound %0
  %2 = 3
  %3 = bound %2
  %4 = %1
  jump b1
b1:
  %5 = %4 < %3
  if %5 then b2 else b4
b2:
  n.6 = %4
  %7 = n.6
  %8 = text %7
  %9 = puts(%8)
  jump b3
b3:
  %10 = 1
  %4 = %4 + %10
  jump b1
b4:
  %11 = nil
  return %11
"#,
    );
}

#[test]
fn for_without_end() {
    check(
        "for n in 1..\n  break\nend",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = bound %0
  %2 = %1
  jump b1
b1:
  jump b2
b2:
  n.3 = %2
  jump b4
b3:
  %4 = 1
  %2 = %2 + %4
  jump b1
b4:
  %5 = nil
  return %5
"#,
    );
}

#[test]
fn return_and_default_value() {
    check(
        "def f(a : Int, b : Int = a) : Int\n  return b if a\n  5\nend\nf(1)",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = call f.b(%0)
  %2 = call f(%0, %1)
  %3 = nil
  return %3

fn f(a.0, b.1)
b0:
  %2 = a.0
  if %2 then b2 else b3
b1:
  %4 = 5
  return %4
b2:
  %3 = b.1
  return %3
b3:
  jump b1

fn f.b(a.0)
b0:
  %1 = a.0
  return %1
"#,
    );
}

#[test]
fn function_without_result_returns_nil() {
    check(
        "def f\n  return if 2\n  5\nend",
        r#"
fn <main>()
b0:
  %0 = nil
  return %0

fn f()
b0:
  %0 = 2
  if %0 then b2 else b3
b1:
  %2 = 5
  %3 = nil
  return %3
b2:
  %1 = nil
  return %1
b3:
  jump b1
"#,
    );
}

// Ошибки до запуска

const GREET: &str = "def greet(name : String, greeting : String = \"Привет\")\nend\n";

#[track_caller]
fn check_call(call: &str, place: &str, message: &str) {
    let source = format!("{GREET}{call}");
    assert_eq!(errors(&source), [(place, message.to_string())]);
}

#[test]
fn unknown_name() {
    check_error(
        "name = 1\nputs nmae",
        "nmae",
        "`nmae` не знаю: нет ни переменной, ни функции с таким именем",
    );
    check_error("foo(1)", "foo(1)", "функции `foo` нет");
    check_error("puts MAX", "MAX", "константы `MAX` нет");
}

#[test]
fn unknown_name_inside_default_value() {
    check_error(
        "def f(a : Int = b)\nend",
        "b",
        "`b` не знаю: нет ни переменной, ни функции с таким именем",
    );
}

#[test]
fn compound_assignment_needs_a_variable() {
    check_error(
        "count += 1",
        "count",
        "переменной `count` ещё нет, сначала напиши `count = ...`",
    );
}

#[test]
fn repeated_function() {
    let second = "def greet\n  1\nend";
    let source = format!("def greet\nend\n{second}");
    check_error(&source, second, "функция `greet` уже есть");
}

#[test]
fn repeated_constant() {
    check_error(
        "MAX = 5\nMAX = 6",
        "MAX = 6",
        "константа `MAX` уже есть, менять её нельзя",
    );
}

#[test]
fn constant_inside_other_code() {
    let message = "константу создаём прямо в файле, а не внутри `def`, `if`, цикла, \
                   блока или лямбды";
    check_error("while true\n  LIMIT = 5\nend", "LIMIT", message);
    check_error("for n in 1..2\n  LIMIT = 5\nend", "LIMIT", message);
    check_error("LIMIT = 5 if true", "LIMIT", message);
    check_error("def f\n  LIMIT = 5\nend", "LIMIT", message);
    check_error("[1].each { |n| LIMIT = n }", "LIMIT", message);
    check_error("loop do\n  LIMIT = 5\nend", "LIMIT", message);
    check_error("f = ->() { LIMIT = 5 }", "LIMIT", message);
}

#[test]
fn return_outside_a_function() {
    check_error("return 1", "return 1", "`return` вне функции и лямбды");
    check_error("return if true", "return", "`return` вне функции и лямбды");
}

#[test]
fn return_value_without_result_type() {
    let message = "`return` со значением, а тип результата не написан: `def имя(...) : Тип`";
    check_error("def f\n  return 5\nend", "return 5", message);
    check_error("def f\n  return nil\nend", "return nil", message);
}

#[test]
fn return_without_value_in_a_function_with_result() {
    check_error(
        "def f(n : Int) : Int\n  return if n > 0\n  1\nend",
        "return",
        "у функции есть тип результата, напиши значение: `return значение`",
    );
}

#[test]
fn function_with_a_builtin_name() {
    for name in ["puts", "panic", "exit", "gets", "loop", "dbg"] {
        let def = format!("def {name}(x : Int)\nend");
        let message = format!("`{name}` это встроенная функция, назови свою иначе");
        // Вызов второй ошибки не даёт.
        check_error(&format!("{def}\n{name}(1)"), &def, &message);
    }
}

#[test]
fn wrong_arguments() {
    check_call(
        "greet()",
        "greet()",
        "в вызове `greet` не хватает аргумента `name`",
    );
    check_call(
        "greet",
        "greet",
        "в вызове `greet` не хватает аргумента `name`",
    );
    check_call(
        "greet(\"Аня\", greting: \"Привет\")",
        "\"Привет\"",
        "у `greet` нет параметра `greting`",
    );
    check_call(
        "greet(\"Аня\", \"Привет\", 3)",
        "3",
        "лишний аргумент: у `greet` параметров 2",
    );
    check_call(
        "greet(\"Аня\", name: \"Борис\")",
        "\"Борис\"",
        "аргумент `name` уже есть",
    );
    check_error("puts(to: 1)", "1", "у `puts` нет параметра `to`");
}

#[test]
fn panic_needs_one_text() {
    let message = "у `panic` должен быть один аргумент: `panic \"текст\"`";
    check_error("panic", "panic", message);
    check_error("panic 1, 2", "panic 1, 2", message);
}

#[test]
fn exit_takes_one_plain_argument() {
    let one = "у `exit` один аргумент, это код выхода: `exit 1`";
    check_error("exit 1, 2", "exit 1, 2", one);
    check_error("exit(code: 1)", "1", "у `exit` нет параметра `code`");
    check_error("exit(1, code: 1)", "1", "у `exit` нет параметра `code`");
    check_error(
        "codes = [1]\nexit(*codes)",
        "*codes",
        "в вызове `exit` не бывает `*`, пиши аргументы по одному",
    );
    check_error("exit { 1 }", "{ 1 }", "`exit` блок не принимает");
    let bang = "`!` после `exit` ничего не меняет: тип там не `T?`. Пиши `exit`";
    check_error("exit!", "exit!", bang);
    check_error("exit!(1)", "exit!(1)", bang);
}

#[test]
fn exit_in_ir() {
    check(
        "exit\nexit 3",
        r#"
fn <main>()
b0:
  %0 = 0
  %1 = exit(%0)
  %2 = 3
  %3 = exit(%2)
  %4 = nil
  return %4
"#,
    );
}

#[test]
fn gets_takes_nothing() {
    let nothing = "у `gets` нет аргументов";
    check_error("gets(1)", "1", nothing);
    check_error("items = [1]\ngets(*items)", "*items", nothing);
    check_error(
        "gets(chomp: true)",
        "true",
        "у `gets` нет параметра `chomp`",
    );
    check_error("gets { 1 }", "{ 1 }", "`gets` блок не принимает");
}

#[test]
fn gets_in_ir() {
    check(
        "gets\ngets!",
        r#"
fn <main>()
b0:
  %0 = gets()
  %1 = gets()
  %2 = not nil %1
  %3 = nil
  return %3
"#,
    );
}

#[test]
fn args_name_is_taken() {
    let message = |what: &str| format!("`ARGS` это аргументы программы, назови {what} иначе");
    for (declaration, what) in [
        ("ARGS = []", "константу"),
        ("class ARGS\nend", "класс"),
        ("struct ARGS\n  x : Int\nend", "структуру"),
        ("enum ARGS\n  a\nend", "`enum`"),
        ("module ARGS\nend", "модуль"),
        ("error ARGS\nend", "ошибку"),
    ] {
        for source in [
            format!("{declaration}\nputs 1"),
            format!("module Shop\n{declaration}\nend"),
            format!("class User\n{declaration}\nend"),
        ] {
            // Не у всех типов бывают вложенные, остальное отсекает парсер.
            if parse(&source).is_ok() {
                check_error(&source, "ARGS", &message(what));
            } else {
                assert!(declaration.starts_with("module"), "{source}");
            }
        }
    }
}

#[test]
fn args_is_not_a_type() {
    check_error(
        "class User < ARGS\nend",
        "ARGS",
        "`ARGS` это константа, наследовать можно только класс",
    );
    check_error(
        "module Shop\nend\nputs Shop::ARGS",
        "Shop::ARGS",
        "в модуле `Shop` нет имени `ARGS`",
    );
}

/// Одна ошибка: вызов относится к своей функции.
#[test]
fn own_exit_is_one_error() {
    let def = "def exit(n : Int)\nend";
    let message = "`exit` это встроенная функция, назови свою иначе";
    check_error(&format!("{def}\nexit 1"), def, message);
}

#[test]
fn integer_that_does_not_fit() {
    let message = "число не помещается в `Int`";
    check_error("puts 9223372036854775808", "9223372036854775808", message);
    check_error("x = -9223372036854775809", "-9223372036854775809", message);
}

#[test]
fn dbg_takes_one_plain_argument() {
    let one = "у `dbg` должен быть один обычный аргумент: `dbg(x)`";
    check_error("dbg", "dbg", one);
    check_error("dbg()", "dbg()", one);
    check_error("dbg(1, 2)", "dbg(1, 2)", one);
    check_error("items = [1]\ndbg(*items)", "dbg(*items)", one);
    check_error("dbg(x: 1)", "1", "у `dbg` нет параметра `x`");
    check_error("dbg(1) { 2 }", "{ 2 }", "`dbg` блок не принимает");
    let bang = "`!` после `dbg` ничего не меняет: тип там не `T?`. Пиши `dbg`";
    check_error("dbg!(1)", "dbg!(1)", bang);
}

#[test]
fn dbg_in_ir() {
    check(
        "x = dbg(2)",
        r#"
fn <main>()
b0:
  %0 = 2
  %1 = shown %0
  %2 = dbg(%1)
  x.3 = %0
  %4 = nil
  return %4
"#,
    );
}

/// Число и символ внутри `dbg` следуют типу так же, как без него.
#[test]
fn types_go_through_dbg() {
    let status = "enum Status\n  ok\nend\n";
    check_line("speed : Float = dbg(2)", "%0 = 2.0");
    check_line("speed : Float = dbg(dbg(2))", "%0 = 2.0");
    check_line("speed : Float = -dbg(2)", "%0 = 2.0");
    check_line("speeds : Array(Float) = dbg([2])", "%0 = 2.0");
    check_line("def f : Float\n  dbg(3)\nend", "%0 = 3.0");
    check_line(
        "def f(x : Float?) : Float\n  y = dbg(x) ?? 3\nend",
        "%7 = 3.0",
    );
    check_line(
        &format!("{status}s : Status = dbg(:ok)"),
        "%0 = Status.ok()",
    );
    check_line("x = [1]\nx.f(dbg(3))", "%7 = %3.f(%4) int 0");
    check_line("x = [1]\nx.f(-dbg(3))", "%8 = %3.f(%7) int 0");
}

/// Свой метод `dbg` это обычный вызов.
#[test]
fn own_dbg_method_is_an_ordinary_call() {
    check_line(
        "class A\n  def dbg(x : Int) : Int\n    x\n  end\n  def f(b : A)\n    b.g(dbg(3))\n  end\nend",
        "%5 = %2.g(%4)",
    );
}

#[test]
fn all_errors_in_file_order() {
    let source = "a = b\ndef f\n  c\nend\nd";
    let places: Vec<&str> = errors(source).into_iter().map(|(place, _)| place).collect();
    assert_eq!(places, ["b", "c", "d"]);
}

#[test]
fn code_after_return_is_checked_too() {
    let source = "def f\n  return\n  nmae\nend";
    assert_eq!(errors(source)[0].0, "nmae");
}

#[test]
fn for_variable_with_a_taken_name() {
    let source = "n = 10\nfor n in 1..3\nend";
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok());
    let message = "`n` уже есть, в цикле это другая переменная, снаружи `n` не изменится";
    assert_eq!(
        describe(source, lowered.warnings),
        [("for n in 1..3", message.to_string())]
    );
}

#[test]
fn for_variable_with_a_parameter_name() {
    let source = "def f(n : Int)\n  for n in 1..2\n  end\nend";
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok());
    let warnings = describe(source, lowered.warnings);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].1.starts_with("`n` уже есть"), "{warnings:?}");
}

#[test]
fn no_warning_when_the_name_is_free() {
    let source = "for n in 1..3\nend\nfor n in 1..3\nend";
    assert!(lower(&parse(source).unwrap()).warnings.is_empty());
}

// Целое число там, где написан `Float`

#[track_caller]
fn check_line(source: &str, line: &str) {
    let ir = ir(source);
    assert!(ir.lines().any(|l| l.trim() == line), "{ir}");
}

#[test]
fn integer_becomes_float() {
    check_line("speed : Float = 2", "%0 = 2.0");
    check_line("speed : Float = -2", "%0 = -2.0");
    check_line("SPEED : Float = 2", "%0 = 2.0");
    check_line("def half(x : Float)\nend\nhalf(3)", "%0 = 3.0");
    check_line("def half(x : Float)\nend\nhalf(x: 3)", "%0 = 3.0");
    check_line("def half(x : Float = 3)\nend", "%0 = 3.0");
    check_line("def f : Float\n  3\nend", "%0 = 3.0");
    check_line("def f : Float\n  return 3\nend", "%0 = 3.0");
}

#[test]
fn integer_becomes_float_in_later_assignment_and_in_if() {
    check_line("speed : Float = 2\nspeed = 3", "%2 = 3.0");
    check_line("speed : Float = if true then 3 end", "%2 = 3.0");
}

#[test]
fn integer_stays_without_float() {
    check_line("speed : Int = 2", "%0 = 2");
    check_line("n = 2\nspeed : Float = n", "%2 = n.1");
}

#[test]
fn integer_becomes_float_inside_an_array() {
    check_line("prices : Array(Float) = [1, 2.5]", "%0 = 1.0");
    check_line("prices : Array(Float)? = [1]", "%0 = 1.0");
    check_line("prices : Array(Array(Float)) = [[1]]", "%0 = 1.0");
    check_line("def f(a : Array(Float))\nend\nf([1])", "%0 = 1.0");
    check_line("def f : Array(Float)\n  [1]\nend", "%0 = 1.0");
    // Числа не прямо в `[ ]` и массив не той глубины.
    check_line("prices : Array(Float) = [1 + 2]", "%0 = 1");
    check_line("prices : Array(Float) = [[1]]", "%0 = 1");
    check_line("price : Float = [1]", "%0 = 1");
}

#[test]
fn integer_becomes_float_in_a_typed_block() {
    let f = "def f(&block : Float -> Float)\n  try block.call(1)\nend\n";
    check_line(&format!("{f}f {{ |x| x }}"), "%0 = 1.0");
    check_line(&format!("{f}f {{ |x| 7 }}"), "%1 = 7.0");
    check_line(&format!("{f}f {{ |x| next 7 }}"), "%1 = 7.0");
}

// Массивы и блоки

#[test]
fn block_is_a_separate_function() {
    check(
        "total = 0\n[1].each { |n| total += n }",
        r#"
fn <main>()
b0:
  %0 = 0
  total.1 = %0
  %2 = 1
  %3 = [%2]
  %4 = %3.each() { <block1> }
  %5 = nil
  return %5

fn <block1>(n.0)
b0:
  %1 = ^1 total.1
  %2 = n.0
  %3 = %1 + %2
  %4 = ^1 total.1 = %3
  %5 = %3
  return %5
"#,
    );
}

#[test]
fn leaving_nested_blocks() {
    check(
        "def f(&block : Int -> nil) : Int
  try loop do
    try loop { return try block.call(1) }
    break 2
  end
end",
        r#"
fn <main>()
b0:
  %0 = nil
  return %0

fn f()
b0:
  %0 = call loop() { <block1> }
  return %0

fn <block1>()
b0:
  %0 = call loop() { <block2> }
  %1 = 2
  break %1

fn <block2>()
b0:
  %0 = 1
  %1 = call ^2 block(%0) int 0
  %2 = nil
  return outer %2
"#,
    );
}

#[test]
fn for_over_an_array_and_indexes() {
    check(
        "items = [1]\nfor n in items\n  items[0] += n\nend",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = [%0]
  items.2 = %1
  %3 = items.2
  %4 = walk %3
  %5 = 0
  %6 = %5
  jump b1
b1:
  %7 = %6 < %4
  if %7 then b2 else b4
b2:
  n.8 = item %3 %6
  %9 = place items.2
  %10 = 0
  %11 = %9[%10] int 0
  %12 = n.8
  %13 = %11 + %12
  %14 = %9[%10] = %13 int 0
  jump b3
b3:
  %15 = 1
  %6 = %6 + %15
  jump b1
b4:
  %16 = end walk
  %17 = nil
  return %17
"#,
    );
}

const REPEAT: &str = "def repeat(times : Int, start : Int, &block : Int -> Int) : Int
  try block.call(start)
end
";

#[track_caller]
fn check_repeat(call: &str, place: &str, message: &str) {
    let source = format!("{REPEAT}{call}");
    assert_eq!(errors(&source), [(place, message.to_string())]);
}

#[test]
fn function_needs_a_block() {
    let message = "`repeat` нужен блок: `{ ... }` или `do ... end` после вызова";
    check_repeat("repeat(3, 1)", "repeat(3, 1)", message);
    check_repeat("puts repeat(3, 1)", "repeat(3, 1)", message);
}

#[test]
fn function_does_not_accept_a_block() {
    check_error(
        "def add(a : Int, b : Int) : Int\n  a + b\nend\nadd(1, 2) { |n| n }",
        "{ |n| n }",
        "`add` блок не принимает",
    );
    check_error(
        "items = [1]\nputs items.map do |n|\nend",
        "do |n|\nend",
        "`puts` блок не принимает",
    );
    check_error("panic(\"a\") { 1 }", "{ 1 }", "`panic` блок не принимает");
}

#[test]
fn number_of_block_parameters() {
    let message = |given| {
        format!(
            "у блока для `repeat` должно быть параметров 1, а здесь {given}. \
             Ненужный параметр пиши как `_`"
        )
    };
    check_repeat("repeat(3, 1) { 5 }", "{ 5 }", &message(0));
    check_repeat("repeat(3, 1) { |a, b| a }", "{ |a, b| a }", &message(2));
    ir(&format!("{REPEAT}repeat(3, 1) {{ |_| 5 }}"));
}

#[track_caller]
fn check_in_block_function(line: &str, place: &str, message: &str) {
    let source =
        format!("def f(&block : Int -> Int)\n  {line}\nend\ndef save(x : Int)\nend\n{REPEAT}");
    assert_eq!(errors(&source), [(place, message.to_string())]);
}

#[test]
fn arguments_of_block_call() {
    check_in_block_function(
        "try block.call(1, 2)",
        "block.call(1, 2)",
        "у блока `block` параметров 1, а аргументов здесь 2",
    );
    check_in_block_function(
        "try block.call",
        "block.call",
        "у блока `block` параметров 1, а аргументов здесь 0",
    );
    check_in_block_function(
        "try block.call(x: 1)",
        "1",
        "у `block.call` нет именованных аргументов",
    );
    check_in_block_function(
        "try block.call(1) { 2 }",
        "{ 2 }",
        "`block.call` блок не принимает",
    );
}

#[test]
fn block_call_needs_try() {
    let message = "перед `block.call` нужен `try`: `try block.call(...)`";
    check_in_block_function("value = block.call(1)", "block.call(1)", message);
    // `try` снаружи вложенного блока показывает другое: что прервётся `each`.
    check_in_block_function(
        "try [1].each { |n| block.call(n) }",
        "block.call(n)",
        message,
    );
    for line in [
        "try [1].each { |n| try block.call(n) }",
        "x = try block.call(1) + block.call(2)",
        "x = 1 + (try block.call(1))",
    ] {
        ir(&format!("def f(&block : Int -> Int)\n  {line}\nend"));
    }
}

#[test]
fn block_is_not_a_value() {
    let message = "блок нельзя сохранить, его можно только вызвать, `try block.call(...)`, \
                   или передать дальше, `&block`";
    for line in [
        "saved = block",
        "block",
        "puts block",
        "puts \"#{block}\"",
        "x = [block]",
        "block.to_s",
        "[1].each { |n| puts block }",
        "save(block)",
        "f = ->() { block }",
    ] {
        check_in_block_function(line, "block", message);
    }
    check_error(
        "def f(&block : Int -> Int) : Int\n  return block\nend",
        "block",
        message,
    );
    let replaced = "блок `block` заменить нельзя";
    check_in_block_function("block = 1", "block", replaced);
    check_in_block_function("->() { block = 1 }", "block", replaced);
    check_in_block_function("block += 1", "block", replaced);
}

#[test]
fn wrong_block_in_def() {
    check_error(
        "def f(&block : Int)\nend",
        "Int",
        "тип блока пишем как `Int -> Int`",
    );
    check_error(
        "def f(&block = 1)\nend",
        "1",
        "у блока не бывает значения по умолчанию",
    );
}

#[test]
fn return_in_a_block() {
    check_error(
        "[1].each { |n| return }",
        "return",
        "`return` вне функции и лямбды",
    );
    check_error(
        "def f\n  [1].each { |n| return n }\nend",
        "return n",
        "`return` со значением, а тип результата не написан: `def имя(...) : Тип`",
    );
    check_error(
        "def f : Int\n  loop { return }\nend",
        "return",
        "у функции есть тип результата, напиши значение: `return значение`",
    );
}

#[test]
fn wrong_loop() {
    let message = "`loop` нужен блок: `{ ... }` или `do ... end` после вызова";
    check_error("loop", "loop", message);
    check_error("loop()", "loop()", message);
    check_error(
        "loop { |n| puts n }",
        "{ |n| puts n }",
        "у блока `loop` нет параметров",
    );
    check_error("loop 1 do\nend", "1", "у `loop` нет аргументов");
    check_error("loop(1) { break }", "1", "у `loop` нет аргументов");
    check_error("loop(x: 1) { break }", "1", "у `loop` нет параметра `x`");
}

#[test]
fn errors_inside_a_block() {
    let source = "[1].map { |n| nmae }";
    assert_eq!(errors(source)[0].0, "nmae");
}

#[test]
fn for_variable_with_a_name_taken_outside_the_block() {
    let source = "n = 1\nloop do\n  for n in [1]\n  end\n  break\nend";
    let warnings = lower(&parse(source).unwrap()).warnings;
    assert_eq!(describe(source, warnings)[0].0, "for n in [1]");
}

// Лямбды

#[test]
fn variables_of_a_lambda_live_in_cells() {
    check(
        "def adder(n : Int) : (Int -> Int)\n  other = 5\n  ->(x : Float) { x + n }\nend\nputs adder(1).call(3)",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = call adder(%0)
  %2 = 3
  %3 = %1.call(%2) int 0
  %4 = text %3
  %5 = puts(%4)
  %6 = nil
  return %6

fn adder(n.0)
b0:
  n.0 = cell n.0
  %1 = 5
  other.2 = %1
  %3 = <lambda1>[n.0]
  return %3

fn <lambda1>[n.0](x.1)
b0:
  %2 = x.1
  %3 = *n.0
  %4 = %2 + %3
  return %4
"#,
    );
}

#[test]
fn block_uses_the_cell_too() {
    check(
        "n = 0\nf = ->() { n }\nloop { n = 1 }",
        r#"
fn <main>()
b0:
  %0 = 0
  %1 = %0
  n.2 = cell %1
  %3 = <lambda1>[n.2]
  f.4 = %3
  %5 = call loop() { <block2> }
  %6 = nil
  return %6

fn <lambda1>[n.0]()
b0:
  %1 = *n.0
  return %1

fn <block2>()
b0:
  %0 = 1
  %1 = ^1 n.2
  %2 = *%1 = %0
  %3 = %0
  return %3
"#,
    );
}

#[test]
fn no_cells_without_lambdas() {
    let text = ir("def f(n : Int, &block : Int -> Int)
  total = n
  for i in 1..n
    total += try block.call(i)
  end
  [1].each { |x| total += x }
  [1].map(&block)
end
f(1) { |n| n }");
    assert!(!text.contains("cell") && !text.contains('*'), "{text}");
}

const APPLY: &str = "def apply(value : Int, change : Int -> Int) : Int
  change.call(value)
end
";

#[test]
fn arguments_of_a_typed_lambda() {
    let check_line = |line: &str, place: &str, message: &str| {
        let source = format!("def f(change : Int -> Int)\n  {line}\nend");
        assert_eq!(errors(&source), [(place, message.to_string())]);
    };
    check_line(
        "change.call(1, 2)",
        "change.call(1, 2)",
        "у лямбды `change` параметров 1, а аргументов здесь 2",
    );
    check_line(
        "change.call(x: 1)",
        "1",
        "у `change.call` нет именованных аргументов",
    );
    // Тип действует и внутри блока, и внутри другой лямбды.
    check_line(
        "->() { [1].each { |n| change.call } }",
        "change.call",
        "у лямбды `change` параметров 1, а аргументов здесь 0",
    );
    check_error(
        "def f(change : (Int -> Int)?)\n  change.call(1, 2)\nend",
        "change.call(1, 2)",
        "у лямбды `change` параметров 1, а аргументов здесь 2",
    );
    check_error(
        "f : Int -> Int = ->(x) { x }\nf.call",
        "f.call",
        "у лямбды `f` параметров 1, а аргументов здесь 0",
    );
}

#[test]
fn lambda_has_other_parameters_than_its_type() {
    let message = |given| {
        format!(
            "по типу у лямбды должно быть параметров 1, а здесь {given}. \
             Ненужный параметр пиши как `_`"
        )
    };
    let source = format!("{APPLY}apply(5, ->(a, b) {{ a }})");
    assert_eq!(errors(&source), [("->(a, b) { a }", message(2))]);
    check_error("f : Int -> Int = ->() { 1 }", "->() { 1 }", &message(0));
    check_repeat("repeat(3, 1, &->() { 1 })", "->() { 1 }", &message(0));
    ir(&format!("{REPEAT}f = ->() {{ 1 }}\nrepeat(3, 1, &f)"));
    check_error(
        "def f : (Int -> Int)\n  return ->() { 1 }\nend",
        "->() { 1 }",
        &message(0),
    );
}

#[test]
fn lambda_does_not_see_the_variable_it_is_assigned_to() {
    check_error(
        "f = ->(x : Int) { f.call(x) }",
        "f",
        "переменной `f` ещё нет, она появится после этого присваивания",
    );
    ir("def f : Int\n  1\nend\nf = ->() { f + 1 }");
}

#[test]
fn block_inside_a_lambda() {
    let call = "`block.call` внутри лямбды нельзя: она может жить дольше блока";
    check_in_block_function("->(x : Int) { try block.call(x) }", "block.call(x)", call);
    check_in_block_function("->(x : Int) { block.call(x) }", "block.call(x)", call);
    check_in_block_function(
        "->() { try [1].each { |n| try block.call(n) } }",
        "block.call(n)",
        call,
    );
    check_in_block_function(
        "->() { [1].each(&block) }",
        "&block",
        "`&block` внутри лямбды нельзя: она может жить дольше блока",
    );
}

#[test]
fn lambda_for_a_function_with_or_without_a_block() {
    ir(&format!(
        "{REPEAT}double = ->(x : Int) {{ x }}\nrepeat(3, 1, &double)"
    ));
    let double = "double = ->(x : Int) { x }\n";
    check_error(
        &format!("def add(a : Int, b : Int) : Int\n  a + b\nend\n{double}add(1, 2, &double)"),
        "&double",
        "`add` блок не принимает",
    );
    check_error(
        &format!("{double}puts(&double)"),
        "&double",
        "`puts` блок не принимает",
    );
    check_error(
        "f = ->() { 1 }\nloop(&f)",
        "&f",
        "лямбда не может остановить `loop`, напиши блок: `loop { ... }`",
    );
}

#[test]
fn own_block_with_other_parameters() {
    check_error(
        &format!("{REPEAT}def f(&block : (Int, Int) -> Int) : Int\n  repeat(3, 1, &block)\nend"),
        "&block",
        "у блока `block` параметров 2, а у блока для `repeat` должно быть 1",
    );
    check_in_block_function(
        "loop(&block)",
        "&block",
        "у блока `block` параметров 1, а у блока для `loop` должно быть 0",
    );
}

#[test]
fn try_adds_nothing() {
    for code in ["x = 1", "[1].each { |n| n }"] {
        let with_try = code
            .replacen("[1]", "try [1]", 1)
            .replacen("= 1", "= try 1", 1);
        assert_eq!(ir(&with_try), ir(code));
    }
}

#[test]
fn try_before_a_lambda() {
    let source = |code: &str| format!("double = ->(x : Int) {{ x }}\n{code}");
    assert_eq!(
        ir(&source("try double.call(5)")),
        ir(&source("double.call(5)"))
    );
}

#[test]
fn for_variable_with_a_name_taken_outside_the_lambda() {
    let source = "n = 1\nf = ->() {\n  for n in [1]\n  end\n}";
    let warnings = lower(&parse(source).unwrap()).warnings;
    assert_eq!(describe(source, warnings)[0].0, "for n in [1]");
}

// `&:имя`

#[test]
fn method_name_is_a_block_with_one_parameter() {
    let block = ir("[1].map { |n| n.abs }");
    assert_eq!(ir("[1].map(&:abs)"), block.replace("n.0", "&:abs.0"));
}

#[test]
fn wrong_method_name_instead_of_a_block() {
    let f = "def f(&block : (Int, Int) -> Int) : Int\n  try block.call(1, 2)\nend\n";
    check_error(
        &format!("{f}f(&:abs)"),
        "&:abs",
        "у блока для `f` должно быть параметров 2, а у `&:abs` он один",
    );
    check_error("puts(&:name)", "&:name", "`puts` блок не принимает");
    check_error("def g\nend\ng(&:name)", "&:name", "`g` блок не принимает");
    check_error(
        "loop(&:name)",
        "&:name",
        "у блока `loop` нет параметров, `&:name` вызвать не у чего",
    );
}

// Диапазоны

#[test]
fn range_outside_of_a_loop() {
    check(
        "x = 1...2\ny = 3..",
        r#"
fn <main>()
b0:
  %0 = 1
  %1 = bound %0
  %2 = 2
  %3 = bound %2
  %4 = range %1...%3
  x.5 = %4
  %6 = 3
  %7 = bound %6
  %8 = range %7..
  y.9 = %8
  %10 = nil
  return %10
"#,
    );
}

#[test]
fn written_range_in_a_loop_is_not_a_value() {
    for source in [
        "for n in 1..5\nend",
        "for n in (1...5)\nend",
        "for n in 1..\nend",
    ] {
        let text = ir(source);
        assert!(
            !text.contains("range") && !text.contains("walk %"),
            "{text}"
        );
    }
    assert!(ir("r = 1..5\nfor n in r\nend").contains("walk %"));
}
