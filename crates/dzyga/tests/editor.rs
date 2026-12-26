//! `dzyga console` in a terminal: typing, history, Tab and Ctrl+C.
#![cfg(unix)]

mod common;

use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use common::save_project;
use common::terminal::{Terminal, dzyga};

const CTRL_C: &str = "\x03";
const CTRL_D: &str = "\x04";
const CTRL_R: &str = "\x12";
const UP: &str = "\x1b[A";
const DOWN: &str = "\x1b[B";
const RIGHT: &str = "\x1b[C";
const HOME: &str = "\x1b[H";
/// The editor writes this when it starts to wait for keys.
const PASTE_ON: &str = "\x1b[?2004h";
const BACKSPACE: &str = "\x7f";

/// An empty folder, it is also the home folder.
fn folder(name: &str) -> PathBuf {
    let folder = save_project(name, &[]);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// The console that is waiting for the first input.
fn open(name: &str) -> Terminal {
    open_in(&folder(name))
}

fn open_in(folder: &Path) -> Terminal {
    let terminal = Terminal::console(folder);
    terminal.ends("dzyga 1>");
    terminal
}

/// Types the text and waits for what a person sees at the end.
#[track_caller]
fn check(terminal: &mut Terminal, keys: &str, end: &str) {
    terminal.press(keys);
    terminal.ends(end);
}

/// Drops what is typed. What comes together with Ctrl+C is dropped too, so waits for the prompt.
#[track_caller]
fn cancel(terminal: &mut Terminal) {
    terminal.press(CTRL_C);
    terminal.ends(">");
}

/// Closes the console, it has to end well.
#[track_caller]
fn close(mut terminal: Terminal) {
    terminal.press(CTRL_D);
    assert_eq!(terminal.status().code(), Some(0), "{}", terminal.screen());
}

// Without the editor

#[test]
fn simple_terminal() {
    let folder = folder("editor_simple");
    let mut terminal = Terminal::start(dzyga(&folder, &["console"]).env("TERM", "dumb"));
    terminal.next("dzyga 1> ");
    terminal.press("def f\n");
    terminal.next("dzyga 1* ");
    terminal.press("end\n");
    terminal.next("dzyga 2> ");
    assert!(!terminal.raw().contains(&0x1b));
    terminal.press(CTRL_D);
    assert_eq!(terminal.status().code(), Some(0));
    assert!(!folder.join(".dzyga_history").exists());
}

#[test]
fn ctrl_c_in_a_simple_terminal() {
    let folder = folder("editor_simple_stop");
    let mut terminal = Terminal::start(dzyga(&folder, &["console"]).env("TERM", "dumb"));
    terminal.next("dzyga 1> ");
    terminal.press(CTRL_C);
    assert!(!terminal.status().success());
}

#[test]
fn input_from_a_pipe() {
    let folder = folder("editor_pipe");
    let input = folder.join("input");
    fs::write(&input, "x = 1\nx + 1\n").unwrap();
    let mut command = dzyga(&folder, &["console"]);
    let out = command.stdin(File::open(input).unwrap()).output().unwrap();
    assert_eq!(out.stdout, b"=> 1\n=> 2\n");
    assert_eq!(out.stderr, b"");
    assert!(!folder.join(".dzyga_history").exists());
}

#[test]
fn output_to_a_file() {
    let folder = folder("editor_output");
    let out = File::create(folder.join("out.txt")).unwrap();
    let mut terminal = Terminal::start_with(&mut dzyga(&folder, &["console"]), Some(out));
    terminal.ends("dzyga 1>");
    check(&mut terminal, "1 + 2\r", "dzyga 1> 1 + 2\ndzyga 2>");
    close(terminal);
    assert_eq!(fs::read(folder.join("out.txt")).unwrap(), b"=> 3\n");
}

// Typing

#[test]
fn fix_the_beginning() {
    let mut terminal = open("editor_beginning");
    let end = "dzyga 1> puts 1\n1\n=> nil\ndzyga 2>";
    check(&mut terminal, &format!("uts 1{HOME}p\r"), end);
    close(terminal);
}

#[test]
fn fix_the_line_above() {
    let mut terminal = open("editor_line_above");
    check(&mut terminal, "def f : Int\r1\r", "def f : Int\n  1\n");
    let keys = format!("{UP}{RIGHT}{BACKSPACE}2{DOWN}end\rf\r");
    terminal.press(&keys);
    terminal.ends("def f : Int\n  2\nend\ndzyga 2> f\n=> 2\ndzyga 3>");
    close(terminal);
}

#[test]
fn paste() {
    let mut terminal = open("editor_paste");
    let code = "def f : Int\n  1\nend";
    let pasted = format!("\x1b[200~{code}\x1b[201~");
    check(&mut terminal, &pasted, &format!("dzyga 1> {code}"));
    let end = format!("dzyga 1> {code}\ndzyga 2> f\n=> 1\ndzyga 3>");
    check(&mut terminal, "\rf\r", &end);
    close(terminal);
}

#[test]
fn typed_ahead() {
    let mut terminal = open("editor_ahead");
    terminal.press("(1..300_000).map { |i| i * 2 }.size\r");
    terminal.press("1\r2\r");
    terminal.ends("=> 1\ndzyga 3> 2\n=> 2\ndzyga 4>");
    close(terminal);
}

#[test]
fn prompts() {
    let mut terminal = open("editor_prompts");
    let end = "dzyga 1> x = 1\n=> 1\ndzyga 2>\ndzyga 2> def f\nend\ndzyga 3> 1\n=> 1\ndzyga 4>";
    check(&mut terminal, "x = 1\r\rdef f\rend\r1\r", end);
    close(terminal);
}

#[test]
fn end_of_the_console() {
    let mut terminal = open("editor_end");
    // On text it only removes the letter under the cursor.
    let keys = format!("def f{CTRL_D}\r{CTRL_D}end\r1\r");
    check(
        &mut terminal,
        &keys,
        "def f\nend\ndzyga 2> 1\n=> 1\ndzyga 3>",
    );
    terminal.press(CTRL_D);
    assert_eq!(terminal.status().code(), Some(0));
    assert!(
        terminal.screen().ends_with("dzyga 3>\n"),
        "{}",
        terminal.screen()
    );

    let mut terminal = open("editor_exit");
    terminal.press("exit 3\r");
    assert_eq!(terminal.status().code(), Some(3));
}

// `gets`

#[test]
fn gets_typed_ahead() {
    let mut terminal = open("editor_gets_ahead");
    check(
        &mut terminal,
        "gets\rAnya\r1\r",
        "=> \"Anya\"\ndzyga 2> 1\n=> 1\ndzyga 3>",
    );
    close(terminal);
}

#[test]
fn ctrl_d_in_gets() {
    let mut terminal = open("editor_gets_end");
    check(&mut terminal, "gets\r", "dzyga 1> gets\n");
    // The editor opens the second time. Ctrl+D pressed before that is lost.
    terminal.next(PASTE_ON);
    terminal.next(PASTE_ON);
    check(&mut terminal, CTRL_D, "=> nil\ndzyga 2>");
    check(&mut terminal, "1\r", "=> 1\ndzyga 3>");
    close(terminal);
}

#[test]
fn editing_in_gets() {
    let mut terminal = open("editor_gets_edit");
    check(&mut terminal, "1\rgets\r", "dzyga 2> gets\n");
    // No history, no Tab, no colors, and `end` stays where it is.
    let keys = format!("{UP}nya{HOME}A\x05\tputs  end\r");
    check(&mut terminal, &keys, "=> \"Anya\\tputs  end\"\ndzyga 3>");
    // Two pasted lines are two answers.
    let keys = "[gets, gets]\r\x1b[200~one\ntwo\x1b[201~\r";
    check(&mut terminal, keys, "=> [\"one\", \"two\"]\ndzyga 4>");
    close(terminal);
}

// History

#[test]
fn whole_function_from_history() {
    let mut terminal = open("editor_history_function");
    let code = "def f : Int\n  1\nend";
    check(
        &mut terminal,
        "def f : Int\r1\rend\r",
        &format!("{code}\ndzyga 2>"),
    );
    check(&mut terminal, UP, &format!("dzyga 2> {code}"));
    check(&mut terminal, "\rf\r", "dzyga 3> f\n=> 1\ndzyga 4>");
    close(terminal);
}

#[test]
fn input_with_an_error_from_history() {
    let mut terminal = open("editor_history_error");
    check(&mut terminal, "puts y\r", "dzyga 2>");
    check(
        &mut terminal,
        &format!("{UP}{BACKSPACE}5\r"),
        "puts 5\n5\n=> nil\ndzyga 3>",
    );
    check(&mut terminal, "doc puts\r", "dzyga 4>");
    check(&mut terminal, UP, "dzyga 4> doc puts");
    check(&mut terminal, DOWN, "dzyga 4>");
    close(terminal);
}

#[test]
fn search_in_history() {
    let mut terminal = open("editor_history_search");
    check(&mut terminal, "total = 10\r1\r2\r", "dzyga 4>");
    check(&mut terminal, &format!("{CTRL_R}tot"), "`tot': total = 10");
    check(&mut terminal, "\r", "dzyga 4> total = 10\n=> 10\ndzyga 5>");
    close(terminal);
}

#[test]
fn what_history_does_not_have() {
    let folder = folder("editor_history_without");
    let mut terminal = open_in(&folder);
    check(&mut terminal, "gets\rsecret\r", "=> \"secret\"\ndzyga 2>");
    check(&mut terminal, "abc", "dzyga 2> abc");
    check(&mut terminal, CTRL_C, "dzyga 2> abc\ndzyga 2>");
    check(&mut terminal, "\r", "dzyga 2> abc\ndzyga 2>\ndzyga 2>");
    check(&mut terminal, UP, "dzyga 2> gets");
    let text = history(&folder);
    assert!(!text.contains("secret") && !text.contains("abc"));
}

fn history(folder: &Path) -> String {
    fs::read_to_string(folder.join(".dzyga_history")).unwrap()
}

#[test]
fn history_in_the_next_run() {
    let home = folder("editor_history_next");
    let mut terminal = open_in(&home);
    check(&mut terminal, "x = 5\r", "dzyga 2>");
    // It is already in the file, and only the owner can read it.
    assert!(history(&home).contains("x = 5\n"));
    let mode = fs::metadata(home.join(".dzyga_history"))
        .unwrap()
        .permissions();
    assert_eq!(mode.mode() & 0o777, 0o600);
    check(&mut terminal, "x = 5\r", "dzyga 3>");
    assert_eq!(history(&home).matches("x = 5").count(), 1);
    close(terminal);

    let other = folder("editor_history_other");
    let mut terminal = Terminal::start(dzyga(&other, &["console"]).env("HOME", &home));
    terminal.ends("dzyga 1>");
    check(&mut terminal, UP, "dzyga 1> x = 5");
}

#[test]
fn two_consoles() {
    let folder = folder("editor_history_two");
    let (mut first, mut second) = (open_in(&folder), open_in(&folder));
    check(&mut first, "11\r", "dzyga 2>");
    check(&mut second, "22\r", "dzyga 2>");
    check(&mut first, "33\r", "dzyga 3>");
    close(first);
    close(second);
    let text = history(&folder);
    let inputs: Vec<&str> = text.lines().filter(|line| !line.starts_with('#')).collect();
    assert_eq!(inputs, ["11", "22", "33"]);
}

#[test]
fn only_the_last_inputs_stay() {
    let folder = folder("editor_history_long");
    let old: Vec<String> = (0..1000).map(|number| number.to_string()).collect();
    fs::write(
        folder.join(".dzyga_history"),
        format!("#V2\n{}\n", old.join("\n")),
    )
    .unwrap();
    let mut terminal = open_in(&folder);
    check(&mut terminal, "5000\r", "dzyga 2>");
    close(terminal);
    let text = history(&folder);
    let inputs: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!((inputs.len(), inputs[0], inputs[999]), (1000, "1", "5000"));
}

#[test]
fn history_without_a_file() {
    let folder = folder("editor_history_closed");
    fs::create_dir(folder.join(".dzyga_history")).unwrap();
    let mut terminal = open_in(&folder);
    check(&mut terminal, "1\r2\r", "=> 2\ndzyga 3>");
    check(&mut terminal, UP, "dzyga 3> 2");
    let screen = terminal.screen();
    assert_eq!(screen.matches("dzyga: could not").count(), 1, "{screen}");
    assert!(screen.contains("=> 1\n"));

    let mut terminal = Terminal::start(dzyga(&folder, &["console"]).env_remove("HOME"));
    terminal.ends("dzyga 1>");
    check(&mut terminal, "1\r", "=> 1\ndzyga 2>");
    check(&mut terminal, UP, "dzyga 2> 1");
    let screen = terminal.screen();
    assert_eq!(screen.matches("dzyga: could not").count(), 1, "{screen}");
}

// Tab

#[test]
fn tab_completes_names() {
    let class = b"class Account\n  def withdraw : Int\n    1\n  end\nend\n";
    let files: &[(&str, &[u8])] = &[("Spinfile", b"dzyga \"0.1\"\n"), ("lib/a.dzg", class)];
    let mut terminal = open_in(&save_project("editor_tab", files));
    check(&mut terminal, "acc = Acc\t", "dzyga 1> acc = Account");
    check(&mut terminal, ".new\r", "dzyga 2>");
    check(&mut terminal, "acc.w\t", "dzyga 2> acc.withdraw");
    check(&mut terminal, "\rcustomer = 1\r", "dzyga 4>");
    check(&mut terminal, "cust\t", "dzyga 4> customer");
    // Nothing changes in a string and with a wrong name.
    cancel(&mut terminal);
    check(&mut terminal, "\"cust\t|", "dzyga 4> \"cust|");
    cancel(&mut terminal);
    check(&mut terminal, "nothing.up\t|", "dzyga 4> nothing.up|");
    cancel(&mut terminal);
    check(
        &mut terminal,
        "doc Account.w\t",
        "dzyga 4> doc Account.withdraw",
    );
}

/// The project needs `http`, and only `http` needs `money`.
#[test]
fn tab_with_spins() {
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"http\", path: \"../http\"\n"),
        ("http/Spinfile", b"spin \"money\", path: \"../money\"\n"),
        (
            "http/a.dzg",
            b"module Http\n  def load : Int\n    1\n  end\nend\n",
        ),
        ("money/Spinfile", b""),
        ("money/a.dzg", b"module Money\nend\n"),
    ];
    let folder = save_project("editor_tab_spins", files);
    let mut terminal = open_in(&folder.join("app"));
    check(&mut terminal, "Ht\t", "dzyga 1> Http");
    check(&mut terminal, ".lo\t", "dzyga 1> Http.load");
    cancel(&mut terminal);
    check(&mut terminal, "Mon\t|", "dzyga 1> Mon|");
    cancel(&mut terminal);
    check(&mut terminal, "doc Http.lo\t", "dzyga 1> doc Http.load");
}

