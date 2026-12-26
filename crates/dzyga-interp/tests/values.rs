//! Scenarios of the `values` spec.

mod common;
use common::{check, check_dynamic, check_panic, execute};

/// The value of each expression as `puts` prints it.
#[track_caller]
fn shows(cases: &[(&str, &str)]) {
    for (code, expected) in cases {
        assert_eq!(
            execute(&format!("puts({code})")),
            (format!("{expected}\n"), None),
            "{code}"
        );
    }
}

#[test]
fn overflow() {
    let max = "9223372036854775807";
    let min = "-9223372036854775808";
    for code in [
        format!("{max} + 1"),
        format!("{min} - 1"),
        format!("{max} * 2"),
        format!("{min} / -1"),
        format!("-({min})"),
    ] {
        let source = format!("puts({code})");
        let (place, message) = execute(&source).1.unwrap();
        assert_eq!(place, code);
        assert!(
            message.starts_with("OverflowError: `Int` overflow"),
            "{message}"
        );
    }
}

#[test]
fn smallest_integer() {
    shows(&[
        ("-9223372036854775808", "-9223372036854775808"),
        ("-9223372036854775808 % -1", "0"),
    ]);
}

#[test]
fn wrapping_operations() {
    shows(&[
        ("9223372036854775807 +% 1", "-9223372036854775808"),
        ("-9223372036854775808 -% 1", "9223372036854775807"),
        ("9223372036854775807 *% 2", "-2"),
    ]);
}

#[test]
fn integer_division() {
    shows(&[
        ("7 / 2", "3"),
        ("7 % 2", "1"),
        ("-7 / 2", "-4"),
        ("-7 % 3", "2"),
        ("7 / -2", "-4"),
        ("7 % -3", "-2"),
        ("-7 / -2", "3"),
        ("-7 % -3", "-1"),
        ("-6 / 2", "-3"),
        ("-6 % 3", "0"),
    ]);
}

#[test]
fn division_by_zero() {
    for code in ["5 / 0", "5 % 0", "1.0 / 0", "1 / 0.0", "1.0 % 0"] {
        check_panic(
            &format!("puts {code}"),
            code,
            "ZeroDivisionError: division by zero",
        );
    }
}

#[test]
fn float_overflow() {
    let cases = [
        ("1e300 * 1e300", "1e300 * 1e300"),
        ("1e308 + 1e308", "1e308 + 1e308"),
        ("-1e308 - 1e308", "-1e308 - 1e308"),
        ("1e300 / 1e-300", "1e300 / 1e-300"),
        ("1e308 * 10", "1e308 * 10.0"),
    ];
    for (code, text) in cases {
        let message = format!("OverflowError: `Float` overflow: {text}");
        check_panic(&format!("puts({code})"), code, &message);
    }
    check_panic(
        "x = 1e300\nx *= 1e300",
        "x *= 1e300",
        "OverflowError: `Float` overflow: 1e300 * 1e300",
    );
    shows(&[("1e300 * 10", "1e301"), ("1e-300 * 1e-300", "0.0")]);
}

#[test]
fn string_order() {
    shows(&[
        ("\"a\" < \"b\"", "true"),
        ("\"b\" < \"a\"", "false"),
        ("\"ab\" > \"a\"", "true"),
        ("\"a\" <= \"a\"", "true"),
        ("\"a\" >= \"b\"", "false"),
        ("\"\" < \"a\"", "true"),
        ("\"Ω\" < \"α\"", "true"),
        ("\"é\" > \"z\"", "true"),
    ]);
}

#[test]
fn integers_with_floats() {
    shows(&[
        ("1 + 1.5", "2.5"),
        ("7 / 2.0", "3.5"),
        ("7.to_f / 2", "3.5"),
        ("2 - 0.5", "1.5"),
        ("2 * 1.5", "3.0"),
        ("-7.5 % 2", "0.5"),
        ("1 == 1.0", "true"),
        ("1 != 1.0", "false"),
        ("2 < 2.5", "true"),
        ("2.5 >= 3", "false"),
    ]);
}

