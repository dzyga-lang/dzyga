//! Scenarios of the `strings` spec.

mod common;
use common::{check, check_panic, execute};

/// The value of each expression as it looks inside an array, so that `""` is visible too.
#[track_caller]
fn shows(cases: &[(&str, &str)]) {
    for (code, expected) in cases {
        let expected = format!("[{expected}]\n");
        assert_eq!(
            execute(&format!("puts [{code}]")),
            (expected, None),
            "{code}"
        );
    }
}

/// Each expression stops the program, and the error points at the whole expression.
#[track_caller]
fn stops(cases: &[(&str, &str)]) {
    for (code, message) in cases {
        check_panic(&format!("puts({code})"), code, message);
    }
}

#[test]
fn character_by_index() {
    shows(&[
        (r#""café"[0]"#, r#""c""#),
        (r#""café"[3]"#, r#""é""#),
        (r#""abc"[2]"#, r#""c""#),
    ]);
    stops(&[
        (
            r#""abc"[3]"#,
            "IndexError: there is no character with index 3, the string size is 3",
        ),
        (
            r#"""[0]"#,
            "IndexError: there is no character with index 0, the string size is 0",
        ),
        (
            r#""été"[3]"#,
            "IndexError: there is no character with index 3, the string size is 3",
        ),
        (
            r#""abc"[-1]"#,
            "IndexError: there is no character with index -1, the string size is 3",
        ),
        (
            r#""abc"[:a]"#,
            "TypeError: the string index is `Symbol`, expected `Int`",
        ),
        (
            r#""abc"[0, 1]"#,
            "CallError: a string takes one index, got: 2",
        ),
    ]);
}

/// Scenarios "Возврат каретки", "Возврат каретки внутри строки" and "Строка с возвратом каретки без
/// массива"
#[test]
fn carriage_return() {
    check(r#"puts "a\r\nb".lines.size, "\r\n".size"#, "2\n2\n");
    shows(&[
        (r#""a\rb""#, r#""a\rb""#),
        (r#""a\r\nb".gsub("\r\n", "\n")"#, r#""a\nb""#),
        ("\"\"\"\n  a\\rb\n  \"\"\"", r#""a\rb\n""#),
    ]);
    check(r#"puts "a\rb""#, "a\rb\n");
}

#[test]
fn part_of_a_string() {
    shows(&[
        (r#""hello"[1..3]"#, r#""ell""#),
        (r#""hello"[1...3]"#, r#""el""#),
        (r#""hello"[3..]"#, r#""lo""#),
        (r#""hello"[..1]"#, r#""he""#),
        (r#""été 1"[1..2]"#, r#""té""#),
        (r#""été"[2..]"#, r#""é""#),
        (r#""été"[1..9]"#, r#""té""#),
        (r#""été"[0..0]"#, r#""é""#),
        (r#""été"[3..]"#, r#""""#),
        (r#""été"[2..0]"#, r#""""#),
        (r#""abc"[3..]"#, r#""""#),
        (r#""abc"[2..0]"#, r#""""#),
        (r#"""[0..]"#, r#""""#),
        (r#""abc"[1..10]"#, r#""bc""#),
    ]);
}

#[test]
fn part_outside_of_a_string() {
    let negative = "has a negative bound, but there is no counting from the end, \
                    the string size is 3. Write";
    stops(&[
        (
            r#""abc"[4..]"#,
            "IndexError: slice `4..` starts after the end of the string, the string size is 3",
        ),
        (
            r#""abc"[-2..]"#,
            &format!("IndexError: slice `-2..` {negative} `text[text.size - 2..]`"),
        ),
        (
            r#""abc"[0..-1]"#,
            &format!("IndexError: slice `0..-1` {negative} `text[0..]`"),
        ),
    ]);
}

#[test]
fn string_cannot_be_changed() {
    for (code, message) in [
        (
            "text[0] = \"b\"",
            "TypeError: `[]=` does not work with `String`",
        ),
        (
            "text[0] += \"b\"",
            "TypeError: `+` does not join `String` and `String`, write `\"#{a}#{b}\"`",
        ),
        (
            "text << \"d\"",
            "TypeError: `<<` does not work with `String` and `String`",
        ),
    ] {
        let source = format!("text = \"abc\"\n{code}");
        let panic = execute(&source).1.unwrap();
        assert_eq!(panic.1, message.to_string(), "{code}");
    }
    check(
        "text = \"a-b\"\ntext.gsub(\"-\", \"+\")\ntext.upcase\nputs text",
        "a-b\n",
    );
}

#[test]
fn characters() {
    shows(&[
        (r#""été".chars"#, r#"["é", "t", "é"]"#),
        (r#""".chars"#, "[]"),
        (r#""🇺🇦".chars.size"#, "2"),
    ]);
}

#[test]
fn lines_of_a_text() {
    shows(&[
        (r#""a\n\nb\n".lines"#, r#"["a", "", "b"]"#),
        (r#""a".lines"#, r#"["a"]"#),
        (r#""a\r\nb".lines"#, r#"["a", "b"]"#),
        // The strings of a file with such line breaks.
        ("\"\"\"\r\n  a\r\n  b\r\n  \"\"\".lines", r#"["a", "b"]"#),
        (r#""".lines"#, "[]"),
        (r#""\n".lines"#, r#"[""]"#),
        (r#""é\n ї ".lines"#, r#"["é", " ї "]"#),
    ]);
}

#[test]
fn split() {
    shows(&[
        (r#""a,b,c".split(",")"#, r#"["a", "b", "c"]"#),
        (r#""a::b".split("::")"#, r#"["a", "b"]"#),
        (r#""abc".split(",")"#, r#"["abc"]"#),
        (r#"",a,,b,,".split(",")"#, r#"["", "a", "", "b"]"#),
        (r#"",,".split(",")"#, "[]"),
        (r#""".split(",")"#, "[]"),
        (r#""  a \t b\n".split"#, r#"["a", "b"]"#),
        (r#""  a  b ".split(" ")"#, r#"["a", "b"]"#),
        (r#""   ".split"#, "[]"),
        (r#""abc".split("")"#, r#"["a", "b", "c"]"#),
    ]);
}

#[test]
fn search() {
    shows(&[
        (r#""".empty?"#, "true"),
        (r#"" ".empty?"#, "false"),
        (r#""report.csv".include?("ort")"#, "true"),
        (r#""report.csv".start_with?("rep")"#, "true"),
        (r#""report.csv".end_with?(".csv")"#, "true"),
        (r#""abc".include?("B")"#, "false"),
        (r#""abc".start_with?("b")"#, "false"),
        (r#""abc".end_with?("abcd")"#, "false"),
        (r#""abc".include?("")"#, "true"),
        (r#""".start_with?("")"#, "true"),
        (r#""abc".end_with?("")"#, "true"),
    ]);
}

#[test]
fn place_of_a_part() {
    shows(&[
        (r#""key=a=b".index("=")"#, "3"),
        (r#""été".index("t")"#, "1"),
        (r#""abc".index("")"#, "0"),
        (r#""abc".index("x")"#, "nil"),
        (r#""a=b".index!("=")"#, "1"),
    ]);
    let (_, panic) = execute("\"abc\".index!(\"=\")");
    let message = panic.unwrap().1;
    assert!(
        message.contains("index!") && message.contains("nil"),
        "{message}"
    );
}

#[test]
fn replacement() {
    shows(&[
        (r#""a-b-c".sub("-", "+")"#, r#""a+b-c""#),
        (r#""a-b-c".gsub("-", "+")"#, r#""a+b+c""#),
        (r#""aaa".gsub("aa", "b")"#, r#""ba""#),
        (r#""abc".gsub("x", "y")"#, r#""abc""#),
        (r#""abc".gsub("", "-")"#, r#""-a-b-c-""#),
        (r#""abc".sub("", "-")"#, r#""-abc""#),
    ]);
    check(r#"puts "a.b".gsub(".", "\\0")"#, "a\\0b\n");
}

#[test]
fn padding() {
    shows(&[
        (r##""[#{"ab".ljust(4)}]""##, r#""[ab  ]""#),
        (r##""[#{"ab".rjust(4)}]""##, r#""[  ab]""#),
        (r#""7".rjust(3, "0")"#, r#""007""#),
        (r#""ab".ljust(5, "xy")"#, r#""abxyx""#),
        (r#""ab".rjust(5, "xy")"#, r#""xyxab""#),
        (r#""abc".ljust(2)"#, r#""abc""#),
        (r#""abc".rjust(-1)"#, r#""abc""#),
        (r#""é".rjust(3, "0")"#, r#""00é""#),
    ]);
    let too_long = "CallError: `ljust`: the result is longer than 1000000000 bytes";
    stops(&[
        (
            r#""a".ljust(3, "")"#,
            "CallError: `ljust`: the string to pad with is empty",
        ),
        (
            r#""abc".ljust(1, "")"#,
            "CallError: `ljust`: the string to pad with is empty",
        ),
        (r#""a".ljust(100000000000)"#, too_long),
        (r#""a".ljust(9223372036854775807, "éé")"#, too_long),
    ]);
}

#[test]
fn upcase() {
    shows(&[
        (r#""Anya été 1".upcase"#, r#""ANYA ÉTÉ 1""#),
        (r#""straße".upcase"#, r#""STRASSE""#),
    ]);
}

#[test]
fn wrong_calls() {
    stops(&[
        (
            r#""a1".include?(1)"#,
            "TypeError: method `include?` expected `String`, got `Int`",
        ),
        (
            r#""a".split(:a)"#,
            "TypeError: method `split` expected `String`, got `Symbol`",
        ),
        (
            r#""a".ljust("3")"#,
            "TypeError: method `ljust` expected `Int`, got `String`",
        ),
        (
            r#""a".ljust(3, 0)"#,
            "TypeError: method `ljust` expected `String`, got `Int`",
        ),
        (
            r#""a".chars(1)"#,
            "CallError: method `chars` takes no arguments",
        ),
        (
            r#""a".lines("b")"#,
            "CallError: method `lines` takes no arguments",
        ),
        (
            r#""a".include?"#,
            "CallError: method `include?` takes one argument",
        ),
        (
            r#""a".gsub("a")"#,
            "CallError: method `gsub` takes two arguments",
        ),
        (
            r#""a".split(",", 2)"#,
            "CallError: method `split` takes at most one argument",
        ),
        (
            r#""a".rjust"#,
            "CallError: method `rjust` takes one or two arguments",
        ),
        (
            r#""abc".chars { |c| puts c }"#,
            "CallError: method `chars` does not take a block",
        ),
    ]);
    let (_, panic) = execute("\"abc\".upcase!");
    let message = panic.unwrap().1;
    assert!(message.contains("changes nothing"), "{message}");
}

#[test]
fn named_arguments_of_built_in_methods() {
    for (code, name) in [
        ("\"a-b\".gsub(to: \"+\", from: \"-\")", "gsub"),
        ("\"a-b\".sub(\"-\", to: \"+\")", "sub"),
        ("[1].include?(x: 1)", "include?"),
        ("[1].join(by: \",\")", "join"),
        ("[1].each(x: 1) { |a| a }", "each"),
        ("(1..3).include?(x: 1)", "include?"),
        ("Set[1].include?(x: 1)", "include?"),
        ("{1 => 2}.key?(x: 1)", "key?"),
        ("5.to_s(x: 1)", "to_s"),
    ] {
        let message = format!("CallError: `{name}` cannot have named arguments");
        check_panic(&format!("x = {code}"), code, &message);
    }
}

#[test]
fn repeated_string() {
    shows(&[
        (r#""-" * 5"#, r#""-----""#),
        (r#""ab" * 3"#, r#""ababab""#),
        (r#""é" * 2"#, r#""éé""#),
        (r#""ab" * 0"#, r#""""#),
        (r#""" * 5"#, r#""""#),
        (r#""" * 9223372036854775807"#, r#""""#),
        (r#""ab" * (1 + 1)"#, r#""abab""#),
    ]);
    check("a = \"ab\"\nb = a\na *= 2\nputs a, b", "abab\nab\n");
    check("depth = 2\nputs \"#{\"  \" * depth}x\"", "    x\n");
}

#[test]
fn wrong_repeat() {
    let long = "CallError: `*`: the result is longer than 1000000000 bytes";
    stops(&[
        (
            r#""a" * -1"#,
            "CallError: `*`: a string cannot be repeated -1 times, the number is negative",
        ),
        (r#""ab" * 500000001"#, long),
        (r#""a" * 9223372036854775807"#, long),
        (
            r#""a" * 2.5"#,
            "TypeError: `*` does not work with `String` and `Float`",
        ),
        (
            r#""a" * nil"#,
            "TypeError: `*` does not work with `String` and `nil`",
        ),
        (
            r#""a" * "b""#,
            "TypeError: `*` does not work with `String` and `String`",
        ),
        (
            r#"3 * "a""#,
            "TypeError: `*` does not work with `Int` and `String`, write the string first: `\"...\" * 3`",
        ),
    ]);
}