/// Names with `internal` are offered only in their own spin.
#[test]
fn tab_and_internal() {
    let http = b"module Http\n  internal class Parser\n  end\n  class Client\n    internal def drop : Int\n      \
        1\n    end\n  end\n  internal def secret : Int\n    1\n  end\nend\n";
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"http\", path: \"../http\"\n"),
        ("http/Spinfile", b""),
        ("http/a.dzg", http),
    ];
    let folder = save_project("editor_tab_internal", files);
    let mut terminal = open_in(&folder.join("app"));
    for name in ["Http.sec", "Http::Par"] {
        let end = format!("dzyga 1> {name}|");
        check(&mut terminal, &format!("{name}\t|"), &end);
        cancel(&mut terminal);
    }
    check(&mut terminal, "client = Http::Cli\t", "Http::Client");
    check(&mut terminal, ".new\r", "dzyga 2>");
    check(&mut terminal, "client.dro\t|", "dzyga 2> client.dro|");
    let mut terminal = open_in(&folder.join("http"));
    check(&mut terminal, "Http.sec\t", "dzyga 1> Http.secret");
    cancel(&mut terminal);
    check(&mut terminal, "Http::Par\t", "dzyga 1> Http::Parser");
}

#[test]
fn tab_with_several_names() {
    let mut terminal = open("editor_tab_list");
    check(&mut terminal, "total_sum = 1\rtotal_tax = 2\r", "dzyga 3>");
    check(&mut terminal, "tot\t", "dzyga 3> total_");
    check(&mut terminal, "\t", "total_sum  total_tax\ndzyga 3> total_");
    check(&mut terminal, "s\t", "dzyga 3> total_sum");
}

