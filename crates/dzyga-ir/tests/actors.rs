//! Errors in actors that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

const ACCOUNT: &str = "error NotEnoughMoney
end
actor Account
  owner : String = \"\"
  balance : Int = 0
  def withdraw(sum : Int) : Int raises NotEnoughMoney
    raise NotEnoughMoney if sum > balance
    self.balance -= sum
  end
  private def secret : Int
    balance
  end
end
";

/// The program has exactly one error, it points to the last `place` in it and has these words.
#[track_caller]
fn check_program(source: &str, place: &str, words: &[&str]) {
    let lowered = lower(&parse(source).unwrap());
    // As in the command: errors of types are shown when there are no others.
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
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

/// The same with this code after `Account`.
#[track_caller]
fn check_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("{ACCOUNT}{code}\n"), place, words);
}

#[track_caller]
fn check_ok(code: &str) {
    let source = format!("{ACCOUNT}{code}\n");
    let lowered = lower(&parse(&source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    if let Err(errors) = lowered.program {
        panic!("{}", errors[0].render(&Sources::one("test", &source)));
    }
}

#[test]
fn nobody_inherits_from_an_actor() {
    check_error(
        "class Savings < Account\nend",
        "Account",
        &["actor", "`Account`"],
    );
}

#[test]
fn method_with_a_block() {
    check_program(
        "actor List\n  def each(&block : (Int) -> nil)\n  end\nend",
        "&block : (Int) -> nil",
        &["cannot take a block", "lambda"],
    );
    check_ok(
        "actor List\n  def self.each(&block : (Int) -> nil)\n    try block.call(1)\n  end\nend",
    );
}

#[test]
fn method_with_borrow() {
    for param in [
        "items : borrow mut Array(Int)",
        "point : borrow Point",
        "point : borrow mut Point",
        "ages : borrow Hash(String, Int)",
        "ids : borrow mut Set(Int)",
    ] {
        check_program(
            &format!(
                "struct Point\n  x : Int = 0\nend\nactor List\n  def add({param})\n  end\nend"
            ),
            param,
            &["`borrow`", "copied"],
        );
    }
}

#[test]
fn fields_of_spawn() {
    let source = "actor Account\n  owner : String\nend\nAccount.spawn";
    check_program(source, "Account.spawn", &["`owner`", "`Account.spawn`"]);
    let words = &["`balance`", "`Int`", "`String`"];
    check_error("Account.spawn(balance: \"5\")", "\"5\"", words);
    check_error("Account.spawn(sum: 5)", "5", &["`Account`", "`sum`"]);
}

#[test]
fn actor_has_spawn_and_not_new() {
    let code = "Account.new(balance: 5)";
    check_error(code, code, &["`Account.spawn(...)`"]);
    check_error("class A\nend\nA.spawn", "A.spawn", &["`spawn`"]);
}

#[test]
fn own_spawn() {
    for name in ["spawn", "new"] {
        let source = format!("actor A\n  def self.{name} : Int\n    1\n  end\nend");
        let lowered = lower(&parse(&source).unwrap());
        let errors = lowered.program.unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].message.contains("`spawn`"), "{errors:?}");
    }
}

#[test]
fn method_that_can_raise() {
    check_ok("a = Account.spawn\na.withdraw(5)");
    check_ok("a = Account.spawn\ntry a.withdraw(5)");
    check_error(
        "def f(a : Account)\n  a.withdraw(5)\nend",
        "a.withdraw(5)",
        &["`withdraw`", "`raises NotEnoughMoney`", "`f`"],
    );
}

#[test]
fn private_method() {
    check_error(
        "a = Account.spawn\na.secret",
        "a.secret",
        &["`secret`", "private"],
    );
}

#[test]
fn fields_are_closed() {
    let words = &["`balance`", "`Account`", "only methods"];
    check_error("a = Account.spawn\nputs a.balance", "a.balance", words);
    check_error("a = Account.spawn\na.balance = 5", "a.balance", words);
    let source = "actor Account\n  balance : Int = 0\n  def f(other : Account) : Int\n    \
                  other.balance\n  end\nend";
    check_program(source, "other.balance", words);
    let source = source.replace("other.balance", "other.balance = 5\n    1");
    check_program(&source, "other.balance", words);
}

#[test]
fn actor_in_a_constant() {
    check_error(
        "BANK = Account.spawn",
        "Account.spawn",
        &["`BANK`", "`Account`"],
    );
}

#[test]
fn name_as_a_value() {
    check_error("x = Account", "Account", &["`Account.spawn(...)`"]);
}

#[test]
fn not_supported_yet() {
    let source = "extend Account\n  def f\n  end\nend";
    check_error(source, "Account", &["not supported yet", "`Account`"]);
}

// Methods that the language calls

/// Both methods that the language calls itself.
const HOOKS: [&str; 2] = ["on_start", "on_stop"];

#[test]
fn first_line_of_a_hook() {
    for name in HOOKS {
        let own = &*format!("`{name}`");
        for (line, place) in [
            ("(n : Int)", "n : Int"),
            (" : Int", "Int"),
            (" raises NotEnoughMoney", "NotEnoughMoney"),
        ] {
            let code = format!("actor A\n  def {name}{line}\n    1\n  end\nend");
            check_error(&code, place, &[own]);
        }
    }
}

#[test]
fn call_of_a_hook() {
    for name in HOOKS {
        let own = &*format!("`{name}`");
        let words = &[own, "`A`", "the language calls it"];
        let start = format!("actor A\n  def {name}\n  end\n");
        check_error(
            &format!("{start}end\na = A.spawn\na.{name}"),
            &format!("a.{name}"),
            words,
        );
        for call in [name, &format!("self.{name}")] {
            check_error(
                &format!("{start}  def go\n    {call}\n  end\nend"),
                call,
                words,
            );
        }
    }
}

#[test]
fn hooks_of_a_class() {
    check_ok(
        "class A\n  def on_stop(n : Int)\n  end\n  def on_start(n : Int) : Int\n    n\n  end\nend",
    );
}
