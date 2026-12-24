mod common;

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use common::*;

fn dzyga(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn prints_version() {
    let out = dzyga(&["--version"]);
    assert!(out.status.success());
    let expected = format!("dzyga {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), expected);
}

#[test]
fn prints_help_without_arguments() {
    let out = dzyga(&[]);
    assert!(out.status.success());
    assert!(String::from_utf8(out.stdout).unwrap().contains("--version"));
}

#[test]
fn rejects_unknown_arguments() {
    let out = dzyga(&["нет-такой"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8(out.stderr).unwrap().contains("нет-такой"));
}

#[test]
fn help_names_watch() {
    let out = dzyga(&["--help"]);
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(
        help.contains("dzyga run [--watch] ФАЙЛ.dzg [АРГУМЕНТЫ]"),
        "{help}"
    );
    let mut lines = help.lines().map(str::trim);
    let option = lines.find(|line| line.starts_with("--watch"));
    assert!(option.unwrap().contains("после каждой правки"), "{help}");
}

// dzyga run

/// Опции стоят до имени файла.
#[test]
fn wrong_options_of_run() {
    for (args, problem) in [
        (&["run"][..], "не указан файл"),
        (&["run", "--watch"], "не указан файл"),
        (&["run", "--wach", "a.dzg"], "не понимаю `--wach`"),
        (
            &["run", "--watch", "--fast", "a.dzg"],
            "не понимаю `--fast`",
        ),
    ] {
        let out = dzyga(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.starts_with(&format!("dzyga: {problem}\n")),
            "{stderr}"
        );
        assert!(stderr.contains("Использование: dzyga run"), "{stderr}");
    }
}

#[test]
fn watch_after_the_file_is_an_argument() {
    let result = run_with_args("args_watch", "puts ARGS", &["--watch"]);
    let expected = (Some(0), "[\"--watch\"]\n".to_string(), String::new());
    assert_eq!(result, expected);
}

#[test]
fn file_that_starts_with_a_dash() {
    let folder = save_project("file_with_a_dash", &[("-a.dzg", b"puts 1")]);
    let done = (Some(0), "1\n".to_string(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "./-a.dzg"]), done);
}

/// Временный файл `имя.dzg` с этой программой.
fn save(name: &str, source: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.dzg"));
    fs::write(&path, source).unwrap();
    path
}

/// Запускает программу из временного файла `имя.dzg`.
fn run_source(name: &str, source: &str) -> (Option<i32>, String, String) {
    run_with_args(name, source, &[])
}

/// То же с аргументами программы.
fn run_with_args(name: &str, source: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let path = save(name, source);
    let out = dzyga(&[&["run", path.to_str().unwrap()], args].concat());
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    (out.status.code(), stdout, stderr)
}

#[test]
fn runs_examples() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for name in [
        "hello",
        "variables",
        "functions",
        "control_flow",
        "blocks",
        "lambdas",
        "fields",
        "classes",
        "inheritance",
        "modules",
        "matching",
        "enums",
        "nil",
        "collections",
        "errors",
        "short_forms",
        "ruby_syntax",
        "ruby_operators",
        "numbers",
    ] {
        let program = examples.join(format!("{name}.dzg"));
        let out = dzyga(&["run", program.to_str().unwrap()]);
        let expected = fs::read(examples.join(format!("{name}.out"))).unwrap();
        assert_eq!(out.status.code(), Some(0), "{name}");
        assert!(out.stdout == expected, "{name}: вывод не совпал с .out");
        assert!(out.stderr.is_empty(), "{name}");
    }
}

/// Команда из `examples/README.md`.
#[test]
fn runs_script_example() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("run")
        .arg(examples.join("script.dzg"))
        .arg("100")
        .stdin(fs::File::open(examples.join("script.in")).unwrap())
        .output()
        .unwrap();
    let expected = fs::read(examples.join("script.out")).unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout == expected, "вывод не совпал с .out");
    assert!(out.stderr.is_empty());
}

#[test]
fn runs_empty_file() {
    let nothing = (Some(0), String::new(), String::new());
    assert_eq!(run_source("empty", ""), nothing);
    assert_eq!(run_source("comment", "# пусто\n"), nothing);
}

#[test]
fn run_needs_exactly_one_file() {
    let out = dzyga(&["run"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("dzyga run [--watch] ФАЙЛ.dzg [АРГУМЕНТЫ]"),
        "{stderr}"
    );
}

#[test]
fn second_file_is_an_argument() {
    let other = save("second_file", "puts \"второй\"");
    let other = other.to_str().unwrap();
    let (code, stdout, stderr) = run_with_args("first_file", "puts ARGS", &[other]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(stdout, format!("[{other:?}]\n"));
}

#[test]
fn arguments_after_the_file() {
    for (name, args, expected) in [
        ("args", &["x", "y z", ""][..], "[\"x\", \"y z\", \"\"]\n"),
        ("args_none", &[], "[]\n"),
        (
            "args_options",
            &["--help", "--", "-V"],
            "[\"--help\", \"--\", \"-V\"]\n",
        ),
    ] {
        let result = run_with_args(name, "puts ARGS", args);
        assert_eq!(result, (Some(0), expected.into(), String::new()), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn argument_that_is_not_utf8() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let path = save("args_bytes", "puts 1");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("run")
        .arg(path)
        .args([OsStr::new("a"), OsStr::from_bytes(b"\xFF")])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(stderr.contains("номер 2 не в UTF-8"), "{stderr}");
}

#[test]
fn question_is_seen_before_the_answer() {
    let path = save(
        "question",
        "puts \"Имя?\"\nname = gets\nputs \"Привет, #{name}\"",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("run")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdin = child.0.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    // Читает другой поток: если вопроса нет, чтение само не закончится.
    let (send, seen) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        send.send(line).unwrap();
        let mut rest = String::new();
        stdout.read_to_string(&mut rest).unwrap();
        send.send(rest).unwrap();
    });
    let question = seen.recv_timeout(LIMIT).expect("вопроса не видно");
    assert_eq!(question, "Имя?\n");
    stdin.write_all("Аня\n".as_bytes()).unwrap();
    let answer = seen.recv_timeout(LIMIT).expect("программа не закончилась");
    assert_eq!(answer, "Привет, Аня\n");
}

#[cfg(unix)]
#[test]
fn folder_instead_of_input() {
    let path = save("folder_input", "puts 1\nputs gets");
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("run")
        .arg(path)
        .stdin(fs::File::open(env!("CARGO_TARGET_TMPDIR")).unwrap())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"1\n");
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains(":2:6: panic: не получилось прочитать ввод: это папка"),
        "{stderr}"
    );
}

#[test]
fn dbg_does_not_change_the_output() {
    let (code, stdout, stderr) = run_source("dbg", "x = 5\nputs dbg(x * 2)");
    assert_eq!((code, stdout.as_str()), (Some(0), "10\n"));
    assert!(stderr.ends_with("dbg.dzg:2:6: x * 2 = 10\n"), "{stderr}");
    assert_eq!(stderr.lines().count(), 1);
}

#[test]
fn dbg_keeps_the_order_in_one_file() {
    let path = save("dbg_order", "puts \"a\"\ndbg(1)\nputs \"b\"");
    let both = Path::new(env!("CARGO_TARGET_TMPDIR")).join("dbg_order.txt");
    let file = fs::File::create(&both).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("run")
        .arg(&path)
        .stdout(file.try_clone().unwrap())
        .stderr(file)
        .status()
        .unwrap();
    assert!(status.success());
    let expected = format!("a\n{}:2:1: 1 = 1\nb\n", path.display());
    assert_eq!(fs::read_to_string(both).unwrap(), expected);
}

/// В потоке ошибок только сам `panic`.
#[test]
fn dbg_with_a_panic_prints_nothing() {
    let (code, stdout, stderr) = run_source("dbg_panic", "dbg(1 / 0)");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":1:5: panic: деление на ноль\ndbg(1 / 0)\n"),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 3, "{stderr}");
}

