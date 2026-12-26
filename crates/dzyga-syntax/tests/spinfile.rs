//! Scenarios of the `spinfile` spec about the text of the file.

use dzyga_syntax::{Sources, Style, module_of, parse_spinfile};

/// All errors in the form in which the command shows them.
fn errors(source: &str) -> Vec<String> {
    let sources = Sources::one("Spinfile", source);
    let errors = parse_spinfile(source).err().unwrap_or_default();
    errors.iter().map(|error| error.render(&sources)).collect()
}

/// One error: `line:column`, the code under the mark and parts of the text.
#[track_caller]
fn check_error(source: &str, place: (usize, usize), code: &str, parts: &[&str]) {
    let errors = parse_spinfile(source).expect_err(source);
    let [error] = &errors[..] else {
        panic!("{source}: {errors:?}");
    };
    let sources = Sources::one("Spinfile", source);
    let found = (sources.line_col(error.span.start), sources.text(error.span));
    assert_eq!(found, (place, code), "{source}");
    for part in parts {
        assert!(error.message.contains(part), "{source}: {}", error.message);
    }
}

const RIGHT: &str = "`dzyga \"0.1\"`";

// Writing a `Spinfile`

#[test]
fn version_and_comment() {
    for source in [
        "dzyga \"0.1\"",
        "# Shop\ndzyga \"0.1\"\n",
        "\n\n  dzyga   \"0.1\" # version\n\n# end",
        "# Shop\r\ndzyga \"0.1\"\r\n",
    ] {
        assert_eq!(errors(source), [""; 0], "{source}");
    }
}

#[test]
fn empty() {
    for source in ["", "\n", "  \t\n\n", "# only\n# comments", "\r\n#\r\n"] {
        assert_eq!(errors(source), [""; 0], "{source:?}");
    }
}

#[test]
fn version_twice() {
    let source = "dzyga \"0.1\"\ndzyga \"0.1\"";
    check_error(source, (2, 1), "dzyga \"0.1\"", &["already exists"]);
}

#[test]
fn wrong_version_command() {
    for (args, code) in [
        ("0.1", "0.1"),
        ("\"0.1\", \"0.2\"", "\"0.2\""),
        ("\"0.1\",", ","),
        ("\"0.1\" if x", "if x"),
        ("\"#{x}\"", "\"#{x}\""),
        ("\"0.#{1}\"", "\"0.#{1}\""),
        ("v\"0.1\"", "v\"0.1\""),
        ("(\"0.1\")", "(\"0.1\")"),
        ("= \"0.1\"", "= \"0.1\""),
    ] {
        check_error(
            &format!("# a\ndzyga {args}"),
            (2, 7 + shift(args)),
            code,
            &[RIGHT],
        );
    }
    check_error("dzyga", (1, 1), "dzyga", &[RIGHT]);
    check_error("dzyga\n\"0.1\"", (1, 1), "dzyga", &[RIGHT]);
    check_error("dzyga\"0.1\"", (1, 1), "dzyga\"0.1\"", &[RIGHT]);
}

/// How many characters after the start of the arguments the error is.
fn shift(args: &str) -> usize {
    match args {
        "\"0.1\", \"0.2\"" => "\"0.1\", ".len(),
        "\"0.1\"," => "\"0.1\"".len(),
        "\"0.1\" if x" => "\"0.1\" ".len(),
        _ => 0,
    }
}

// The language version

#[test]
fn other_version() {
    for version in ["0.2", "1.0", "0.10", "00.1", "99999999999999999999.0"] {
        let code = format!("{version:?}");
        let parts = [version, "only understands 0.1"];
        check_error(&format!("dzyga {code}"), (1, 7), &code, &parts);
    }
}

#[test]
fn not_a_version() {
    for version in [
        "0.1.0", "~> 0.1", "", "0", "0.", ".1", " 0.1", "0.1 ", "-0.1", "٠.١", "zero",
    ] {
        let code = format!("{version:?}");
        check_error(
            &format!("dzyga {code}"),
            (1, 7),
            &code,
            &["two numbers", RIGHT],
        );
    }
}

