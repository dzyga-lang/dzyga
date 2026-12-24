//! Команда `dzyga console` со вводом из канала.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use common::{LIMIT, save_project};

fn start(folder: &Path, input: &[u8]) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("console")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // Консоль может закончиться, не дочитав ввод.
    let _ = process.stdin.take().unwrap().write_all(input);
    process.wait_with_output().unwrap()
}

/// Вывод, поток ошибок и код выхода.
fn run_in(folder: &Path, input: &str) -> (String, String, i32) {
    let out = start(folder, input.as_bytes());
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
        out.status.code().unwrap(),
    )
}

/// Консоль без проекта.
fn run(input: &str) -> (String, String, i32) {
    run_in(Path::new(env!("CARGO_TARGET_TMPDIR")), input)
}

/// Ошибок нет, код 0.
#[track_caller]
fn check(input: &str, expected: &str) {
    let (out, errors, code) = run(input);
    assert_eq!((out.as_str(), errors.as_str()), (expected, ""));
    assert_eq!(code, 0);
}

/// Первые строки ошибок: место и текст.
fn first_lines(errors: &str) -> Vec<&str> {
    let lines = errors.lines();
    lines.filter(|line| line.starts_with("(console")).collect()
}

#[track_caller]
fn check_errors(input: &str, expected: &str, places: &[&str]) {
    let (out, errors, code) = run(input);
    assert_eq!(out, expected, "{errors}");
    assert_eq!(first_lines(&errors), places);
    assert_eq!(code, 0);
}

const UNKNOWN_Y: &str = "`y` не знаю: нет ни переменной, ни функции с таким именем";

// Запуск

#[test]
fn one_expression() {
    check("1 + 2\n", "=> 3\n");
    check("1 + 2", "=> 3\n");
    check("ARGS\n", "=> []\n");
}

#[test]
fn empty_input() {
    check("", "");
    check("\n\n# слово\n  \n", "");
}

#[test]
fn extra_argument() {
    for extra in ["a.dzg", "--all"] {
        let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
            .args(["console", extra])
            .output()
            .unwrap();
        let errors = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(errors.contains(extra) && errors.contains("Использование"));
    }
}

#[test]
fn no_prompts_without_a_terminal() {
    check("x = 1\nx + 1\n", "=> 1\n=> 2\n");
}

// Незаконченный ввод

#[test]
fn function_in_several_lines() {
    check(
        "def twice(x : Int) : Int\n  x * 2\nend\ntwice(4)\n",
        "=> 8\n",
    );
    // Пустая строка и комментарий внутри ввод не заканчивают.
    check("def f : Int\n\n  # один\n  1\nend\nf\n", "=> 1\n");
}

#[test]
fn brackets_and_operators() {
    check("[1,\n2]\n1 +\n2\n", "=> [1, 2]\n=> 3\n");
    check("4 |\n3\n40 >>\n2\n~\n5\n", "=> 7\n=> 10\n=> -6\n");
    check(
        "a = [1]\n[*a,\n2]\nx = ..\n5\n",
        "=> [1]\n=> [1, 2]\n=> ..5\n",
    );
    check("[1, 2].\nsize\n", "=> 2\n");
    check("\"\"\"\n  а\n\"\"\"\n", "=> \"а\\n\"\n");
}

#[test]
fn error_inside_unfinished() {
    let (out, errors, _) = run("def f\n  1 + * 2\n5\n");
    assert_eq!(out, "=> 5\n");
    assert!(errors.starts_with("(console 1):2:7:"), "{errors}");
}

#[test]
fn string_without_a_quote() {
    check_errors(
        "x = \"abc\n1\n",
        "=> 1\n",
        &["(console 1):1:5: строка не закрыта, нужна `\"`"],
    );
}

#[test]
fn input_ends_inside_a_function() {
    check_errors(
        "def f\n",
        "",
        &["(console 1):1:1: не хватает `end` для `def`"],
    );
}

#[test]
fn line_not_in_utf8() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let out = start(folder, b"def f\n\xff\n1\n");
    assert_eq!(out.stdout, b"=> 1\n");
    let errors = String::from_utf8(out.stderr).unwrap();
    assert_eq!(errors, "dzyga: строка ввода не в UTF-8\n");
}

// Значения

#[test]
fn shown_values() {
    check(
        "\"а\"\nnil\n:ok\n[1, \"b\"]\nX = 5\n",
        "=> \"а\"\n=> nil\n=> :ok\n=> [1, \"b\"]\n=> 5\n",
    );
    check("puts \"привет\"\n", "привет\n=> nil\n");
    check("x = 0\nwhile x < 2\n  x += 1\nend\n", "=> 0\n=> nil\n");
    check("a, b = (1, 2)\nb\n", "=> (1, 2)\n=> 2\n");
}

