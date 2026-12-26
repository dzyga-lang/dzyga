//! Environments, `.env` files and settings in every command. Each command gets its own variables, the
//! ones of the system do not matter.

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use common::*;

type Outcome = (Option<i32>, String, String);

/// Runs the command in this directory. `input` is for the console.
fn run_with(folder: &Path, args: &[&str], vars: &[(&str, &str)], input: &str) -> Outcome {
    let mut command = Command::new(env!("CARGO_BIN_EXE_dzyga"));
    for name in [
        "DZYGA_ENV",
        "A",
        "B",
        "C",
        "URL",
        "API_KEY",
        "CITY",
        "LEVEL",
    ] {
        command.env_remove(name);
    }
    let mut process = command
        .args(args)
        .envs(vars.iter().copied())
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
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn dzyga(folder: &Path, args: &[&str], vars: &[(&str, &str)]) -> Outcome {
    run_with(folder, args, vars, "")
}

/// The command ends well and prints this.
#[track_caller]
fn prints(folder: &Path, args: &[&str], vars: &[(&str, &str)], expected: &str) {
    let done = dzyga(folder, args, vars);
    assert_eq!(done, (Some(0), expected.into(), String::new()), "{args:?}");
}

/// The command prints nothing and ends with an error with these words.
#[track_caller]
fn fails(folder: &Path, args: &[&str], vars: &[(&str, &str)], words: &[&str]) -> String {
    let (code, out, errors) = dzyga(folder, args, vars);
    assert_eq!((code, &*out), (Some(1), ""), "{args:?}: {errors}");
    for word in words {
        assert!(errors.contains(word), "no {word:?}: {errors}");
    }
    errors
}

fn save(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
    let files = files.iter().map(|(name, text)| (*name, text.as_bytes()));
    save_project(&format!("config_{name}"), &files.collect::<Vec<_>>())
}

const RUN: &[&str] = &["run", "main.dzg"];
const STAGING: &str = "environments :development, :test, :staging, :production\n";
const URL: &str = "config App\n  url : String = env(\"URL\")\nend\n";

// Environments

#[test]
fn environment_of_a_command() {
    let test = "test \"a\" do\n  puts Dzyga.env\n  assert Dzyga.env == :test\nend\n";
    let folder = save(
        "command",
        &[("main.dzg", &format!("puts Dzyga.env\n{test}"))],
    );
    prints(&folder, RUN, &[], "development\n");
    let (code, out, errors) = dzyga(&folder, &["test", "main.dzg"], &[]);
    assert_eq!(code, Some(0), "{out}{errors}");
    let (code, out, _) = run_with(&folder, &["console"], &[], "Dzyga.env\n");
    assert_eq!((code, &*out), (Some(0), "=> :development\n"));
}

#[test]
fn environment_from_the_variable() {
    let source = "puts Dzyga.env\nputs App.size\nconfig App\n  size : Int = 20\n  on :test, :staging\n    \
                  size = 5\n  end\nend";
    let folder = save("variable", &[("Spinfile", STAGING), ("main.dzg", source)]);
    prints(&folder, RUN, &[("DZYGA_ENV", "staging")], "staging\n5\n");
    prints(&folder, RUN, &[], "development\n20\n");
}

#[test]
fn unknown_environment() {
    let source = "puts 1\ntest \"a\" do\n  puts 2\nend";
    let folder = save("unknown", &[("Spinfile", STAGING), ("main.dzg", source)]);
    let words = &[
        "`DZYGA_ENV`",
        "`stagin`",
        "`development`, `test`, `staging`, `production`",
    ];
    for args in [RUN, &["test"], &["test", "main.dzg"], &["console"]] {
        fails(&folder, args, &[("DZYGA_ENV", "stagin")], words);
    }
    fails(&folder, RUN, &[("DZYGA_ENV", "")], &["`DZYGA_ENV`"]);
}

#[test]
fn unknown_environment_in_on() {
    let source = "config App\n  size : Int = 20\n  on :stagin\n    size = 5\n  end\nend";
    let folder = save("on", &[("Spinfile", STAGING), ("main.dzg", source)]);
    let words = &["main.dzg:3:6", "`:stagin`", "`:staging`"];
    fails(&folder, RUN, &[], words);
    fails(&folder, &["check"], &[], words);
}

// `.env` files

const VARS: &str = "[\"A\", \"B\", \"C\"].each { |name| puts ENV[name] ?? \"none\" }\n";

#[test]
fn order_of_files() {
    let test =
        "test \"a\" do\n  assert ENV[\"B\"] == \"test\"\n  assert ENV[\"C\"] == \"all\"\nend\n";
    let folder = save(
        "order",
        &[
            ("Spinfile", ""),
            ("main.dzg", &format!("{VARS}{test}")),
            ("lib/a.dzg", ""),
            (".env", "A=all\nB=all\nC=all\nDZYGA_ENV=production\n"),
            (".env.development", "A=own\nB=own\n"),
            (".env.test", "B=test\n"),
        ],
    );
    prints(&folder, RUN, &[("A", "system")], "system\nown\nall\n");
    let (code, out, errors) = dzyga(&folder, &["test"], &[]);
    assert_eq!(code, Some(0), "{out}{errors}");
    prints(
        &folder.join("lib"),
        &["run", "../main.dzg"],
        &[],
        "own\nown\nall\n",
    );
    let (_, out, _) = run_with(&folder, &["console"], &[], "ENV[\"B\"]\n");
    assert_eq!(out, "=> \"own\"\n");
}

#[test]
fn file_in_a_directory_of_the_project() {
    let folder = save(
        "nested",
        &[("Spinfile", ""), (".env", "A=1"), ("lib/a.dzg", VARS)],
    );
    prints(
        &folder.join("lib"),
        &["run", "a.dzg"],
        &[],
        "1\nnone\nnone\n",
    );
}

#[test]
fn env_without_a_project() {
    let folder = save(
        "alone",
        &[("a/main.dzg", VARS), ("a/.env", "A=1"), (".env", "B=1")],
    );
    prints(&folder, &["run", "a/main.dzg"], &[], "1\nnone\nnone\n");
}

#[test]
fn directory_is_not_a_file() {
    let folder = save("directory", &[("main.dzg", VARS), (".env/a", "A=1")]);
    prints(&folder, RUN, &[], "none\nnone\nnone\n");
}

#[test]
fn env_is_stronger_than_on() {
    let source = "config App\n  url : String = env(\"URL\")\n  on :development\n    url = \"local\"\n  end\nend\n\
                  puts App.url";
    let folder = save("stronger", &[("main.dzg", source), (".env", "URL=file")]);
    prints(&folder, RUN, &[], "file\n");
}

#[test]
fn values_in_env() {
    let source = "[\"A\", \"B\", \"C\", \"D\", \"E\"].each { |name| puts ENV[name] ?? \"none\" }";
    let env = "A=1 # one\nexport B = two words\nC=\"x\\ny # z\"\nD='$A\\n'\nE=\n";
    let folder = save("values", &[("main.dzg", source), (".env", env)]);
    prints(&folder, RUN, &[], "1\ntwo words\nx\ny # z\n$A\\n\n\n");
}

#[test]
fn wrong_env_file() {
    for (i, line) in ["API_KEY abc", "=abc", "A=\"abc", "A=\"abc\" d"]
        .iter()
        .enumerate()
    {
        let env = format!("B=1\n{line}\n");
        let folder = save(
            &format!("wrong_{i}"),
            &[("main.dzg", "puts 1"), (".env", &env)],
        );
        let errors = fails(&folder, RUN, &[], &[".env:2: "]);
        assert!(!errors.contains("abc"), "{errors}");
    }
    let folder = save("twice", &[("main.dzg", "puts 1"), (".env", "A=1\n\nA=2")]);
    fails(&folder, RUN, &[], &[".env:3: ", "`A`"]);
    let files: &[(&str, &[u8])] = &[("main.dzg", b"puts 1"), (".env", b"A=\xFF")];
    let folder = save_project("config_bytes", files);
    fails(&folder, RUN, &[], &[".env:1: ", "UTF-8"]);
}

// Settings

#[test]
fn everything_wrong_is_told_at_once() {
    let source = "puts 1\nconfig App\n  url : String = env(\"URL\")\n  secret api_key : String = \
                  env(\"API_KEY\")\nend";
    let folder = save("all", &[("main.dzg", source)]);
    let places = &[
        "main.dzg:3:3: ",
        "main.dzg:4:10: ",
        "`URL`",
        "`API_KEY`",
        "`development`",
    ];
    let errors = fails(&folder, RUN, &[], places);
    assert_eq!(errors.matches("main.dzg:").count(), 2, "{errors}");
    prints(&folder, RUN, &[("URL", "a"), ("API_KEY", "b")], "1\n");
}

#[test]
fn settings_of_the_whole_project() {
    let files = &[
        ("Spinfile", ""),
        ("main.dzg", "puts 1"),
        ("lib/app.dzg", URL),
        (
            "tests/a.dzg",
            "test \"a\" do\n  puts App.url\nend\ntest \"b\" do\nend",
        ),
    ];
    let folder = save("project", files);
    fails(&folder, RUN, &[], &["lib/app.dzg:2:3: ", "`URL`"]);
    let errors = fails(
        &folder,
        &["test"],
        &[],
        &["lib/app.dzg:2:3: ", "`URL`", "`test`"],
    );
    assert_eq!(errors.matches("lib/app.dzg").count(), 1, "{errors}");
    fails(&folder, &["console"], &[], &["lib/app.dzg:2:3: ", "`URL`"]);
    prints(&folder, &["check"], &[], "");
    let (code, out, errors) = dzyga(&folder, &["test"], &[("URL", "db")]);
    assert_eq!((code, &*errors), (Some(0), ""), "{out}");
}

#[test]
fn config_in_another_file() {
    let app = "config App\n  page_size : Int = 20\nend";
    let files = &[
        ("Spinfile", ""),
        ("lib/app.dzg", app),
        ("main.dzg", "puts App.page_size"),
    ];
    let folder = save("other_file", files);
    prints(&folder, RUN, &[], "20\n");
    let (_, out, _) = run_with(&folder, &["console"], &[], "App.page_size\n");
    assert_eq!(out, "=> 20\n");
    let (_, out, errors) = run_with(
        &folder,
        &["console"],
        &[],
        "config Own\n  a : Int = 1\nend\n",
    );
    assert_eq!(out, "");
    assert!(
        errors.starts_with("(console 1):1:8: ") && errors.contains("file"),
        "{errors}"
    );
}

#[test]
fn json_log() {
    let folder = save("log", &[("main.dzg", "Log.info(\"paid\", sum: 100)")]);
    let log = |vars| dzyga(&folder, RUN, vars).2;
    assert_eq!(log(&[]), "[info] paid sum=100\n");
    let json = "{\"level\":\"info\",\"text\":\"paid\",\"values\":{\"sum\":100}}\n";
    assert_eq!(log(&[("DZYGA_ENV", "production")]), json);
}

// Macros

#[test]
fn settings_in_a_macro() {
    let app = "config App\n  page_size : Int = 20\nend\n";
    for (i, code) in ["ENV[\"A\"]", "App.page_size", "Dzyga.env"]
        .iter()
        .enumerate()
    {
        let source =
            format!("{app}macro show\n  x = {code}\n  quote\n    puts 1\n  end\nend\nshow\n");
        let folder = save(&format!("macro_{i}"), &[("main.dzg", &source)]);
        fails(&folder, RUN, &[], &["main.dzg:5:7: "]);
    }
    let source = format!(
        "{app}macro show\n  quote\n    puts App.page_size\n    puts Dzyga.env\n    puts ENV[\"CITY\"] ?? \
         \"none\"\n  end\nend\nshow\n"
    );
    let folder = save("quote", &[("main.dzg", &source)]);
    prints(&folder, RUN, &[], "20\ndevelopment\nnone\n");
}

// `dzyga config`

const SHOP: &str = "enum LogLevel\n  debug\n  info\nend\nconfig App\n  url : String = env(\"URL\")\n  \
                    level : LogLevel = env(\"LEVEL\", default: :info)\n  page_size : Int = 20\n  \
                    per_hour : Int = 100\n  on :staging\n    page_size = 5\n  end\nend\nputs \"started\"\n";

#[test]
fn sources_of_values() {
    let files = &[
        ("Spinfile", STAGING),
        ("main.dzg", SHOP),
        (".env.staging", "LEVEL=debug"),
    ];
    let folder = save("sources", files);
    for args in [
        &["config", "--env", "staging", "main.dzg"][..],
        &["config", "--env", "staging"],
    ] {
        prints(
            &folder,
            args,
            &[("URL", "db")],
            "environment: staging\nApp.url = \"db\" (URL from the system)\nApp.level = debug (LEVEL \
             from .env.staging)\nApp.page_size = 5 (on :staging)\nApp.per_hour = 100 (default)\n",
        );
    }
    prints(
        &folder,
        &["config", "main.dzg"],
        &[("URL", "db")],
        "environment: development\nApp.url = \"db\" (URL from the system)\nApp.level = info (default, \
         LEVEL is not set)\nApp.page_size = 20 (default)\nApp.per_hour = 100 (default)\n",
    );
    let words = &["main.dzg:6:3: ", "`URL`"];
    let (code, out, errors) = dzyga(&folder, &["config", "main.dzg"], &[]);
    assert_eq!(code, Some(1));
    assert!(out.contains("App.url has no value (URL)\n"), "{out}");
    assert!(out.contains("App.page_size = 20 (default)\n"), "{out}");
    assert!(words.iter().all(|word| errors.contains(word)), "{errors}");
}

#[test]
fn full_names_and_secrets() {
    let source = "config MainDb, prefix: \"MAIN_DB_\"\n  url : String = env(\"URL\")\n  secret api_key : \
                  String = env(\"API_KEY\")\nend";
    let folder = save("names", &[("main.dzg", source)]);
    prints(
        &folder,
        &["config", "main.dzg"],
        &[("MAIN_DB_URL", "db"), ("MAIN_DB_API_KEY", "abc")],
        "environment: development\nMainDb.url = \"db\" (MAIN_DB_URL from the system)\nMainDb.api_key = \
         [hidden] (MAIN_DB_API_KEY from the system)\n",
    );
}

#[test]
fn program_without_settings() {
    let folder = save("nothing", &[("main.dzg", "puts 1")]);
    let out = "environment: development\nThere is no `config` in the program\n";
    prints(&folder, &["config", "main.dzg"], &[], out);
}

#[test]
fn environment_of_the_config_command() {
    let folder = save(
        "env_option",
        &[("Spinfile", STAGING), ("main.dzg", "puts 1")],
    );
    for (args, vars, name) in [
        (&["config"][..], &[][..], "development"),
        (&["config"], &[("DZYGA_ENV", "test")], "test"),
        (
            &["config", "--env", "staging"],
            &[("DZYGA_ENV", "test")],
            "staging",
        ),
    ] {
        let (code, out, _) = dzyga(&folder, args, vars);
        assert_eq!(code, Some(0));
        assert!(out.starts_with(&format!("environment: {name}\n")), "{out}");
    }
    let words = &["`--env`", "`stagin`", "`staging`"];
    fails(&folder, &["config", "--env", "stagin"], &[], words);
    for args in [
        &["config", "--env"][..],
        &["config", "--env", "--x"],
        &["config", "--x"],
    ] {
        let (code, _, errors) = dzyga(&folder, args, &[]);
        assert_eq!(code, Some(2), "{args:?}");
        assert!(errors.contains("Usage"), "{errors}");
    }
}

#[test]
fn second_name_of_a_type() {
    let source = "type Port = Int\nconfig App\n  port : Port = env(\"PORT\", default: 80)\nend\n\
                  puts App.port\n";
    let folder = save("type_name", &[("main.dzg", source)]);
    prints(&folder, RUN, &[], "80\n");
    prints(&folder, RUN, &[("PORT", "81")], "81\n");
}
