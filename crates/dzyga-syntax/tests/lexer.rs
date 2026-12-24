use std::fs;
use std::path::Path;

use dzyga_syntax::{Keyword, Sources, StrPart, Token, TokenKind, lex};

/// Токены одной строкой: `n:` имя, `c:` константа, `k:` слово языка, `s:` символ.
/// `_` перед токеном значит, что перед ним был пробел.
fn show(tokens: &[Token]) -> String {
    let words: Vec<String> = tokens
        .iter()
        .map(|t| {
            let space = if t.space_before { "_" } else { "" };
            format!("{space}{}", show_kind(&t.kind))
        })
        .collect();
    words.join(" ")
}

fn show_kind(kind: &TokenKind) -> String {
    match kind {
        TokenKind::Name(name) => format!("n:{name}"),
        TokenKind::Const(name) => format!("c:{name}"),
        TokenKind::Keyword(keyword) => format!("k:{}", keyword.text()),
        TokenKind::Int(value) => value.to_string(),
        TokenKind::Float(value) => format!("{value:?}"),
        TokenKind::Symbol(name) => format!("s:{name}"),
        TokenKind::Str { tag, parts } => {
            let parts: Vec<String> = parts
                .iter()
                .map(|part| match part {
                    StrPart::Text(text) => format!("{text:?}"),
                    StrPart::Code(tokens) => format!("{{{}}}", show(tokens)),
                })
                .collect();
            format!("{}<{}>", tag.as_deref().unwrap_or(""), parts.join(" "))
        }
        TokenKind::Op(op) => op.text().to_string(),
        TokenKind::Comment(text) => text.clone(),
        TokenKind::Newline => "NL".to_string(),
    }
}

#[track_caller]
fn check(source: &str, expected: &str) {
    let lexed = lex(source);
    assert_eq!(lexed.errors, [], "{source}");
    assert_eq!(show(&lexed.tokens), expected, "{source}");
}

/// Ошибки в виде `строка:столбец сообщение`.
fn errors(source: &str) -> Vec<String> {
    lex(source)
        .errors
        .iter()
        .map(|e| {
            let (line, col) = Sources::one("test", source).line_col(e.span.start);
            format!("{line}:{col} {}", e.message)
        })
        .collect()
}

#[test]
fn keeps_spaces_around_minus_and_brackets() {
    check("foo -1", "n:foo _- 1");
    check("foo - 1", "n:foo _- _1");
    check("foo-1", "n:foo - 1");
    check("foo [1]", "n:foo _[ 1 ]");
    check("foo[1]", "n:foo [ 1 ]");
}

#[test]
fn question_and_bang_belong_to_method_name() {
    check("x.blank?().to_s", "n:x . n:blank? ( ) . n:to_s");
    check("password?(v)", "n:password? ( n:v )");
    check("items.first!", "n:items . n:first!");
    check("create!(name)", "n:create! ( n:name )");
}

#[test]
fn question_and_bang_as_operators() {
    check("x?.y", "n:x ?. n:y");
    check("user?.city ?? \"x\"", "n:user ?. n:city _?? _<\"x\">");
    check("a??b", "n:a ?? n:b");
    check("a!=b", "n:a != n:b");
    check("cache ??= 1", "n:cache _??= _1");
    check("!ready", "! n:ready");
}

#[test]
fn optional_type() {
    check("x : Int? = nil", "n:x _: _c:Int ? _= _k:nil");
    check("Array(T)?", "c:Array ( c:T ) ?");
}

#[test]
fn numbers() {
    check("1_000_000", "1000000");
    check("1.5", "1.5");
    check("1_000.25", "1000.25");
    check("1.minutes", "1 . n:minutes");
    check("7.to_f / 2", "7 . n:to_f _/ _2");
    check("1..5", "1 .. 5");
    check("1...5", "1 ... 5");
    check("items[2..]", "n:items [ 2 .. ]");
    check("18446744073709551615", "18446744073709551615");
}

