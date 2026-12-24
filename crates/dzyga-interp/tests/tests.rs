use std::io;

use dzyga_interp::{Env, TestEnv, run, run_test};
use dzyga_ir::{Program, lower, lower_tests};
use dzyga_syntax::{Sources, parse};

/// Вывод одного теста и его поломки: код под отметкой и текст.
type Outcome<'a> = (String, Vec<(&'a str, String)>);

fn program(source: &str) -> Program {
    lower_tests(&parse(source).unwrap()).program.unwrap()
}

fn launch<'a>(program: &Program, test: usize, source: &'a str) -> Outcome<'a> {
    let mut out = Vec::new();
    let mut failures = Vec::new();
    let env = TestEnv {
        sources: &Sources::one("a.dzg", source),
        out: &mut out,
        errors: &mut io::sink(),
        failed: &mut |error| {
            failures.push(error);
            Ok(())
        },
    };
    run_test(program, test, env).unwrap();
    let failures = failures.into_iter();
    let failures = failures.map(|e| (&source[e.span.start..e.span.end], e.message));
    (String::from_utf8(out).unwrap(), failures.collect())
}

/// Каждый тест файла по порядку.
fn launch_all(source: &str) -> Vec<Outcome<'_>> {
    let program = program(source);
    let tests = 0..program.tests.len();
    tests.map(|test| launch(&program, test, source)).collect()
}

/// Все тесты прошли и вывели это.
#[track_caller]
fn check_passed(source: &str, expected: &[&str]) {
    let expected = expected.iter().map(|out| (out.to_string(), Vec::new()));
    assert_eq!(launch_all(source), expected.collect::<Vec<_>>(), "{source}");
}

/// Первый тест вывел `expected` и упал один раз.
#[track_caller]
fn check_failed(source: &str, expected: &str, place: &str, message: &str) {
    let failed = vec![(place, message.to_string())];
    let first = launch_all(source).swap_remove(0);
    assert_eq!(first, (expected.to_string(), failed), "{source}");
}

/// Одна ошибка до запуска: место и текст.
#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    let tree = parse(source).unwrap();
    for lowered in [lower(&tree), lower_tests(&tree)] {
        let errors = lowered.program.unwrap_err();
        let errors: Vec<_> = errors
            .iter()
            .map(|e| (&source[e.span.start..e.span.end], e.message.as_str()))
            .collect();
        assert_eq!(errors, [(place, message)], "{source}");
    }
}