/// Как `dzyga run a.dzg | head -1`: сообщение об ошибке, а не паника Rust.
#[test]
fn closed_output_is_an_error_not_a_crash() {
    let path = save(
        "closed_output",
        "for n in 1..200_000\n  puts n\nend\nexit 0",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("run")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut line = String::new();
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    stdout.read_line(&mut line).unwrap();
    assert_eq!(line, "1\n");
    drop(stdout);
    let mut stderr = String::new();
    let mut from = child.0.stderr.take().unwrap();
    from.read_to_string(&mut stderr).unwrap();
    assert!(stderr.contains("не получилось записать вывод"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(child.0.wait().unwrap().code(), Some(1));
}

#[test]
fn reports_missing_file() {
    let out = dzyga(&["run", "missing.dzg"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8(out.stderr).unwrap();
    assert!(
        stderr.contains("`missing.dzg`: такого файла нет"),
        "{stderr}"
    );
}

#[test]
fn error_in_the_last_line_stops_everything() {
    // Ошибка в тексте, в разборе и в именах.
    for (name, last, place) in [
        ("text_error", "x = 'a'", ":2:5: "),
        ("parse_error", "puts 1 +", ":2:9: "),
        ("name_error", "puts nmae", ":2:6: "),
    ] {
        let (code, stdout, stderr) = run_source(name, &format!("puts \"a\"\n{last}"));
        assert_eq!(code, Some(1), "{name}");
        assert_eq!(stdout, "", "{name}");
        assert!(stderr.contains(place), "{stderr}");
    }
}

#[test]
fn warning_does_not_stop_the_program() {
    let source = "n = 10\nfor n in 1..2\n  puts n\nend\nputs n\n";
    let (code, stdout, stderr) = run_source("warning", source);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "1\n2\n10\n");
    assert!(
        stderr.contains(":2:1: предупреждение: `n` уже есть"),
        "{stderr}"
    );
}

#[test]
fn reports_construction_of_next_stage() {
    let source = "error NotFound
end
puts 1
begin
  raise NotFound.new
rescue e : NotFound
  case e
    in _ : NotFound then 1
  end
end";
    let (code, stdout, stderr) = run_source("next_stage", source);
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "");
    assert!(stderr.contains(":8:12: пока не умею"), "{stderr}");
    assert!(stderr.ends_with("\n           ^^^^^^^^\n"), "{stderr}");
}

#[test]
fn exit_codes() {
    for (name, exit, status) in [
        ("exit_one", "exit 1", 1),
        ("exit_three", "exit 3", 3),
        ("exit_zero", "exit", 0),
        ("exit_parens", "exit()", 0),
        ("exit_300", "exit 300", 44),
        ("exit_256", "exit 256", 0),
        ("exit_minus", "exit(-1)", 255),
        ("exit_finally", "begin\n  exit 1\nfinally\n  exit 2\nend", 2),
        (
            "exit_error",
            "error A\nend\nbegin\n  raise A.new\nfinally\n  exit 4\nend",
            4,
        ),
    ] {
        let result = run_source(name, &format!("puts \"a\"\n{exit}\nputs \"b\""));
        assert_eq!(
            result,
            (Some(status), "a\n".into(), String::new()),
            "{name}"
        );
    }
}

#[test]
fn exit_and_panic() {
    for (name, first, last) in [
        ("exit_then_panic", "exit 0", "1 / 0"),
        ("panic_then_exit", "1 / 0", "exit 0"),
        ("exit_wrong_code", "exit false", "2"),
    ] {
        let source = format!("puts \"a\"\nbegin\n  {first}\nfinally\n  {last}\nend");
        let (code, stdout, stderr) = run_source(name, &source);
        assert_eq!((code, stdout.as_str()), (Some(1), "a\n"), "{name}");
        assert!(stderr.contains("panic: "), "{stderr}");
    }
}

/// Вывод больше буфера дописывается до завершения.
#[test]
fn exit_keeps_long_output() {
    let source = "for n in 1..50_000\n  puts n\nend\nexit 3";
    let (code, stdout, stderr) = run_source("exit_long", source);
    assert_eq!((code, stderr.as_str()), (Some(3), ""));
    assert_eq!(stdout.lines().count(), 50_000);
    assert!(stdout.ends_with("\n50000\n"));
}

#[test]
fn runs_a_range_outside_of_a_loop() {
    let (code, stdout, _) = run_source("range", "x = 1..2\nputs x");
    assert_eq!((code, stdout.as_str()), (Some(0), "1..2\n"));
}

#[test]
fn runs_try_before_a_call() {
    let source = "x = try add(1, 2)\nputs x\ndef add(a : Int, b : Int) : Int\n  a + b\nend";
    let (code, stdout, _) = run_source("try", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "3\n"));
}

const FIND: &str = "error NotFound
  id : Int
  message : String = \"нет пользователя #{id}\"
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user#{id}\"
end
";

#[test]
fn uncaught_error_keeps_output_and_shows_place() {
    let text = ":6:3: NotFound: нет пользователя 7\n  raise NotFound.new(id: id) if id > 2\n  ^^^";
    for (name, last) in [
        ("uncaught", "puts try find(7)"),
        ("uncaught_block", "try [7].each { |id| try find(id) }"),
        ("uncaught_lambda", "f = ->() { try find(7) }\nf.call"),
    ] {
        let (code, stdout, stderr) = run_source(name, &format!("{FIND}puts \"a\"\n{last}"));
        assert_eq!(code, Some(1), "{name}");
        assert_eq!(stdout, "a\n", "{name}");
        assert!(stderr.contains(text), "{stderr}");
    }
}

#[test]
fn uncaught_error_without_a_message_is_named_once() {
    let source = "error Invalid\n  field : String\nend\nraise Invalid.new(field: \"name\")";
    let (code, _, stderr) = run_source("uncaught_name", source);
    assert_eq!(code, Some(1));
    assert!(stderr.contains(":4:1: Invalid\nraise Invalid"), "{stderr}");
}

#[test]
fn many_errors_in_a_loop() {
    let source = format!(
        "{FIND}count = 0
for i in 1..1_000_000
  begin
    try find(i + 2)
  rescue NotFound
    count += 1
  end
end
puts count"
    );
    let (code, stdout, _) = run_source("many_errors", &source);
    assert_eq!((code, stdout.as_str()), (Some(0), "1000000\n"));
}

#[test]
fn panic_keeps_output_and_shows_place() {
    let (code, stdout, stderr) = run_source("panic", "puts \"a\"\nputs 1 / 0");
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "a\n");
    assert!(stderr.contains(":2:6: panic: деление на ноль"), "{stderr}");
}

#[test]
fn finally_runs_before_the_program_stops() {
    for (name, code, place) in [
        (
            "finally_error",
            "raise NotFound.new(id: 7)",
            ":10:3: NotFound: нет пользователя 7\n  raise NotFound",
        ),
        (
            "finally_panic",
            "1 / 0",
            ":10:3: panic: деление на ноль\n  1 / 0",
        ),
    ] {
        let source = format!("{FIND}begin\n  {code}\nfinally\n  puts \"закрыли\"\nend\nputs 1");
        let (code, stdout, stderr) = run_source(name, &source);
        assert_eq!(code, Some(1), "{name}");
        assert_eq!(stdout, "закрыли\n", "{name}");
        assert!(stderr.contains(place), "{stderr}");
    }
}

/// Каждый проход уходит из `begin` по-своему.
#[test]
fn many_finally_in_a_loop() {
    let source = format!(
        "{FIND}count = 0
for i in 1..1_000_000
  begin
    begin
      next if i % 3 == 0
      try find(7) if i % 3 == 1
    finally
      count += 1
    end
  rescue NotFound
  end
end
puts count"
    );
    let (code, stdout, _) = run_source("many_finally", &source);
    assert_eq!((code, stdout.as_str()), (Some(0), "1000000\n"));
}

#[test]
fn endless_recursion_with_finally_is_a_panic() {
    let source = "class Counter
  writable count : Int = 0
end
def f(counter : Counter)
  f(counter)
finally
  counter.count += 1
end
f(Counter.new)";
    let (code, stdout, stderr) = run_source("finally_recursion", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":5:3: panic: слишком глубокая рекурсия"),
        "{stderr}"
    );
}

#[test]
fn endless_recursion_is_a_panic() {
    let (code, _, stderr) = run_source("recursion", "def f\n  f\nend\nf");
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains(":2:3: panic: слишком глубокая рекурсия"),
        "{stderr}"
    );
}

#[test]
fn endless_recursion_through_blocks_is_a_panic() {
    let source = "def f\n  [1].each { |n| f }\nend\nf";
    let (code, _, stderr) = run_source("block_recursion", source);
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains("panic: слишком глубокая рекурсия"),
        "{stderr}"
    );
}

#[test]
fn endless_recursion_through_a_lambda_is_a_panic() {
    let source = "f = ->() { 0 }\nf = ->() { f.call }\nf.call";
    let (code, _, stderr) = run_source("lambda_recursion", source);
    assert_eq!(code, Some(1));
    assert!(
        stderr.contains(":2:12: panic: слишком глубокая рекурсия"),
        "{stderr}"
    );
}