#[test]
fn hex_numbers() {
    check("0xFF 0xff 0xFFFF_0000", "255 _255 _4294901760");
    check("0x1e5", "485");
    check("0xFFFFFFFFFFFFFFFF", "18446744073709551615");
    assert_eq!(errors("0x"), ["1:1 после `0x` нужны цифры"]);
    assert_eq!(errors("0xZZ"), ["1:1 не понимаю число `0xZZ`"]);
    assert_eq!(
        errors("0x1FFFFFFFFFFFFFFFF"),
        ["1:1 слишком большое целое число"]
    );
    for bad in ["0x_F", "0xF_", "0xF__F"] {
        assert_eq!(
            errors(bad),
            ["1:1 `_` в числе ставим только между цифрами"],
            "{bad}"
        );
    }
}

#[test]
fn binary_and_octal_numbers() {
    check("0b1010 0b1111_0000 0o17", "10 _240 _15");
    assert_eq!(errors("0b"), ["1:1 после `0b` нужны цифры"]);
    for bad in ["0b12", "0o8", "0B1", "0O7", "0XFF", "0b1e5"] {
        assert_eq!(errors(bad), [format!("1:1 не понимаю число `{bad}`")]);
    }
    for bad in ["0b_1", "0b1_", "0o1__7"] {
        assert_eq!(
            errors(bad),
            ["1:1 `_` в числе ставим только между цифрами"],
            "{bad}"
        );
    }
}

#[test]
fn extra_zero() {
    let octal = ", восьмеричное число пиши `0o";
    for (bad, short, octal) in [
        ("010", "10", format!("{octal}10`")),
        ("007", "7", format!("{octal}7`")),
        ("0_1", "1", format!("{octal}1`")),
        ("08", "8", String::new()),
        ("00", "0", String::new()),
        ("01.5", "1.5", String::new()),
        ("00.5", "0.5", String::new()),
    ] {
        let message = format!("1:1 лишний ноль в начале числа, пиши `{short}`{octal}");
        assert_eq!(errors(bad), [message], "{bad}");
        let end = lex(bad).errors[0].span.end;
        assert_eq!(end, bad.len(), "{bad}");
    }
    check("0 0.5 1.05 1e05 0e5", "0 _0.5 _1.05 _100000.0 _0.0");
}

#[test]
fn bit_operators() {
    check("a & b | c ^ ~d", "n:a _& _n:b _| _n:c _^ _~ n:d");
    check("a >> b << c", "n:a _>> _n:b _<< _n:c");
    check(
        "a &= 1 |= 1 ^= 1 <<= 1 >>= 1",
        "n:a _&= _1 _|= _1 _^= _1 _<<= _1 _>>= _1",
    );
    check("a >= b <= c <=> d", "n:a _>= _n:b _<= _n:c _<=> _n:d");
}

#[test]
fn powers_of_ten() {
    check("1e5 1.5e-3 2e+3", "100000.0 _0.0015 _2000.0");
    check("1_0e1_0", "100000000000.0");
    check("1e5.to_i", "100000.0 . n:to_i");
    assert_eq!(errors("1e"), ["1:1 не понимаю число `1e`"]);
    assert_eq!(errors("1e999"), ["1:1 слишком большое дробное число"]);
    for bad in ["1_e5", "1e5_"] {
        assert_eq!(
            errors(bad),
            ["1:1 `_` в числе ставим только между цифрами"],
            "{bad}"
        );
    }
}

#[test]
fn wrapping_operators() {
    check("a +% b -% c *% d", "n:a _+% _n:b _-% _n:c _*% _n:d");
}

#[test]
fn operators_from_other_languages() {
    assert_eq!(errors("a ||= 1"), ["1:3 оператора `||=` нет, пиши `??=`"]);
    assert_eq!(errors("a ** 2"), ["1:3 оператора `**` нет"]);
    check("a || b", "n:a _|| _n:b");
    assert_eq!(errors("user&.name"), ["1:5 оператора `&.` нет, пиши `?.`"]);
    assert!(errors("a =~ b")[0].starts_with("1:3 оператора `=~` нет"));
    assert_eq!(errors("a !~ b"), ["1:3 оператора `!~` нет"]);
    check("a = ~b", "n:a _= _~ n:b");
}