/// Вывод обычного запуска, который дошёл до конца.
fn run_file(source: &str) -> String {
    let program = lower(&parse(source).unwrap()).program.unwrap();
    let mut out = Vec::new();
    let env = Env {
        sources: &Sources::one("a.dzg", source),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    run(&program, env).unwrap();
    String::from_utf8(out).unwrap()
}

// Обычный запуск

#[test]
fn ordinary_run_skips_tests() {
    let source = "puts \"a\"\ntest \"b\" do\n  puts \"b\"\n  assert false\nend\nputs \"c\"";
    assert_eq!(run_file(source), "a\nc\n");
}

#[test]
fn tests_are_listed_in_file_order() {
    let source = "def f\nend\ntest \"первый\" do\nend\nmodule M\n  A = 1\nend\n\n\
                  test \"второй\" do\n  f\nend";
    let program = program(source);
    let tests = program.tests.iter();
    let tests: Vec<_> = tests
        .map(|test| (&*test.name, &source[test.span.start..test.span.end]))
        .collect();
    let second = "test \"второй\" do\n  f\nend";
    assert_eq!(
        tests,
        [("первый", "test \"первый\" do\nend"), ("второй", second)]
    );
}

// Что видно в тесте

#[test]
fn functions_constants_and_types_are_visible() {
    check_passed(
        "test \"a\" do\n  assert add(LIMIT, M.one) == Point.new(x: 6).x\nend\n\
         def add(a : Int, b : Int) : Int\n  a + b\nend\nLIMIT = 5\n\
         module M\n  def one : Int\n    1\n  end\nend\nstruct Point\n  x : Int\nend",
        &[""],
    );
}

#[test]
fn file_variables_are_not_visible() {
    check_error(
        "x = 5\ntest \"a\" do\n  assert x == 5\nend",
        "x",
        "`x` не знаю: нет ни переменной, ни функции с таким именем",
    );
    // Своя переменная с тем же именем другая.
    let source = "x = 5\ntest \"a\" do\n  x = 1\n  [1].each { |n| x += n }\n  puts x\nend\nputs x";
    check_passed(source, &["2\n"]);
    assert_eq!(run_file(source), "5\n");
}

#[test]
fn private_method_is_closed() {
    let class = "class A\n  private def secret : Int\n    1\n  end\nend\n";
    let ordinary = {
        let source = format!("{class}def f\n  puts A.new.secret\nend\nf");
        let program = lower(&parse(&source).unwrap()).program.unwrap();
        let env = Env {
            sources: &Sources::one("a.dzg", &source),
            args: Vec::new(),
            input: &mut io::empty(),
            out: &mut io::sink(),
            errors: &mut io::sink(),
        };
        match run(&program, env).unwrap_err() {
            dzyga_interp::Stop::Panic(error) => error.message,
            stop => panic!("{stop:?}"),
        }
    };
    let source = format!("{class}test \"a\" do\n  puts A.new.secret\nend");
    check_failed(&source, "", "A.new.secret", &ordinary);
}

const FIND: &str = "error NotFound\n  id : Int\n  message : String = \"нет пользователя #{id}\"\nend\n\
                    def find(id : Int) : Int raises NotFound\n  \
                    raise NotFound.new(id: id) if id > 5\n  id\nend\n";

#[test]
fn rescue_and_finally_without_begin() {
    let source = format!(
        "{FIND}test \"a\" do\n  try find(9)\n  assert false\nrescue NotFound\n  puts \"нет\"\n\
         finally\n  puts \"конец\"\nend"
    );
    check_passed(&source, &["нет\nконец\n"]);
}

#[test]
fn what_a_test_cannot_do() {
    let test = |code: &str| format!("test \"a\" do\n  {code}\nend");
    let message = "`return` в тесте писать нельзя, это не функция";
    check_error(&test("return"), "return", message);
    check_error(&test("[1].each { |n| return }"), "return", message);
    let message = "`self` бывает только в методах класса";
    check_error(&test("puts self"), "self", message);
    let message = "`super` бывает только в методах класса";
    check_error(&test("super()"), "super()", message);
    let message = "константу создаём прямо в файле, а не в тесте";
    check_error(&test("LIMIT = 5"), "LIMIT", message);
    for word in ["break", "next"] {
        let source = test(word);
        let error = parse(&source).unwrap_err().remove(0);
        assert_eq!(&source[error.span.start..error.span.end], word);
    }
    // В цикле, блоке и лямбде они работают как обычно.
    check_passed(
        &test(
            "[1, 2].each { |n| puts n if n > 1 }\n  [1].each { |n| next }\n  while true\n    break\n  end\n  f = ->(n) { return n + 1 }\n  puts f.call(1)",
        ),
        &["2\n2\n"],
    );
}

// Команды файла

#[test]
fn file_commands_are_skipped() {
    check_passed(
        "LIMIT = 5\nputs \"старт\"\nx = 1\nx += 1\nif x == 2\n  puts \"два\"\nend\n\
         [1].each { |n| puts n }\nwhile x < 9\n  x += 1\nend\nexit 3\nLAST = LIMIT + 1\n\
         test \"a\" do\n  assert LIMIT == 5 && LAST == 6\nend\npanic \"стоп\"",
        &[""],
    );
    check_passed(
        "error A\nend\nraise A.new\nLIMIT = 5\ntest \"a\" do\n  assert LIMIT == 5\nend",
        &[""],
    );
}

#[test]
fn constants_of_modules_and_classes() {
    check_passed(
        "test \"a\" do\n  assert M::A == 1 && C::B == 2\nend\nputs \"старт\"\n\
         module M\n  A = 1\nend\nclass C\n  B = M::A + 1\nend",
        &[""],
    );
}

#[test]
fn typo_in_a_file_command() {
    check_error(
        "putss 5\ntest \"a\" do\nend",
        "putss 5",
        "функции `putss` нет",
    );
    check_error(
        "test \"a\" do\n  assert addd(2, 3) == 5\nend",
        "addd(2, 3)",
        "функции `addd` нет",
    );
}

#[test]
fn constant_from_a_file_variable() {
    let test = "test \"a\" do\nend";
    for value in [
        "base + 1",
        "[1].map { |n| n + base }",
        "->(n) { n + base }",
        "base.to_s",
        "[base]",
        "\"#{base}\"",
    ] {
        let source = format!("base = 5\nLIMIT = {value}\n{test}");
        assert_eq!(run_file(&source), "");
        let errors = lower_tests(&parse(&source).unwrap()).program.unwrap_err();
        let [error] = &errors[..] else {
            panic!("{source}\n{errors:?}");
        };
        let start = source.rfind("base").unwrap();
        assert_eq!((error.span.start, error.span.end), (start, start + 4));
        assert_eq!(
            error.message,
            "`base` это переменная, а в `dzyga test` команды файла не выполняются. \
             Сделай её тоже константой: `BASE = ...`"
        );
    }
    let source = format!("total = 0\nLIMIT = [1].each {{ |n| total += n }}\n{test}");
    let errors = lower_tests(&parse(&source).unwrap()).program.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert!(errors[0].message.contains("`TOTAL = ...`"));
}

#[test]
fn constant_with_its_own_variables() {
    check_passed(
        "k = 1\nLIMIT = [1, 2].map { |n| n + 1 }\nputs k\nADD = ->(n) {\n  m = n\n  m + 1\n}\n\
         test \"a\" do\n  assert LIMIT == [2, 3] && ADD.call(1) == 2\nend",
        &[""],
    );
}

#[test]
fn broken_constant_fails_every_test() {
    let source = "LIMIT = 1 / 0\ntest \"a\" do\n  puts 1\nend\ntest \"b\" do\nend";
    let failed = ("1 / 0", "panic: деление на ноль".to_string());
    let failed = (String::new(), vec![failed]);
    assert_eq!(launch_all(source), [failed.clone(), failed]);
}

// Когда тест прошёл

#[test]
fn empty_test_passes() {
    check_passed(
        "test \"a\" do\nend\ntest \"b\" do\n  puts 1\nend",
        &["", "1\n"],
    );
}

#[test]
fn uncaught_error_fails_the_test() {
    check_failed(
        &format!("{FIND}test \"a\" do\n  try find(9)\nend"),
        "",
        "raise NotFound.new(id: id)",
        "NotFound: нет пользователя 9",
    );
}

#[test]
fn other_tests_go_on() {
    let source = |code: &str| {
        format!(
            "def deep : Int\n  deep + 1\nend\ndef stop\n  exit 0\nend\n\
             test \"a\" do\n  {code}\nend\ntest \"b\" do\n  puts \"b\"\nend"
        )
    };
    for (code, place, message) in [
        ("puts 1 / 0", "1 / 0", "panic: деление на ноль"),
        ("stop", "exit 0", "тест вызвал exit 0"),
        ("exit 3", "exit 3", "тест вызвал exit 3"),
        ("exit", "exit", "тест вызвал exit 0"),
        ("puts deep", "deep", "panic: слишком глубокая рекурсия"),
    ] {
        let source = source(code);
        check_failed(&source, "", place, message);
        assert_eq!(launch_all(&source)[1], ("b\n".into(), Vec::new()));
    }
}

#[test]
fn finally_runs_after_a_failure() {
    for (code, place) in [
        ("assert false", "false"),
        ("exit 1", "exit 1"),
        ("panic \"a\"", "panic \"a\""),
    ] {
        let source = format!("test \"a\" do\n  {code}\nfinally\n  puts \"закрыли\"\nend");
        let (out, failures) = launch_all(&source).swap_remove(0);
        assert_eq!(out, "закрыли\n");
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].0, place);
    }
}