#[test]
fn deep_recursion_through_lazy_is_a_panic() {
    let source = "class Node
  tail : Node?
  lazy depth : Int = (tail?.depth ?? 0) + 1
end
node = Node.new(tail: nil)
for _ in 2..100_000
  node = Node.new(tail: node)
end
puts node.depth";
    let (code, stdout, stderr) = run_source("lazy_recursion", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains(":3:23: panic: слишком глубокая рекурсия"),
        "{stderr}"
    );
}

#[test]
fn long_chain_of_lambdas_does_not_crash() {
    let source = "def wrap(f : () -> Int) : (() -> Int)
  ->() { f.call }
end
f = ->() { 0 }
for _ in 1..1_000_000
  f = wrap(f)
end
puts \"конец\"";
    let (code, stdout, _) = run_source("lambda_chain", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "конец\n"));
}

#[test]
fn long_chain_of_objects_does_not_crash() {
    let source = "class Node
  prev : Node?
end
node = Node.new(prev: nil)
for _ in 1..1_000_000
  node = Node.new(prev: node)
end
puts \"конец\"";
    let (code, stdout, _) = run_source("object_chain", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "конец\n"));
}

#[test]
fn deeply_nested_array_does_not_crash() {
    let source = "a = [1]\nfor _ in 1..1_000_000\n  a = [a]\nend\nputs \"конец\"";
    let (code, stdout, _) = run_source("nested", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "конец\n"));
}

#[test]
fn very_long_expression_does_not_crash() {
    let mut code = "1".to_string();
    for _ in 0..100 {
        code = format!("({code}){}", " + 1".repeat(900));
    }
    let (status, stdout, _) = run_source("long", &format!("puts {code}"));
    assert_eq!((status, stdout.as_str()), (Some(0), "90001\n"));
}

#[test]
fn long_chain_of_variants_does_not_crash() {
    let source = "enum List
  empty
  more(rest : List)
end
list : List = :empty
for _ in 1..1_000_000
  list = List.more(list)
end
puts \"конец\"";
    let (code, stdout, _) = run_source("variant_chain", source);
    assert_eq!((code, stdout.as_str()), (Some(0), "конец\n"));
}

#[test]
fn failed_assert_stops_the_program() {
    let source = "puts \"a\"\nassert 1 == 2\nputs \"b\"";
    let (code, stdout, stderr) = run_source("failed_assert", source);
    assert_eq!((code, stdout.as_str()), (Some(1), "a\n"));
    assert!(stderr.contains(":2:8: assert не прошёл\n"), "{stderr}");
    assert!(
        stderr.ends_with("\nassert 1 == 2\n       ^^^^^^\n"),
        "{stderr}"
    );
}

#[test]
fn failed_assert_raises_stops_the_program() {
    let source = "error A\nend\nputs \"a\"\nassert_raises(A) do\n  1\nend\nputs \"b\"";
    let (code, stdout, stderr) = run_source("failed_assert_raises", source);
    assert_eq!((code, stdout.as_str()), (Some(1), "a\n"));
    assert!(
        stderr
            .contains(":4:1: assert_raises не прошёл\n  ждали:    A\n  получили: ошибки не было\n"),
        "{stderr}"
    );
    assert!(
        stderr.ends_with("\nassert_raises(A) do\n^^^^^^^^^^^^^^^^^^^\n"),
        "{stderr}"
    );
}

#[test]
fn exit_in_to_s_does_not_hide_a_failed_assert() {
    let source = "class A\n  def to_s : String\n    exit 0\n  end\nend\nassert A.new == A.new";
    let (code, _, stderr) = run_source("assert_and_exit", source);
    assert_eq!(code, Some(1));
    for part in ["assert не прошёл", "значения показать не получилось"]
    {
        assert!(stderr.contains(part), "{stderr}");
    }
}

#[test]
fn run_does_not_run_tests() {
    let source = "puts \"a\"\ntest \"b\" do\n  puts \"b\"\n  assert false\nend";
    let result = run_source("skips_tests", source);
    assert_eq!(result, (Some(0), "a\n".into(), String::new()));
}

#[test]
fn run_checks_tests() {
    let source = "puts \"a\"\ntest \"b\" do\n  assert addd(2, 3) == 5\nend";
    let (code, stdout, stderr) = run_source("typo_in_a_test", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains(":3:10: функции `addd` нет"), "{stderr}");
}

