use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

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

// dzyga run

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
        stderr.contains("dzyga run ФАЙЛ.dzg [АРГУМЕНТЫ]"),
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

/// Столько ждём программу, прежде чем решить, что она зависла.
const LIMIT: Duration = Duration::from_secs(30);

/// Останавливает программу, даже если тест упал.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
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
