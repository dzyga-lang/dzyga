//! Сценарии спеки `ranges`. Ошибки до запуска проверяют тесты `dzyga-ir`.

mod common;
use common::{check, check_panic, execute};

const MAX: &str = "9223372036854775807";
const MIN: &str = "-9223372036854775808";

/// Каждое выражение печатает свою строку.
#[track_caller]
fn check_values(cases: &[(&str, &str)]) {
    for (code, expected) in cases {
        let source = format!("x = {code}\nputs [x]");
        check(&source, &format!("[{expected}]\n"));
    }
}

// Диапазон это значение

#[test]
fn range_is_a_value() {
    check(
        "def total(days : Range) : Int\n  days.sum\nend\nweek = 1..7\nputs total(week)",
        "28\n",
    );
    check(
        "WEEK = 1..7\ndef size(days : Range = WEEK) : Int\n  days.size\nend\nputs size, size(1..2)",
        "7\n2\n",
    );
    check("n = 3\nr = 1..n\nn = 5\nputs r", "1..3\n");
    check("puts 1 + 1..2 * 3", "2..6\n");
    check("puts(if 5..1 then \"да\" else \"нет\" end)", "да\n");
    check(
        "r = 1..2\nf = ->() { r }\nputs f.call, [r, 3..], {1 => r}, (r, 1)",
        "1..2\n[1..2, 3..]\n{1 => 1..2}\n(1..2, 1)\n",
    );
    check(
        "def a : Int\n  puts \"a\"\n  1\nend\ndef b : Int\n  puts \"b\"\n  2\nend\nr = a..b\nputs r, r",
        "a\nb\n1..2\n1..2\n",
    );
}

#[test]
fn bound_is_not_an_integer() {
    for (code, place, ty) in [
        ("x = 1..2.5", "2.5", "Float"),
        ("x = \"a\"..\"c\"", "\"a\"", "String"),
        ("x = 1..nil", "nil", "nil"),
        ("x = nil..", "nil", "nil"),
    ] {
        let message = format!("граница диапазона это `{ty}`, а нужен `Int`");
        check_panic(code, place, &message);
    }
}

// Вывод

#[test]
fn text_of_a_range() {
    check(
        "puts 1..3, 1...3, (1..), (1...), (-2..2)",
        "1..3\n1...3\n1..\n1...\n-2..2\n",
    );
    check(
        "puts \"дни #{1..3}\", (1..3).to_s, [1..3]",
        "дни 1..3\n1..3\n[1..3]\n",
    );
}

// Сравнение

#[test]
fn comparing_ranges() {
    check_values(&[
        ("(1..3) == (1..3)", "true"),
        ("(1..) == (1..)", "true"),
        ("(1..3) == (1..4)", "false"),
        ("(1..3) == (1...4)", "false"),
        ("(1..3) == (1..)", "false"),
        ("(1..3) == nil", "false"),
        ("(1..3) != (1..4)", "true"),
        ("(5..1) == (4..1)", "false"),
        ("[1..3].include?(1..3)", "true"),
    ]);
    check_panic(
        "(1..3) == [1, 2, 3]",
        "(1..3) == [1, 2, 3]",
        "`==` не подходит для `Range` и `Array`",
    );
    for op in ["<", "<=", ">", ">=", "<=>"] {
        let code = format!("(1..3) {op} (1..4)");
        let message = format!("`{op}` не подходит для `Range` и `Range`");
        check_panic(&code, &code, &message);
    }
}

// Обход с блоком

#[test]
fn each_over_a_range() {
    check("puts (1..2).each { |n| puts n }", "1\n2\n1..2\n");
    check(
        "(9223372036854775806..9223372036854775807).each { |n| puts n }\nputs 0",
        "9223372036854775806\n9223372036854775807\n0\n",
    );
    check(
        &format!("({MIN}...-9223372036854775806).each {{ |n| puts n }}"),
        "-9223372036854775808\n-9223372036854775807\n",
    );
}

#[test]
fn map_and_select_over_a_range() {
    check_values(&[
        ("(1...4).map { |n| n * n }", "[1, 4, 9]"),
        ("(1..7).select { |n| n % 3 == 0 }", "[3, 6]"),
        ("(5..1).map { |n| puts n }", "[]"),
        ("(1...1).map { |n| puts n }", "[]"),
        ("(5..1).select { |n| puts n }", "[]"),
        ("(1..3).map(&:to_s)", "[\"1\", \"2\", \"3\"]"),
        ("(1..3).map { |n| next 0 if n == 2\n n }", "[1, 0, 3]"),
    ]);
    check(
        "double = ->(x : Int) { x * 2 }\nputs (1..3).map(&double)",
        "[2, 4, 6]\n",
    );
    check(
        "def f : Int\n  (1..3).each { |n| return n * 10 if n == 2 }\n  0\nend\nputs f",
        "20\n",
    );
}

