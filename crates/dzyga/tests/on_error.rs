//! `on_error` in projects, in tests and in the console, and how the log shows the error that has
//! stopped the program.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::save_project;

const CALC: &str = "actor Calc
  def div(n : Int) : Int
    10 / n
  end
  def wrong : Int
    assert 1 == 2
    1
  end
end
";

/// Output, error stream and exit code.
fn dzyga(folder: &Path, args: &[&str], env: Option<&str>, input: &str) -> (String, String, i32) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    match env {
        Some(env) => command.env("DZYGA_ENV", env),
        None => command.env_remove("DZYGA_ENV"),
    };
    let mut process = command
        .args(args)
        .env("API_KEY", "abc123")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // The command could have ended without reading.
    let _ = process.stdin.take().unwrap().write_all(input.as_bytes());
    let out = process.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (
        text(out.stdout),
        text(out.stderr),
        out.status.code().unwrap(),
    )
}

fn run(name: &str, files: &[(&str, &str)], env: Option<&str>) -> (String, String, i32) {
    let files: Vec<_> = files
        .iter()
        .map(|(file, text)| (*file, text.as_bytes()))
        .collect();
    let folder = save_project(&format!("on_error_{name}"), &files);
    let main = if folder.join("app").exists() {
        "app"
    } else {
        "."
    };
    dzyga(&folder.join(main), &["run", "main.dzg"], env, "")
}

// Files

#[test]
fn in_another_file() {
    let handler = "on_error do |e, place|\n  puts \"told #{e.message} #{place}\"\nend\n";
    let files = [
        ("Spinfile", ""),
        ("lib/errors.dzg", handler),
        ("main.dzg", "1 / 0\n"),
    ];
    let (out, errors, code) = run("another_file", &files, None);
    assert_eq!(
        (&*out, code),
        ("told division by zero main.dzg:1:1\n", 1),
        "{errors}"
    );
}

/// The file with the constant is computed first, and no command of the program runs.
#[test]
fn constant_of_another_file() {
    let lib = "MAX = 1 / 0\non_error do |e, place|\n  puts \"told #{e.message} #{place}\"\nend\n";
    let files = [
        ("Spinfile", ""),
        ("lib/a.dzg", lib),
        ("main.dzg", "puts \"start\"\nputs MAX\n"),
    ];
    let (out, errors, code) = run("constant", &files, None);
    assert_eq!(
        (&*out, code),
        ("told division by zero lib/a.dzg:1:7\n", 1),
        "{errors}"
    );
}

#[test]
fn second_in_another_file() {
    let files = [
        ("Spinfile", ""),
        ("lib/a.dzg", "on_error do |e|\nend\n"),
        ("main.dzg", "puts 1\non_error do |e|\nend\n"),
    ];
    let (out, errors, code) = run("second", &files, None);
    assert_eq!((&*out, code), ("", 1));
    assert!(
        errors.contains("there can only be one `on_error`"),
        "{errors}"
    );
    assert!(errors.contains("lib/a.dzg:1"), "{errors}");
    assert!(errors.contains("main.dzg:2"), "{errors}");
}

#[test]
fn in_a_spin() {
    let files = [
        ("app/Spinfile", "spin \"http\", path: \"../http\"\n"),
        ("app/main.dzg", "puts 1\n"),
        ("http/Spinfile", ""),
        (
            "http/http.dzg",
            "module Http\nend\non_error do |e|\n  puts 1\nend\n",
        ),
    ];
    let (out, errors, code) = run("spin", &files, None);
    assert_eq!((&*out, code), ("", 1), "{errors}");
    assert!(
        errors.contains("http.dzg:3:1: a spin cannot have `on_error`"),
        "{errors}"
    );
}

// The log

