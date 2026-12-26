//! Scenarios of the `spinfile` spec about the text of the file.

use dzyga_syntax::{
    Error, Origin, Sources, Style, Version, Wanted, find_members, hide_tokens, is_same_address,
    module_of, parse_spinfile, parse_spinspec_at,
};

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
        let names = (sources.text(spin.name_span), sources.text(spin.from_span));
        let Origin::Path(path) = &spin.from else {
            panic!("{spin:?}");
        };
        (&*spin.name, module_of(&spin.name), &**path, names)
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
    for name in [
        "spec",
        "factory",
        "http",
        "csv",
        "regex",
        "json_api",
        "fast_json",
        "logs",
    ] {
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

// Spins from git

const GIT: &str = "git: \"https://example.com/http\"";

#[test]
fn spin_from_git() {
    let source = format!(
        "spin \"http\", \"~> 1.2\", {GIT}\nspin \"a\",\n  {GIT},\n  force: true\nspin \"b\", force: true, path: \"b\""
    );
    let found = parse_spinfile(&source).unwrap().spins;
    let found = found.iter().map(|spin| {
        let version = spin.version.as_ref().map(|(wanted, _)| wanted.to_string());
        (spin.from.clone(), version, spin.is_forced)
    });
    let git = Origin::Git("https://example.com/http".to_string());
    let expected = [
        (git.clone(), Some("~> 1.2".to_string()), false),
        (git, None, true),
        (Origin::Path("b".to_string()), None, true),
    ];
    assert_eq!(found.collect::<Vec<_>>(), expected);
}

#[test]
fn folder_and_git_together() {
    let both = "and not both";
    let source = format!("spin \"http\", path: \"../http\", {GIT}");
    check_error(&source, (1, 31), "git", &[both]);
    let source = format!("spin \"http\", {GIT}, path: \"../http\"");
    check_error(&source, (1, 47), "path", &[both]);
    let source = "spin \"http\", \"~> 1.2\", path: \"../http\"";
    check_error(source, (1, 14), "\"~> 1.2\"", &[both]);
}

#[test]
fn version_without_address() {
    let source = "dzyga \"0.1\"\nspin \"http\", \"~> 1.2\"";
    let right = "`spin \"http\", \"~> 1.2\", git: \"https://example.com/http\"`";
    check_error(source, (2, 14), "\"~> 1.2\"", &[right]);
}

#[test]
fn wrong_force() {
    for (value, code) in [("false", "false"), ("1", "1"), ("\"true\"", "\"true\"")] {
        let source = format!("spin \"http\", path: \"../http\", force: {value}");
        check_error(&source, (1, 38), code, &["`force: true`"]);
    }
}

// Versions

/// The newest of the versions that fits.
fn best<'a>(wanted: &str, versions: &[&'a str]) -> Option<&'a str> {
    let wanted = Wanted::parse(wanted).expect(wanted);
    let versions = versions
        .iter()
        .map(|text| (Version::parse(text).unwrap(), *text));
    let good = versions.filter(|(version, _)| wanted.accepts(version));
    good.max().map(|(_, text)| text)
}

#[test]
fn conditions() {
    let versions = ["1.2.0", "1.2.3", "1.4.0", "2.0.0"];
    for (wanted, expected) in [
        ("~> 1.2", Some("1.4.0")),
        ("~> 1", Some("1.4.0")),
        ("~> 1.2.0", Some("1.2.3")),
        ("~>1.2.1", Some("1.2.3")),
        ("~> 1.5", None),
        ("1.2.0", Some("1.2.0")),
        ("1.2.1", None),
        (">= 1.2, < 1.4", Some("1.2.3")),
        ("> 1.4", Some("2.0.0")),
        ("> 2", None),
        ("<= 1.4", Some("1.4.0")),
        ("< 1.2.3", Some("1.2.0")),
        ("~> 4294967295.4294967295.4294967295", None),
    ] {
        assert_eq!(best(wanted, &versions), expected, "{wanted}");
    }
    assert_eq!(
        best("~> 0.3", &["0.3.1", "0.10.0", "1.0.0"]),
        Some("0.10.0")
    );
}