#[test]
fn tab_after_a_pool_and_root() {
    let text = b"actor Mailer\n  def deliver : Int\n    1\n  end\nend\nsupervisor Root\n  \
                 pool Mailer, size: 2\nend\n";
    let files: &[(&str, &[u8])] = &[("Spinfile", b"dzyga \"0.1\"\n"), ("lib/a.dzg", text)];
    let mut terminal = open_in(&save_project("editor_tab_pool", files));
    check(&mut terminal, "Mailer.del\t", "dzyga 1> Mailer.deliver");
    cancel(&mut terminal);
    check(&mut terminal, "Root.\t", "dzyga 1> Root.spawn");
    let mut terminal = open("editor_tab_root");
    check(&mut terminal, "Root.\t", "dzyga 1> Root.spawn");
}

#[test]
fn tab_runs_nothing() {
    let mut terminal = open("editor_tab_call");
    let code = "def load : String\n  puts \"loading\"\n  \"a\"\nend";
    check(
        &mut terminal,
        &format!("\x1b[200~{code}\x1b[201~\r"),
        "dzyga 2>",
    );
    check(&mut terminal, "load().upc\t", "dzyga 2> load().upcase");
    assert!(!terminal.screen().contains("\nloading"));
    check(&mut terminal, "\r", "loading\n=> \"A\"\ndzyga 3>");
}