#[test]
fn biggest_ranges_start_at_once() {
    let whole = format!("({MIN}..{MAX})");
    check(
        &format!("puts {whole}.each {{ |n| break n }}"),
        &format!("{MIN}\n"),
    );
    check(&format!("{whole}.select {{ |n| break }}\nputs 1"), "1\n");
    check(
        &format!("({MAX}..{MIN}).each {{ |n| puts n }}\nputs 1"),
        "1\n",
    );
    check(
        &format!("({MIN}...{MIN}).each {{ |n| puts n }}\nputs 1"),
        "1\n",
    );
}

// Методы

#[test]
fn size_and_sum() {
    check_values(&[
        ("(1..7).size", "7"),
        ("(1...7).size", "6"),
        ("(1..100).sum", "5050"),
        ("(-2..2).sum", "0"),
        ("(5..1).size", "0"),
        ("(5..1).sum", "0"),
        ("(1...1).size", "0"),
        ("(5..5).sum", "5"),
        ("(1..1_000_000_000).sum", "500000000500000000"),
        ("(1..9223372036854775807).size", MAX),
    ]);
    // Чисел больше, чем помещается в `Int`, а сумма маленькая.
    check(
        &format!("puts ({MIN}..{MAX}).sum"),
        "-9223372036854775808\n",
    );
    check(&format!("puts (-{MAX}..{MAX}).sum"), "0\n");
    check(&format!("puts ({MIN}...{MIN}).size"), "0\n");
}

#[test]
fn range_into_an_array() {
    check_values(&[
        ("(1..3).to_a", "[1, 2, 3]"),
        ("(1...3).to_a", "[1, 2]"),
        ("(5..1).to_a", "[]"),
        (
            "(9223372036854775806..9223372036854775807).to_a",
            "[9223372036854775806, 9223372036854775807]",
        ),
    ]);
    check(
        "r = 1..2\na = r.to_a\na << 5\nputs a, r.to_a",
        "[1, 2, 5]\n[1, 2]\n",
    );
}

#[test]
fn search_in_a_range() {
    check_values(&[
        ("(1..3).include?(3)", "true"),
        ("(1...3).include?(3)", "false"),
        ("(1...3).include?(2.5)", "true"),
        ("(1..3).include?(3.5)", "false"),
        ("(1..3).include?(0.5)", "false"),
        ("(5..1).include?(3)", "false"),
        ("(1..3).include?(nil)", "false"),
        ("(1..).include?(1000)", "true"),
        ("(1..).include?(0)", "false"),
        // Рядом с такими числами соседние `Int` в `Float` не различить.
        ("(1..9007199254740993).include?(9007199254740992.0)", "true"),
        ("(9007199254740993..).include?(9007199254740992.0)", "false"),
        ("(1..9223372036854775807).include?(1e300)", "false"),
        ("(1..).include?(1e300)", "true"),
    ]);
    check_panic(
        "(1..3).include?(\"a\")",
        "(1..3).include?(\"a\")",
        "`include?`: в `Range` ищут число, а это `String`",
    );
}

#[test]
fn too_many_numbers() {
    for (range, name, reason) in [
        (format!("-1..{MAX}"), "size", "не помещается в `Int`"),
        (format!("{MIN}..{MAX}"), "size", "не помещается в `Int`"),
        (format!("1..{MAX}"), "sum", "не помещается в `Int`"),
        (format!("{MIN}..-1"), "sum", "не помещается в `Int`"),
        (format!("1..{MAX}"), "to_a", "не хватает памяти"),
        (format!("{MIN}..{MAX}"), "to_a", "не хватает памяти"),
    ] {
        let code = format!("({range}).{name}");
        let (_, panic) = execute(&code);
        let (place, message) = panic.unwrap();
        assert_eq!(place, code);
        assert!(
            message.contains(name) && message.ends_with(reason),
            "{message}"
        );
    }
}

// Без конца

#[test]
fn endless_range() {
    check("puts (1..).each { |n| break n if n * n > 50 }", "8\n");
    check("puts (1...).map { |n| break n if n > 3 }", "4\n");
    for name in ["size", "sum", "to_a"] {
        let code = format!("(1..).{name}");
        let message = format!("`{name}`: у диапазона `1..` нет конца");
        check_panic(&code, &code, &message);
    }
}