#[test]
fn versions_before_release() {
    let versions = ["1.0.0", "1.1.0-beta", "1.1.0-beta.2", "1.1.0-beta.10"];
    for (wanted, expected) in [
        ("~> 1.0", Some("1.0.0")),
        (">= 1.0", Some("1.0.0")),
        ("< 1.1", Some("1.0.0")),
        ("~> 1.1.0-beta", Some("1.1.0-beta.10")),
        ("1.1.0-beta", Some("1.1.0-beta")),
        (">= 1.0.0-beta", Some("1.0.0")),
    ] {
        assert_eq!(best(wanted, &versions), expected, "{wanted}");
    }
    // The order from the description of SemVer.
    let order = [
        "1.0.0-alpha",
        "1.0.0-alpha.1",
        "1.0.0-alpha.beta",
        "1.0.0-beta",
        "1.0.0-beta.2",
        "1.0.0-beta.11",
        "1.0.0-rc.1",
        "1.0.0",
    ];
    let parsed: Vec<Version> = order.iter().map(|v| Version::parse(v).unwrap()).collect();
    assert!(parsed.is_sorted_by(|a, b| a < b));
    let shown: Vec<String> = parsed.iter().map(Version::to_string).collect();
    assert_eq!(shown, order);
}

#[test]
fn wrong_version_of_a_spin() {
    for version in [
        "1.2",
        "v1.2.0",
        "latest",
        "^1.2",
        "~> 1.2.3.4",
        "01.2.0",
        "1.0.0+5",
        ">= 1.2,",
        "",
        "~> 1.2-beta",
        "1.0.0-",
        "1.0.0-a..b",
        "1.0.0-01",
        "= 1.0.0",
        "4294967296.0.0",
        "-1.0.0",
        "~> ",
        "1.0.0-\u{e9}",
        "!= 1.0.0",
    ] {
        let code = format!("{version:?}").replace("\\u{e9}", "\u{e9}");
        let source = format!("spin \"http\", {code}, {GIT}");
        check_error(&source, (1, 14), &code, &["`\"~> 1.2\"`"]);
    }
    let source = format!("spin \"http\", \"~> #{{x}}\", {GIT}");
    check_error(&source, (1, 14), "\"~> #{x}\"", &["`\"~> 1.2\"`"]);
}

#[test]
fn version_for_a_new_spin() {
    for (version, expected) in [
        ("1.4.2", "~> 1.4"),
        ("0.4.2", "~> 0.4.2"),
        ("2.0.0-beta.1", "~> 2.0.0-beta.1"),
    ] {
        let version = Version::parse(version).unwrap();
        assert_eq!(version.and_later(), expected);
        assert!(Wanted::parse(expected).unwrap().accepts(&version));
    }
}

#[test]
fn versions_of_tags() {
    let version = |tag| Version::of_tag(tag).map(|version| version.to_string());
    assert_eq!(version("v1.2.0-beta").as_deref(), Some("1.2.0-beta"));
    for tag in [
        "1.2.0",
        "v1.2",
        "-v1.2.0",
        "v1.2.0/x",
        "vv1.2.0",
        "v1.2.0 ",
        "release-9",
    ] {
        assert_eq!(version(tag), None, "{tag}");
    }
}

// Addresses

#[test]
fn good_addresses() {
    for address in [
        "https://example.com/http.git",
        "https://example.com:8443/team/http",
        "ssh://git@example.com:22/http",
        "git@example.com:team/http",
        "git@example.com:/srv/http.git",
        "file:///srv/git/http",
    ] {
        let source = format!("spin \"http\", git: \"{address}\"");
        assert_eq!(errors(&source), [""; 0], "{address}");
    }
}

#[test]
fn dangerous_addresses() {
    for address in [
        "ext::sh -c touch% x",
        "ext::sh",
        "ext::a@b:c",
        "a@b::c",
        "--upload-pack=touch x",
        "--upload-pack=x",
        "-x",
        "-x@example.com:http",
        "ssh://-oProxyCommand=x/http",
        "ssh://%2doProxyCommand=x/http",
        "ssh://git@-oProxyCommand=x/http",
        "git@-oProxyCommand=x:http",
        "git@example.com:-x",
        "git@example.com:",
        "http://example.com/http",
        "git://example.com/http",
        "../http",
        "/srv/http",
        "C:/http",
        "file://http",
        "file://server/share",
        "https://anna:secret@example.com/http",
        "https://token@example.com/http",
        "https://to/ken@example.com/http",
        "ssh://git:secret@example.com/http",
        "https://example.com",
        "https:///http",
        "https://example.com/\u{e9}",
        "https://example.com/a'b",
        "https://example.com/a\\nb",
        "https://example.com/a\\\"b",
        "https://example.com/a\\\\b",
    ] {
        let source = format!("spin \"http\", git: \"{address}\"");
        check_error(&source, (1, 19), &format!("\"{address}\""), &["address"]);
    }
}