#[test]
fn integer_in_code_where_float_is_written() {
    check("speed : Float = 2\nputs speed", "2.0\n");
    check("SPEED : Float = 2\nputs SPEED", "2.0\n");
    check(
        "def half(x : Float) : Float\n  x / 2\nend\nputs half(3)",
        "1.5\n",
    );
    check("def two : Float\n  2\nend\nputs two", "2.0\n");
    check("speed : Float? = 2\nputs speed", "2.0\n");
    check(
        "speed : Float = if true then 1 else 2 end\nputs speed",
        "1.0\n",
    );
    check("speed : Float = 2.5\nspeed = 3\nputs speed", "3.0\n");
}

#[test]
fn computed_integer_stays_integer() {
    check("x : Float = 1 + 2\nputs x", "3\n");
}

#[test]
fn number_conversion() {
    shows(&[
        ("-2.5.to_i", "-2"),
        ("-2.5.floor", "-3"),
        ("-2.5.round", "-3"),
        ("2.5.round", "3"),
        ("2.4.round", "2"),
        ("7.to_f", "7.0"),
        ("-9223372036854775808.0.to_i", "-9223372036854775808"),
    ]);
}

#[test]
fn absolute_value() {
    shows(&[("-2.abs", "2"), ("2.abs", "2"), ("-2.5.abs", "2.5")]);
    let code = "-9223372036854775808.abs";
    let message = "OverflowError: `Int` overflow: (-9223372036854775808).abs";
    check_panic(&format!("puts({code})"), code, message);
}

#[test]
fn float_too_big_for_integer() {
    for method in ["to_i", "floor", "round"] {
        let code = format!("1e300.{method}");
        let message = format!("OverflowError: `{method}`: 1e300 does not fit in `Int`");
        check_panic(&format!("puts {code}"), &code, &message);
    }
    // 2^63: one more than the biggest `Int`.
    let code = "9223372036854775808.0.to_i";
    let source = format!("puts {code}");
    assert_eq!(execute(&source).1.unwrap().0, code);
}

#[test]
fn number_from_string() {
    shows(&[
        ("\"42\".to_i", "42"),
        ("\"-42\".to_i", "-42"),
        ("\"+5\".to_i", "5"),
        ("\"-5\".to_i", "-5"),
        ("\" 42 \".to_i == nil", "true"),
        ("\"1_000\".to_i == nil", "true"),
        ("\"1.5\".to_i == nil", "true"),
        ("\"99999999999999999999\".to_i == nil", "true"),
        ("\"1e999\".to_f == nil", "true"),
        ("\".5\".to_f == nil", "true"),
        ("\"5.\".to_f == nil", "true"),
        ("\"abc\".to_i == nil", "true"),
        ("\"42abc\".to_i == nil", "true"),
        ("\"\".to_i == nil", "true"),
        ("\"1.5\".to_f", "1.5"),
        ("\"-2\".to_f", "-2.0"),
        ("\"1e3\".to_f", "1000.0"),
        ("\"1.5x\".to_f == nil", "true"),
        ("\"inf\".to_f == nil", "true"),
        ("\"NaN\".to_f == nil", "true"),
    ]);
}

#[test]
fn equality() {
    shows(&[
        ("\"αβ\" == \"αβ\"", "true"),
        ("\"αβ\" != \"αβ\"", "false"),
        (":ok == :ok", "true"),
        (":ok == :no", "false"),
        ("true == false", "false"),
        ("nil == nil", "true"),
        ("nil == 1", "false"),
        ("\"a\" != nil", "true"),
    ]);
}