#[test]
fn run_skips_the_tests_of_the_example() {
    let out = dzyga_in_repo(&["run", "examples/tests.dzg"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap(), "комиссия 2\n");
    assert!(out.stderr.is_empty());
}

// Проект

/// Запускает команду из этой папки.
fn dzyga_in(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let stdout = String::from_utf8(out.stdout).unwrap();
    let stderr = String::from_utf8(out.stderr).unwrap();
    (out.status.code(), stdout, stderr)
}

#[test]
fn good_spinfile() {
    for (i, spinfile) in ["# Магазин\ndzyga \"0.1\"\n", "", "# пусто"]
        .iter()
        .enumerate()
    {
        let code = b"test \"a\" do\n  assert 1 == 2\nend\ndbg 1 + 1\nputs 1";
        let files = [("Spinfile", spinfile.as_bytes()), ("main.dzg", code)];
        let folder = save_project(&format!("good_spinfile_{i}"), &files);
        let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
        assert_eq!((code, stdout.as_str()), (Some(0), "1\n"), "{stderr}");
        assert_eq!(stderr, "main.dzg:4:1: 1 + 1 = 2\n");
        // `Spinfile` стоит на линейке раньше, но места в отчёте от этого не меняются.
        let (code, stdout, stderr) = dzyga_in(&folder, &["test", "main.dzg"]);
        assert_eq!((code, stderr.as_str()), (Some(1), ""));
        assert!(
            stdout.contains("1. a (main.dzg:1)\nmain.dzg:2:10: assert"),
            "{stdout}"
        );
    }
}

#[test]
fn error_in_spinfile() {
    let main = b"puts 1\ntest \"a\" do\nend";
    let files: [(&str, &[u8]); 2] = [
        ("shop/Spinfile", b"# \xD0\x9C\ndzyga \"0.2\"\n"),
        ("shop/bin/main.dzg", main),
    ];
    let folder = save_project("error_in_spinfile", &files);
    let full = folder.join("shop/bin/main.dzg");
    let full = full.to_str().unwrap();
    for command in ["run", "test"] {
        for (from, file, spinfile) in [
            ("", "shop/bin/main.dzg", "shop/Spinfile".to_string()),
            ("shop", "bin/main.dzg", "Spinfile".to_string()),
            ("shop/bin", "main.dzg", "../Spinfile".to_string()),
            ("", full, folder.join("shop/Spinfile").display().to_string()),
        ] {
            let (code, stdout, stderr) = dzyga_in(&folder.join(from), &[command, file]);
            assert_eq!((code, stdout.as_str()), (Some(1), ""), "{command} {file}");
            assert!(stderr.starts_with(&format!("{spinfile}:2:7: ")), "{stderr}");
            assert!(
                stderr.ends_with("\ndzyga \"0.2\"\n      ^^^^^\n"),
                "{stderr}"
            );
        }
    }
}

#[test]
fn spinfile_that_is_not_utf8() {
    let files: [(&str, &[u8]); 2] = [("Spinfile", b"# \xFF"), ("main.dzg", b"puts 1")];
    let folder = save_project("spinfile_not_utf8", &files);
    let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(
        stderr.contains("`Spinfile`") && stderr.contains("UTF-8"),
        "{stderr}"
    );
}

#[cfg(unix)]
#[test]
fn spinfile_that_cannot_be_read() {
    use std::os::unix::fs::PermissionsExt;

    let folder = save_project(
        "spinfile_closed",
        &[("Spinfile", b""), ("main.dzg", b"puts 1")],
    );
    let spinfile = folder.join("Spinfile");
    fs::set_permissions(&spinfile, fs::Permissions::from_mode(0o000)).unwrap();
    // Для root закрытых файлов нет.
    if fs::read(&spinfile).is_ok() {
        return;
    }
    let (code, stdout, stderr) = dzyga_in(&folder, &["run", "main.dzg"]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains("`Spinfile`: нет доступа"), "{stderr}");
}

/// Запускает `file` из папки `from` этого проекта.
fn run_in(folder: &Path, from: &str, file: &str) -> (Option<i32>, String, String) {
    dzyga_in(&folder.join(from), &["run", file])
}

/// Программа дошла до конца, поток ошибок пустой.
#[track_caller]
fn check_run(folder: &Path, file: &str, expected: &str) {
    let done = (Some(0), expected.to_string(), String::new());
    assert_eq!(run_in(folder, "", file), done);
}

/// Программа не началась, в потоке ошибок есть этот текст.
#[track_caller]
fn check_not_started(folder: &Path, file: &str, text: &str) {
    let (code, stdout, stderr) = run_in(folder, "", file);
    assert_eq!((code, stdout.as_str()), (Some(1), ""), "{stderr}");
    assert!(stderr.contains(text), "{stderr}");
}

const HELLO: &[u8] = "def hello : String\n  \"привет\"\nend".as_bytes();

#[test]
fn root_is_above_the_file() {
    let files: [(&str, &[u8]); 3] = [
        ("shop/Spinfile", b""),
        ("shop/text.dzg", HELLO),
        ("shop/bin/start.dzg", b"puts hello"),
    ];
    let folder = save_project("root_above", &files);
    check_run(&folder, "shop/bin/start.dzg", "привет\n");
}

/// Папка с тестами лежит внутри репозитория: `Spinfile` не должно быть и выше неё.
#[test]
fn file_without_a_project() {
    let folder = save_project("no_project", &[("a.dzg", b"puts hello"), ("b.dzg", HELLO)]);
    check_not_started(&folder, "a.dzg", "a.dzg:1:6: `hello` не знаю");
}

/// Подсказка для слов из Ruby есть и в других файлах проекта.
#[test]
fn words_of_ruby_in_a_project() {
    for (name, code, text) in [
        (
            "ruby_unless",
            "def hello\n  puts 1 unless true\nend",
            "lib.dzg:2:10: слова `unless` нет, пиши `if !(...)`",
        ),
        (
            "ruby_yield",
            "def hello\n  yield 1\nend",
            "lib.dzg:2:3: слова `yield` нет, возьми блок параметром `&block`",
        ),
    ] {
        let files: [(&str, &[u8]); 3] = [
            ("Spinfile", b""),
            ("lib.dzg", code.as_bytes()),
            ("main.dzg", b"hello()"),
        ];
        check_not_started(&save_project(name, &files), "main.dzg", text);
    }
}

#[test]
fn project_inside_a_project() {
    let files: [(&str, &[u8]); 5] = [
        ("shop/Spinfile", b""),
        ("shop/text.dzg", HELLO),
        ("shop/main.dzg", b"puts hello"),
        ("shop/tools/Spinfile", b""),
        ("shop/tools/a.dzg", b"puts hello"),
    ];
    let folder = save_project("project_inside", &files);
    check_not_started(&folder, "shop/tools/a.dzg", "shop/tools/a.dzg:1:6: `hello`");
    check_run(&folder, "shop/main.dzg", "привет\n");
}

#[cfg(unix)]
#[test]
fn links_in_a_project() {
    use std::os::unix::fs::symlink;

    let files: [(&str, &[u8]); 4] = [
        ("shop/Spinfile", b""),
        ("shop/lib/cart.dzg", b"class Cart\n  n : Int = 1\nend"),
        ("shop/main.dzg", b"puts Cart.new.n"),
        ("bin/readme.txt", b""),
    ];
    let folder = save_project("links", &files);
    let shop = fs::canonicalize(folder.join("shop")).unwrap();
    // Ссылка на файл проекта снаружи, на сам корень и второе имя файла внутри.
    symlink(shop.join("main.dzg"), folder.join("bin/shop.dzg")).unwrap();
    symlink(&shop, folder.join("shop/again")).unwrap();
    symlink(shop.join("lib/cart.dzg"), folder.join("shop/copy.dzg")).unwrap();
    check_run(&folder, "bin/shop.dzg", "1\n");
    check_run(&folder, "shop/main.dzg", "1\n");
}

#[test]
fn files_of_a_project() {
    let files: [(&str, &[u8]); 9] = [
        ("Spinfile", b""),
        ("lib/shop/cart.dzg", b"class Cart\n  n : Int = 1\nend"),
        ("main.dzg", b"puts Cart.new.n"),
        // Дальше то, что в проект не входит.
        (".old/a.dzg", b"("),
        (".b.dzg", b"("),
        ("tools/Spinfile", b""),
        ("tools/c.dzg", b"("),
        ("notes.txt", b"("),
        (".try.dzg", b"puts Cart.new.n + 1"),
    ];
    let folder = save_project("files_of_a_project", &files);
    check_run(&folder, "main.dzg", "1\n");
    // Скрытый файл входит, если запустили его самого, а команды `main.dzg` тогда лишние.
    check_not_started(&folder, ".try.dzg", "main.dzg:1:1: запущен `.try.dzg`");
    fs::write(folder.join("main.dzg"), "").unwrap();
    check_run(&folder, ".try.dzg", "2\n");
}

#[test]
fn syntax_errors_of_all_files() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("lib/b.dzg", b"def"),
        ("lib/a.dzg", b"\nx = ("),
        ("main.dzg", b"puts nothing"),
    ];
    let folder = save_project("syntax_errors", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let places = stderr.lines().filter(|line| line.contains(".dzg:"));
    let places: Vec<&str> = places.map(|line| line.split(':').next().unwrap()).collect();
    // Имена проверяем, когда все файлы разобраны.
    assert_eq!(places, ["lib/a.dzg", "lib/b.dzg"], "{stderr}");
}

#[test]
fn files_that_are_not_utf8() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"# \xFF"),
        ("lib/b.dzg", b"\xFF"),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("files_not_utf8", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(lines.len(), 2, "{stderr}");
    for (line, name) in lines.iter().zip(["`lib/a.dzg`", "`lib/b.dzg`"]) {
        assert!(line.contains(name) && line.contains("UTF-8"), "{stderr}");
    }
}

#[cfg(unix)]
#[test]
fn files_without_access() {
    use std::os::unix::fs::PermissionsExt;

    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def f\nend"),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("files_without_access", &files);
    for closed in ["lib/a.dzg", "lib"] {
        let path = folder.join(closed);
        let before = fs::metadata(&path).unwrap().permissions();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        // Для root закрытых файлов нет.
        let is_root = fs::read(folder.join("lib/a.dzg")).is_ok();
        let result = run_in(&folder, "", "main.dzg");
        // Сначала возвращаем права: иначе папку не удалить и в следующий раз.
        fs::set_permissions(&path, before).unwrap();
        if is_root {
            return;
        }
        let (code, stdout, stderr) = result;
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        assert!(
            stderr.contains(&format!("`{closed}`: нет доступа")),
            "{stderr}"
        );
    }
}

#[test]
fn panic_names_its_file() {
    let math = "# 1\n# 2\n# 3\n# 4\n# 5\ndef half(x : Int) : Int\n  10 / x\nend";
    let files = [
        ("shop/Spinfile", &b""[..]),
        ("shop/lib/math.dzg", math.as_bytes()),
        ("shop/main.dzg", b"puts half(0)"),
    ];
    let folder = save_project("panic_in_a_file", &files);
    let full = folder.join("shop/main.dzg");
    let full_math = folder.join("shop/lib/math.dzg").display().to_string();
    for (from, file, name) in [
        ("shop", "main.dzg", "lib/math.dzg"),
        ("shop/lib", "../main.dzg", "math.dzg"),
        ("", "shop/main.dzg", "shop/lib/math.dzg"),
        ("", full.to_str().unwrap(), &*full_math),
    ] {
        let (code, stdout, stderr) = run_in(&folder, from, file);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        let expected = format!("{name}:7:3: panic: деление на ноль\n  10 / x\n  ^^^^^^\n");
        assert_eq!(stderr, expected);
    }
}

#[test]
fn uncaught_error_dbg_and_warning_name_their_file() {
    let find = "error Lost\n  message : String = \"нет\"\nend\ndef find(id : Int) raises Lost\n  \
                dbg(id)\n  raise Lost\nend\ndef shadow\n  n = 1\n  for n in 1..2\n  end\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/find.dzg", find.as_bytes()),
        ("main.dzg", b"puts 1\ntry find(7)"),
    ];
    let folder = save_project("error_in_a_file", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), "1\n"));
    let first = stderr.lines().next().unwrap();
    assert!(
        first.starts_with("lib/find.dzg:10:3: предупреждение: "),
        "{stderr}"
    );
    let end = "lib/find.dzg:5:3: id = 7\nlib/find.dzg:6:3: Lost: нет\n  raise Lost\n  ^^^^^^^^^^\n";
    assert!(stderr.ends_with(end), "{stderr}");
}