#[test]
fn nothing_after_declarations() {
    let input = "def f\nend\nclass A\nend\nstruct S\n  x : Int\nend\nenum E\n  one\nend\n\
                 error Lost\nend\nmodule M\n  X = 1\nend\n";
    check(input, "");
}

#[test]
fn own_text_breaks() {
    check_errors(
        "class A\n  def to_s : String\n    panic \"нет\"\n  end\nend\na = A.new\n1\n",
        "=> 1\n",
        &["(console 1):3:5: panic: нет"],
    );
}

// Переменные

#[test]
fn variables_between_inputs() {
    check(
        "x = 1\nx += 1\n[1, 2].map { |n| n + x }\n",
        "=> 1\n=> 2\n=> [3, 4]\n",
    );
    check(
        "x = 1\nf = ->() { x }\nx = 5\nf.call\n",
        "=> 1\n=> <lambda>\n=> 5\n=> 5\n",
    );
    check(
        "n = 1\nf = ->(v) { n += v }\nf.call(2)\nn\n",
        "=> 1\n=> <lambda>\n=> 3\n=> 3\n",
    );
    check(
        "struct P\n  x : Int\nend\np = P.new(x: 1)\nq = p\np.x = 2\n[p, q]\n",
        "=> P(x: 1)\n=> P(x: 1)\n=> 2\n=> [P(x: 2), P(x: 1)]\n",
    );
}

#[test]
fn function_does_not_see_variables() {
    check_errors(
        "y = 1\ndef f : Int\n  y\nend\nputs f\n",
        "=> 1\n",
        &[
            &format!("(console 2):2:3: {UNKNOWN_Y}"),
            "(console 3):1:6: `f` не знаю: нет ни переменной, ни функции с таким именем",
        ],
    );
}

#[test]
fn unpacking_with_a_star() {
    check(
        "a, *rest = [1, 2]\nrest\nrest << 5\n[a, *rest]\n",
        "=> [1, 2]\n=> [2]\n=> [2, 5]\n=> [1, 2, 5]\n",
    );
    // После `panic` прежние значения на месте, а новых переменных нет.
    let (out, errors, _) = run("a = 1\nrest = [2]\na, b, *rest = [9]\n[a, rest]\nb\n");
    assert_eq!(out, "=> 1\n=> [2]\n=> [1, [2]]\n");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 2, "{errors}");
    assert!(lines[0].contains("нужно значений минимум 2"), "{errors}");
    assert!(lines[1].contains("`b` не знаю"), "{errors}");
}

#[test]
fn assignment_did_not_happen() {
    let (out, errors, _) = run("x = 1\nx = [1][5]\ny = [1][5]\nx\ny\n");
    assert_eq!(out, "=> 1\n=> 1\n");
    let lines = first_lines(&errors);
    assert_eq!(lines.len(), 3);
    assert!(lines[0].contains("panic") && lines[1].contains("panic"));
    assert_eq!(lines[2], format!("(console 5):1:1: {UNKNOWN_Y}"));
    // Лямбда из прерванного ввода оставляет свои переменные.
    check_errors(
        "xs = []\na = 1\nxs << ->() { a }\nb = 2\nxs << ->() { b }\nxs[1].call\n",
        "=> []\n=> 1\n=> [<lambda>]\n=> 2\n=> [<lambda>, <lambda>]\n=> 2\n",
        &[],
    );
}

// Объявления

#[test]
fn class_from_another_input() {
    check(
        "class User\n  name : String\nend\nUser.new(name: \"Аня\").name\n",
        "=> \"Аня\"\n",
    );
}

#[test]
fn name_below_is_not_seen() {
    let unknown = |name| format!("`{name}` не знаю: нет ни переменной, ни функции с таким именем");
    check_errors(
        "def a : Int\n  b\nend\ndef b : Int\n  1\nend\na\n",
        "",
        &[
            &format!("(console 1):2:3: {}", unknown("b")),
            &format!("(console 3):1:1: {}", unknown("a")),
        ],
    );
}

#[test]
fn test_in_the_console() {
    let (out, errors, code) = run("test \"a\" do\nend\n1\n");
    assert_eq!((out.as_str(), code), ("=> 1\n", 0));
    assert!(errors.contains("dzyga test"), "{errors}");
}

#[test]
fn function_again() {
    check(
        "def f : Int\n  1\nend\ndef g : Int\n  f\nend\ndef f : Int\n  2\nend\nf\ng\n",
        "=> 2\n=> 1\n",
    );
}