#[test]
fn assert_in_the_code_the_test_calls() {
    let helpers = "def positive(n : Int)\n  assert n > 0\nend\n\
                   class Checker\n  def positive(n : Int)\n    assert n > 0\n  end\nend\n\
                   def give(n : Int, &block : Int -> nil)\n  try block.call(n)\nend\n";
    for code in [
        "positive(-1)",
        "Checker.new.positive(-1)",
        "give(-1) { |n| assert n > 0 }",
        "check = ->(n) { assert n > 0 }\n  check.call(-1)",
        "[-1].each { |n| assert n > 0 }",
    ] {
        let source = format!("{helpers}test \"a\" do\n  {code}\n  puts 1\nend");
        let message = "assert не прошёл\n  слева:  -1\n  справа: 0";
        check_failed(&source, "", "n > 0", message);
    }
}

// Тесты не зависят друг от друга

#[test]
fn constants_are_new_for_each_test() {
    check_passed(
        "def load : Int\n  puts \"загрузка\"\n  5\nend\nLIMIT = load()\n\
         test \"a\" do\n  assert LIMIT == 5\nend\ntest \"b\" do\n  assert LIMIT == 5\nend",
        &["загрузка\n", "загрузка\n"],
    );
    let test = |name| format!("test \"{name}\" do\n  LIST << 2\n  assert LIST.size == 2\nend\n");
    let source = format!("LIST = [1]\n{}{}", test("a"), test("b"));
    check_passed(&source, &["", ""]);
}

