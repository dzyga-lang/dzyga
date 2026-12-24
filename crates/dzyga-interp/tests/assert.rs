mod common;

use common::{check, execute, launch};
use dzyga_interp::Stop;

/// `assert` не прошёл: место, строки после `assert не прошёл` и вывод программы.
#[track_caller]
fn check_failed(source: &str, place: &str, lines: &[&str], expected: &str) {
    let mut message = "assert не прошёл".to_string();
    for line in lines {
        message += &format!("\n  {line}");
    }
    let failed = Some((place, message));
    assert_eq!(execute(source), (expected.to_string(), failed), "{source}");
}

/// Строка о разнице между этими значениями. `None`, если её нет.
#[track_caller]
fn difference(before: &str, left: &str, right: &str) -> Option<String> {
    let source = format!("{before}\nassert {left} == {right}");
    let (out, failed) = execute(&source);
    assert_eq!(out, "", "{source}");
    let (place, message) = failed.expect("проверка не должна пройти");
    assert_eq!(place, format!("{left} == {right}"));
    let last = message.lines().last().unwrap();
    last.strip_prefix("  разница: ").map(String::from)
}

#[track_caller]
fn check_difference(before: &str, left: &str, right: &str, expected: &str) {
    let found = difference(before, left, right);
    assert_eq!(found.as_deref(), Some(expected), "{left} == {right}");
}

// Что проверяет

#[test]
fn passed_assert_is_silent() {
    check(
        "assert 1 == 1\nassert 0\nassert \"a\"\nputs \"дальше\"",
        "дальше\n",
    );
    check("assert 1 == 2 if false\nputs 1", "1\n");
    check("assert = 1\nputs assert + 1", "2\n");
}

#[test]
fn condition_is_evaluated_once() {
    let next_id = "class Ids\n  id : Int = 0\n  def next_id : Int\n    puts \"вызов\"\n    \
                   id += 1\n    id\n  end\nend\nids = Ids.new\n";
    check(&format!("{next_id}assert ids.next_id == 1"), "вызов\n");
    check_failed(
        &format!("{next_id}assert ids.next_id == 5"),
        "ids.next_id == 5",
        &["слева:  1", "справа: 5"],
        "вызов\n",
    );
    check_failed(
        &format!("{next_id}assert !ids.next_id"),
        "!ids.next_id",
        &["получилось: false"],
        "вызов\n",
    );
}

#[test]
fn assert_gives_nil() {
    check(
        "def f(n : Int) : Int?\n  assert n == 1\nend\nputs f(1) == nil\n\
         puts [1].map { |n| assert n == 1 }",
        "true\n[nil]\n",
    );
}

#[test]
fn breakage_in_the_condition() {
    let (out, failed) = execute("assert 1 / 0 == 1");
    let (place, message) = failed.unwrap();
    assert_eq!((out.as_str(), place), ("", "1 / 0"));
    assert_eq!(message, "panic: деление на ноль");
    let (_, stop) = launch("def f : Bool\n  exit 3\nend\nassert f");
    assert!(matches!(stop, Some(Stop::Exit { code: 3, .. })), "{stop:?}");
    let (_, stop) = launch("error A\nend\ndef f : Bool raises A\n  raise A\nend\nassert try f");
    assert!(matches!(stop, Some(Stop::Raised(_))), "{stop:?}");
}

// Не прошла

#[test]
fn rescue_does_not_catch_it() {
    check_failed(
        "begin\n  assert 1 == 2\n  puts 1\nrescue Error\n  puts \"поймали\"\nfinally\n  \
         puts \"закрыли\"\nend\nputs 2",
        "1 == 2",
        &["слева:  1", "справа: 2"],
        "закрыли\n",
    );
    check_failed(
        "def f : Bool\n  assert nil\n  true\nend\nputs f rescue 5",
        "nil",
        &["получилось: nil"],
        "",
    );
}

// Стороны

#[test]
fn both_sides() {
    let cart = "class Cart\n  total : Int\nend\ncart = Cart.new(total: 250)\n";
    check_failed(
        &format!("{cart}assert cart.total == 300"),
        "cart.total == 300",
        &["слева:  250", "справа: 300"],
        "",
    );
    let same = ["слева:  \"1\"", "справа: \"1\""];
    check_failed("assert \"1\" != \"1\"", "\"1\" != \"1\"", &same, "");
    let five = ["слева:  5", "справа: 5"];
    check_failed("price = 5\nassert price > 5", "price > 5", &five, "");
    check_failed("assert 5 < 5", "5 < 5", &five, "");
    let sides = ["слева:  6", "справа: 5"];
    check_failed("assert 6 <= 5", "6 <= 5", &sides, "");
    let sides = ["слева:  5", "справа: 6"];
    check_failed("assert 5 >= 6", "5 >= 6", &sides, "");
}