#[test]
fn class_again() {
    check(
        "class A\n  def name : Int\n    1\n  end\nend\na = [A.new]\n\
         class A\n  def name : Int\n    2\n  end\nend\na[0].name\nA.new.name\n",
        "=> [A()]\n=> 1\n=> 2\n",
    );
    check(
        "enum E\n  one\nend\nxs = [E.one]\nenum E\n  two\nend\nxs[0] == :one\nE.two\nxs\n",
        "=> [one]\n=> true\n=> two\n=> [one]\n",
    );
    check(
        "def f : Int\n  1\nend\nxs = [->() { f }]\ndef f : Int\n  2\nend\nxs[0].call\n",
        "=> [<lambda>]\n=> 1\n",
    );
}

#[test]
fn child_declared_later() {
    let start = "class A\n  size : Int = 1\n  def name : Int\n    1\n  end\n  def all : Array(Int)\n    \
                 [name, self.name, size, self.size]\n  end\nend\na = A.new\na.all\n";
    let child = "class B < A\n  def name : Int\n    2\n  end\n  def size : Int\n    3\n  end\nend\n\
                 B.new.all\na.all\n";
    check(
        &format!("{start}{child}"),
        "=> A(size: 1)\n=> [1, 1, 1, 1]\n=> [2, 2, 1, 3]\n=> [1, 1, 1, 1]\n",
    );
}

#[test]
fn constant_and_module_again() {
    check("X = 1\nX = 2\nX\n", "=> 1\n=> 2\n=> 2\n");
    check(
        "module Shop\n  def a : Int\n    1\n  end\nend\n\
         module Shop\n  def b : Int\n    a + 1\n  end\nend\nShop.a\nShop.b\n",
        "=> 1\n=> 2\n",
    );
}

#[test]
fn own_check_functions() {
    check(
        "def assert(x : Int) : Int\n  x\nend\nassert(5)\n\
         def assert_raises(x : Int) : Int\n  x\nend\nassert_raises(6)\n",
        "=> 5\n=> 6\n",
    );
}

// Ошибки

#[test]
fn error_before_the_start() {
    check_errors(
        "puts y\n1\n",
        "=> 1\n",
        &[&format!("(console 1):1:6: {UNKNOWN_Y}")],
    );
}

#[test]
fn panic_in_an_old_input() {
    let (out, errors, _) = run("def f(xs : Array(Int)) : Int\n  xs[5]\nend\nf([1])\n");
    assert_eq!(out, "");
    assert!(errors.starts_with("(console 1):2:3: panic:"), "{errors}");
    assert!(errors.contains("\n  xs[5]\n"), "{errors}");
}

#[test]
fn uncaught_error() {
    check_errors(
        "error Lost\nend\ndef f raises Lost\n  raise Lost.new\nend\ntry f\n1\n",
        "=> 1\n",
        &["(console 2):2:3: Lost"],
    );
}

#[test]
fn done_before_panic_stays() {
    let (out, _, _) = run("xs = [1]\nf = ->() do\n  xs << 2\n  panic \"a\"\nend\nf.call\nxs\n");
    assert_eq!(out, "=> [1]\n=> <lambda>\n=> [1, 2]\n");
    // Обход прервался, массив снова можно менять.
    let (out, _, _) = run("xs = [1]\nxs.each { |x| panic \"a\" }\nxs << 2\n");
    assert_eq!(out, "=> [1]\n=> [1, 2]\n");
}

#[test]
fn constant_without_a_value() {
    check_errors(
        "X = panic(\"a\")\nX\nX = 1\nX\n",
        "=> 1\n=> 1\n",
        &[
            "(console 1):1:5: panic: a",
            "(console 2):1:1: panic: константа `X` ещё не получила значение",
        ],
    );
}

#[test]
fn finally_before_the_stop() {
    let body = |last| format!("begin\n  {last}\nfinally\n  puts \"конец\"\nend\n1\n");
    let (out, _, code) = run(&body("panic \"a\""));
    assert_eq!((out.as_str(), code), ("конец\n=> 1\n", 0));
    let (out, _, code) = run(&body("exit 4"));
    assert_eq!((out.as_str(), code), ("конец\n", 4));
}

#[test]
fn deep_recursion() {
    check_errors(
        "def f : Int\n  f\nend\nf\n1\n",
        "=> 1\n",
        &["(console 1):2:3: panic: слишком глубокая рекурсия"],
    );
}

#[test]
fn warnings_are_shown() {
    let (out, errors, _) = run("x = 1\nfor x in 1..2\nend\nx\n");
    assert_eq!(out, "=> 1\n=> nil\n=> 1\n");
    assert!(
        errors.starts_with("(console 2):1:1: предупреждение: `x` уже есть"),
        "{errors}"
    );
}

// Конец

#[test]
fn exit_ends_the_console() {
    assert_eq!(run("exit 3\nputs 1\n"), (String::new(), String::new(), 3));
    assert_eq!(run("exit\nputs 1\n").2, 0);
}