// Environments

const ALL: &str = "environments :development, :test, :production";

#[test]
fn environments() {
    let read = |source| parse_spinfile(source).unwrap().environments;
    let usual = ["development", "test", "production"];
    assert_eq!(read(""), usual);
    assert_eq!(read(ALL), usual);
    let own = ["development", "test", "staging_2", "production"];
    for source in [
        "environments :development, :test, :staging_2, :production\ndzyga \"0.1\"",
        "dzyga \"0.1\"\nenvironments :development, :test, # two\n\n  :staging_2,\n  :production\n",
    ] {
        assert_eq!(read(source), own, "{source}");
    }
}

#[test]
fn required_environments() {
    let source = "environments :development, :production";
    check_error(source, (1, 1), "environments", &["`:test`"]);
}

#[test]
fn wrong_environments() {
    for (source, column, code) in [
        ("environments", 1, "environments"),
        ("environments \"test\"", 14, "\"test\""),
        ("environments :test :production", 20, ":production"),
        ("environments :Test", 14, ":Test"),
        (
            "environments :development, :test, :production, :test",
            48,
            ":test",
        ),
        ("environments :development, :test, :production,", 46, ","),
        ("environments :\"a b\"", 14, ":"),
    ] {
        check_error(source, (1, column), code, &[]);
    }
}

#[test]
fn environments_twice() {
    check_error(&format!("{ALL}\n{ALL}"), (2, 1), ALL, &["already"]);
}

// Spins

const SPIN: &str = "`spin \"http\", path: \"../http\"`";

#[test]
fn spins() {
    let source = "spin \"http\", path: \"../http\" # a\ndzyga \"0.1\"\nspin \"json_api2\",\n  path: \
                  \"libs/json api\"\n";
    let found = parse_spinfile(source).unwrap().spins;
    let sources = Sources::one("Spinfile", source);
    let found = found.iter().map(|spin| {
        let names = (sources.text(spin.name_span), sources.text(spin.path_span));
        (&*spin.name, module_of(&spin.name), &*spin.path, names)
    });
    let found: Vec<_> = found.collect();
    let names = ("\"http\"", "\"../http\"");
    let others = ("\"json_api2\"", "\"libs/json api\"");
    let expected = [
        ("http", "Http".to_string(), "../http", names),
        ("json_api2", "JsonApi2".to_string(), "libs/json api", others),
    ];
    assert_eq!(found, expected);
}

#[test]
fn wrong_spin_command() {
    for (source, column, code) in [
        ("spin", 1, "spin"),
        ("spin \"http\"", 6, "\"http\""),
        ("spin \"http\",", 12, ","),
        ("spin http, path: \"../http\"", 6, "http"),
        ("spin \"#{x}\", path: \"../http\"", 6, "\"#{x}\""),
        ("spin \"http\" path: \"../http\"", 13, "path"),
        ("spin \"http\", folder: \"../http\"", 14, "folder"),
        ("spin \"http\", path", 14, "path"),
        ("spin \"http\", path \"../http\"", 19, "\"../http\""),
        ("spin \"http\", path:", 18, ":"),
        ("spin \"http\", path: http", 20, "http"),
        ("spin \"http\", path: \"#{x}\"", 20, "\"#{x}\""),
        ("spin \"http\", path: \"\"", 20, "\"\""),
        ("spin \"http\", path: \"../http\", 1", 31, "1"),
        ("spin \"http\", path: \"../http\" if x", 30, "if"),
    ] {
        check_error(source, (1, column), code, &[SPIN]);
    }
}