#[test]
fn tab_as_an_indent() {
    let mut terminal = open("editor_tab_indent");
    check(&mut terminal, "\t1", "dzyga 1>   1");
    cancel(&mut terminal);
    check(&mut terminal, "def f\r\t1", "dzyga 1> def f\n    1");
}

// Indents and colors

#[test]
fn indents() {
    let mut terminal = open("editor_indents");
    let keys = "def f(x : Int) : Int\rif x > 0\r1\relse\r2\rend\rend\r";
    check(&mut terminal, keys, "end\ndzyga 2>");
    let code = "def f(x : Int) : Int\n  if x > 0\n    1\n  else\n    2\n  end\nend";
    check(&mut terminal, UP, &format!("dzyga 2> {code}"));
}

#[test]
fn colors() {
    let folder = folder("editor_colors");
    let mut terminal = open_in(&folder);
    check(&mut terminal, "def f(x = \"ab", "def f(x = \"ab");
    let raw = String::from_utf8(terminal.raw()).unwrap();
    assert!(
        raw.contains("\x1b[35mdef\x1b[0m") && raw.contains("\x1b[32m\"ab\x1b[0m"),
        "{raw:?}"
    );

    let mut terminal = Terminal::start(dzyga(&folder, &["console"]).env("NO_COLOR", "1"));
    terminal.ends("dzyga 1>");
    check(&mut terminal, "xx = 1\rx\t", "dzyga 2> xx");
    check(&mut terminal, UP, "dzyga 2> xx = 1");
    let raw = String::from_utf8(terminal.raw()).unwrap();
    let codes = raw.split("\x1b[").skip(1);
    let mut colors = codes.filter(|code| {
        code.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';')
            .starts_with('m')
    });
    assert_eq!(colors.next(), None);
}