#[test]
fn closed_output() {
    let mut process = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("console")
        .current_dir(env!("CARGO_TARGET_TMPDIR"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(process.stdout.take());
    // Процессы соседних тестов сразу после запуска тоже держат этот вывод открытым,
    // поэтому пишем, пока консоль не закончится.
    let mut input = process.stdin.take().unwrap();
    let start = Instant::now();
    while input.write_all(b"1\n").is_ok() && start.elapsed() < LIMIT {
        thread::sleep(Duration::from_millis(10));
    }
    drop(input);
    let out = process.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let errors = String::from_utf8(out.stderr).unwrap();
    assert!(errors.starts_with("dzyga: не получилось записать вывод"));
}

#[test]
fn gets_reads_the_next_line() {
    check("name = gets\nАня\nname\n", "=> \"Аня\"\n=> \"Аня\"\n");
    check("gets\n", "=> nil\n");
}

// Проект

#[test]
fn names_of_the_project() {
    let folder = save_project(
        "console-names",
        &[
            ("Spinfile", b"dzyga \"0.1\"\n"),
            (
                "lib/shop.dzg",
                b"module Shop\n  def total : Int\n    LIMIT + 1\n  end\n  LIMIT = 4\nend\n\
                  class A\n  def name : Int\n    1\n  end\n  def hi : Int\n    name\n  end\nend\n",
            ),
            (
                "main.dzg",
                "puts \"старт\"\nx = 1\ntest \"a\" do\nend\n".as_bytes(),
            ),
        ],
    );
    let (out, errors, code) = run_in(&folder.join("lib"), "Shop.total\nx\n");
    assert_eq!((out.as_str(), code), ("=> 5\n", 0));
    assert_eq!(first_lines(&errors).len(), 1, "{errors}");
    assert!(errors.starts_with("(console 2):1:1: `x` не знаю"));

    // Имя проекта можно объявить заново, а класс продолжить наследником.
    let input = "class B < A\n  def name : Int\n    2\n  end\nend\nB.new.hi\n\
                 module Shop\n  def total : Int\n    0\n  end\nend\nShop.total\n";
    let (out, errors, _) = run_in(&folder, input);
    assert_eq!((out.as_str(), errors.as_str()), ("=> 2\n=> 0\n", ""));
}

#[test]
fn no_spinfile() {
    let folder = save_project("console-alone", &[("a.dzg", b"def f : Int\n  1\nend\n")]);
    let (out, errors, _) = run_in(&folder, "f\n");
    assert_eq!(out, "");
    assert!(
        errors.starts_with("(console 1):1:1: `f` не знаю"),
        "{errors}"
    );
}

#[test]
fn broken_project() {
    let spinfile: (&str, &[u8]) = ("Spinfile", b"dzyga \"0.1\"\n");
    type Files<'a> = &'a [(&'a str, &'a [u8])];
    let cases: [(&str, Files, &str, i32); 5] = [
        ("syntax", &[spinfile, ("a.dzg", b"def\n")], "a.dzg:1:4:", 1),
        (
            "names",
            &[spinfile, ("a.dzg", b"puts y\n")],
            "a.dzg:1:6:",
            1,
        ),
        ("spinfile", &[("Spinfile", b"end\n")], "Spinfile:1:1:", 1),
        (
            "constant",
            &[spinfile, ("a.dzg", b"X = [1][5]\n")],
            "a.dzg:1:5: panic:",
            1,
        ),
        ("exit", &[spinfile, ("a.dzg", b"X = exit(4)\n")], "", 4),
    ];
    for (name, files, start, expected) in cases {
        let folder = save_project(&format!("console-broken-{name}"), files);
        let (out, errors, code) = run_in(&folder, "puts 1\n");
        assert_eq!((out.as_str(), code), ("", expected), "{name}: {errors}");
        assert!(errors.starts_with(start), "{name}: {errors}");
    }
}

/// Слова из Ruby дают подсказку сразу и не ждут `end`.
#[test]
fn words_of_ruby() {
    let (out, errors, code) = run("unless true\nuntil x\ncase 5\nwhen 1\n1 + 1\nensure\n");
    assert_eq!((out.as_str(), code), ("=> 2\n", 0), "{errors}");
    let lines = first_lines(&errors);
    let starts = [
        ("(console 1):1:1:", "`if !(...)`"),
        ("(console 2):1:1:", "`while !(...)`"),
        ("(console 3):2:1:", "`in 1`"),
        ("(console 5):1:1:", "`finally`"),
    ];
    assert_eq!(lines.len(), starts.len(), "{errors}");
    for (line, (start, advice)) in lines.iter().zip(starts) {
        assert!(line.starts_with(start) && line.contains(advice), "{line}");
    }
}