#[test]
fn error_from_a_constant_looks_uncaught() {
    let a = "error Lost\n  message : String = \"нет\"\nend\ndef load : Int raises Lost\n  \
             raise Lost\nend\nA = try load()";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/a.dzg", a.as_bytes()),
        ("main.dzg", b"puts 1"),
    ];
    let folder = save_project("error_in_a_constant", &files);
    let (code, stdout, stderr) = run_in(&folder, "", "main.dzg");
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert_eq!(
        stderr,
        "lib/a.dzg:5:3: Lost: нет\n  raise Lost\n  ^^^^^^^^^^\n"
    );
}

#[test]
fn arguments_and_no_file_in_a_project() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def args : Array(String)\n  ARGS\nend"),
        ("main.dzg", b"puts args"),
    ];
    let folder = save_project("arguments_in_a_project", &files);
    let done = (Some(0), "[\"x\"]\n".to_string(), String::new());
    assert_eq!(dzyga_in(&folder, &["run", "main.dzg", "x"]), done);
    let (code, stdout, stderr) = dzyga_in(&folder, &["run"]);
    assert_eq!((code, stdout.as_str()), (Some(2), ""));
    assert!(stderr.contains("dzyga run [--watch] ФАЙЛ.dzg"), "{stderr}");
}

/// Программа из канала: настоящего файла у неё нет, проекта тоже.
#[cfg(unix)]
#[test]
fn program_from_the_input() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .args(["run", "/dev/stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input.write_all(b"puts 1").unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert_eq!((out.status.code(), &out.stdout[..]), (Some(0), &b"1\n"[..]));
}

// dzyga test

fn dzyga_in_repo(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .args(args)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .output()
        .unwrap()
}

/// Запускает тесты из временного файла `имя.dzg`. Вместо пути к нему в выводе `ФАЙЛ`.
fn test_source(name: &str, source: &str) -> (Option<i32>, String, String) {
    let path = save(name, source);
    let path = path.to_str().unwrap();
    let out = dzyga(&["test", path]);
    let text = |bytes| String::from_utf8(bytes).unwrap().replace(path, "ФАЙЛ");
    (out.status.code(), text(out.stdout), text(out.stderr))
}

/// Все тесты прошли, вывод и поток ошибок такие.
#[track_caller]
fn check_report(name: &str, source: &str, code: i32, expected: &str) {
    let result = test_source(name, source);
    assert_eq!(result, (Some(code), expected.into(), String::new()));
}

#[test]
fn tests_of_the_example() {
    let out = dzyga_in_repo(&["test", "examples/tests.dzg"]);
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let expected = fs::read(examples.join("tests.out")).unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout == expected, "вывод не совпал с .out");
    assert!(out.stderr.is_empty());
}

#[test]
fn all_tests_passed() {
    check_report(
        "test_passed",
        "puts \"старт\"\nexit 3\nLIMIT = 5\ntest \"a\" do\n  assert LIMIT == 5\nend\n\
         test \"b\" do\nend",
        0,
        "✓ a\n✓ b\n\nТестов: 2, все прошли\n",
    );
}

#[test]
fn no_tests() {
    for (name, source) in [
        ("test_nothing", ""),
        ("test_no_tests", "puts 1"),
        ("test_empty_group", "describe \"a\" do\n  let b = 1\nend"),
    ] {
        check_report(name, source, 0, "Тестов нет\n");
    }
}

#[test]
fn wrong_call_of_test() {
    let path = save("test_wrong_call", "test \"a\" do\n  puts 1\nend");
    let path = path.to_str().unwrap();
    for (args, problem) in [
        (&["test"][..], "не указан файл"),
        (&["test", path, "b.dzg"], "`b.dzg` лишний"),
        (&["test", "--native", path], "не понимаю `--native`"),
        (&["test", path, "--native"], "не понимаю `--native`"),
        (&["test", "--native"], "не понимаю `--native`"),
    ] {
        let out = dzyga(args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(problem), "{stderr}");
        assert!(stderr.contains("dzyga test [ФАЙЛ.dzg]"), "{stderr}");
    }
}

#[test]
fn help_names_test_but_not_the_hidden_command() {
    let help = String::from_utf8(dzyga(&["--help"]).stdout).unwrap();
    assert!(help.contains("dzyga test [ФАЙЛ.dzg]"), "{help}");
    assert!(help.contains("тесты всего проекта"), "{help}");
    assert!(help.contains("Корень проекта"), "{help}");
    assert!(!help.contains("__"), "{help}");
}

#[test]
fn file_with_tests_that_cannot_be_read() {
    for (file, problem) in [
        ("missing.dzg", "`missing.dzg`: такого файла нет"),
        (env!("CARGO_TARGET_TMPDIR"), "это папка"),
    ] {
        let out = dzyga(&["test", file]);
        assert_eq!(out.status.code(), Some(1));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains(problem), "{stderr}");
    }
}

#[test]
fn errors_before_the_tests() {
    // Ошибка в тексте, в разборе и в именах.
    for (name, code, place) in [
        ("test_text_error", "x = 'a'", ":5:7: "),
        ("test_parse_error", "puts 1 +", ":6:1: "),
        (
            "test_name_error",
            "assert addd(2, 3) == 5",
            ":5:10: функции `addd` нет",
        ),
    ] {
        let source = format!("test \"a\" do\n  puts 1\nend\ntest \"b\" do\n  {code}\nend");
        let (status, stdout, stderr) = test_source(name, &source);
        assert_eq!((status, stdout.as_str()), (Some(1), ""), "{name}");
        assert_eq!(stderr.matches(place).count(), 1, "{stderr}");
    }
}

#[test]
fn constant_from_a_variable_of_the_file() {
    let source = "base = 5\nLIMIT = base + 1\ntest \"a\" do\n  puts 1\nend";
    let (code, stdout, stderr) = test_source("test_base", source);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.contains(":2:9: `base` это переменная"), "{stderr}");
    let result = run_source("run_base", source);
    assert_eq!(result, (Some(0), String::new(), String::new()));
}

#[test]
fn warning_is_printed_once() {
    let source = "n = 10\nfor n in 1..2\nend\ntest \"a\" do\nend\ntest \"b\" do\nend";
    let (code, stdout, stderr) = test_source("test_warning", source);
    assert_eq!(code, Some(0));
    assert_eq!(stdout, "✓ a\n✓ b\n\nТестов: 2, все прошли\n");
    assert_eq!(stderr.matches("предупреждение").count(), 1, "{stderr}");
}

/// Первый тест заканчивается последним, но в отчёте он первый. Отчёт каждый раз один и тот же.
#[test]
fn report_is_in_file_order() {
    let source = "def slow\n  i = 0\n  while i < 300_000\n    i += 1\n  end\nend\n\
                  test \"долгий\" do\n  slow\n  puts \"готово\"\nend\n\
                  describe \"пустая\" do\n  context \"тоже\" do\n  end\nend\n\
                  describe \"a\" do\n  it \"1\" do\n  end\n  context \"b\" do\n    it \"2\" do\n    \
                  end\n  end\n  it \"3\" do\n  end\nend\n\
                  describe \"a\" do\n  context \"c\" do\n    it \"4\" do\n    end\n  end\nend\n\
                  test \"последний\" do\nend";
    let expected = "✓ долгий\n  | готово\na\n  ✓ 1\n  b\n    ✓ 2\n  ✓ 3\na\n  c\n    ✓ 4\n\
                    ✓ последний\n\nТестов: 6, все прошли\n";
    for _ in 0..3 {
        check_report("test_order", source, 0, expected);
    }
}

#[test]
fn failed_tests_are_explained_at_the_end() {
    let source = "def positive(n : Int)\n  puts \"проверка\"\n  assert n > 0\nend\n\
                  describe \"счёт\" do\n  after do\n    panic \"стоп\"\n  end\n\n  \
                  it \"снимает\" do\n    positive(-1)\n  end\nend\n\
                  test \"верный\" do\nend\ntest \"выход\" do\n  exit 0\nend";
    check_report(
        "test_failed",
        source,
        1,
        "счёт\n  ✗ снимает\n    | проверка\n✓ верный\n✗ выход\n\nУпали:\n\n\
         1. счёт снимает (ФАЙЛ:10)\n\
         ФАЙЛ:3:10: assert не прошёл\n  слева:  -1\n  справа: 0\n  assert n > 0\n         ^^^^^\n\
         ФАЙЛ:7:5: panic: стоп\n    panic \"стоп\"\n    ^^^^^^^^^^^^\n\n\
         2. выход (ФАЙЛ:16)\n\
         ФАЙЛ:17:3: тест вызвал exit 0\n  exit 0\n  ^^^^^^\n\n\
         Тестов: 3, упало: 2\n",
    );
}