#[test]
fn stop_in_json() {
    let record = "{\"level\":\"error\",\"text\":\"program stopped\",\"values\":{\"error\":\
                  \"ZeroDivisionError: division by zero\",\"at\":\"main.dzg:1:6\"}}\n";
    let main = "puts 1 / 0\n";
    let production = Some("production");
    let ran = run("json", &[("main.dzg", main)], production);
    assert_eq!(ran, (String::new(), record.into(), 1));
    let told = format!("{main}on_error do\n  Log.info(\"told\")\nend\n");
    let (_, errors, code) = run("json_told", &[("main.dzg", &told)], production);
    let log = format!("{record}{{\"level\":\"info\",\"text\":\"told\"}}\n");
    assert_eq!((errors, code), (log, 1));
}

#[test]
fn secret_in_the_error() {
    let main = "config App\n  secret api_key : String = env(\"API_KEY\")\nend\nerror Leak\n  \
                message : String\nend\nraise Leak.new(message: \"key #{App.api_key}\")\n";
    for handler in ["", "on_error do\nend\n"] {
        for env in [None, Some("production")] {
            let files = [("main.dzg", &*format!("{main}{handler}"))];
            let (_, errors, code) = run("secret", &files, env);
            assert_eq!(code, 1, "{errors}");
            assert!(errors.contains("key [hidden]"), "{errors}");
            assert!(!errors.contains("abc123"), "{errors}");
        }
    }
}

#[test]
fn error_before_the_run_in_production() {
    let files = [("main.dzg", "putz 1\n")];
    let (_, errors, _) = run("before", &files, Some("production"));
    assert!(errors.starts_with("main.dzg:1:1: "), "{errors}");
    assert_eq!(errors, run("before", &files, None).1);
}

// `dzyga test`

fn test(name: &str, tests: &str) -> (String, String, i32) {
    let source = format!(
        "{CALC}on_error do |e, place, actor|\n  puts \"told #{{actor ?? \"-\"}}\"\nend\n{tests}"
    );
    let folder = save_project(&format!("on_error_{name}"), &[("a.dzg", source.as_bytes())]);
    dzyga(&folder, &["test", "a.dzg"], None, "")
}

#[test]
fn fall_in_a_test() {
    let (out, errors, code) = test(
        "test",
        "test \"a\" do\n  calc = Calc.spawn\n  assert (calc.div(0) rescue 5) == 5\nend\n",
    );
    assert_eq!(code, 0, "{out}{errors}");
    assert_eq!(out.matches("told Calc").count(), 1, "{out}{errors}");
}

#[test]
fn failed_tests() {
    let (out, errors, code) = test(
        "failed",
        "test \"a\" do\n  1 / 0\nend\ntest \"b\" do\n  assert 1 == 2\nend\ntest \"c\" do\n  \
         Calc.spawn.wrong\nend\n",
    );
    assert_eq!(code, 1, "{out}{errors}");
    assert!(out.contains("failed: 3"), "{out}");
    assert!(!out.contains("told"), "{out}");
}

/// The fall is not caught, so the test fails, and `on_error` knows only about the fall. The message
/// that the test has sent before still comes to `after`.
#[test]
fn fall_that_fails_a_test() {
    let (out, errors, code) = test(
        "fall",
        "actor Note\n  n : Int = 0\n  def say(text : String)\n    puts text\n  end\nend\ndescribe \"a\" do\n  \
         let note = Note.spawn\n  after do\n    puts \"after\"\n  end\n  it \"a\" do\n    \
         note.async.say(\"note\")\n    Calc.spawn.div(0)\n  end\nend\n",
    );
    assert_eq!(code, 1, "{out}{errors}");
    assert_eq!(out.matches("told Calc").count(), 1, "{out}{errors}");
    assert_eq!(out.matches("told").count(), 1, "{out}{errors}");
    assert_eq!(out.matches("note\n").count(), 1, "{out}{errors}");
}

// The console

