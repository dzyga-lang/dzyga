//! `dzyga build --only-requires`: `requires` is checked, `ensures` is not even computed.

use super::*;

const FLAG: &str = "--only-requires";

/// Builds `a.dzg` with the option and runs it.
#[track_caller]
fn only_requires(folder: &Path) -> Outcome {
    assert_eq!(dzyga(folder, &["build", FLAG, "a.dzg"]), done(""));
    program(folder, "a")
}

/// Without the option the program stops because of the contract with this text.
#[track_caller]
fn broken_without_it(folder: &Path, text: &str) {
    assert_eq!(dzyga(folder, &["build", "a.dzg"]), done(""));
    let (code, _, errors) = program(folder, "a");
    assert_eq!(code, Some(1), "{errors}");
    assert!(errors.contains(text), "{errors}");
}

#[test]
fn broken_ensures_does_not_stop_the_program() {
    let source = "def add(n : Int) : Int\n  ensures result > n\n  n\nend\nputs add(3)";
    let folder = save("only_ensures", source);
    assert_eq!(only_requires(&folder), done("3\n"));
    broken_without_it(&folder, "contract of `add` is broken: `ensures result > n`");
}

#[test]
fn broken_invariant_does_not_stop_the_program() {
    let source = "class Account\n  writable balance : Int = 0\n  invariant balance >= 0\n  \
                  def take(n : Int)\n    balance -= n\n  end\nend\n\
                  a = Account.new\na.take(5)\nputs a\na.balance = -7\n\
                  puts a, Account.new(balance: -1)";
    let folder = save("only_invariant", source);
    let expected = "Account(balance: -5)\nAccount(balance: -7)\nAccount(balance: -1)\n";
    assert_eq!(only_requires(&folder), done(expected));
    broken_without_it(
        &folder,
        "contract of `Account` is broken after `Account.take`: `invariant balance >= 0`",
    );
}

#[test]
fn broken_requires_stops_the_program() {
    let source = "def add(n : Int) : Int\n  requires n > 0\n  ensures result > n\n  puts \"add\"\n  n\n\
                  end\nputs \"start\"\nputs add(0)";
    let folder = save("only_requires", source);
    let compiled = only_requires(&folder);
    assert_eq!(compiled, dzyga(&folder, &["run", "a.dzg"]));
    assert_eq!((compiled.0, &*compiled.1), (Some(1), "start\n"));
    let start = "a.dzg:8:6: RequiresError: contract of `add` is broken: `requires n > 0`";
    assert!(compiled.2.starts_with(start), "{}", compiled.2);
}

#[test]
fn everywhere_a_contract_can_be() {
    let source = "\
def plain(n : Int) : Int
  ensures result > n
  n
end
module Shop
  def cost(n : Int) : Int
    ensures result > n
    n
  end
  struct Item
    x : Int
    def twice : Int
      ensures result == 0
      x * 2
    end
  end
end
class Prices
  rate : Int = 2
  invariant rate > 0
  def self.half(n : Int) : Int
    ensures result == n
    n / 2
  end
end
struct Point
  x : Int
  def self.on(x : Int) : Point
    ensures result.x != x
    Point.new(x: x)
  end
  def move(by : Int)
    ensures x == old(x)
    x += by
  end
  def +(other : Point) : Point
    ensures result.x == 0
    Point.new(x: x + other.x)
  end
end
extend Int
  def tens : Int
    ensures result == self
    self / 10
  end
end
decorator loud
  around do |call|
    puts \"before\"
    call.run
  end
end
@loud
def third(n : Int) : Int
  ensures result == n
  n / 3
end
def same(x : T) : T forall T
  ensures false
  x
end
";
    let calls = [
        ("puts plain(1)", "1\n"),
        ("puts Shop.cost(2)", "2\n"),
        ("puts Shop::Item.new(x: 2).twice", "4\n"),
        ("puts Prices.half(8)", "4\n"),
        ("puts Point.on(3).x", "3\n"),
        ("p = Point.new(x: 1)\np.move(2)\nputs p.x", "3\n"),
        ("puts (Point.new(x: 1) + Point.new(x: 2)).x", "3\n"),
        ("puts 50.tens", "5\n"),
        ("puts third(9)", "before\n3\n"),
        ("puts same(7), same(true)", "7\ntrue\n"),
    ];
    for (i, (call, output)) in calls.into_iter().enumerate() {
        let folder = save(&format!("only_places_{i}"), &format!("{source}{call}"));
        assert_eq!(only_requires(&folder), done(output), "{call}");
        broken_without_it(&folder, "is broken: `ensures ");
    }
}