#[test]
fn numbers_have_run_out() {
    let overflow = format!("переполнение `Int`: {MAX} + 1");
    for (code, place) in [
        (format!("({MAX}..).each {{ |n| puts n }}"), None),
        (format!("r = {MAX}..\nfor n in r\n  puts n\nend"), Some("r")),
    ] {
        let (out, panic) = execute(&code);
        assert_eq!(out, format!("{MAX}\n"));
        let expected = (place.unwrap_or(&code), format!("panic: {overflow}"));
        assert_eq!(panic, Some(expected));
    }
}

// Неверные вызовы

#[test]
fn wrong_calls() {
    for (code, message) in [
        ("(1..3).sort", "у `Range` нет метода `sort`"),
        ("(1..3).map", "методу `map` нужен блок"),
        ("(1..3).size { |n| n }", "метод `size` блок не принимает"),
        (
            "(1..3).each { |a, b| puts a }",
            "у блока для `each` должен быть один параметр, а здесь 2",
        ),
        ("(1..3).size(1)", "у метода `size` нет аргументов"),
        (
            "(1..3).include?",
            "у метода `include?` должен быть один аргумент",
        ),
        ("(1..3).each(1) { |n| n }", "у метода `each` нет аргументов"),
        ("(1..3) + 1", "`+` не подходит для `Range` и `Int`"),
        ("-(1..3)", "`-` не подходит для `Range`"),
    ] {
        check_panic(code, code, message);
    }
    for name in ["size", "each", "to_s"] {
        let code = format!("(1..3).{name}!");
        let (_, panic) = execute(&code);
        let message = panic.unwrap().1;
        assert!(message.contains(name) && message.contains('!'), "{message}");
    }
}

#[test]
fn index_of_a_range() {
    for (code, message) in [
        ("r[0]", "`[]` не подходит для `Range`"),
        ("r[0..1]", "`[]` не подходит для `Range`"),
        ("r << 4", "`<<` не подходит для `Range` и `Int`"),
    ] {
        check_panic(&format!("r = 1..3\n{code}"), code, message);
    }
    let (_, panic) = execute("r = 1..3\nr[0] = 5");
    assert_eq!(panic.unwrap().1, "panic: `[]` не подходит для `Range`");
}

#[test]
fn method_after_a_range_without_brackets() {
    check_panic("1..3.size", "3.size", "у `Int` нет метода `size`");
}

// Без начала

#[test]
fn range_without_a_start() {
    check_values(&[
        ("(..5).include?(5)", "true"),
        ("(...5).include?(5)", "false"),
        ("(..5).include?(6)", "false"),
        ("(..5).include?(-100)", "true"),
        ("(..5).include?(2.5)", "true"),
        ("(..5).include?(nil)", "false"),
        ("..5", "..5"),
        ("...-1", "...-1"),
        ("(..5) == (..5)", "true"),
        ("(..5) == (...5)", "false"),
        ("(..5) == (0..5)", "false"),
        ("(..5) == (5..)", "false"),
        ("Set[..5, ..5, 5.., ...5].size", "3"),
    ]);
    check("puts (..5), (...-1), [..5]", "..5\n...-1\n[..5]\n");
    check(
        "COLD = ..0\ndef has(r : Range, n : Int) : Bool\n  r.include?(n)\nend\nputs has(COLD, -5)",
        "true\n",
    );
    check_panic(
        "x = (..5).include?(\"a\")",
        "(..5).include?(\"a\")",
        "`include?`: в `Range` ищут число, а это `String`",
    );
}

#[test]
fn nothing_to_start_from() {
    let walk = "у диапазона `..5` нет начала, обойти его нельзя";
    for method in ["each", "map", "select"] {
        let code = format!("(..5).{method} {{ |n| puts n }}");
        assert_eq!(
            execute(&code),
            (
                String::new(),
                Some((code.as_str(), format!("panic: {walk}")))
            )
        );
    }
    for name in ["size", "sum", "to_a"] {
        let code = format!("(..5).{name}");
        let message = format!("`{name}`: у диапазона `..5` нет начала");
        check_panic(&format!("x = {code}"), &code, &message);
    }
    for (source, place) in [
        ("for n in ..5\n  puts n\nend", "..5"),
        ("r = ..5\nfor n in r\n  puts n\nend", "r"),
        ("for a, b in ..5\n  puts a\nend", "..5"),
    ] {
        let expected = (String::new(), Some((place, format!("panic: {walk}"))));
        assert_eq!(execute(source), expected);
    }
    check_panic(
        "puts(*(..5))",
        "*(..5)",
        "у диапазона `..5` нет начала, разложить его через `*` нельзя",
    );
    for (bound, name) in [("2.5", "Float"), ("nil", "nil")] {
        let message = format!("граница диапазона это `{name}`, а нужен `Int`");
        check_panic(&format!("x = ..{bound}"), bound, &message);
        check_panic(&format!("for n in ..{bound}\nend"), bound, &message);
    }
}