#[test]
fn in_the_console() {
    let folder = save_project("on_error_console", &[("a.txt", b"")]);
    let handler = |word: &str| format!("on_error do |e| puts \"{word}: #{{e.message}}\" end\n");
    let input = format!(
        "{CALC}calc = Calc.spawn\n{}calc.div(0)\n{}calc.div(0)\n1 / 0\n",
        handler("a"),
        handler("b")
    );
    let (out, errors, _) = dzyga(&folder, &["console"], None, &input);
    let told: Vec<&str> = out
        .lines()
        .filter(|line| line.contains(": division"))
        .collect();
    assert_eq!(
        told,
        ["a: division by zero", "b: division by zero"],
        "{out}\n{errors}"
    );
    assert_eq!(
        errors.matches("ActorDown: Calc is down").count(),
        2,
        "{errors}"
    );
    assert_eq!(errors.matches("ZeroDivisionError").count(), 1, "{errors}");
}

#[test]
fn project_in_the_console() {
    let lib = format!("{CALC}on_error do |e|\n  puts \"told #{{e.message}}\"\nend\n");
    let folder = save_project(
        "on_error_project",
        &[("Spinfile", b""), ("lib/a.dzg", lib.as_bytes())],
    );
    let input = "calc = Calc.spawn\ncalc.div(0) rescue 0\n";
    let (out, errors, code) = dzyga(&folder, &["console"], None, input);
    assert!(out.contains("told division by zero\n"), "{out}\n{errors}");
    assert_eq!(code, 0);
}

/// The body of its own `on_error` in `supervisor Root`.
fn root(body: &str) -> String {
    let word = if body.is_empty() {
        ""
    } else {
        "  on_error Calc do |e|\n    puts "
    };
    let end = if body.is_empty() { "" } else { "\n  end\n" };
    format!("supervisor Root\n{word}{body}{end}end\n")
}

#[test]
fn own_in_a_test() {
    let (out, errors, code) = test(
        "own_test",
        &format!(
            "{}test \"a\" do\n  calc = Calc.spawn\n  assert (calc.div(0) rescue 5) == 5\nend\n",
            root("\"own\"")
        ),
    );
    assert_eq!(code, 0, "{out}{errors}");
    assert_eq!(out.matches("own\n").count(), 1, "{out}");
    assert!(!out.contains("told"), "{out}");
}

#[test]
fn own_in_the_console() {
    let folder = save_project("on_error_own_console", &[("a.txt", b"")]);
    let mut input = format!("{CALC}calc = Calc.spawn\n");
    for body in ["\"a: #{e.message}\"", "\"b: #{e.message}\"", ""] {
        input += &format!("{}calc.div(0)\n", root(body));
    }
    let (out, errors, _) = dzyga(&folder, &["console"], None, &input);
    let told: Vec<&str> = out
        .lines()
        .filter(|line| line.contains(": division"))
        .collect();
    assert_eq!(
        told,
        ["a: division by zero", "b: division by zero"],
        "{out}\n{errors}"
    );
    assert_eq!(
        errors.matches("ActorDown: Calc is down").count(),
        3,
        "{errors}"
    );
}

/// The log hides a secret in every record, and `on_error` gets the error as it is.
#[test]
fn secret_in_a_lost_answer() {
    let main = "config App\n  secret api_key : String = env(\"API_KEY\")\nend\nmacro show(text)\n  \
                quote\n    puts $text\n  end\nend\nerror Leak\n  message : String\nend\nactor Calc\n  \
                n : Int = 0\n  def leak raises Leak\n    raise Leak.new(message: \"key \
                #{App.api_key}\")\n  end\n  def ready : Int\n    1\n  end\nend\nsupervisor Root\n  on_error Calc do |e|\n    \
                show(e.message.size)\n    raise e\n  end\nend\ncalc = Calc.spawn\ncalc.async.leak\ncalc.ready\nputs 1 / 0\n";
    for env in [None, Some("production")] {
        let (out, errors, code) = run("secret_lost", &[("main.dzg", main)], env);
        assert_eq!((&*out, code), ("10\n", 1), "{errors}");
        assert_eq!(errors.matches("key [hidden]").count(), 2, "{errors}");
        assert!(errors.contains("on_error failed"), "{errors}");
        assert!(!errors.contains("abc123"), "{errors}");
        assert_eq!(
            errors.contains("program stopped"),
            env.is_some(),
            "{errors}"
        );
    }
}
