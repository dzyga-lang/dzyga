use std::fs;
use std::path::Path;
use std::process::{Command, Output};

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

/// Запускает программу из временного файла `имя.dzg`.
fn run_source(name: &str, source: &str) -> (Option<i32>, String, String) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.dzg"));
    fs::write(&path, source).unwrap();
    let out = dzyga(&["run", path.to_str().unwrap()]);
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

#[test]
fn runs_empty_file() {
    let nothing = (Some(0), String::new(), String::new());
    assert_eq!(run_source("empty", ""), nothing);
    assert_eq!(run_source("comment", "# пусто\n"), nothing);
}

#[test]
fn run_needs_exactly_one_file() {
    for args in [&["run"][..], &["run", "a.dzg", "b.dzg"]] {
        let out = dzyga(args);
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(stderr.contains("dzyga run ФАЙЛ.dzg"), "{stderr}");
    }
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
    let (code, stdout, stderr) = run_source("exit", "puts 1\nexit 1");
    assert_eq!(code, Some(1));
    assert_eq!(stdout, "");
    assert!(stderr.contains(":2:1: пока не умею `exit`"), "{stderr}");
    assert!(stderr.ends_with("\n^^^^^^\n"), "{stderr}");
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