#[test]
fn condition_is_not_computed() {
    let old = "def f(n : Int) : Int\n  ensures result == old(10 / n)\n  1\nend\nputs f(0)";
    let folder = save("only_old", old);
    assert_eq!(only_requires(&folder), done("1\n"));
    broken_without_it(&folder, "division by zero");

    let inside = "def check(n : Int) : Bool\n  requires n > 0\n  true\nend\n\
                  def f(n : Int) : Int\n  ensures check(result)\n  n\nend\nputs f(0)";
    let folder = save("only_inside", inside);
    assert_eq!(only_requires(&folder), done("0\n"));
    broken_without_it(&folder, "`requires n > 0`");
}

#[test]
fn other_files_too() {
    let code = "def cost(n : Int) : Int\n  requires n > 0\n  ensures result > n\n  n\nend\n";
    let folder = save_project(
        "build_only_files",
        &[
            ("Spinfile", b""),
            ("a.dzg", b"puts cost(1)\nputs cost(0)"),
            ("lib/cost.dzg", code.as_bytes()),
        ],
    );
    let (exit, output, errors) = only_requires(&folder);
    assert_eq!((exit, &*output), (Some(1), "1\n"));
    assert!(errors.starts_with("a.dzg:2:6: RequiresError: "), "{errors}");
    assert!(errors.contains("`requires n > 0`"), "{errors}");
    broken_without_it(&folder, "`ensures result > n`");
}

#[test]
fn spins_too() {
    let code = "module Money\n  def cost(n : Int) : Int\n    requires n > 0\n    ensures result > n\n    \
                n\n  end\nend\n";
    let root = save_project(
        "build_only_spins",
        &[
            ("app/Spinfile", b"spin \"money\", path: \"../money\"\n"),
            ("app/a.dzg", b"puts Money.cost(1)\nputs Money.cost(0)"),
            ("money/Spinfile", b""),
            ("money/money.dzg", code.as_bytes()),
        ],
    );
    let folder = root.join("app");
    let (exit, output, errors) = only_requires(&folder);
    assert_eq!((exit, &*output), (Some(1), "1\n"));
    assert!(errors.contains("`requires n > 0`"), "{errors}");
    broken_without_it(&folder, "`ensures result > n`");
}

#[test]
fn mistakes_in_conditions_are_still_errors() {
    let noisy = "def noisy : Bool\n  puts 1\n  true\nend\n";
    for (i, (code, place)) in [
        ("def f(n : Int)\n  ensures nn > 0\nend\nf(1)", "6:11"),
        ("def f(n : Int)\n  ensures n\nend\nf(1)", "6:11"),
        ("def f(n : Int)\n  ensures noisy\nend\nf(1)", "6:11"),
        ("class A\n  n : Int = 0\n  invariant n\nend\nputs 1", "7:13"),
    ]
    .into_iter()
    .enumerate()
    {
        let folder = save(&format!("only_mistakes_{i}"), &format!("{noisy}{code}"));
        let built = dzyga(&folder, &["build", FLAG, "a.dzg"]);
        assert_eq!(built.0, Some(1), "{code}");
        assert!(
            built.2.starts_with(&format!("a.dzg:{place}: ")),
            "{}",
            built.2
        );
        assert_eq!(built, dzyga(&folder, &["build", "a.dzg"]), "{code}");
        assert_eq!(files(&folder), ["a.dzg"]);
    }
}