#[test]
fn sides_look_like_in_an_array() {
    check_failed(
        "assert nil == :a",
        "nil == :a",
        &["слева:  nil", "справа: :a"],
        "",
    );
    check_failed(
        "enum Status\n  ok\n  bad(code : Int)\nend\nassert Status.bad(5) == Status.ok",
        "Status.bad(5) == Status.ok",
        &["слева:  bad(code: 5)", "справа: ok"],
        "",
    );
    check_failed(
        "class A\n  n : Int\n  def to_s : String\n    \"<#{n}>\"\n  end\nend\n\
         a = A.new(n: 1)\nb = A.new(n: 2)\nassert a == b",
        "a == b",
        &["слева:  <1>", "справа: <2>"],
        "",
    );
}

#[test]
fn not_a_comparison() {
    check_failed(
        "class User\n  active : Bool\n  def active? : Bool\n    active\n  end\nend\n\
         user = User.new(active: false)\nassert user.active?",
        "user.active?",
        &["получилось: false"],
        "",
    );
    check_failed(
        "assert \"abc\".to_i",
        "\"abc\".to_i",
        &["получилось: nil"],
        "",
    );
}

#[test]
fn place_without_try() {
    let find = "error Missing\nend\ndef find : Int raises Missing\n  30\nend\n";
    check_failed(
        &format!("{find}assert try find == 20"),
        "find == 20",
        &["слева:  30", "справа: 20"],
        "",
    );
    check_failed(
        &format!("{find}assert try find > 5 && find < 7"),
        "find < 7",
        &["слева:  30", "справа: 7"],
        "",
    );
}

#[test]
fn only_the_failed_part_of_and() {
    let start = "a = 1\nb = 5\n";
    check_failed(
        &format!("{start}assert a == 1 && b == 2"),
        "b == 2",
        &["слева:  5", "справа: 2"],
        "",
    );
    check_failed(
        &format!("{start}assert a == 2 && 1 / 0 == 1"),
        "a == 2",
        &["слева:  1", "справа: 2"],
        "",
    );
    check_failed(
        &format!("{start}assert a == 2 || b == 2"),
        "a == 2 || b == 2",
        &["получилось: false"],
        "",
    );
}

// Разница

#[test]
fn difference_in_strings() {
    check_difference("", "\"abc\"", "\"abd\"", "символ 3: \"c\" и \"d\"");
    check_difference("", "\"ab\"", "\"abc\"", "символ 3: ничего и \"c\"");
    check_difference("", "\"ёж\"", "\"ё\"", "символ 2: \"ж\" и ничего");
    check_difference("", "\"\"", "\"a\"", "символ 1: ничего и \"a\"");
    check_difference("", "\"a\\nb\"", "\"a\\nc\"", "строка 2: \"b\" и \"c\"");
    check_difference("", "\"a\"", "\"a\\n\"", "строка 2: ничего и \"\"");
}

#[test]
fn difference_in_arrays() {
    check_difference("", "[1, 2, 3]", "[1, 5, 3]", "[1]: 2 и 5");
    check_difference("", "[1]", "[1, 2]", "[1]: ничего и 2");
    check_difference("", "[1, 2]", "[1]", "[1]: 2 и ничего");
    // У вложенных видно только внешнее место.
    let nested = "[1]: [2, 3] и [2, 4]";
    check_difference("", "[[1], [2, 3]]", "[[1], [2, 4]]", nested);
    // Длина разная, поэтому до сравнения типов дело не доходит.
    check_difference("", "[1, 2]", "[\"a\"]", "[0]: 1 и \"a\"");
}

#[test]
fn difference_in_hashes() {
    let ann = "{\"Аня\" => 30}";
    check_difference("", ann, "{\"Аня\" => 31}", "[\"Аня\"]: 30 и 31");
    check_difference("", ann, "{\"Борис\" => 25}", "[\"Аня\"]: 30 и ничего");
    let both = "{\"Аня\" => 30, \"Борис\" => 25}";
    check_difference("", ann, both, "[\"Борис\"]: ничего и 25");
    check_difference("", "{1 => nil}", "{2 => nil}", "[1]: nil и ничего");
    check_difference("", "{1 => 1, 2 => 2}", "{\"a\" => 1}", "[1]: 1 и ничего");
}

#[test]
fn difference_in_structs() {
    let point = "struct Point\n  x : Int\n  y : Int\nend";
    let (left, right) = ("Point.new(x: 1, y: 2)", "Point.new(x: 1, y: 5)");
    check_difference(point, left, right, "y: 2 и 5");
}