// Ctrl+C

#[test]
fn ctrl_c_while_typing() {
    let mut terminal = open("editor_cancel");
    check(&mut terminal, "x = 1\rdef f\r", "dzyga 2> def f\n");
    check(&mut terminal, CTRL_C, "dzyga 2>");
    check(&mut terminal, "x\r", "dzyga 2> x\n=> 1\ndzyga 3>");
    assert!(!terminal.screen().contains("(console"));
    close(terminal);
}

/// Pastes the code, runs it and waits until it logs `go`: now Ctrl+C is not a key.
#[track_caller]
fn start(terminal: &mut Terminal, code: &str) {
    terminal.press(&format!("\x1b[200~{code}\x1b[201~\r"));
    terminal.ends("\n[info] go\n");
}

#[test]
fn endless_loops_stop() {
    let mut terminal = open("editor_loops");
    check(&mut terminal, "x = 1\r", "dzyga 2>");
    start(&mut terminal, "Log.info(\"go\")\nloop { x += 1 }");
    terminal.press(CTRL_C);
    // Between two calls of the block it is the whole `loop`.
    terminal.next("(console 2):2:");
    terminal.next(": stopped by Ctrl+C");
    check(&mut terminal, "x > 1\r", "=> true\ndzyga 4>");
    let codes = [
        "Log.info(\"go\")\nloop { }",
        "Log.info(\"go\")\nwhile true\nend",
        "Log.info(\"go\")\n[1].map { |n| loop { } }",
        "Log.info(\"go\")\n[1].each do |n|\n  while true\n    x += 1\n  end\nend",
        "def g(n : Int) : Int\n  return n if n < 2\n  g(n - 1) + g(n - 2)\nend\nLog.info(\"go\")\ng(90)",
    ];
    for (at, code) in codes.iter().enumerate() {
        start(&mut terminal, code);
        terminal.press(CTRL_C);
        terminal.next(&format!("(console {}):", at + 4));
        terminal.next("stopped by Ctrl+C");
        terminal.ends(&format!("dzyga {}>", at + 5));
    }
    close(terminal);
}