#[test]
fn equality_of_lambdas() {
    check(
        "double = ->(x : Int) { x * 2 }\na = double\nputs a == double, [double].include?(a)",
        "true\ntrue\n",
    );
    shows(&[
        ("->() { 5 } == ->() { 5 }", "false"),
        ("->() { 5 } == nil", "false"),
    ]);
    // Each time another lambda is created, even if the code is the same.
    check(
        "def f : (() -> Int)\n  ->() { 5 }\nend\nputs f == f, f != f",
        "false\ntrue\n",
    );
    check_panic(
        "puts(->() { 5 } == 5)",
        "->() { 5 } == 5",
        "TypeError: `==` does not work with `lambda` and `Int`",
    );
}

#[test]
fn equality_of_different_types() {
    check_panic(
        "puts(:ok == \"ok\")",
        ":ok == \"ok\"",
        "TypeError: `==` does not work with `Symbol` and `String`",
    );
    check_panic(
        "puts(1 != true)",
        "1 != true",
        "TypeError: `!=` does not work with `Int` and `Bool`",
    );
}

#[test]
fn operation_for_wrong_types() {
    let cases = [
        (
            "1 + \"a\"",
            "TypeError: `+` does not work with `Int` and `String`",
        ),
        (
            "nil < 1",
            "TypeError: `<` does not work with `nil` and `Int`",
        ),
        (
            "1.5 +% 1",
            "TypeError: `+%` does not work with `Float` and `Int`",
        ),
        (
            ":a < :b",
            "TypeError: `<` does not work with `Symbol` and `Symbol`",
        ),
        (
            "true > false",
            "TypeError: `>` does not work with `Bool` and `Bool`",
        ),
        (
            "\"a\" < 1",
            "TypeError: `<` does not work with `String` and `Int`",
        ),
        (
            "\"a\" * \"b\"",
            "TypeError: `*` does not work with `String` and `String`",
        ),
        ("-(\"a\")", "TypeError: `-` does not work with `String`"),
        (
            "->() { 5 } + 1",
            "TypeError: `+` does not work with `lambda` and `Int`",
        ),
    ];
    for (code, message) in cases {
        check_panic(&format!("puts({code})"), code, message);
    }
}

#[test]
fn adding_strings() {
    check_panic(
        "puts \"a\" + \"b\"",
        "\"a\" + \"b\"",
        "TypeError: `+` does not join `String` and `String`, write `\"#{a}#{b}\"`",
    );
}

#[test]
fn unknown_method() {
    check_panic(
        "puts 5.size",
        "5.size",
        "NoMethodError: `Int` has no method `size`",
    );
    for method in ["round", "floor", "to_i"] {
        let code = format!("7.{method}");
        let message = format!("NoMethodError: `Int` has no method `{method}`");
        check_panic(&format!("puts {code}"), &code, &message);
    }
    check_panic(
        "puts 1.5.to_f",
        "1.5.to_f",
        "NoMethodError: `Float` has no method `to_f`",
    );
    check_panic(
        "puts 5.to_s(2)",
        "5.to_s(2)",
        "CallError: method `to_s` takes no arguments",
    );
}

#[test]
fn text_of_values() {
    check("puts \"#{1} #{true} #{:ok}\"", "1 true ok\n");
    check("puts \"[#{nil}]\"", "[]\n");
    check("puts nil", "\n");
    shows(&[
        ("\"a\"", "a"),
        (":ok", "ok"),
        ("1.5.to_s", "1.5"),
        ("\"[#{nil.to_s}]\"", "[]"),
    ]);
}

#[test]
fn integer_in_array_where_float_is_written() {
    check(
        "prices : Array(Float) = [1, 2.5]\nputs prices",
        "[1.0, 2.5]\n",
    );
    check(
        "def first(items : Array(Float)) : Float\n  items[0]\nend\nputs first([1, 2])",
        "1.0\n",
    );
    check(
        "rows : Array(Array(Float)) = [[1], [2]]\nputs rows",
        "[[1.0], [2.0]]\n",
    );
    check(
        "prices : Array(Float) = []\nprices << 3\nputs prices",
        "[3.0]\n",
    );
}