#[test]
fn output_of_tests_is_not_mixed() {
    let test = |name: &str| {
        let code = format!("puts \"{name}1\"\n  puts \"{name}2\"\n  puts \"{name}3\"");
        format!("test \"{name}\" do\n  {code}\nend\n")
    };
    let names = ["a", "b", "c", "d", "e", "f"];
    let source: String = names.iter().map(|name| test(name)).collect();
    let expected = names.map(|name| format!("✓ {name}\n  | {name}1\n  | {name}2\n  | {name}3\n"));
    let expected = format!("{}\nТестов: 6, все прошли\n", expected.concat());
    check_report("test_output", &source, 0, &expected);
}

#[test]
fn puts_and_dbg_keep_the_order() {
    let source = "describe \"a\" do\n  it \"b\" do\n    puts \"a\"\n    dbg(1)\n    \
                  puts \"b\\n\", \"\"\n  end\nend";
    check_report(
        "test_dbg",
        source,
        0,
        "a\n  ✓ b\n    | a\n    | ФАЙЛ:4:5: 1 = 1\n    | b\n    | \n    | \n\n\
         Тестов: 1, все прошли\n",
    );
}

#[test]
fn long_output_is_cut() {
    let test = |name: &str, code: &str| format!("test \"{name}\" do\n  {code}\nend\n");
    let source = [
        test("много", "for n in 1..5000\n    puts n\n  end"),
        test("ровно", "for n in 1..1000\n    puts n\n  end"),
        // Одна строка в 3 мегабайта.
        test(
            "длинная",
            "text = \"яя\"\n  for _ in 1..20\n    text = \"#{text}#{text}\"\n  end\n  \
             puts \"a#{text}\"\n  puts 2",
        ),
    ];
    let (code, stdout, stderr) = test_source("test_long", &source.concat());
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    let numbers: String = (1..=1000).map(|n| format!("  | {n}\n")).collect();
    let cut = "  | ... дальше не показано\n";
    let start = format!("✓ много\n{numbers}{cut}✓ ровно\n{numbers}✓ длинная\n  | aяя");
    assert!(stdout.starts_with(&start));
    assert!(stdout.ends_with(&format!("я\n{cut}\nТестов: 3, все прошли\n")));
    assert!(stdout.len() < 1_200_000, "{}", stdout.len());
}

#[test]
fn tests_do_not_read_the_input() {
    let path = save(
        "test_input",
        "test \"a\" do\n  assert gets == nil && ARGS.empty?\nend",
    );
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("test")
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdin = child.0.stdin.take().unwrap();
    // Команда может закончиться раньше.
    let _ = stdin.write_all("Аня\n".as_bytes());
    let mut stdout = String::new();
    let mut from = child.0.stdout.take().unwrap();
    from.read_to_string(&mut stdout).unwrap();
    assert_eq!(stdout, "✓ a\n\nТестов: 1, все прошли\n");
}

#[test]
fn recursion_in_a_test() {
    let source = "def deep : Int\n  deep + 1\nend\ntest \"a\" do\n  puts deep\nend\n\
                  test \"b\" do\nend";
    let (code, stdout, stderr) = test_source("test_recursion", source);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    assert!(stdout.starts_with("✗ a\n✓ b\n"), "{stdout}");
    assert!(
        stdout.contains(":2:3: panic: слишком глубокая рекурсия"),
        "{stdout}"
    );
}

/// Все сценарии про 10 секунд сразу, чтобы ждать один раз.
#[test]
fn endless_tests_are_stopped() {
    let source = "describe \"вечный\" do\n  after do\n    puts \"убрали\"\n  end\n  \
                  it \"первый\" do\n    puts \"a\"\n    loop { }\n  finally\n    puts \"конец\"\n  \
                  end\nend\n\
                  describe \"второй\" do\n  after do\n    loop { puts 1 }\n  end\n  \
                  it \"печатает\" do\n    assert false\n  end\nend\n\
                  test \"верный\" do\nend";
    let start = Instant::now();
    let (code, stdout, stderr) = test_source("test_endless", source);
    let time = start.elapsed();
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    let ones = "    | 1\n".repeat(1000);
    let expected = format!(
        "вечный\n  ✗ первый\n    | a\nвторой\n  ✗ печатает\n{ones}    \
         | ... дальше не показано\n✓ верный\n\nУпали:\n\n\
         1. вечный первый (ФАЙЛ:5)\n\
         ФАЙЛ:5:6: тест не закончился за 10 секунд\n  it \"первый\" do\n     ^^^^^^^^\n\n\
         2. второй печатает (ФАЙЛ:16)\n\
         ФАЙЛ:17:12: assert не прошёл\n  получилось: false\n    assert false\n           ^^^^^\n\
         ФАЙЛ:16:6: тест не закончился за 10 секунд\n  it \"печатает\" do\n     ^^^^^^^^^^\n\n\
         Тестов: 3, упало: 2\n"
    );
    assert_eq!(stdout, expected);
    assert!(time >= Duration::from_secs(10), "{time:?}");
    if cores() > 1 {
        assert!(time < Duration::from_secs(19), "{time:?}");
    }
}

fn cores() -> usize {
    thread::available_parallelism().map_or(1, usize::from)
}

// Тесты проекта

/// `dzyga test` в этой папке, `args` идут после `test`.
fn test_in(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    dzyga_in(folder, &[&["test"], args].concat())
}

/// Отчёт такой, поток ошибок пустой.
#[track_caller]
fn check_tests(folder: &Path, args: &[&str], code: i32, expected: &str) {
    let done = (Some(code), expected.to_string(), String::new());
    assert_eq!(test_in(folder, args), done);
}

/// Команды из `examples/README.md`.
#[test]
fn example_with_a_project() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let folder = examples.join("project");
    let expected = |name: &str| fs::read_to_string(folder.join(name)).unwrap();
    let out = dzyga_in_repo(&["run", "examples/project/main.dzg"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stdout == expected("main.out").as_bytes(),
        "вывод не совпал с .out"
    );
    assert!(out.stderr.is_empty());
    check_tests(&folder, &[], 0, &expected("test.out"));
}

#[test]
fn tests_of_one_file_in_a_project() {
    let a = "describe \"a\" do\n  it \"1\" do\n    puts hello\n  end\nend\n\
             test \"упал\" do\n  assert hello == \"\"\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/text.dzg", HELLO),
        ("tests/a.dzg", a.as_bytes()),
        ("tests/b.dzg", b"test \"b\" do\nend"),
        ("tests/c.dzg", b""),
    ];
    let folder = save_project("one_file_of_tests", &files);
    let expected = "a\n  ✓ 1\n    | привет\n✗ упал\n\nУпали:\n\n1. упал (tests/a.dzg:6)\n\
                    tests/a.dzg:7:10: assert не прошёл\n  слева:  \"привет\"\n  справа: \"\"\n  разница: символ 1: \"п\" и ничего\n  \
                    assert hello == \"\"\n         ^^^^^^^^^^^\n\nТестов: 2, упало: 1\n";
    check_tests(&folder, &["tests/a.dzg"], 1, expected);
    // Второй файл стоит в программе после первого, номера его тестов начинаются не с нуля.
    let expected = "✓ b\n\nТестов: 1, все прошли\n";
    check_tests(&folder, &["tests/b.dzg"], 0, expected);
    check_tests(&folder.join("tests"), &["b.dzg"], 0, expected);
    check_tests(&folder, &["tests/c.dzg"], 0, "Тестов нет\n");
}