#[test]
fn no_place_in_a_struct_with_its_own_equality() {
    let own = "struct Point\n  x : Int\n  def ==(other : Point) : Bool\n    x + 1 == other.x\n  \
               end\n  def hash : Int\n    1\n  end\nend";
    assert_eq!(difference(own, "Point.new(x: 1)", "Point.new(x: 5)"), None);
}

#[test]
fn private_field_is_not_shown() {
    let user = "struct User\n  private pin : Int\n  name : String\nend";
    let (left, right) = (
        "User.new(pin: 1, name: \"a\")",
        "User.new(pin: 2, name: \"b\")",
    );
    check_difference(user, left, right, "name: \"a\" и \"b\"");
}

#[test]
fn no_difference_for_other_values() {
    assert_eq!(difference("", "1", "2"), None);
    assert_eq!(difference("", "(1, 2)", "(1, 3)"), None);
    assert_eq!(difference("", "Set[1]", "Set[2]"), None);
    assert_eq!(difference("", "nil", "[1]"), None);
    let (_, failed) = execute("assert [1] != [1]");
    assert!(!failed.unwrap().1.contains("разница"));
}

#[test]
fn different_objects_with_one_text() {
    let same = "текст одинаковый, но это не равные значения";
    let user = "class User\n  name : String\nend";
    let new = "User.new(name: \"Аня\")";
    check_difference(user, new, new, same);
    let source = format!("{user}\nassert {new} == {new}");
    let (_, message) = execute(&source).1.unwrap();
    assert_eq!(message.matches("User(name: \"Аня\")").count(), 2);
    let array = format!("[{new}]");
    check_difference(user, &array, &array, same);
}

#[test]
fn own_code_finds_the_difference() {
    // Свой `==` вызываем и в поиске, свой `to_s` и для ключа.
    let id = "class Id\n  n : Int\n  def ==(other : Id) : Bool\n    n == other.n\n  end\n  \
              def hash : Int\n    n\n  end\n  def to_s : String\n    \"id#{n}\"\n  end\nend";
    check_difference(
        id,
        "[Id.new(n: 1), Id.new(n: 2)]",
        "[Id.new(n: 1), Id.new(n: 3)]",
        "[1]: id2 и id3",
    );
    check_difference(
        id,
        "{Id.new(n: 1) => 1, Id.new(n: 2) => 2}",
        "{Id.new(n: 1) => 1, Id.new(n: 2) => 3}",
        "[id2]: 2 и 3",
    );
    check_difference(
        id,
        "{Id.new(n: 1) => 1}",
        "{Id.new(n: 1) => 1, Id.new(n: 2) => 3}",
        "[id2]: ничего и 3",
    );
}

// Поломка при показе

#[test]
fn own_to_s_breaks() {
    for (code, reason) in [
        ("1 / 0", "деление на ноль"),
        ("exit 0", "сработал `exit 0`"),
        ("panic \"стоп\"", "стоп"),
        ("assert 1 == 2", "assert не прошёл"),
        ("to_s", "слишком глубокая рекурсия"),
    ] {
        let source = format!(
            "class A\n  n : Int\n  def to_s : String\n    {code}\n    \"a\"\n  end\nend\n\
             a = A.new(n: 1)\nb = A.new(n: 2)\nbegin\n  assert a == b\nfinally\n  puts 1\nend"
        );
        let line = format!("значения показать не получилось: {reason}");
        check_failed(&source, "a == b", &[&line], "1\n");
    }
}

#[test]
fn own_equality_breaks_in_the_search() {
    // Первое сравнение проходит, а при поиске разницы `==` вызывают снова.
    let source = "CALLS = [0]\nclass A\n  n : Int\n  def ==(other : A) : Bool\n    \
                  CALLS[0] += 1\n    1 / 0 if CALLS[0] > 1\n    false\n  end\n  \
                  def hash : Int\n    n\n  end\nend\nassert [A.new(n: 1)] == [A.new(n: 2)]";
    check_failed(
        source,
        "[A.new(n: 1)] == [A.new(n: 2)]",
        &[
            "слева:  [A(n: 1)]",
            "справа: [A(n: 2)]",
            "значения показать не получилось: деление на ноль",
        ],
        "",
    );
}

#[test]
fn failed_deep_in_the_stack() {
    // Места для служебного вызова уже нет, но говорим всё равно об `assert`.
    for depth in 9_990..10_010 {
        let source =
            format!("def f(n : Int)\n  assert 1 == 2 if n == 0\n  f(n - 1)\nend\nf({depth})");
        let message = execute(&source).1.unwrap().1;
        assert!(
            message.starts_with("assert не прошёл\n  слева:  1")
                || message == "panic: слишком глубокая рекурсия",
            "{message}"
        );
    }
}