// Ввод и аргументы

#[test]
fn input_and_arguments_are_empty() {
    check_passed(
        "test \"a\" do\n  assert gets == nil\n  assert ARGS.empty?\nend",
        &[""],
    );
    let (_, failures) = launch_all("test \"a\" do\n  puts gets!\nend").swap_remove(0);
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].0, "gets!");
}

// Части теста по отдельности: `before` и `after` это функции других тестов.

/// Первый тест, у которого `before` и `after` это тесты с такими номерами.
fn launch_around<'a>(source: &'a str, before: &[usize], after: &[usize]) -> Outcome<'a> {
    let mut program = program(source);
    let funcs = |tests: &[usize]| tests.iter().map(|id| program.tests[*id].func).collect();
    let (before, after) = (funcs(before), funcs(after));
    program.tests[0].before = before;
    program.tests[0].after = after;
    launch(&program, 0, source)
}

#[test]
fn parts_of_a_test() {
    let source = "LIST = [0]\ntest \"тест\" do\n  LIST << 1\n  assert LIST.size == 9\nend\n\
                  test \"1\" do\n  LIST << 2\n  puts LIST\nend\n\
                  test \"2\" do\n  panic \"стоп\"\nend";
    let assert = |size: usize| {
        let message = format!("assert не прошёл\n  слева:  {size}\n  справа: 9");
        ("LIST.size == 9", message)
    };
    let stop = ("panic \"стоп\"", "panic: стоп".to_string());

    // Константы у всех частей одни.
    let (out, failures) = launch_around(source, &[1], &[1]);
    assert_eq!(out.lines().last(), Some("[0, 2, 1, 2]"));
    assert_eq!(failures, [assert(3)]);
    // Упал тест и `after`, остальные `after` выполняются.
    let (out, failures) = launch_around(source, &[], &[2, 1]);
    assert_eq!(out.lines().last(), Some("[0, 1, 2]"));
    assert_eq!(failures, [assert(2), stop.clone()]);
    // Упал `before`: ни следующий, ни тест не выполняются.
    let (out, failures) = launch_around(source, &[2, 1], &[1]);
    assert_eq!(out.lines().last(), Some("[0, 2]"));
    assert_eq!(failures, [stop]);
}

// Группы

/// Код внутри `describe "группа" do`.
fn group(code: &str) -> String {
    format!("describe \"группа\" do\n{code}\nend")
}

const ACCOUNT: &str = "class Account\n  balance : Int = 0\n  def deposit(sum : Int)\n    \
                       balance += sum\n  end\nend\n";

fn full_names(source: &str) -> Vec<String> {
    let program = program(source);
    let tests = program.tests.iter();
    tests.map(|test| program.full_name(test)).collect()
}