#[test]
fn ctrl_c_runs_finally() {
    let mut terminal = open("editor_finally");
    let code = "error Lost\nend\ndef f(x : Int) raises Lost\n  raise Lost.new if x > 5\n  Log.info(\"go\")\n  loop { }\nend";
    check(
        &mut terminal,
        &format!("\x1b[200~{code}\x1b[201~\r"),
        "dzyga 2>",
    );
    let code = "begin\n  f(1)\nrescue Error\n  puts \"caught\"\nfinally\n  puts \"closed\"\nend";
    start(&mut terminal, code);
    terminal.press(CTRL_C);
    terminal.next("closed\r\n");
    terminal.next("stopped by Ctrl+C");
    check(&mut terminal, "1\r", "=> 1\ndzyga 4>");
    assert!(!terminal.screen().contains("\ncaught"));
    close(terminal);
}

/// `rescue` around the call of an actor does not catch Ctrl+C.
#[test]
fn ctrl_c_in_an_actor() {
    let mut terminal = open("editor_actor");
    let code = "actor A\n  def spin : Int\n    Log.info(\"go\")\n    loop { }\n    1\n  end\n  \
                def one : Int\n    1\n  end\nend\na = A.spawn";
    check(
        &mut terminal,
        &format!("\x1b[200~{code}\x1b[201~\r"),
        "dzyga 2>",
    );
    start(&mut terminal, "x = a.spin rescue 5\nputs \"caught\"");
    terminal.press(CTRL_C);
    terminal.next("stopped by Ctrl+C");
    // The actor has started again.
    check(&mut terminal, "a.one\r", "=> 1\ndzyga 4>");
    assert!(!terminal.screen().contains("\ncaught"));
    close(terminal);
}

#[test]
fn ctrl_c_in_gets() {
    let mut terminal = open("editor_gets_stop");
    check(&mut terminal, "name = gets\r", "name = gets\n");
    // The editor opens the second time.
    terminal.next(PASTE_ON);
    terminal.next(PASTE_ON);
    check(&mut terminal, CTRL_C, "dzyga 2>");
    assert!(
        terminal
            .screen()
            .contains("(console 1):1:8: stopped by Ctrl+C")
    );
    check(&mut terminal, "1\r", "=> 1\ndzyga 3>");
    close(terminal);
}

/// The first one is not noticed: this is one long operation of the language itself.
const LONG: &str =
    "text = \"abcdefgh\" * 30_000_000\nLog.info(\"go\")\nloop { text.gsub(\"h\", \"g\") }";

#[test]
fn second_ctrl_c_closes() {
    let mut terminal = open("editor_second");
    start(&mut terminal, LONG);
    terminal.press(CTRL_C);
    thread::sleep(Duration::from_millis(50));
    terminal.press(CTRL_C);
    assert_eq!(terminal.status().code(), Some(130), "{}", terminal.screen());
}

/// The terminal is as before the console, whatever ends it.
#[test]
fn terminal_after_the_console() {
    let folder = folder("editor_settings");
    for (keys, code) in [("exit 3\r", 3), (CTRL_D, 0), (CTRL_C, 130)] {
        let script = format!(
            // The system sets `pendin` itself.
            "s() {{ stty -a | sed s/-*pendin//; }}; trap : INT; s; {} console; echo code $?; s; echo over",
            env!("CARGO_BIN_EXE_dzyga")
        );
        let mut command = Command::new("sh");
        command.env_remove("DZYGA_ENV");
        command.args(["-c", &script]).current_dir(&folder);
        command.env("HOME", &folder).env("TERM", "xterm-256color");
        let mut terminal = Terminal::start(&mut command);
        terminal.ends("dzyga 1>");
        if keys == CTRL_C {
            start(&mut terminal, LONG);
            terminal.press(CTRL_C);
            thread::sleep(Duration::from_millis(50));
        }
        terminal.press(keys);
        terminal.ends("\nover\n");
        let screen = terminal.screen();
        assert!(screen.contains(&format!("code {code}\n")), "{screen}");
        let before = screen.split("dzyga 1>").next().unwrap();
        assert_eq!(screen.matches(before).count(), 2, "{screen}");
    }
}