#[test]
fn commands_of_a_project_do_not_run_in_tests() {
    // `x` в двух файлах это разные переменные, в `main.dzg` её меняет лямбда.
    let main = "puts \"a\"\nx = 1\nadd = ->() { x += 1 }\nadd.call\nexit 3";
    let load = "x = \"b\"\nputs x\nloop { }";
    let files = [
        ("Spinfile", &b""[..]),
        ("main.dzg", main.as_bytes()),
        ("bin/load.dzg", load.as_bytes()),
        ("tests/a.dzg", b"test \"a\" do\n  puts 1\nend\nputs \"c\""),
    ];
    let folder = save_project("commands_and_tests", &files);
    let expected = "tests/a.dzg\n  ✓ a\n    | 1\n\nТестов: 1, все прошли\n";
    check_tests(&folder, &[], 0, expected);
    let expected = "✓ a\n  | 1\n\nТестов: 1, все прошли\n";
    check_tests(&folder, &["tests/a.dzg"], 0, expected);

    // Переменная из `bin/load.dzg` в `main.dzg` не видна.
    fs::write(folder.join("main.dzg"), "puts x").unwrap();
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.starts_with("main.dzg:1:6: `x` не знаю"), "{stderr}");
}

#[test]
fn error_in_another_file_stops_the_tests() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def f\n  helo\nend"),
        ("tests/a.dzg", b"test \"a\" do\n  puts 1\nend"),
    ];
    let folder = save_project("error_near_tests", &files);
    for args in [&["tests/a.dzg"][..], &[]] {
        let (code, stdout, stderr) = test_in(&folder, args);
        assert_eq!((code, stdout.as_str()), (Some(1), ""));
        assert!(stderr.starts_with("lib/a.dzg:2:3: `helo`"), "{stderr}");
    }
}

/// Все процессы работают с текстами, которые команда прочитала в начале.
#[test]
fn another_file_changes_during_the_tests() {
    let tests: String = (0..40)
        .map(|n| format!("test \"{n}\" do\n  slow\n  puts {n}\nend\n"))
        .collect();
    let tests = format!("test \"начало\" do\nend\n{tests}");
    let slow = SLOW.replace("500_000", "50_000");
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/slow.dzg", slow.as_bytes()),
        ("tests/a.dzg", tests.as_bytes()),
    ];
    let folder = save_project("changed_project", &files);
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("test")
        .current_dir(&folder)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut text = String::new();
    for _ in 0..2 {
        stdout.read_line(&mut text).unwrap();
    }
    fs::write(
        folder.join("lib/slow.dzg"),
        "def slow\n  panic \"новый\"\nend",
    )
    .unwrap();
    stdout.read_to_string(&mut text).unwrap();
    let expected: String = (0..40).map(|n| format!("  ✓ {n}\n    | {n}\n")).collect();
    let expected = format!("tests/a.dzg\n  ✓ начало\n{expected}\nТестов: 41, все прошли\n");
    assert_eq!(text, expected);
}

#[test]
fn own_assert_in_another_file() {
    let check = "def assert(x : Int)\n  puts \"своя #{x}\"\nend";
    let tests = "test \"проверка\" do\n  assert 1 == 1\nend\ntest \"вызов\" do\n  assert(5)\nend\n\
                 test \"упал\" do\n  assert 1 == 2\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/check.dzg", check.as_bytes()),
        ("tests/a.dzg", tests.as_bytes()),
    ];
    let folder = save_project("own_assert", &files);
    let (code, stdout, stderr) = test_in(&folder, &["tests/a.dzg"]);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    let start = "✓ проверка\n✓ вызов\n  | своя 5\n✗ упал\n";
    assert!(stdout.starts_with(start), "{stdout}");
    assert!(
        stdout.contains("tests/a.dzg:8:10: assert не прошёл"),
        "{stdout}"
    );
}

#[test]
fn constants_in_tests_of_a_project() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("main.dzg", b"MAX = 5\nputs MAX"),
        ("lib/a.dzg", b"LIMIT = MAX + 1"),
        ("tests/a.dzg", b"test \"a\" do\n  assert LIMIT == 6\nend"),
    ];
    let folder = save_project("constants_in_tests", &files);
    let expected = "tests/a.dzg\n  ✓ a\n\nТестов: 1, все прошли\n";
    check_tests(&folder, &[], 0, expected);

    // Проект из одного файла это тоже проект: константу ниже прочитать можно.
    let source =
        b"A = B + 1\nmodule M\n  C = A\nend\nB = 1\ntest \"a\" do\n  assert M::C == 2\nend";
    let folder = save_project(
        "constants_in_one_file",
        &[("Spinfile", b""), ("a.dzg", source)],
    );
    let expected = "✓ a\n\nТестов: 1, все прошли\n";
    check_tests(&folder, &["a.dzg"], 0, expected);
}

#[test]
fn constant_from_a_variable_in_a_project() {
    let source = "base = 5\nLIMIT = base + 1\ntest \"a\" do\n  puts 1\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("a.dzg", b"base = 1"),
        ("b.dzg", source.as_bytes()),
        // Здесь это не переменная файла, а опечатка.
        ("c.dzg", b"MAX = base"),
    ];
    let folder = save_project("constant_from_a_variable", &files);
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    let errors: Vec<&str> = stderr.lines().filter(|l| l.contains(".dzg:")).collect();
    assert_eq!(errors.len(), 2, "{stderr}");
    assert!(
        errors[0].starts_with("b.dzg:2:9: `base` это переменная"),
        "{stderr}"
    );
    assert!(
        errors[1].starts_with("c.dzg:1:7: `base` не знаю"),
        "{stderr}"
    );
}

#[test]
fn broken_constant_in_a_project_fails_every_test() {
    let files: [(&str, &[u8]); 4] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"\nLIMIT = 1 / 0"),
        ("tests/a.dzg", b"test \"a\" do\nend"),
        ("tests/b.dzg", b"test \"b\" do\nend"),
    ];
    let folder = save_project("broken_constant", &files);
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stderr.as_str()), (Some(1), ""));
    assert_eq!(
        stdout.matches("lib/a.dzg:2:9: panic").count(),
        2,
        "{stdout}"
    );
}

#[test]
fn tests_from_a_folder_inside_a_project() {
    let files: [(&str, &[u8]); 4] = [
        ("shop/Spinfile", b""),
        ("shop/lib/a.dzg", b"test \"a\" do\nend"),
        ("shop/tests/b.dzg", b"test \"b\" do\nend"),
        ("other.dzg", b"("),
    ];
    let folder = save_project("tests_from_a_folder", &files);
    let expected = "a.dzg\n  ✓ a\n../tests/b.dzg\n  ✓ b\n\nТестов: 2, все прошли\n";
    check_tests(&folder.join("shop/lib"), &[], 0, expected);
    // Выше корня проекта нет.
    let (code, stdout, stderr) = test_in(&folder, &[]);
    assert_eq!((code, stdout.as_str()), (Some(2), ""));
    assert!(stderr.contains("не указан файл"), "{stderr}");
}

#[test]
fn project_without_tests() {
    let files: [(&str, &[u8]); 2] = [("Spinfile", b""), ("main.dzg", b"puts 1")];
    let folder = save_project("project_without_tests", &files);
    check_tests(&folder, &[], 0, "Тестов нет\n");
    // И совсем без файлов.
    fs::remove_file(folder.join("main.dzg")).unwrap();
    check_tests(&folder, &[], 0, "Тестов нет\n");
}

#[test]
fn wrong_call_of_test_in_a_project() {
    let test = b"test \"a\" do\n  puts 1\nend";
    let files: [(&str, &[u8]); 3] = [("Spinfile", b""), ("a.dzg", test), ("b.dzg", b"")];
    let folder = save_project("wrong_call_in_a_project", &files);
    for args in [
        &["a.dzg", "b.dzg"][..],
        &["--native", "a.dzg"],
        &["--native"],
    ] {
        let (code, stdout, stderr) = test_in(&folder, args);
        assert_eq!((code, stdout.as_str()), (Some(2), ""), "{args:?}");
        assert!(stderr.contains("dzyga test [ФАЙЛ.dzg]"), "{stderr}");
    }
    for (file, problem) in [("missing.dzg", "такого файла нет"), (".", "это папка")]
    {
        let (code, stdout, stderr) = test_in(&folder, &[file]);
        assert_eq!((code, stdout.as_str()), (Some(1), ""), "{file}");
        assert!(stderr.contains(problem), "{stderr}");
    }
}

#[test]
fn error_in_spinfile_stops_the_tests() {
    let files: [(&str, &[u8]); 2] = [
        ("shop/Spinfile", b"#\ndzyga \"0.2\"\n"),
        ("shop/a.dzg", b"test \"a\" do\nend"),
    ];
    let folder = save_project("spinfile_and_tests", &files);
    let (code, stdout, stderr) = test_in(&folder.join("shop"), &[]);
    assert_eq!((code, stdout.as_str()), (Some(1), ""));
    assert!(stderr.starts_with("Spinfile:2:7: "), "{stderr}");
}