#[test]
fn integer_put_into_an_array() {
    const PRICES: &str = "prices : Array(Float) = []\n";
    let run = |code: &str, output: &str| check(&format!("{PRICES}{code}"), output);
    run(
        "prices << -3\nprices << (true ? 3 : 4)\nputs prices",
        "[-3.0, 3.0]\n",
    );
    run(
        "prices << 3 << 4\nprices[0] = 5\nputs prices",
        "[5.0, 4.0]\n",
    );
    // A computed value stays as it is, and only a dynamic file can put it there.
    for code in [
        "prices << 1 + 2\nputs prices",
        "n = 3\nprices << n\nputs prices",
    ] {
        check_dynamic(&format!("{PRICES}{code}"), "[3]\n");
    }
    run("f = ->() { prices << 3 }\nf.call()\nputs prices", "[3.0]\n");
    check(
        "def add(prices : Array(Float))\n  prices << 3\n  prices[0] = 4\nend\n\
         prices = [1.5]\nadd(prices)\nputs prices",
        "[4.0, 3.0]\n",
    );
    // A dynamic file looks only at the type written for the variable.
    let car = "class Car\n  prices : Array(Float) = []\nend\ncar = Car.new\n";
    for (code, ordinary, dynamic) in [
        (
            "prices : Array(Float) = [1.5]\nprices <<= 3\nputs prices",
            "[1.5, 3.0]\n",
            "[1.5, 3]\n",
        ),
        (
            &format!("{car}car.prices << 3\ncar.prices[0] = 4\nputs car.prices"),
            "[4.0]\n",
            "[4]\n",
        ),
        (
            "rows : Array(Array(Float)) = [[]]\nrows[0] << 3\nputs rows",
            "[[3.0]]\n",
            "[[3]]\n",
        ),
        (
            "items = [1.5]\nitems << 3\nputs items",
            "[1.5, 3.0]\n",
            "[1.5, 3]\n",
        ),
    ] {
        check(code, ordinary);
        check_dynamic(code, dynamic);
    }
    // With another type nothing changes.
    check(
        "items : Array(Int) = [1]\nitems << 3\nputs items",
        "[1, 3]\n",
    );
}

const STATUS: &str = "enum Status\n  ok\n  failed\nend\n";

#[test]
fn number_and_symbol_in_a_hash() {
    check(
        "prices : Hash(String, Float) = {\"a\" => 2}\nputs prices",
        "{\"a\" => 2.0}\n",
    );
    // `ok` without a colon is a variant, not a symbol.
    check(
        &format!("{STATUS}rates : Hash(Status, Float) = {{:ok => 1, :failed => -2}}\nputs rates"),
        "{ok => 1.0, failed => -2.0}\n",
    );
    check(
        "h : Hash(Float, Int) = {1 => 1, 1.0 => 2}\nputs h",
        "{1.0 => 2}\n",
    );
}

#[test]
fn number_and_symbol_in_a_set() {
    check("s : Set(Float) = Set[1, 2]\nputs s", "Set[1.0, 2.0]\n");
    check(
        &format!("{STATUS}s : Set(Status) = Set[:ok]\nputs s"),
        "Set[ok]\n",
    );
}