// `debugger`

/// Runs `a.dzg` with this text in a terminal.
fn run(name: &str, text: &str, args: &[&str]) -> Terminal {
    let folder = save_project(name, &[("a.dzg", text.as_bytes())]);
    Terminal::start(&mut dzyga(&folder, args))
}

const RUN: &[&str] = &["run", "a.dzg"];

#[test]
fn names_at_a_stop() {
    let text = "class Account\n  def withdraw(amount : Int) : Int\n    debugger\n    amount\n  end\nend\n\
                puts Account.new.withdraw(5)\n";
    let mut terminal = run("editor_debug_names", text, RUN);
    terminal.ends("debug 1>");
    check(&mut terminal, "amo\t", "debug 1> amount");
    check(&mut terminal, ".ab\t", "debug 1> amount.abs");
    check(&mut terminal, "\r", "=> 5\ndebug 2>");
    check(&mut terminal, "withd\t", "debug 2> withdraw");
    cancel(&mut terminal);
    check(&mut terminal, "cont\t", "debug 2> continue");
    terminal.press("\r");
    assert_eq!(terminal.status().code(), Some(0));
    assert!(terminal.screen().ends_with("continue\n5\n"));
}

#[test]
fn history_at_a_stop() {
    let text = "[1, 2].each do |x|\n  debugger\n  puts x\nend\n";
    let mut terminal = run("editor_debug_history", text, RUN);
    terminal.ends("debug 1>");
    check(&mut terminal, "x * 2\r", "=> 2\ndebug 2>");
    check(&mut terminal, "continue\r", "debugger\ndebug 2>");
    check(&mut terminal, &format!("{UP}{UP}"), "debug 2> x * 2");
}

#[test]
fn gets_after_a_stop() {
    let text = "debugger\nname = gets\nputs \"hi #{name}\"\n";
    let mut terminal = run("editor_debug_gets", text, RUN);
    terminal.ends("debug 1>");
    terminal.press("continue\rAnya\r");
    assert_eq!(terminal.status().code(), Some(0));
    assert!(
        terminal.screen().ends_with("hi Anya\n"),
        "{}",
        terminal.screen()
    );
}

#[test]
fn prompt_at_a_stop_with_errors_in_a_file() {
    let text = "x = 5\ndebugger\nputs x\n";
    let folder = save_project("editor_debug_file", &[("a.dzg", text.as_bytes())]);
    let script = format!(
        "exec {} run a.dzg > out.txt 2> errors.txt",
        env!("CARGO_BIN_EXE_dzyga")
    );
    let mut command = Command::new("sh");
    command.env_remove("DZYGA_ENV");
    command.args(["-c", &script]).current_dir(&folder);
    command.env("HOME", &folder).env("TERM", "xterm-256color");
    let mut terminal = Terminal::start(&mut command);
    terminal.ends("debug 1>");
    check(&mut terminal, "x + 1\r", "debug 1> x + 1\ndebug 2>");
    terminal.press(CTRL_D);
    assert_eq!(terminal.status().code(), Some(0));
    assert_eq!(fs::read(folder.join("out.txt")).unwrap(), b"5\n");
    let errors = fs::read_to_string(folder.join("errors.txt")).unwrap();
    assert!(
        errors.contains("=> 6\n") && !errors.contains("debug 1>"),
        "{errors}"
    );
}

#[test]
fn simple_terminal_at_a_stop() {
    let folder = save_project(
        "editor_debug_simple",
        &[("a.dzg", b"x = 5\ndebugger\nputs x\n")],
    );
    let mut terminal = Terminal::start(dzyga(&folder, RUN).env("TERM", "dumb"));
    terminal.next("debug 1> ");
    terminal.press("x\ncontinue\n");
    assert_eq!(terminal.status().code(), Some(0));
    assert!(!terminal.raw().contains(&0x1b));
}