#[test]
fn token_in_an_error() {
    let errors = errors("spin \"http\", git: \"https://to/ken@example.com/http\" # @");
    let [error] = &errors[..] else {
        panic!("{errors:?}");
    };
    let (_, line) = error.split_once('\n').unwrap();
    let expected = "spin \"http\", git: \"https://******@example.com/http\" # @\n                  \
                    ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^";
    assert_eq!(line, expected);
    assert_eq!(
        hide_tokens("ssh://git@a/b http://a/b"),
        "ssh://git@a/b http://a/b"
    );
}

#[test]
fn same_addresses() {
    let address = "https://example.com/http";
    for other in [
        address,
        "https://example.com/http.git",
        "https://example.com/http/",
    ] {
        assert!(is_same_address(address, other), "{other}");
    }
    assert!(!is_same_address(address, "https://example.com/http2"));
}

// Descriptions of spins

const SPEC: &str = "# HTTP client\nname \"http\"\nversion \"1.2.0\"\n\ndzyga \"0.1\"\nlicense \"MIT OR Apache-2.0\" # any\n";

#[test]
fn good_description() {
    let spec = parse_spinspec_at(SPEC, 0).unwrap();
    let version = spec.version.to_string();
    let found = (&*spec.name, &*version, &*spec.license);
    assert_eq!(found, ("http", "1.2.0", "MIT OR Apache-2.0"));
}

/// The place and the text of the only error.
#[track_caller]
fn wrong_description(source: &str) -> ((usize, usize), String) {
    let errors: Vec<Error> = parse_spinspec_at(source, 0).expect_err(source);
    let [error] = &errors[..] else {
        panic!("{source}: {errors:?}");
    };
    let sources = Sources::one("http.spinspec", source);
    // It must also be possible to show it.
    error.render(&sources);
    (sources.line_col(error.span.start), error.message.clone())
}

#[test]
fn missing_in_a_description() {
    for (line, right) in [
        ("name \"http\"\n", "`name \"http\"`"),
        ("version \"1.2.0\"\n", "`version \"1.2.0\"`"),
        ("dzyga \"0.1\"\n", "`dzyga \"0.1\"`"),
        ("license \"MIT OR Apache-2.0\"", "`license \"MIT\"`"),
    ] {
        let (place, message) = wrong_description(&SPEC.replace(line, ""));
        assert_eq!(place, (1, 1));
        assert!(message.contains(right), "{message}");
    }
    assert_eq!(wrong_description("").0, (1, 1));
}

#[test]
fn wrong_command_in_a_description() {
    for (old, new, column) in [
        ("name \"http\"", "author \"Anna\"", 1),
        ("name \"http\"", "name \"Http\"", 6),
        ("name \"http\"", "name", 1),
        ("name \"http\"", "name http", 6),
        ("name \"http\"", "name \"http\", \"b\"", 14),
        ("name \"http\"", "spin \"http\", path: \"a\"", 1),
        ("version \"1.2.0\"", "version \"1.2\"", 9),
        ("dzyga \"0.1\"", "dzyga \"0.2\"", 7),
        ("license \"MIT OR Apache-2.0\"", "license \"\"", 9),
        ("license \"MIT OR Apache-2.0\"", "name \"b\"", 1),
    ] {
        let line = SPEC.lines().position(|line| line.starts_with(old)).unwrap() + 1;
        let (place, message) = wrong_description(&SPEC.replace(old, new));
        assert_eq!(place, (line, column), "{new}: {message}");
    }
}

// Dynamic spins

const NO_DYNAMIC: &str = "`allow_dynamic false, except: [\"mocks\"]`";

#[test]
fn allow_dynamic() {
    let read = |source| {
        let found = parse_spinfile(source).unwrap().no_dynamic;
        found.map(|names| names.into_iter().map(|(name, _)| name).collect::<Vec<_>>())
    };
    assert_eq!(read(""), None);
    assert_eq!(read("allow_dynamic true"), None);
    assert_eq!(read("allow_dynamic false # all"), Some(vec![]));
    let source = "allow_dynamic false, except: [\"mocks\",\n  \"web\"]\ndzyga \"0.1\"";
    assert_eq!(read(source), Some(vec!["mocks".into(), "web".into()]));
}

