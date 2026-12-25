//! Errors in actors with a `key` that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::parse;

const WALLET: &str = "actor Wallet
  key user_id : Int
  balance : Int = 0
  def add : Int
    self.balance += 1
  end
end
";

/// The program has exactly one error, it points to the last `place` in it and has these words.
#[track_caller]
fn check_program(source: &str, place: &str, words: &[&str]) {
    let errors = match parse(source) {
        Err(errors) => errors,
        Ok(tree) => {
            let lowered = lower(&tree);
            lowered.program.err().unwrap_or(lowered.type_errors)
        }
    };
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let start = source.rfind(place).unwrap();
    let span = error.span;
    assert_eq!(
        (span.start, &source[span.start..span.end]),
        (start, place),
        "{source}\n{error:?}"
    );
    for word in words {
        assert!(error.message.contains(word), "{source}\n{error:?}");
    }
}

/// The same with this code after `Wallet`.
#[track_caller]
fn check_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("{WALLET}{code}\n"), place, words);
}

/// The same with these lines in an actor.
#[track_caller]
fn check_body(lines: &str, place: &str, words: &[&str]) {
    check_program(&format!("actor A\n{lines}\nend\n"), place, words);
}

#[track_caller]
fn check_ok(source: &str) {
    let lowered = lower(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    assert!(lowered.program.is_ok(), "{source}\n{:?}", lowered.program);
}

#[test]
fn wrong_key() {
    check_body("  key id", "id", &["`key user_id : Int`"]);
    check_body(
        "  key id : Float",
        "Float",
        &["`Int` or `String`", "`Float`"],
    );
    check_body("  key id : Int = 5", "5", &["`key`", "default"]);
    check_body("  key id : Int?", "Int?", &["`Int` or `String`", "`Int?`"]);
    check_body("  key a : Int\n  key b : Int", "key", &["one `key`"]);
    check_body("  private key id : Int", "private", &["`key`"]);
}

#[test]
fn key_in_a_wrong_place() {
    for (word, base) in [("class", ""), ("struct", ""), ("mixin", "")] {
        let source = format!("{word} A{base}\n  key id : Int\nend\n");
        check_program(&source, "key", &["`key`", "in an actor"]);
    }
    let source = "single actor A\n  key id : Int\nend\n";
    check_program(source, "key", &["`single actor`", "`key`", "`actor A`"]);
}

#[test]
fn field_without_a_value() {
    let words = ["`limit`", "default value", "A.at"];
    check_body("  key id : Int\n  limit : Int", "limit : Int", &words);
    check_ok(
        "actor A\n  key id : Int\n  lazy limit : Int = id * 2\n  def show : Int\n    limit\n  end\nend\nputs A.at(1).show",
    );
}

#[test]
fn write_to_the_key() {
    let method = |line: &str| format!("  key id : Int\n  def go\n    {line}\n  end");
    check_body(
        &method("self.id = 6"),
        "self.id",
        &["`id`", "`key`", "changed"],
    );
    check_body(
        &method("self.id += 6"),
        "self.id",
        &["`id`", "`key`", "changed"],
    );
}

#[test]
fn field_with_the_name_key() {
    check_ok(
        "actor A\n  key : Int = 1\n  idle_stop : Int = 2\n  def show : Int\n    key + idle_stop\n  end\nend\nputs A.spawn.show",
    );
    check_ok(
        "actor A\n  key key : Int\n  idle_stop 5.seconds\n  def show : Int\n    key\n  end\nend\nputs A.at(1).show",
    );
}

#[test]
fn wrong_call_of_at() {
    check_error("Wallet.at", "Wallet.at", &["one argument", "user_id"]);
    check_error(
        "Wallet.at(\"a\")",
        "\"a\"",
        &["`user_id`", "`Int`", "`String`"],
    );
    check_error("Wallet.at(1, 2)", "Wallet.at(1, 2)", &["one argument"]);
    check_error("Wallet.at(user_id: 1)", "1", &["`Wallet.at(user_id)`"]);
    check_error("Wallet.at(1) { 2 }", "{ 2 }", &["`Wallet.at`", "block"]);
    check_error("Wallet.at(*[1])", "*[1]", &["Wallet.at(user_id)"]);
    let account = "actor Account\nend\nAccount.at(1)";
    check_error(account, "Account.at(1)", &["`at`", "Account"]);
}

#[test]
fn other_ways_to_start() {
    for (code, place) in [
        ("Wallet.spawn(user_id: 5)", "Wallet.spawn(user_id: 5)"),
        ("Wallet.new", "Wallet.new"),
        ("Root.spawn(Wallet)", "Wallet"),
        ("supervisor Root\n  child Wallet\nend", "Wallet"),
        ("supervisor Root\n  pool Wallet, size: 2\nend", "Wallet"),
    ] {
        check_error(code, place, &["`key`", "Wallet.at"]);
    }
}

#[test]
fn own_at() {
    let at = "  def self.at(n : Int)\n    n\n  end";
    check_body(
        &format!("  key id : Int\n{at}"),
        "def self.at(n : Int)\n    n\n  end",
        &["already has `at`"],
    );
    check_ok(&format!("actor A\n{at}\nend\nputs A.at(1)"));
}

#[test]
fn wrong_idle_stop() {
    let key = "  key id : Int\n";
    let words = ["`idle_stop 10.minutes`"];
    for (value, place) in [
        ("", "\n"),
        ("5", "5"),
        ("0.seconds", "0"),
        ("5.hours", "5"),
        ("pause", "pause"),
        ("99999999999999999999.minutes", "99999999999999999999"),
    ] {
        let source = format!("{key}  idle_stop {value}");
        let source = format!("actor A\n{}\nend\n", source.trim_end());
        let errors = parse(&source).err();
        let errors = errors.unwrap_or_else(|| panic!("{source}"));
        let error = &errors[0];
        if place != "\n" {
            assert_eq!(error.span.start, source.rfind(place).unwrap(), "{source}");
        }
        if !value.starts_with('9') {
            assert!(error.message.contains(words[0]), "{source}\n{error:?}");
        }
    }
    let twice = format!("{key}  idle_stop 1.minutes\n  idle_stop 2.minutes");
    check_body(&twice, "idle_stop", &["already"]);
}

#[test]
fn idle_stop_in_a_wrong_place() {
    check_program(
        "class A\n  idle_stop 10.minutes\nend\n",
        "idle_stop",
        &["`key`"],
    );
    check_body("  idle_stop 10.minutes", "idle_stop", &["`key`"]);
}