#[test]
fn colon() {
    check("foo :x", "n:foo _s:x");
    check("foo : Int", "n:foo _: _c:Int");
    check("foo: 1", "n:foo : _1");
    check("{name:, age:}", "{ n:name : , _n:age : }");
    check("map(&:name)", "n:map ( & s:name )");
    check("Http::Url", "c:Http :: c:Url");
    check("[:draft, :paid?]", "[ s:draft , _s:paid? ]");
}

#[test]
fn words() {
    check("if x then y end", "k:if _n:x _k:then _n:y _k:end");
    check("actor Account raises", "n:actor _c:Account _n:raises");
    check("Repo.for(id)", "c:Repo . n:for ( n:id )");
    check("x?.end", "n:x ?. n:end");
    check("def in", "k:def _n:in");
    check("def self.guest", "k:def _k:self . n:guest");
    check("MAX_NAME _x self.y", "c:MAX_NAME _n:_x _k:self . n:y");
}

#[test]
fn every_keyword_is_recognized() {
    for keyword in Keyword::ALL {
        check(keyword.text(), &format!("k:{}", keyword.text()));
    }
}

#[test]
fn operators() {
    check("a <=> b <= c << d", "n:a _<=> _n:b _<= _n:c _<< _n:d");
    check("a +% b % c", "n:a _+% _n:b _% _n:c");
    check("->(x : Int) { }", "-> ( n:x _: _c:Int ) _{ _}");
    check("{ |a, b| a }", "{ _| n:a , _n:b | _n:a _}");
    check("a || b && c", "n:a _|| _n:b _&& _n:c");
    check("$name @cached", "$ n:name _@ n:cached");
    check("$(\"#{x}?\")", "$ ( <{n:x} \"?\"> )");
}