#[test]
fn wrong_allow_dynamic() {
    for (source, column, code) in [
        ("allow_dynamic", 1, "allow_dynamic"),
        ("allow_dynamic 1", 15, "1"),
        ("allow_dynamic \"false\"", 15, "\"false\""),
        ("allow_dynamic true, except: [\"web\"]", 19, ","),
        ("allow_dynamic false except", 21, "except"),
        ("allow_dynamic false,", 20, ","),
        ("allow_dynamic false, except: \"web\"", 30, "\"web\""),
        ("allow_dynamic false, except: []", 31, "]"),
        ("allow_dynamic false, except: [\"web\"", 31, "\"web\""),
        ("allow_dynamic false, except: [web]", 31, "web"),
        ("allow_dynamic false, except: [\"web\"], 1", 37, ","),
        ("allow_dynamic false, only: [\"web\"]", 22, "only"),
    ] {
        check_error(source, (1, column), code, &[NO_DYNAMIC]);
    }
}

#[test]
fn allow_dynamic_twice() {
    for first in ["allow_dynamic false", "allow_dynamic true"] {
        let source = format!("{first}\nallow_dynamic false");
        check_error(&source, (2, 1), "allow_dynamic false", &["already exists"]);
    }
}

// Members of a repository

const MEMBERS: &str = "`members \"apps/*\"`";

#[test]
fn members() {
    let source = "dzyga \"0.1\"\nmembers \"apps/*\", # ours\n  \"tools/cli\"\nspin \"http\", path: \"../http\"\n";
    let found = parse_spinfile(source).unwrap();
    assert_eq!(found.spins.len(), 1);
    let members = found.members.unwrap();
    let paths: Vec<&str> = members.paths.iter().map(|path| &*path.text).collect();
    assert_eq!(paths, ["apps/*", "tools/cli"]);
    let has = |folder: &str| {
        let parts: Vec<&str> = folder.split('/').collect();
        members.paths.iter().any(|path| path.has(&parts))
    };
    for (folder, expected) in [
        ("apps/web", true),
        ("tools/cli", true),
        ("apps", false),
        ("apps/web/plugin", false),
        ("apps/.old", false),
        ("tools/web", false),
        ("libs/web", false),
    ] {
        assert_eq!(has(folder), expected, "{folder}");
    }
}

#[test]
fn wrong_members() {
    for (args, code) in [
        ("apps", "apps"),
        ("[\"apps/*\"]", "["),
        ("\"#{x}\"", "\"#{x}\""),
        ("\"apps/*\" \"tools\"", "\"tools\""),
        ("\"apps/*\", 1", "1"),
        ("\"apps/*\",", ","),
        ("\"\"", "\"\""),
    ] {
        let source = format!("members {args}");
        let column = source.rfind(code).unwrap() + 1;
        check_error(&source, (1, column), code, &[MEMBERS]);
    }
    check_error("members", (1, 1), "members", &[MEMBERS]);
}

#[test]
fn wrong_paths_of_members() {
    for (path, part) in [
        ("../apps/*", "not inside"),
        ("apps/../../x", "not inside"),
        ("/apps", "not inside"),
        ("apps/", "`apps/*`"),
        ("apps//web", "`apps/*`"),
        ("./apps", "`apps/*`"),
        (".", "`apps/*`"),
        ("apps/**", "`apps/*`"),
        ("apps/web-*", "`apps/*`"),
    ] {
        let code = format!("\"{path}\"");
        check_error(&format!("members {code}"), (1, 9), &code, &[path, part]);
    }
}

#[test]
fn members_twice() {
    let source = "members \"apps/*\"\nmembers \"apps/*\"";
    check_error(source, (2, 1), "members \"apps/*\"", &["already exist"]);
}

/// Mistakes in other commands do not hide the members.
#[test]
fn members_of_a_broken_spinfile() {
    let found = |source: &str| find_members(source).map(|read| read.map(|all| all.paths.len()));
    assert_eq!(found("dzyga \"0.2\"\nmembers \"a\", \"b\"\n"), Some(Ok(2)));
    assert_eq!(found("puts 'x\nmembers \"a\"\n"), Some(Ok(1)));
    assert!(matches!(found("members 1"), Some(Err(_))));
    assert_eq!(found("dzyga \"0.1\"\n# members \"a\"\n"), None);
}

// Other commands

#[test]
fn other_code() {
    for source in [
        "puts 1",
        "x = 5",
        "def f",
        "\"0.1\"",
        "Dzyga \"0.1\"",
        "member \"a\"",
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
    let style = |source: &str| {
        parse_spinfile(source)
            .expect(source)
            .format
            .unwrap_or_default()
    };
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