#[test]
fn report_of_a_project() {
    let test = "test \"складывает\" do\n  puts \"раз\\nдва\"\nend\n\
                describe \"счёт\" do\n  it \"пустой\" do\n    puts 1\n  end\nend";
    let second = "describe \"счёт\" do\n  it \"пустой\" do\n  end\n  context \"c\" do\n    \
                  it \"d\" do\n    end\n  end\nend\ntest \"складывает\" do\nend";
    let files = [
        ("Spinfile", &b""[..]),
        ("lib/empty.dzg", b"def f\nend"),
        ("tests/b.dzg", second.as_bytes()),
        ("tests/a.dzg", test.as_bytes()),
    ];
    let folder = save_project("report_of_a_project", &files);
    let expected = "tests/a.dzg\n  ✓ складывает\n    | раз\n    | два\n  счёт\n    ✓ пустой\n      \
                    | 1\ntests/b.dzg\n  счёт\n    ✓ пустой\n    c\n      ✓ d\n  ✓ складывает\n\n\
                    Тестов: 5, все прошли\n";
    for _ in 0..3 {
        check_tests(&folder, &[], 0, expected);
    }

    let two = b"test \"a\" do\nend";
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("tests/a.dzg", two),
        ("tests/b.dzg", two),
    ];
    let folder = save_project("two_files_with_tests", &files);
    let expected = "tests/a.dzg\n  ✓ a\ntests/b.dzg\n  ✓ a\n\nТестов: 2, все прошли\n";
    check_tests(&folder, &[], 0, expected);
}

#[test]
fn failure_in_another_file() {
    let files: [(&str, &[u8]); 3] = [
        ("Spinfile", b""),
        ("lib/a.dzg", b"def positive(n : Int)\n  assert n > 0\nend"),
        (
            "tests/a.dzg",
            b"describe \"a\" do\n  it \"b\" do\n  end\n  it \"c\" do\n    positive(-1)\n  end\nend",
        ),
    ];
    let folder = save_project("failure_in_a_file", &files);
    let expected = "tests/a.dzg\n  a\n    ✓ b\n    ✗ c\n\nУпали:\n\n1. a c (tests/a.dzg:4)\n\
                    lib/a.dzg:2:10: assert не прошёл\n  слева:  -1\n  справа: 0\n  assert n > 0\n         \
                    ^^^^^\n\nТестов: 2, упало: 1\n";
    check_tests(&folder, &[], 1, expected);
}

// Процессы с тестами

/// `dzyga test`, которую тест останавливает сам.
#[cfg(unix)]
fn start_tests(path: &Path) -> Running {
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("test")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    Running(child)
}

/// Смотрит снова и снова, пока не получится ответ.
#[cfg(unix)]
#[track_caller]
fn wait_for<T>(what: &str, look: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(start.elapsed() < LIMIT, "не дождались: {what}");
        thread::sleep(Duration::from_millis(10));
    }
}

const SLOW: &str = "def slow\n  i = 0\n  while i < 500_000\n    i += 1\n  end\nend\n";

#[cfg(unix)]
#[test]
fn killed_process_fails_only_its_test() {
    let source = format!(
        "{SLOW}test \"первый\" do\n  puts \"a\"\n  loop {{ }}\nend\ntest \"второй\" do\n  for _ in 1..4\n    slow\n  end\nend"
    );
    let path = save("test_killed", &source);
    let mut command = start_tests(&path);
    let id = command.0.id();
    // Второй процесс заканчивается сам, остаётся тот, что выполняет первый тест.
    if cores() > 1 {
        wait_for("двух процессов", || {
            (children(id).len() == 2).then_some(())
        });
    }
    let process = wait_for("одного процесса", || match children(id)[..] {
        [process] => Some(process),
        _ => None,
    });
    // Пусть успеет напечатать.
    thread::sleep(Duration::from_millis(1000));
    kill("KILL", process);
    let mut stdout = String::new();
    let mut from = command.0.stdout.take().unwrap();
    from.read_to_string(&mut stdout).unwrap();
    assert_eq!(command.0.wait().unwrap().code(), Some(1));
    let expected = "✗ первый\n  | a\n✓ второй\n\nУпали:\n\n1. первый (ФАЙЛ:7)\n\
                    ФАЙЛ:7:6: процесс с тестом остановился\ntest \"первый\" do\n     ^^^^^^^^\n\n\
                    Тестов: 2, упало: 1\n";
    assert_eq!(stdout.replace(path.to_str().unwrap(), "ФАЙЛ"), expected);
}

#[cfg(unix)]
#[test]
fn processes_end_with_the_command() {
    let path = save(
        "test_stopped",
        "test \"a\" do\n  loop { }\nend\ntest \"b\" do\n  loop { puts 1 }\nend",
    );
    // По одной: тесты живут 10 секунд, и последняя команда могла бы закончиться сама.
    for signal in ["KILL", "INT", "TERM"] {
        let mut command = start_tests(&path);
        let id = command.0.id();
        let need = cores().min(2);
        let ids = wait_for("процессов", || {
            let ids = children(id);
            (ids.len() == need).then_some(ids)
        });
        kill(signal, id);
        command.0.wait().unwrap();
        check_gone(&ids);
    }
}

#[cfg(unix)]
#[test]
fn closed_output_stops_the_tests() {
    let source = format!(
        "{SLOW}test \"a\" do\nend\ntest \"b\" do\n  slow\nend\ntest \"c\" do\n  loop {{ }}\nend"
    );
    let mut command = start_tests(&save("test_closed", &source));
    let mut stdout = BufReader::new(command.0.stdout.take().unwrap());
    let mut line = String::new();
    stdout.read_line(&mut line).unwrap();
    assert_eq!(line, "✓ a\n");
    drop(stdout);
    let ids = children(command.0.id());
    let mut stderr = String::new();
    let mut from = command.0.stderr.take().unwrap();
    from.read_to_string(&mut stderr).unwrap();
    assert!(stderr.contains("не получилось записать вывод"), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert_eq!(command.0.wait().unwrap().code(), Some(1));
    check_gone(&ids);
}

/// Все процессы работают с текстом, который команда прочитала в начале.
#[test]
fn file_changes_during_the_tests() {
    let tests: String = (0..40)
        .map(|n| format!("test \"{n}\" do\n  slow\n  puts {n}\nend\n"))
        .collect();
    let source = format!("{SLOW}test \"начало\" do\nend\n{tests}");
    let path = save("test_changed", &source.replace("500_000", "50_000"));
    let child = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .arg("test")
        .arg(&path)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut stdout = BufReader::new(child.0.stdout.take().unwrap());
    let mut text = String::new();
    stdout.read_line(&mut text).unwrap();
    fs::write(&path, "test \"другой\" do\n  assert false\nend").unwrap();
    stdout.read_to_string(&mut text).unwrap();
    let expected: String = (0..40).map(|n| format!("✓ {n}\n  | {n}\n")).collect();
    let expected = format!("✓ начало\n{expected}\nТестов: 41, все прошли\n");
    assert_eq!(text, expected);
}

/// Команда уже работает, а её файла больше нет. Файл с тестами это канал: пока в нём пусто,
/// команда ждёт.
#[cfg(unix)]
#[test]
fn process_that_cannot_be_started() {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let program = folder.join("dzyga_removed");
    let file = folder.join("test_pipe.dzg");
    let _ = fs::remove_file(&file);
    fs::copy(env!("CARGO_BIN_EXE_dzyga"), &program).unwrap();
    let made = Command::new("mkfifo").arg(&file).status().unwrap();
    assert!(made.success());
    let child = Command::new(&program)
        .arg("test")
        .arg(&file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    // Откроется, когда команда начнёт читать.
    let (send, opened) = mpsc::channel();
    let pipe = file.clone();
    thread::spawn(move || send.send(fs::OpenOptions::new().write(true).open(pipe)));
    let mut pipe = opened.recv_timeout(LIMIT).expect("файл не читают").unwrap();
    fs::remove_file(&program).unwrap();
    pipe.write_all(b"test \"a\" do\nend").unwrap();
    drop(pipe);
    let mut stderr = String::new();
    let mut from = child.0.stderr.take().unwrap();
    from.read_to_string(&mut stderr).unwrap();
    assert!(
        stderr.contains("не получилось запустить процесс с тестами"),
        "{stderr}"
    );
    assert_eq!(child.0.wait().unwrap().code(), Some(1));
    fs::remove_file(file).unwrap();
}