#[test]
fn number_and_symbol_in_nested_collections() {
    check(
        "x : Hash(String, Array((Int, Float)))? = {\"a\" => [(1, 2)]}\nputs x",
        "{\"a\" => [(1, 2.0)]}\n",
    );
    check(
        &format!(
            "{STATUS}x : Hash(Status, Hash(Float, Set(Float?))) = {{:ok => {{1 => Set[2, nil]}}}}
puts x
y : Set((Status, Float)) = Set[(:ok, 1)]
puts y
z : Array(Set(Status)) = [Set[:ok]]
puts z
t : (Hash(String, Float), Set(Status)) = ({{\"a\" => 1}}, Set[:ok])
puts t"
        ),
        "{ok => {1.0 => Set[2.0, nil]}}
Set[(ok, 1.0)]
[Set[ok]]
({\"a\" => 1.0}, Set[ok])
",
    );
}

#[test]
fn collection_type_in_a_signature_and_a_field() {
    check(
        &format!(
            "{STATUS}def f(h : Hash(String, Float), s : Set(Float) = Set[1]) : Set(Status)
  puts h, s
  Set[:ok]
end
puts f({{\"a\" => 2}})
class A
  rates : Hash(Status, Float) = {{:ok => 3}}
end
puts A.new, A.new(rates: {{:failed => 4}})
x : Hash(String, Float)? = nil
x ??= {{\"a\" => 5}}
puts x"
        ),
        "{\"a\" => 2.0}
Set[1.0]
Set[ok]
A(rates: {ok => 3.0})
A(rates: {failed => 4.0})
{\"a\" => 5.0}
",
    );
}

#[test]
fn write_to_a_collection() {
    let prices = "prices : Hash(String, Float) = {}\nprices[\"a\"] = 2\nputs prices";
    check(prices, "{\"a\" => 2.0}\n");
    check_dynamic(prices, "{\"a\" => 2}\n");
    let set = "s : Set(Float) = Set[]\ns << 3\nputs s";
    check(set, "Set[3.0]\n");
    check_dynamic(set, "Set[3]\n");
}

#[test]
fn text_of_arrays() {
    shows(&[
        ("[1, 2]", "[1, 2]"),
        ("[]", "[]"),
        ("[[1], [2]]", "[[1], [2]]"),
        (r#"["a, b", "c"]"#, r#"["a, b", "c"]"#),
        ("[:ok, nil]", "[:ok, nil]"),
        ("[nil, true]", "[nil, true]"),
        ("[1.0, nil]", "[1.0, nil]"),
        (r#"["\"\n"]"#, r#"["\"\n"]"#),
        (r#"["\t\\"]"#, r#"["\t\\"]"#),
        (r##"["\#{x} #1"]"##, r##"["\#{x} #1"]"##),
        (r##""#{["a"]}""##, r#"["a"]"#),
        (r#"["a"].to_s"#, r#"["a"]"#),
    ]);
    check_dynamic("puts [:ok, nil, true, 1.0]", "[:ok, nil, true, 1.0]\n");
}

#[test]
fn text_of_lambdas() {
    let double = "double = ->(x : Int) { x * 2 }";
    check(
        &format!("{double}\nputs double, \"#{{double}}\", [double], double.to_s"),
        "<lambda>\n<lambda>\n[<lambda>]\n<lambda>\n",
    );
}

#[test]
fn text_of_floats() {
    shows(&[
        ("7.to_f", "7.0"),
        ("0.1 + 0.2", "0.30000000000000004"),
        ("1e5", "100000.0"),
        ("1e300", "1e300"),
        ("1.5e-9", "1.5e-9"),
    ]);
}

#[test]
fn strip_and_downcase() {
    shows(&[
        (r#""[#{"  a b\n".strip}]""#, "[a b]"),
        (r#""[#{"\t a\t".strip}]""#, "[a]"),
        (r#""Anya ÉTÉ 1".downcase"#, "anya été 1"),
    ]);
    check(
        "a = \" A \"\nb = a.strip\nc = a.downcase\nputs \"[#{a}]\"",
        "[ A ]\n",
    );
    check_panic(
        "5.strip",
        "5.strip",
        "NoMethodError: `Int` has no method `strip`",
    );
    let message = "CallError: method `strip` takes no arguments";
    check_panic("\"a\".strip(1)", "\"a\".strip(1)", message);
}

#[test]
fn size_of_a_string() {
    // A flag is two Unicode characters.
    check("puts \"café\".size, \"\".size, \"🇺🇦\".size", "4\n0\n2\n");
    let message = "CallError: method `size` takes no arguments";
    check_panic("\"a\".size(1)", "\"a\".size(1)", message);
}

#[test]
fn extra_zero_in_a_string() {
    // An extra zero is an error in code, but not in a string.
    shows(&[("\"010\".to_i", "10")]);
}

#[test]
fn bit_operators() {
    shows(&[
        ("12 & 10", "8"),
        ("12 | 10", "14"),
        ("12 ^ 10", "6"),
        ("~5", "-6"),
        ("~0", "-1"),
        ("(-1 & 255)", "255"),
        ("(-8 | 1)", "-7"),
    ]);
    check(
        "READ = 0b01\nWRITE = 0b10\nmode = READ | WRITE\n\
         puts mode & WRITE != 0, mode & ~WRITE",
        "true\n1\n",
    );
}

#[test]
fn bit_operators_need_integers() {
    for (code, message) in [
        (
            "1 & 2.0",
            "TypeError: `&` does not work with `Int` and `Float`",
        ),
        (
            "\"a\" | \"b\"",
            "TypeError: `|` does not work with `String` and `String`",
        ),
        (
            "[1] & [1]",
            "TypeError: `&` does not work with `Array` and `Array`",
        ),
        (
            "5 ^ nil",
            "TypeError: `^` does not work with `Int` and `nil`",
        ),
        ("~1.5", "TypeError: `~` does not work with `Float`"),
        (
            "true & false",
            "TypeError: `&` does not work with `Bool` and `Bool`, write `&&`",
        ),
        (
            "true | false",
            "TypeError: `|` does not work with `Bool` and `Bool`, write `||`",
        ),
        (
            "true ^ false",
            "TypeError: `^` does not work with `Bool` and `Bool`, write `!=`",
        ),
        (
            "~true",
            "TypeError: `~` does not work with `Bool`, write `!`",
        ),
        (
            "1.5 << 2",
            "TypeError: `<<` does not work with `Float` and `Int`",
        ),
        (
            "1 << 2.0",
            "TypeError: `<<` does not work with `Int` and `Float`",
        ),
        (
            "[1] >> 1",
            "TypeError: `>>` does not work with `Array` and `Int`",
        ),
    ] {
        check_panic(&format!("x = {code}"), code, message);
    }
}

#[test]
fn shifts() {
    shows(&[
        ("1 << 10", "1024"),
        ("(-3 << 2)", "-12"),
        ("20 >> 2", "5"),
        ("(-5 >> 1)", "-3"),
        ("1 << 62", "4611686018427387904"),
        ("(-1 << 63)", "-9223372036854775808"),
        ("0 << 1000", "0"),
        ("8 >> 64", "0"),
        ("8 >> 1000", "0"),
        ("(-8 >> 1000)", "-1"),
        ("8 >> 4294967296", "0"),
    ]);
    for code in ["1 << 63", "1 << 64", "3 << 62", "1 << 4294967296"] {
        let message = format!(
            "OverflowError: `Int` overflow: {code}. `*%` drops the extra bits: `a *% (1 << n)`"
        );
        check_panic(&format!("x = {code}"), code, &message);
    }
    for op in ["<<", ">>"] {
        let code = format!("8 {op} -1");
        let message = format!("MathError: shift `{op}` by a negative number -1");
        check_panic(&format!("x = {code}"), &code, &message);
    }
}

#[test]
fn compound_bit_assignments() {
    check(
        "x = 12\nx &= 10\nputs x\nx |= 1\nputs x\nx ^= 3\nputs x\nx <<= 4\nputs x\nx >>= 1\nputs x",
        "8\n9\n10\n160\n80\n",
    );
    check(
        "class Doc
  writable mode : Int = 1
end
def next_index : Int
  puts \"index\"
  1
end
file = Doc.new
file.mode |= 4
items = [1, 2]
items[next_index()] <<= 3
puts file.mode, items",
        "index\n5\n[1, 16]\n",
    );
    check(
        "items = [1]\nsame = items\nitems <<= 2\nputs items, same",
        "[1, 2]\n[1, 2]\n",
    );
}

/// Types are checked from stage 2b.
#[test]
fn unknown_type_of_a_variable() {
    check("x : Nope = 5\nputs x", "5\n");
}