#[test]
fn strings() {
    check(r#""""#, "<>");
    check(r#""a\n\t\"\\\#{x}""#, r##"<"a\n\t\"\\#{x}">"##);
    check("\"цена # 5\"", "<\"цена # 5\">");
    check(r##""a#{x + 1}b""##, r#"<"a" {n:x _+ _1} "b">"#);
    check(
        r##""#{names.map { |n| "<#{n}>" }}!""##,
        r#"<{n:names . n:map _{ _| n:n | _<"<" {n:n} ">"> _}} "!">"#,
    );
    check(r#"sql"id = 1""#, r#"sql<"id = 1">"#);
    check(r#"puts "x""#, r#"n:puts _<"x">"#);
}

#[test]
fn triple_quotes_remove_common_indent() {
    check(
        "x = \"\"\"\n    <p>\n      #{name}\n\n    </p>\n  \"\"\"",
        r#"n:x _= _<"<p>\n  " {n:name} "\n\n</p>\n">"#,
    );
    check(
        "html\"\"\"\n  #{a}\n  b \"c\"\n\"\"\"",
        r#"html<{n:a} "\nb \"c\"\n">"#,
    );
    check("\"\"\"раз\"\"\"", "<\"раз\">");
}

#[test]
fn comments_and_newlines() {
    check("x # раз\n\n# два", "n:x _# раз NL NL # два");
    check("a\r\nb", "n:a NL n:b");
    check("# x\r\n", "# x NL");
}

#[test]
fn reports_errors_with_position() {
    assert_eq!(
        errors("a\nпривет = 1"),
        ["2:1 имена пишем латиницей, а здесь `привет`"]
    );
    assert_eq!(errors("\"привет\" ; 1"), ["1:10 не понимаю символ `;`"]);
    assert_eq!(errors("'x'").len(), 2);
    assert_eq!(
        errors("x = \"abc\ny"),
        ["1:5 строка не закрыта, нужна `\"`"]
    );
    assert_eq!(
        errors("\"\"\"\nabc"),
        ["1:1 строка не закрыта, нужна `\"\"\"`"]
    );
    assert_eq!(
        errors("99999999999999999999"),
        ["1:1 слишком большое целое число"]
    );
    assert_eq!(errors("12abc"), ["1:1 не понимаю число `12abc`"]);
    for bad in ["1__0", "1_", "1_.5", "1.5_"] {
        assert_eq!(
            errors(bad),
            ["1:1 `_` в числе ставим только между цифрами"],
            "{bad}"
        );
    }
    assert!(errors("\"\\q\"")[0].starts_with("1:2 не знаю `\\q`"));
}

#[test]
fn error_texts() {
    assert_eq!(errors("'x'")[0], "1:1 строки пишем в двойных кавычках");
    assert_eq!(
        errors(r#""\q""#),
        [r#"1:2 не знаю `\q`, есть `\n`, `\t`, `\"`, `\\` и `\#`"#]
    );
}

#[test]
fn cyrillic_in_string_and_comment() {
    check("puts \"Привет\" # вывод", "n:puts _<\"Привет\"> _# вывод");
}

#[test]
fn brace_in_nested_string_does_not_close_interpolation() {
    check(r##""a#{f("}")}b""##, r#"<"a" {n:f ( <"}"> )} "b">"#);
}

#[test]
fn windows_newlines_give_the_same_tokens() {
    let source = "x = \"\"\"\n  a\n    b\n\"\"\" # c\ny\n";
    let windows = source.replace('\n', "\r\n");
    check(&windows, &show(&lex(source).tokens));
}

#[test]
fn unclosed_string_does_not_eat_next_line() {
    let lexed = lex("x = \"abc\ny = 1");
    assert_eq!(lexed.errors.len(), 1);
    assert_eq!(show(&lexed.tokens), "n:x _= _<\"abc\"> NL n:y _= _1");
}

#[test]
fn unclosed_interpolation_does_not_eat_next_line() {
    let source = "\"a#{x\ny = 1";
    assert_eq!(
        errors(source),
        [
            "1:3 вставка не закрыта, нужна `}`",
            "1:1 строка не закрыта, нужна `\"`"
        ]
    );
    assert!(show(&lex(source).tokens).ends_with("NL n:y _= _1"));
}

#[test]
fn continues_after_error() {
    let lexed = lex("a ; b ` c");
    assert_eq!(lexed.errors.len(), 2);
    assert_eq!(show(&lexed.tokens), "n:a _n:b _n:c");
}

#[test]
fn deep_nesting_is_an_error_not_a_crash() {
    let source = "\"#{".repeat(100_000);
    assert!(
        errors(&source)
            .iter()
            .any(|e| e.contains("слишком много вложенных строк"))
    );
}

#[test]
fn renders_error() {
    let source = "x = 1\nпуть = 2\n";
    assert_eq!(
        lex(source).errors[0].render(&Sources::one("a.dzg", source)),
        "a.dzg:2:1: имена пишем латиницей, а здесь `путь`\nпуть = 2\n^^^^"
    );
}

/// Между токенами могут быть только пробелы: лексер ничего не потерял.
fn check_gaps(source: &str, tokens: &[Token], start: usize) {
    let mut pos = start;
    for token in tokens {
        let gap = &source[pos..token.span.start];
        assert!(
            gap.chars().all(|c| c == ' ' || c == '\t'),
            "потеряли {gap:?}"
        );
        assert_eq!(token.space_before, !gap.is_empty());
        pos = token.span.end;
        if let TokenKind::Str { parts, .. } = &token.kind {
            for part in parts {
                if let StrPart::Code(code) = part
                    && let Some(first) = code.first()
                {
                    let gap = usize::from(first.space_before);
                    check_gaps(source, code, first.span.start - gap);
                }
            }
        }
    }
}

#[test]
fn reads_all_examples() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let mut count = 0;
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "dzg") {
            continue;
        }
        let source = fs::read_to_string(&path).unwrap();
        let lexed = lex(&source);
        assert_eq!(lexed.errors, [], "{}", path.display());
        check_gaps(&source, &lexed.tokens, 0);
        let end = lexed.tokens.last().unwrap().span.end;
        assert!(source[end..].trim().is_empty(), "{}", path.display());
        count += 1;
    }
    assert!(count > 0, "не нашли примеров");
}