#[test]
fn full_name_has_all_groups() {
    let source = format!(
        "{ACCOUNT}module Shop\n  class Cart\n  end\nend\nLIMIT = 1\n\
         describe Account do\n  it \"первый\" do\n  end\n  context \"счёт пустой\" do\n    \
         it \"не снимает\" do\n    end\n  end\n  it \"последний\" do\n  end\nend\n\
         describe Shop::Cart do\n  describe LIMIT do\n    it \"a\" do\n    end\n  end\nend\n\
         test \"b\" do\nend"
    );
    assert_eq!(
        full_names(&source),
        [
            "Account первый",
            "Account счёт пустой не снимает",
            "Account последний",
            "Shop::Cart LIMIT a",
            "b"
        ]
    );
}

#[test]
fn group_is_named_after_something_in_the_program() {
    let module = "module Shop\nend\nenum Size\n  big\nend\nstruct Point\n  x : Int\nend\n\
                  error Late\nend\n";
    for name in ["Shop", "Size", "Point", "Late"] {
        let source = format!("{module}describe {name} do\n  it \"a\" do\n  end\nend");
        assert_eq!(full_names(&source), [format!("{name} a")]);
    }
    for (name, message) in [
        ("Acount", "имени `Acount` в программе нет"),
        ("Shop::Cart", "в модуле `Shop` нет имени `Cart`"),
        ("Shp::Cart", "ни модуля, ни класса `Shp` нет"),
        (
            "Hash",
            "`Hash` это не имя из программы, напиши название в кавычках: `\"Hash\"`",
        ),
    ] {
        let source = format!("{module}describe {name} do\nend");
        check_error(&source, name, message);
        let source = format!("{module}{}", group(&format!("context {name} do\nend")));
        check_error(&source, name, message);
    }
}

#[test]
fn file_is_visible_in_a_group() {
    let source = format!(
        "LIMIT = 5\ndef twice(n : Int) : Int\n  n * 2\nend\n{}",
        group(
            "let n = twice(LIMIT)\nbefore do\n  assert LIMIT == 5\nend\n\
             it \"a\" do\n  assert twice(n) == LIMIT * 4\nend"
        )
    );
    check_passed(&source, &[""]);
    let message = "`x` не знаю: нет ни переменной, ни функции с таким именем";
    for code in [
        "it \"a\" do\n  puts x\nend",
        "let a = x",
        "before do\n  puts x\nend",
        "after do\n  puts x\nend",
    ] {
        check_error(&format!("x = 5\n{}", group(code)), "x", message);
    }
}

/// Объект группы скрытый: в текстах о нём ни слова.
#[test]
fn what_a_group_cannot_do() {
    let place = |code: &str| {
        [
            group(&format!("it \"a\" do\n  {code}\nend\nlet balance = 1")),
            group(&format!("before do\n  {code}\nend\nlet balance = 1")),
            group(&format!("after do\n  {code}\nend\nlet balance = 1")),
        ]
    };
    for source in place("return") {
        let message = "`return` в тесте писать нельзя, это не функция";
        check_error(&source, "return", message);
    }
    for source in place("LIMIT = 5") {
        let message = "константу создаём прямо в файле, а не в тесте";
        check_error(&source, "LIMIT", message);
    }
    let message = "`self` бывает только в методах класса";
    let in_let = |code: &str| group(&format!("let balance = 1\nlet a = {code}"));
    for code in ["puts self", "puts self.balance", "self.balance = 5"] {
        for source in place(code) {
            check_error(&source, "self", message);
        }
    }
    for code in ["self", "->() { self }", "self.balance", "[self]"] {
        check_error(&in_let(code), "self", message);
    }
    let message = "`super` бывает только в методах класса";
    for source in place("super()").into_iter().chain([in_let("super()")]) {
        check_error(&source, "super()", message);
    }
    for source in place("puts super") {
        check_error(&source, "super", message);
    }
    let message = "`balance` это `let`, аргументов и блока у него нет";
    for source in place("balance(5)") {
        check_error(&source, "balance(5)", message);
    }
    let message = "`!` после `n` ничего не меняет: тип там не `T?`. Пиши `n`";
    let source = group("let n : Int = 1\nit \"a\" do\n  puts n!\nend");
    check_error(&source, "n!", message);
}