#[test]
fn wrong_spin_name() {
    for name in [
        "Http", "my-http", "1http", "", "_http", "http_", "a__b", "http_1", "é",
    ] {
        let code = format!("{name:?}");
        let source = format!("spin {code}, path: \"../http\"");
        check_error(
            &source,
            (1, 6),
            &code,
            &["cannot be the name", "`http_client`"],
        );
    }
    for (name, module) in [
        ("string", "String"),
        ("log", "Log"),
        ("kernel", "Kernel"),
        ("actor_down", "ActorDown"),
        ("rust_error", "RustError"),
        ("json", "Json"),
        ("json_error", "JsonError"),
        ("parse_error", "ParseError"),
    ] {
        let code = format!("{name:?}");
        let source = format!("spin {code}, path: \"../http\"");
        let parts = [format!("already has `{module}`")];
        check_error(&source, (1, 6), &code, &[&parts[0]]);
    }
    for name in ["csv", "regex", "json_api", "fast_json", "logs"] {
        let source = format!("spin {name:?}, path: \"../{name}\"");
        assert_eq!(errors(&source), [""; 0], "{name}");
    }
}

#[test]
fn spin_twice() {
    let second = "spin \"http\", path: \"b\"";
    let source = format!("spin \"http\", path: \"a\"\n{second}");
    check_error(&source, (2, 1), second, &["already"]);
}

// The crate in Rust

const CRATE: &str = "`rust \"rust\"`";

#[test]
fn crate_in_rust() {
    assert_eq!(parse_spinfile("").unwrap().rust, None);
    let source = "dzyga \"0.1\"\nrust \"native/my crate\" # ours\n";
    let found = parse_spinfile(source).unwrap().rust.unwrap();
    let place = Sources::one("Spinfile", source)
        .text(found.span)
        .to_string();
    assert_eq!(
        (&*found.path, &*place),
        ("native/my crate", "\"native/my crate\"")
    );
}

#[test]
fn wrong_crate_command() {
    for (source, column, code) in [
        ("rust", 1, "rust"),
        ("rust path: \"rust\"", 6, "path: \"rust\""),
        ("rust \"#{x}\"", 6, "\"#{x}\""),
        ("rust \"a\", \"b\"", 11, "\"b\""),
        ("rust \"\"", 6, "\"\""),
        ("rust 1", 6, "1"),
    ] {
        check_error(source, (1, column), code, &[CRATE]);
    }
}

#[test]
fn crate_twice() {
    let source = "rust \"rust\"\nrust \"rust\"";
    check_error(source, (2, 1), "rust \"rust\"", &["already"]);
}

// What `Spinfile` does not have yet

#[test]
fn not_yet() {
    let source = "dzyga \"0.1\"\nspin \"http\", \"~> 1.2\"";
    let parts = ["not supported yet", SPIN];
    check_error(source, (2, 14), "\"~> 1.2\"", &parts);
    let source = "spin \"http\", git: \"https://example.com/http\"";
    check_error(source, (1, 14), "git", &parts);
}

#[test]
fn other_code() {
    for source in [
        "puts 1",
        "x = 5",
        "def f",
        "\"0.1\"",
        "Dzyga \"0.1\"",
        "members \"a\"",
        "config App",
        "end",
    ] {
        check_error(source, (1, 1), source, &[RIGHT]);
        check_error(
            &format!("dzyga \"0.1\"\n{source}\n"),
            (2, 1),
            source,
            &[RIGHT],
        );
    }
}

// Any text gives an answer, not a crash

#[test]
fn errors_in_the_text_are_shown_together() {
    assert_eq!(errors("dzyga '0.1'\nτιμή").len(), 3);
}

#[test]
fn cut_spinfile() {
    let source = "# Shop «Éé»\r\ndzyga \"0.1\" # version\nspin \"http\", \"~> #{x + \"1\"}\"\n";
    let command = source.find("dzyga").unwrap();
    for end in 0..=source.len() {
        // Half of a character does not reach the parser, the replacement character is here instead.
        let cut = String::from_utf8_lossy(&source.as_bytes()[..end]);
        let shown = errors(&cut);
        let whole = "dzyga \"0.1\"".len();
        let good =
            end <= command || (command + whole..=source.find("spin").unwrap()).contains(&end);
        assert_eq!(shown.is_empty(), good, "{cut:?}: {shown:?}");
        // And the end without the start.
        errors(&String::from_utf8_lossy(&source.as_bytes()[end..]));
    }
}

