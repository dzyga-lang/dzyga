//! SIGTERM and Ctrl+C while `dzyga run` runs a program: actors stop first.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitStatus, Stdio};

mod common;

use common::{Running, kill, save_project};

const ACTOR: &str = "actor A
  def ask : String
    Log.info(\"ready\")
    line = gets rescue nil
    puts \"got #{line}\"
    \"a\"
  end
  def on_stop
    puts \"stop\"
  end
end
a = A.spawn
";

/// A running program. It says `ready` in the log when it can get a signal.
struct Program {
    process: Running,
    log: BufReader<std::process::ChildStderr>,
}

impl Program {
    fn start(name: &str, text: &str) -> Self {
        let folder = save_project(name, &[("a.dzg", text.as_bytes())]);
        let mut process = Running(
            Command::new(env!("CARGO_BIN_EXE_dzyga"))
                .args(["run", "a.dzg"])
                .current_dir(folder)
                // Nobody writes here, but it does not end.
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let log = BufReader::new(process.0.stderr.take().unwrap());
        let mut program = Self { process, log };
        program.wait_for("ready");
        program
    }

    fn wait_for(&mut self, text: &str) {
        let mut line = String::new();
        self.log.read_line(&mut line).unwrap();
        assert_eq!(line, format!("[info] {text}\n"));
    }

    fn kill(&self, signal: &str) {
        kill(signal, self.process.0.id());
    }

    /// The output and what the process has ended with. Its input stays open until then.
    fn end(mut self) -> (String, ExitStatus) {
        let mut out = String::new();
        let mut stdout = self.process.0.stdout.take().unwrap();
        stdout.read_to_string(&mut out).unwrap();
        let input = self.process.0.stdin.take();
        let status = self.process.0.wait().unwrap();
        drop(input);
        (out, status)
    }
}

#[test]
fn gets_in_the_file() {
    for (signal, code) in [("TERM", 143), ("INT", 130)] {
        let text = format!(
            "{ACTOR}begin\n  Log.info(\"ready\")\n  gets\n  puts \"never\"\nfinally\n  \
             puts \"finally\"\nend"
        );
        let program = Program::start(&format!("signal_gets_{signal}"), &text);
        program.kill(signal);
        let (out, status) = program.end();
        assert_eq!((&*out, status.code()), ("finally\nstop\n", Some(code)));
    }
}

#[test]
fn gets_in_an_actor() {
    let program = Program::start("signal_gets_actor", &format!("{ACTOR}puts a.ask"));
    program.kill("TERM");
    let (out, status) = program.end();
    assert_eq!((&*out, status.code()), ("got \nstop\n", Some(143)));
}

#[test]
fn second_signal() {
    let actor = ACTOR.replace("puts \"stop\"", "Log.info(\"stopping\")\n    loop { }");
    let text = format!("{actor}Log.info(\"ready\")\nloop {{ }}");
    let mut program = Program::start("second_signal", &text);
    program.kill("TERM");
    program.wait_for("stopping");
    program.kill("INT");
    assert_eq!(program.end().1.signal(), Some(2));
}

#[test]
fn program_without_actors() {
    let text = "begin\n  Log.info(\"ready\")\n  loop { }\nfinally\n  puts \"finally\"\nend";
    let program = Program::start("signal_without_actors", text);
    program.kill("TERM");
    let (out, status) = program.end();
    assert_eq!((&*out, status.signal()), ("", Some(15)));
}

/// It ends its work first, and one that never ends gets 5 seconds.
#[test]
fn during_on_error() {
    let start = "actor A\n  def fail(n : Int) : Int\n    1 / n\n  end\n  def on_stop\n    puts \"stop\"\n  \
                 end\nend\na = A.spawn\n";
    for (name, body, told) in [
        (
            "short",
            "puts gets rescue \"none\"\n  puts \"told\"",
            "told\n",
        ),
        ("long", "loop { }", ""),
    ] {
        let text = format!(
            "{start}on_error do\n  Log.info(\"ready\")\n  {body}\nend\na.fail(0) rescue 0\n\
             puts \"never\""
        );
        let folder = save_project(
            &format!("signal_on_error_{name}"),
            &[("a.dzg", text.as_bytes())],
        );
        let mut process = Running(
            Command::new(env!("CARGO_BIN_EXE_dzyga"))
                .args(["run", "a.dzg"])
                .current_dir(folder)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut log = BufReader::new(process.0.stderr.take().unwrap());
        let mut line = String::new();
        while !line.contains("ready") {
            line.clear();
            assert!(log.read_line(&mut line).unwrap() > 0, "{name}");
        }
        kill("TERM", process.0.id());
        let mut out = String::new();
        let mut stdout = process.0.stdout.take().unwrap();
        stdout.read_to_string(&mut out).unwrap();
        let status = process.0.wait().unwrap();
        let mut rest = String::new();
        log.read_to_string(&mut rest).unwrap();
        assert!(
            out.ends_with(&format!("{told}stop\n")),
            "{name}: {out}\n{rest}"
        );
        assert!(!out.contains("never"), "{name}: {out}");
        assert_eq!(status.code(), Some(143), "{name}: {rest}");
        assert_eq!(
            rest.contains("did not end in 5 seconds"),
            told.is_empty(),
            "{rest}"
        );
    }
}

#[test]
fn waiting_for_a_timer() {
    for (signal, code) in [("TERM", 143), ("INT", 130)] {
        let text = "actor A\n  after 1.seconds do\n    Log.info(\"ready\")\n  end\n  \
                    every 1000.seconds do\n    puts \"never\"\n  end\n  def on_stop\n    \
                    puts \"stop\"\n  end\nend\nA.spawn\nputs \"end\"";
        let program = Program::start(&format!("signal_timer_{signal}"), text);
        program.kill(signal);
        let (out, status) = program.end();
        assert_eq!((&*out, status.code()), ("end\nstop\n", Some(code)));
    }
}