// `let`

const LOAD: &str = "def load : Int\n  puts \"загрузка\"\n  5\nend\n";

#[test]
fn let_is_computed_once_and_only_when_read() {
    let code = "let user = load()\nit \"a\" do\n  puts \"тест\"\n  assert user == user\nend\n\
                it \"b\" do\nend";
    let source = format!("{LOAD}{}", group(code));
    check_passed(&source, &["тест\nзагрузка\n", ""]);
}

#[test]
fn let_reads_another_let() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let acc = Account.new(balance: balance)\n  \
         let balance = 100\n  it \"a\" do\n    assert acc.balance == 100\n  end\nend"
    );
    check_passed(&source, &[""]);
}

#[test]
fn let_with_a_type() {
    let code = "let speed : Float = 2\nlet status : Status = :late\nlet none : Int? = nil\n\
                it \"a\" do\n  puts speed, status == :late, none ?? 7\nend";
    let source = format!("enum Status\n  late\nend\n{}", group(code));
    check_passed(&source, &["2.0\ntrue\n7\n"]);
}

#[test]
fn let_in_blocks_lambdas_and_strings() {
    let code = "let list = [1]\nlet n = 2\nlet add = ->(x : Int) { x + n }\n\
                it \"a\" do\n  list << n\n  list[0] = 5\n  [1].each { |x| list << x + n }\n  \
                f = ->() { list.size + n }\n  puts \"#{list} #{f.call} #{add.call(1)}\"\n  \
                puts n - 1, list[0]\nend";
    check_passed(&group(code), &["[5, 2, 3] 5 3\n1\n5\n"]);
    // Структура меняется на месте, как переменная.
    let code = "let point = Point.new(x: 1)\nit \"a\" do\n  point.x += 1\n  puts point.x\nend";
    let source = format!("struct Point\n  x : Int\nend\n{}", group(code));
    check_passed(&source, &["2\n"]);
}

#[test]
fn let_with_a_bang() {
    let code = "let a : Int? = nil\nlet b = \"x\".to_i\nit \"a\" do\n  puts a!\nend\n\
                it \"b\" do\n  puts b!\nend";
    let source = group(code);
    let outcomes = launch_all(&source);
    for (name, (_, failures)) in ["a", "b"].into_iter().zip(outcomes) {
        let message = format!("panic: `{name}!` вместо значения получил `nil`");
        assert_eq!(failures, [(&*format!("{name}!"), message)]);
    }
}

#[test]
fn let_that_reads_itself() {
    let source = group("let a = b\nlet b = a\nit \"a\" do\n  puts a\nend");
    let message = "panic: `let a` ещё считается, а его выражение снова читает `a`";
    check_failed(&source, "", "a", message);
}

#[test]
fn error_from_let_is_a_panic() {
    let code = "let user = try find(9)\nit \"a\" do\n  puts user rescue nil\nend";
    let source = format!("{FIND}{}", group(code));
    check_failed(
        &source,
        "",
        "raise NotFound.new(id: id)",
        "panic: из `let user` вышла ошибка `NotFound: нет пользователя 9`. `rescue` вокруг \
         чтения её не ловит, поймай её в самом выражении",
    );
    // `panic` и `exit` проходят как есть, а своё `rescue` работает.
    let code = "let a = 1 / 0\nlet b = exit 3\nlet c = try find(9) rescue 7\n\
                it \"a\" do\n  puts a\nend\nit \"b\" do\n  puts b\nend\nit \"c\" do\n  puts c\nend";
    let source = format!("{FIND}{}", group(code));
    let failed = |place, message: &str| (String::new(), vec![(place, message.to_string())]);
    assert_eq!(
        launch_all(&source),
        [
            failed("1 / 0", "panic: деление на ноль"),
            failed("exit 3", "тест вызвал exit 3"),
            ("7\n".into(), Vec::new()),
        ]
    );
}

#[test]
fn changed_object_is_new_in_the_next_test() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let acc = Account.new(balance: 100)\n  \
         it \"a\" do\n    acc.deposit(-80)\n    assert acc.balance == 20\n  end\n  \
         it \"b\" do\n    assert acc.balance == 100\n  end\nend"
    );
    check_passed(&source, &["", ""]);
}