#[test]
fn strange_spinfile() {
    for source in [
        "\0",
        "\u{feff}dzyga \"0.1\"",
        "dzyga \"\"\"\n0.1",
        "dzyga \"\\",
        "((((((((",
        "}",
    ] {
        assert!(!errors(source).is_empty(), "{source:?}");
    }
    assert!(!errors(&"\"#{".repeat(10_000)).is_empty());
    assert!(!errors(&"dzyga ".repeat(10_000)).is_empty());
}

// The style

#[test]
fn own_style() {
    let style = |source: &str| parse_spinfile(source).expect(source).format;
    assert_eq!(style("dzyga \"0.1\""), Style::default());
    assert_eq!(style("format do\nend"), Style::default());
    let found =
        style("format do # ours\n\n  indent 4\n  # why\n  hash_spaces true\nend\ndzyga \"0.1\"");
    let expected = Style {
        indent: 4,
        hash_spaces: true,
        ..Style::default()
    };
    assert_eq!(found, expected);
    let all = "format do\r\nindent 1\r\nindent_branches false\r\nmax_blank_lines 8\r\n\
               hash_spaces false\r\nalign_columns false\r\nend\r\n";
    let expected = Style {
        indent: 1,
        indent_branches: false,
        max_blank_lines: 8,
        hash_spaces: false,
        align_columns: false,
    };
    assert_eq!(style(all), expected);
}

#[test]
fn typo_in_a_setting() {
    let source = "format do\n  indnt 4\nend";
    check_error(source, (2, 3), "indnt", &["maybe you meant `indent`"]);
}

#[test]
fn unknown_setting() {
    let source = "format do\n  quotes :double\nend";
    let all = [
        "`quotes`",
        "`indent`",
        "`indent_branches`",
        "`max_blank_lines`",
        "`hash_spaces`",
        "`align_columns`",
    ];
    check_error(source, (2, 3), "quotes", &all);
}

#[test]
fn wrong_value_of_a_setting() {
    for (line, column, code, part) in [
        ("indent 0", 8, "0", "from 1 to 8"),
        ("indent 9", 8, "9", "from 1 to 8"),
        ("indent \"2\"", 8, "\"2\"", "from 1 to 8"),
        ("indent -1", 8, "-1", "from 1 to 8"),
        ("indent", 1, "indent", "from 1 to 8"),
        ("indent 2, 3", 11, "3", "from 1 to 8"),
        ("indent 2,", 8, "2,", "from 1 to 8"),
        ("indent = 2", 8, "= 2", "from 1 to 8"),
        ("max_blank_lines true", 17, "true", "from 1 to 8"),
        ("hash_spaces 1", 13, "1", "`true` or `false`"),
        ("align_columns nil", 15, "nil", "`true` or `false`"),
    ] {
        // `indent 2,` would go on to the next line.
        let end = if line.ends_with(',') { "" } else { "\nend" };
        check_error(
            &format!("format do\n{line}{end}"),
            (2, column),
            code,
            &[part],
        );
    }
}

#[test]
fn setting_twice() {
    let source = "format do\n  indent 2\n  indent 4\nend";
    check_error(source, (3, 3), "indent 4", &["already exists"]);
    let source = "format do\nend\nformat do\nend";
    check_error(source, (3, 1), "format do", &["already exists"]);
}

#[test]
fn wrong_format_block() {
    let right = "`format do`";
    check_error("format", (1, 1), "format", &[right]);
    check_error("format indent: 4", (1, 8), "indent: 4", &[right]);
    check_error("format do indent 4 end", (1, 11), "indent 4 end", &[right]);
    check_error("format do\n4\nend", (2, 1), "4", &[right]);
    check_error("format do\nend 1", (2, 5), "1", &["after `end`"]);
    for source in ["format do", "format do\n  indent 4\n"] {
        check_error(source, (1, 1), "format", &["has no `end`"]);
    }
}