#[test]
fn ctrl_c_at_a_stop() {
    let text = "x = 5\ndebugger\nLog.info(\"go\")\nloop { }\n";
    let mut terminal = run("editor_debug_stop", text, RUN);
    terminal.ends("debug 1>");
    check(&mut terminal, "x +", "debug 1> x +");
    cancel(&mut terminal);
    check(&mut terminal, "x\r", "=> 5\ndebug 2>");
    check(&mut terminal, "continue\r", "[info] go\n");
    terminal.press(CTRL_C);
    let status = terminal.status();
    assert_eq!(status.signal(), Some(2), "{status}");
}

/// The program ends as without `debugger`, and the terminal is as before.
#[test]
fn ctrl_c_in_gets_after_a_stop() {
    let text = "debugger\nputs \"name?\"\ngets\n";
    let folder = save_project("editor_debug_gets_stop", &[("a.dzg", text.as_bytes())]);
    let script = format!(
        "s() {{ stty -a | sed s/-*pendin//; }}; trap : INT; s > 1; {} run a.dzg; echo code $?; s > 2; echo over",
        env!("CARGO_BIN_EXE_dzyga")
    );
    let mut command = Command::new("sh");
    command.env_remove("DZYGA_ENV");
    command.args(["-c", &script]).current_dir(&folder);
    command.env("HOME", &folder).env("TERM", "xterm-256color");
    let mut terminal = Terminal::start(&mut command);
    terminal.ends("debug 1>");
    terminal.next(PASTE_ON);
    terminal.press("continue\r");
    terminal.next(PASTE_ON);
    terminal.press(CTRL_C);
    terminal.ends("over\n");
    assert!(
        terminal.screen().contains("code 130\n"),
        "{}",
        terminal.screen()
    );
    let settings = |name| fs::read_to_string(folder.join(name)).unwrap();
    assert_eq!(settings("1"), settings("2"));
}

#[test]
fn stop_in_the_console() {
    let mut terminal = open("editor_debug_console");
    let code = "def f(x : Int) : Int\n  debugger\n  x + 1\nend";
    check(
        &mut terminal,
        &format!("\x1b[200~{code}\x1b[201~\r"),
        "dzyga 2>",
    );
    check(&mut terminal, "f(5)\r", "debug 1>");
    start(&mut terminal, "Log.info(\"go\")\nloop { }");
    terminal.press(CTRL_C);
    terminal.next("stopped by Ctrl+C");
    terminal.ends("debug 2>");
    check(&mut terminal, "continue\r", "=> 6\ndzyga 3>");
    close(terminal);
}

/// The program is killed in the middle of a stop, and nobody gives the terminal back.
#[test]
fn stop_under_watch() {
    let text = "x = 1\ndebugger\nputs x\n";
    let folder = save_project("editor_debug_watch", &[("a.dzg", text.as_bytes())]);
    let mut terminal = Terminal::start(&mut dzyga(&folder, &["run", "--watch", "a.dzg"]));
    terminal.next("debug 1> ");
    fs::write(folder.join("a.dzg"), text.replace("puts x", "puts x + 1")).unwrap();
    terminal.next("debug 1> ");
    // The terminal itself shows what is typed.
    terminal.press("x + 41\n");
    terminal.next("x + 41\r\n");
    terminal.next("=> 42");
    assert!(
        !terminal
            .raw()
            .windows(PASTE_ON.len())
            .any(|part| part == PASTE_ON.as_bytes())
    );
}

/// Macros of a module are offered after its name, without it only after `use`.
#[test]
fn tab_and_macros_of_modules() {
    let macros = b"module Spec\n  macro thrice(x)\n    quote\n      $x * 3\n    end\n  end\n  \
        internal macro hidden(x)\n    quote\n      $x\n    end\n  end\nend\n";
    let files: &[(&str, &[u8])] = &[
        ("app/Spinfile", b"spin \"spec\", path: \"../spec\"\n"),
        ("spec/Spinfile", b""),
        ("spec/a.dzg", macros),
    ];
    let folder = save_project("editor_tab_macros", files);
    let mut terminal = open_in(&folder.join("app"));
    check(&mut terminal, "Spec.th\t", "dzyga 1> Spec.thrice");
    cancel(&mut terminal);
    check(&mut terminal, "Spec.hid\t|", "dzyga 1> Spec.hid|");
    cancel(&mut terminal);
    check(&mut terminal, "thr\t|", "dzyga 1> thr|");
    cancel(&mut terminal);
    check(&mut terminal, "use Spec\r", "dzyga 2>");
    check(&mut terminal, "thr\t", "dzyga 2> thrice");
}