#[test]
fn inner_let_replaces_the_outer_one() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let balance = 100\n  \
         let acc = Account.new(balance: balance)\n  before do\n    puts \"до #{{balance}}\"\n  \
         end\n  after do\n    puts \"после #{{balance}}\"\n  end\n  \
         it \"a\" do\n    puts acc.balance\n  end\n  \
         context \"b\" do\n    let balance = 0\n    it \"b\" do\n      puts acc.balance\n    end\n    \
         context \"c\" do\n      let balance = 7\n      it \"c\" do\n        puts acc.balance\n      \
         end\n    end\n  end\n  it \"d\" do\n    puts acc.balance\n  end\nend"
    );
    check_passed(
        &source,
        &[
            "до 100\n100\nпосле 100\n",
            "до 0\n0\nпосле 0\n",
            "до 7\n7\nпосле 7\n",
            "до 100\n100\nпосле 100\n",
        ],
    );
}

#[test]
fn type_of_the_outer_let() {
    let nested = |outer: &str, inner: &str| {
        let test = "it \"a\" do\n  puts speed\nend";
        group(&format!(
            "let {outer}\ncontext \"b\" do\n  let {inner}\n  {test}\n  \
             context \"c\" do\n    let speed = 3\n    {test}\n  end\nend"
        ))
    };
    check_passed(
        &nested("speed : Float = 1", "speed = 2"),
        &["2.0\n", "3.0\n"],
    );
    let same = nested("speed : Float = 1", "speed : Float = 2");
    check_passed(&same, &["2.0\n", "3.0\n"]);
    check_passed(
        &nested("speed = 1", "speed : Float = 2"),
        &["2.0\n", "3.0\n"],
    );

    let source = nested("speed : Float = 1", "speed : Int = 2");
    let errors = lower_tests(&parse(&source).unwrap()).program.unwrap_err();
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    assert_eq!(error.span.start, source.find("speed : Int").unwrap());
    assert_eq!(
        error.message,
        "у внешнего `let speed` другой тип, напиши такой же: `let speed : Float`"
    );
}

// `before` и `after`

#[test]
fn order_of_before_and_after() {
    let print = |word: &str, text: &str| format!("{word} do\n  puts \"{text}\"\nend\n");
    let inner = [
        print("before", "b3"),
        print("after", "a3"),
        "it \"a\" do\n  puts \"тест\"\nend".into(),
    ];
    let outer = [
        print("before", "b1"),
        print("after", "a1"),
        format!("context \"b\" do\n{}\nend\n", inner.concat()),
        // Действуют и те, что ниже теста.
        print("before", "b2"),
        print("after", "a2"),
    ];
    let source = group(&outer.concat());
    check_passed(&source, &["b1\nb2\nb3\nтест\na3\na2\na1\n"]);
}

#[test]
fn before_shares_let_with_the_test() {
    let source = format!(
        "{ACCOUNT}describe Account do\n  let acc = Account.new(balance: 100)\n  before do\n    \
         sum = 50\n    acc.deposit(sum)\n  end\n  it \"a\" do\n    assert acc.balance == 150\n    \
         acc.deposit(1)\n  end\n  after do\n    puts acc.balance\n  end\nend"
    );
    check_passed(&source, &["151\n"]);
    let source = group("before do\n  sum = 50\nend\nit \"a\" do\n  puts sum\nend");
    let message = "`sum` не знаю: нет ни переменной, ни функции с таким именем";
    check_error(&source, "sum", message);
}

#[test]
fn failure_in_before() {
    let code = "before do\n  1 / 0\nend\nbefore do\n  puts \"второй\"\nend\n\
                after do\n  puts \"убрали\"\nend\nit \"a\" do\n  puts \"тест\"\nend";
    let message = "panic: деление на ноль";
    check_failed(&group(code), "убрали\n", "1 / 0", message);
}