#[test]
fn unsupported_code_in_ensures_is_not_in_the_way() {
    let source = "error Bad\nend\ndef fails(n : Int) : Bool raises Bad\n  n > 0\nend\n\
                  def f(n : Int) : Int\n  ensures fails(n) rescue false\n  n\nend\nputs f(1)";
    let folder = save("only_unsupported", source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.starts_with("a.dzg:7:11: not supported yet"),
        "{errors}"
    );
    assert_eq!(only_requires(&folder), done("1\n"));
}

#[test]
fn warning_is_shown_once() {
    let folder = save("only_warning", "n = 5\nfor n in 1..2\n  puts n\nend");
    let built = dzyga(&folder, &["build", FLAG, "a.dzg"]);
    assert_eq!((built.0, &*built.1), (Some(0), ""));
    assert_eq!(built.2.matches("warning: ").count(), 1, "{}", built.2);
    assert_eq!(built, dzyga(&folder, &["build", "a.dzg"]));
}

const BROKEN: &str = "def f(n : Int) : Int\n  ensures result > n\n  n\nend\nputs f(1)";

#[test]
fn order_of_options() {
    let folder = save("only_order", BROKEN);
    for args in [
        &["build", FLAG, "-o", "app", "a.dzg"][..],
        &["build", "-o", "app", FLAG, "a.dzg"],
        &["build", FLAG, FLAG, "-o", "app", "a.dzg"],
    ] {
        assert_eq!(dzyga(&folder, args), done(""), "{args:?}");
        assert_eq!(program(&folder, "app"), done("1\n"), "{args:?}");
        assert_eq!(files(&folder), ["a.dzg", "app"]);
        fs::remove_file(folder.join("app")).unwrap();
    }
}

#[test]
fn builds_replace_each_other() {
    let folder = save("only_again", BROKEN);
    broken_without_it(&folder, "`ensures result > n`");
    assert_eq!(only_requires(&folder), done("1\n"));
    broken_without_it(&folder, "`ensures result > n`");
    assert_eq!(files(&folder), ["a", "a.dzg"]);
}

#[test]
fn only_build_has_it() {
    let folder = save("only_build", "puts ARGS");
    for command in ["run", "test"] {
        let (code, output, errors) = dzyga(&folder, &[command, FLAG, "a.dzg"]);
        assert_eq!((code, &*output), (Some(2), ""), "{command}");
        assert!(
            errors.starts_with("dzyga: unknown option `--only-requires`"),
            "{errors}"
        );
    }
    let (code, output, _) = dzyga(&folder, &["run", "a.dzg", FLAG]);
    assert_eq!((code, &*output), (Some(0), "[\"--only-requires\"]\n"));
    fs::write(folder.join("a.dzg"), BROKEN).unwrap();
    let (code, _, errors) = dzyga(&folder, &["run", "a.dzg", FLAG]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("`ensures result > n`"), "{errors}");
}

#[test]
fn function_with_a_block() {
    let source = "def half(n : Int, &block : Int -> Int) : Int\n  requires n > 0\n  \
                  ensures result > 1\n  block.call(n / 2)\nend\n\
                  puts half(2) { |x| x }\nputs half(0) { |x| x }";
    let folder = save("only_requires_block", source);
    let (code, output, errors) = only_requires(&folder);
    assert_eq!((code, &*output), (Some(1), "1\n"), "{errors}");
    let start = "a.dzg:7:6: RequiresError: contract of `half` is broken: `requires n > 0`";
    assert!(errors.starts_with(start), "{errors}");
    broken_without_it(
        &folder,
        "contract of `half` is broken: `ensures result > 1`",
    );
}