#[test]
fn failures_in_the_test_and_after() {
    let code = "after do\n  panic \"последний\"\nend\nafter do\n  puts \"цел\"\nend\n\
                after do\n  panic \"стоп\"\nend\nit \"a\" do\n  assert false\nend";
    let source = group(code);
    let (out, failures) = launch_all(&source).swap_remove(0);
    assert_eq!(out, "цел\n");
    assert_eq!(
        failures,
        [
            ("false", "assert не прошёл\n  получилось: false".to_string()),
            ("panic \"стоп\"", "panic: стоп".to_string()),
            ("panic \"последний\"", "panic: последний".to_string()),
        ]
    );
}

#[test]
fn broken_constant_skips_before_and_after() {
    let code = "before do\n  puts 1\nend\nafter do\n  puts 2\nend\nit \"a\" do\n  puts 3\nend";
    let source = format!("LIMIT = 1 / 0\n{}", group(code));
    check_failed(&source, "", "1 / 0", "panic: деление на ноль");
}

/// Функции групп стоят вперемешку с остальными, и номера у всех верные.
#[test]
fn groups_between_other_code() {
    let source = format!(
        "{}\ndef one(n : Int = 1) : Int\n  n\nend\n{ACCOUNT}{}\nputs [1].map {{ |n| n + one }}\n\
         test \"c\" do\n  puts one\nend",
        group("let a = [one].map { |n| n + 1 }\nit \"a\" do\n  puts a\nend"),
        group("it \"b\" do\n  puts Account.new.balance\nend"),
    );
    check_passed(&source, &["[2]\n", "0\n", "1\n"]);
    assert_eq!(run_file(&source), "[2]\n");
}

/// Самая глубокая вложенность, которую пропускает парсер.
#[test]
fn deep_groups() {
    let depth = 100;
    let open = "describe \"a\" do\nlet n = 1\nbefore do\n  puts n\nend\n".repeat(depth);
    let source = format!("{open}it \"b\" do\nend\n{}", "end\n".repeat(depth));
    check_passed(&source, &[&*"1\n".repeat(depth)]);
}

// Готовые примеры

#[test]
fn examples_in_test_mode() {
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut checked = 0;
    for file in std::fs::read_dir(examples).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "dzg") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let source = format!("{source}\ntest \"последний\" do\n  puts \"тест\"\nend");
        // Часть примеров ещё не умеет даже парсер.
        let Ok(tree) = parse(&source) else {
            continue;
        };
        if lower(&tree).program.is_err() {
            continue;
        }
        let program = lower_tests(&tree).program.unwrap();
        let (out, failures) = launch(&program, program.tests.len() - 1, &source);
        assert_eq!(failures, [], "{path:?}");
        assert!(out.ends_with("тест\n"), "{path:?}\n{out}");
        checked += 1;
    }
    assert!(checked > 15, "{checked}");
}

// `assert_raises`

#[test]
fn assert_raises_in_tests() {
    let source = "error A\nend\ntest \"нет\" do\n  assert_raises(A) { 1 }\n  puts 1\nend\n\
                  test \"есть\" do\n  e = assert_raises(A) { raise A }\n  puts e.message\nend";
    let message = "assert_raises не прошёл\n  ждали:    A\n  получили: ошибки не было";
    let failed = vec![("assert_raises(A) { 1 }", message.to_string())];
    let expected = [(String::new(), failed), ("A\n".to_string(), Vec::new())];
    assert_eq!(launch_all(source), expected);
}

#[test]
fn assert_raises_in_a_group() {
    let source = "error Empty\nend\nclass Account\n  balance : Int\n  \
                  def withdraw(sum : Int) : Int raises Empty\n    \
                  raise Empty if sum > balance\n    balance -= sum\n    balance\n  end\nend\n\
                  describe Account do\n  let balance = 0\n  \
                  let acc = Account.new(balance: balance)\n  \
                  it \"не снимает\" do\n    assert_raises(Empty) { try acc.withdraw(10) }\n    \
                  assert acc.balance == 0\n  end\nend";
    check_passed(source, &[""]);
}

#[test]
fn raise_after_or_in_a_test() {
    let source = "error Bad\nend\ntest \"a\" do\n  begin\n    false || raise Bad\n  rescue Bad\n    puts \"поймали\"\n  end\nend";
    check_passed(source, &["поймали\n"]);
}
