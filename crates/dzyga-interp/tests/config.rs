//! Scenarios of the `config` spec, `ENV`, `Dzyga.env` and secrets in the log. Variables of the system
//! are not read here. Files and commands are checked in `dzyga/tests/config.rs`.

use std::ffi::OsString;
use std::io;

use dzyga_interp::{Env, EnvFile, Settings, Stop, System, run};
use dzyga_ir::{Program, lower_files};
use dzyga_syntax::{Error, Sources, parse_one};

const LEVEL: &str = "enum LogLevel\n  debug\n  info\nend\n";
const APP: &str = "config App\n  page_size : Int = 20\nend\n";

fn compile(source: &str) -> (Sources, Result<Program, Vec<Error>>) {
    let sources = Sources::one("a.dzg", source);
    let program = parse_one(source, 0).and_then(|tree| lower_files(&[tree], 0, &sources).checked());
    (sources, program)
}

struct Run {
    environment: &'static str,
    vars: Vec<(OsString, OsString)>,
    files: Vec<EnvFile>,
}

fn with(vars: &[(&str, &str)]) -> Run {
    let vars = vars.iter().map(|(name, value)| (name.into(), value.into()));
    Run {
        environment: "development",
        vars: vars.collect(),
        files: Vec::new(),
    }
}

impl Run {
    fn at(mut self, environment: &'static str) -> Self {
        self.environment = environment;
        self
    }

    fn gather(self, program: &Program) -> Result<Settings, Vec<Error>> {
        Settings::gather(
            program,
            System::new(self.environment, self.vars, self.files),
        )
    }

    /// The output, the error stream and why the program stopped.
    #[track_caller]
    fn launch(self, source: &str) -> (String, String, Option<Stop>) {
        let (sources, program) = compile(source);
        let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
        let settings = self.gather(&program);
        let settings = settings.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
        let (mut out, mut errors) = (Vec::new(), Vec::new());
        let env = Env {
            sources: &sources,
            settings: &settings,
            args: Vec::new(),
            input: &mut io::empty(),
            out: &mut out,
            errors: &mut errors,
        };
        let stop = run(&program, env).err();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (text(out), text(errors), stop)
    }

    #[track_caller]
    fn prints(self, source: &str, out: &str) {
        let (printed, _, stop) = self.launch(source);
        assert!(stop.is_none(), "{source}\n{stop:?}");
        assert_eq!(printed, out, "{source}");
    }

    #[track_caller]
    fn logs(self, source: &str, log: &str) {
        let (_, printed, stop) = self.launch(source);
        assert!(stop.is_none(), "{source}\n{stop:?}");
        assert_eq!(printed, log, "{source}");
    }

    /// What is wrong at the start: the code under the mark and the text.
    #[track_caller]
    fn fails(self, source: &str) -> Vec<(String, String)> {
        let (sources, program) = compile(source);
        let program = program.unwrap_or_else(|e| panic!("{}", e[0].render(&sources)));
        let errors = self.gather(&program).expect_err("the settings are fine");
        let errors = errors.into_iter();
        let errors = errors.map(|error| (sources.text(error.span).to_string(), error.message));
        errors.collect()
    }
}

#[track_caller]
fn prints(source: &str, out: &str) {
    with(&[]).prints(source, out);
}

/// The only error before the run: the code under the mark and parts of the text.
#[track_caller]
fn wrong(source: &str, code: &str, words: &[&str]) {
    let (sources, program) = compile(source);
    let errors = program.err();
    let errors = errors.unwrap_or_else(|| panic!("no error:\n{source}"));
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    assert_eq!(sources.text(error.span), code, "{source}\n{error:?}");
    for word in words {
        assert!(error.message.contains(word), "no {word:?}: {error:?}");
    }
}

/// The same for a line of `config App`.
#[track_caller]
fn wrong_line(line: &str, code: &str, words: &[&str]) {
    let source = format!("{LEVEL}config App\n  page_size : Int = 20\n  {line}\nend\n");
    wrong(&source, code, words);
}

// A declaration

#[test]
fn plain_fields() {
    prints(&format!("puts App.page_size\n{APP}"), "20\n");
    prints(
        "module Shop\n  config Limits\n    items : Int = 3\n  end\n  def n : Int\n    Limits.items\n  \
         end\nend\nputs Shop::Limits.items\nputs Shop.n",
        "3\n3\n",
    );
}

#[test]
fn ordinary_names() {
    prints("config = 5\nputs config", "5\n");
    prints("def config(n : Int) : Int\n  n\nend\nputs config(5)", "5\n");
    prints(
        "def on(name : Symbol) : Int\n  7\nend\nx = on :test\nputs x + on(:test)",
        "14\n",
    );
    prints("on = 1\nsecret = 2\nputs on + secret", "3\n");
    prints(
        "def env(name : String) : String\n  name\nend\nputs env(\"a\")",
        "a\n",
    );
}

#[test]
fn wrong_body() {
    let words = &["fields", "`secret`", "`on"];
    for (line, code) in [
        ("def f : Int\n    1\n  end", "def"),
        ("private", "private"),
        ("writable x : Int = 1", "writable"),
        ("MAX = 5", "MAX"),
        ("puts 1", "puts"),
    ] {
        wrong_line(line, code, words);
    }
}

#[test]
fn wrong_place() {
    let inner = "config App\n    a : Int = 1\n  end";
    for source in [
        format!("class A\n  {inner}\nend"),
        format!("def f\n  {inner}\nend"),
        format!("if true\n  {inner}\nend"),
    ] {
        wrong(&source, "config", &["`config`"]);
    }
}

#[test]
fn taken_name() {
    for (other, code) in [
        ("class App\nend", "App"),
        ("App = 5", "App = 5"),
        ("config App\n  a : Int = 1\nend", "App"),
    ] {
        wrong(&format!("{APP}{other}"), code, &["`App`"]);
    }
}

// Fields

#[test]
fn all_types() {
    prints(
        &format!(
            "{LEVEL}config App\n  a : String = \"é\\n\"\n  b : Int = -5\n  c : Float = 1.5\n  \
             d : Bool = true\n  e : LogLevel = :info\n  f : String? = nil\n  g : Float = 2\n  \
             h : Int? = 3\nend\nputs App\nputs App.e == :info"
        ),
        "App(a: \"é\\n\", b: -5, c: 1.5, d: true, e: info, f: nil, g: 2.0, h: 3)\ntrue\n",
    );
}

#[test]
fn wrong_types() {
    let types = &["`String`", "`Int`", "`Float`", "`Bool`", "`enum`"];
    let before = "class User\nend\nenum Shape\n  dot\n  circle(size : Int)\nend\n";
    for (field, code) in [
        ("user : User = nil", "User"),
        ("shape : Shape = :dot", "Shape"),
        ("range : Range = nil", "Range"),
    ] {
        wrong(&format!("{before}config App\n  {field}\nend"), code, types);
    }
    // `[]` is not a literal here, and this is told first.
    wrong_line(
        "hosts : Array(String) = env(\"HOSTS\")",
        "Array(String)",
        types,
    );
}

#[test]
fn no_value() {
    wrong(
        "config App\n  page_size : Int\nend",
        "page_size",
        &["`page_size : Int = env(\"PAGE_SIZE\")`"],
    );
}

#[test]
fn only_literals() {
    for (value, ty) in [
        ("MAX", "Int"),
        ("2 + 2", "Int"),
        ("\"#{x}\"", "String"),
        ("[]", "Array(String)"),
        ("-x", "Int"),
    ] {
        wrong_line(
            &format!("a : {ty} = {value}"),
            value,
            &["right here", "number"],
        );
    }
}

#[test]
fn literals_of_other_types() {
    for (ty, value, found) in [
        ("Int", "\"20\"", "`String`"),
        ("Int", "1.5", "`Float`"),
        ("Int", "nil", "`nil`"),
        ("String", "5", "`Int`"),
        ("Bool", ":info", "`Symbol`"),
        ("LogLevel", "true", "`Bool`"),
    ] {
        let words = &[&*format!("`{ty}`"), found];
        wrong_line(&format!("a : {ty} = {value}"), value, words);
        wrong_line(
            &format!("a : {ty} = env(\"A\", default: {value})"),
            value,
            words,
        );
    }
    wrong_line("a : LogLevel = :loud", ":loud", &["loud"]);
}

#[test]
fn repeated_field() {
    wrong_line("page_size : Int = 5", "page_size", &["already exists"]);
}

// Variables

#[test]
fn value_from_a_variable() {
    let source = "config App\n  url : String = env(\"URL\")\nend\nputs App.url";
    with(&[("URL", "db")]).prints(source, "db\n");
    let source = format!(
        "{LEVEL}config App\n  level : LogLevel = env(\"LEVEL\", default: :info)\nend\nputs App.level"
    );
    prints(&source, "info\n");
    with(&[("LEVEL", "debug")]).prints(&source, "debug\n");
    prints(
        "config App\n  proxy : String? = env(\"PROXY\")\nend\nputs App.proxy == nil",
        "true\n",
    );
}

#[test]
fn wrong_env() {
    let right = &["`env(\"NAME\")`"];
    for (value, code) in [
        ("env()", "env()"),
        ("env", "env"),
        ("env(NAME)", "NAME"),
        ("env(\"\")", "\"\""),
        ("env(\"A=B\")", "\"A=B\""),
        ("env(\"A#{x}\")", "\"A#{x}\""),
        ("env(\"A\", 5)", "5"),
        ("env(\"A\", size: 5)", "5"),
    ] {
        wrong_line(&format!("a : Int = {value}"), code, right);
    }
    wrong("x = env(\"HOME\")", "env(\"HOME\")", &["`ENV[\"HOME\"]`"]);
}

const TYPES: &str = "config App\n  a : Int = env(\"A\")\n  b : Float = env(\"B\")\n  \
                     c : Bool = env(\"C\")\n  d : LogLevel = env(\"D\")\n  e : String = env(\"E\")\nend\nputs App";

#[test]
fn texts_become_values() {
    let vars = [
        ("A", "-5"),
        ("B", "1.5"),
        ("C", "true"),
        ("D", "debug"),
        ("E", ""),
    ];
    let expected = "App(a: -5, b: 1.5, c: true, d: debug, e: \"\")\n";
    with(&vars).prints(&format!("{LEVEL}{TYPES}"), expected);
}

#[test]
fn wrong_texts() {
    let vars = [
        ("A", "many"),
        ("B", ""),
        ("C", "yes"),
        ("D", "loud"),
        ("E", ""),
    ];
    let errors = with(&vars).fails(&format!("{LEVEL}{TYPES}"));
    let expected = [
        ("a", ["`A`", "`many`", "`Int`"]),
        ("b", ["`B`", "``", "`Float`"]),
        ("c", ["`C`", "`yes`", "`Bool`"]),
        ("d", ["`D`", "`loud`", "`LogLevel`: one of `debug`, `info`"]),
    ];
    assert_eq!(errors.len(), expected.len(), "{errors:?}");
    for ((code, text), (name, words)) in errors.iter().zip(expected) {
        assert_eq!(code, name);
        for word in words {
            assert!(text.contains(word), "no {word}: {text}");
        }
    }
}

#[cfg(unix)]
#[test]
fn not_utf8() {
    use std::os::unix::ffi::OsStringExt;

    let mut run = with(&[]);
    run.vars
        .push(("URL".into(), OsString::from_vec(vec![b'a', 0xFF])));
    let errors = run.fails("config App\n  url : String = env(\"URL\")\nend");
    assert_eq!(errors.len(), 1);
    assert!(
        errors[0].1.contains("`URL`") && errors[0].1.contains("UTF-8"),
        "{errors:?}"
    );

    let mut run = with(&[]);
    run.vars
        .push(("URL".into(), OsString::from_vec(vec![0xFF])));
    let (_, _, stop) = run.launch("puts ENV[\"URL\"] ?? \"\"");
    let Some(Stop::Panic(error)) = stop else {
        panic!("{stop:?}");
    };
    assert!(error.message.contains("`URL`") && error.message.contains("UTF-8"));
}

#[test]
fn all_problems_at_once() {
    let source = "puts 1\nconfig App\n  url : String = env(\"URL\")\n  secret api_key : String = \
                  env(\"API_KEY\")\nend";
    let errors = with(&[]).fails(source);
    assert_eq!(errors.len(), 2, "{errors:?}");
    for ((code, text), (field, name)) in errors
        .iter()
        .zip([("url", "`URL`"), ("api_key", "`API_KEY`")])
    {
        assert_eq!(code, field);
        assert!(
            text.contains(name) && text.contains("`development`"),
            "{text}"
        );
    }
}

#[test]
fn files_after_the_system() {
    let file = |name: &str, vars: &[(&str, &str)]| EnvFile {
        name: name.into(),
        vars: vars
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect(),
    };
    let mut run = with(&[("A", "system")]);
    run.files = vec![
        file(".env.development", &[("A", "own"), ("B", "own")]),
        file(".env", &[("A", "all"), ("B", "all"), ("C", "all")]),
    ];
    run.prints(
        "config App\n  a : String = env(\"A\")\n  b : String = env(\"B\")\n  c : String = \
         env(\"C\")\n  on :development\n    c = \"on\"\n  end\nend\nputs App\nputs ENV[\"C\"] ?? \"none\"",
        "App(a: \"system\", b: \"own\", c: \"all\")\nall\n",
    );
}

// `on`

#[test]
fn value_of_an_environment() {
    let source = "config App\n  size : Int = 20\n  url : String = env(\"URL\")\n  on :test, \
                  :production\n    size = 5\n  end\n  on :development, :test, :production\n    \
                  url = \"local\"\n  end\nend\nputs App.size\nputs App.url";
    with(&[]).at("production").prints(source, "5\nlocal\n");
    prints(source, "20\nlocal\n");
    with(&[("URL", "db")]).prints(source, "20\ndb\n");
}

#[test]
fn wrong_on() {
    let on = |names: &str, line: &str| format!("on {names}\n    {line}\n  end");
    wrong_line(
        &on(":stagin", "page_size = 1"),
        ":stagin",
        &["`:stagin`", "`:development`, `:test`, `:production`"],
    );
    wrong_line(&on(":test", "pagesize = 5"), "pagesize", &["`pagesize`"]);
    wrong_line(&on(":test, :test", "page_size = 5"), ":test", &["already"]);
    wrong_line(&on(":test", "page_size = \"5\""), "\"5\"", &["`Int`"]);
    wrong_line(
        &on(":test", "page_size = 1\n    page_size = 2"),
        "page_size",
        &["already"],
    );
    let first = on(":test", "page_size = 5");
    wrong_line(
        &format!("{first}\n  {first}"),
        "page_size",
        &["already", "`:test`"],
    );
    wrong_line(&on(":test", "page_size = MAX"), "MAX", &["right here"]);
    wrong_line(&on(":test", "puts 1"), "puts", &["`field = value`"]);
}

// Secrets

const SECRET: &str =
    "config App\n  page_size : Int = 20\n  secret api_key : String = env(\"API_KEY\")\nend\n";

#[test]
fn secret_is_read_and_not_shown() {
    let run = || with(&[("API_KEY", "abc")]);
    run().prints(&format!("{SECRET}puts App.api_key == \"abc\""), "true\n");
    let shown = "App(page_size: 20, api_key: [hidden])\n";
    run().prints(
        &format!("{SECRET}puts App\nputs [App]"),
        &format!("{shown}[{}]\n", shown.trim()),
    );
    let log = format!("a.dzg:5:1: App = {shown}");
    run().logs(&format!("{SECRET}dbg(App)"), &log);
    // Nothing is hidden when a person asks for the value itself.
    run().prints(&format!("{SECRET}puts App.api_key"), "abc\n");
}

#[test]
fn secret_in_the_code() {
    let words = &["only comes from a variable"];
    wrong_line("secret key : String = \"abc\"", "\"abc\"", words);
    wrong_line(
        "secret key : String = env(\"KEY\", default: \"abc\")",
        "\"abc\"",
        words,
    );
    wrong_line(
        "secret key : String = env(\"KEY\")\n  on :test\n    key = \"abc\"\n  end",
        "key",
        words,
    );
    wrong_line("secret pin : Int = env(\"PIN\")", "Int", &["`String`"]);
    wrong(
        "class A\n  secret key : String\nend",
        "secret",
        &["`config`"],
    );
}

// A value

#[test]
fn nothing_changes_it() {
    wrong(
        &format!("{APP}App.page_size = 5"),
        "App.page_size",
        &["`App`"],
    );
    wrong(
        &format!("{APP}App.page_size += 5"),
        "App.page_size",
        &["`App`"],
    );
    wrong(
        &format!("{APP}x = App\nx.page_size = 5"),
        "x.page_size",
        &["`config App`"],
    );
}

#[test]
fn not_a_type() {
    wrong(&format!("{APP}App.new"), "App.new", &["`new`"]);
    wrong(
        &format!("{APP}def f(x : App) : Int\n  1\nend"),
        "App",
        &["is a `config`"],
    );
    wrong(
        &format!("{APP}class A < App\nend"),
        "App",
        &["is a `config`"],
    );
    wrong(
        &format!("{APP}puts App.pagesize"),
        "App.pagesize",
        &["`pagesize`", "`page_size`"],
    );
}

#[test]
fn from_an_actor() {
    prints(
        &format!(
            "{APP}actor Reader\n  def size : Int\n    App.page_size\n  end\n  def same(other : Int) : \
             Bool\n    App.page_size == other\n  end\nend\nreader = Reader.spawn\nputs \
             reader.size\nputs reader.same(App.page_size)"
        ),
        "20\ntrue\n",
    );
}

#[test]
fn constants_from_settings() {
    for (value, code) in [
        ("ENV[\"HOME\"]", "ENV"),
        ("App.page_size * 2", "App"),
        ("Dzyga.env", "Dzyga"),
    ] {
        wrong(
            &format!("{APP}X = {value}"),
            code,
            &["when the program is built"],
        );
        wrong(
            &format!("{APP}module Shop\n  X = {value}\nend"),
            code,
            &["when the program is built"],
        );
    }
}

// `Dzyga.env` and `ENV`

#[test]
fn environment() {
    prints(
        "puts Dzyga.env\nputs Dzyga.env == :development",
        "development\ntrue\n",
    );
    with(&[]).at("test").prints("puts Dzyga.env", "test\n");
    for (source, code) in [
        ("puts Dzyga.version", "Dzyga.version"),
        ("puts Dzyga.env(1)", "Dzyga.env(1)"),
        ("x = Dzyga", "Dzyga"),
    ] {
        wrong(source, code, &["`Dzyga.env`"]);
    }
    prints(
        "class Dzyga\n  def self.env : Int\n    5\n  end\nend\nputs Dzyga.env",
        "5\n",
    );
}

#[test]
fn variables_of_the_system() {
    let source = "puts ENV[\"CITY\"] ?? \"none\"";
    prints(source, "none\n");
    with(&[("CITY", "Kyiv")]).prints(source, "Kyiv\n");
    prints("ENV = \"mine\"\nputs ENV", "mine\n");
    wrong(
        "ENV[\"CITY\"] = \"Lviv\"",
        "ENV[\"CITY\"]",
        &["only for reading"],
    );
    wrong(
        "ENV[\"CITY\"] ??= \"Lviv\"",
        "ENV[\"CITY\"]",
        &["only for reading"],
    );
    for (source, code) in [
        ("x = ENV", "ENV"),
        ("ENV.size", "ENV"),
        ("ENV[1]", "1"),
        ("ENV[\"A\", \"B\"]", "\"B\""),
    ] {
        wrong(source, code, &["`ENV"]);
    }
}

#[test]
fn variable_in_a_dynamic_file() {
    let (_, _, stop) = with(&[]).launch("# dynamic\nx = 1\nputs ENV[x]");
    let Some(Stop::Panic(error)) = stop else {
        panic!("{stop:?}");
    };
    assert!(error.message.contains("ENV") && error.message.contains("`String`"));
    with(&[("A", "b")]).prints("# dynamic\nx = \"A\"\nputs ENV[x]", "b\n");
}

// The log

#[test]
fn json_log() {
    for (source, log) in [
        (
            "Log.info(\"paid\", sum: 100, by: \"Anya\", status: :ok, to: nil)",
            r#"{"level":"info","text":"paid","values":{"sum":100,"by":"Anya","status":":ok","to":null}}"#,
        ),
        (
            "Log.warn(\"a\\n\\\"b\\\"\")",
            r#"{"level":"warn","text":"a\n\"b\""}"#,
        ),
        (
            "Log.info(\"a\", y: 1.5, z: true, w: [1])",
            r#"{"level":"info","text":"a","values":{"y":1.5,"z":true,"w":"[1]"}}"#,
        ),
    ] {
        with(&[]).at("production").logs(source, &format!("{log}\n"));
        assert!(!with(&[]).at("test").launch(source).1.starts_with('{'));
    }
}

#[test]
fn secrets_in_the_log() {
    let source = format!(
        "{SECRET}Log.info(\"key #{{App.api_key}}\", key: App.api_key, url: \"x?key=#{{App.api_key}}\")"
    );
    let log = "[info] key [hidden] key=\"[hidden]\" url=\"x?key=[hidden]\"\n";
    with(&[("API_KEY", "abc")]).logs(&source, log);

    let source = format!(
        "{SECRET}struct Box\n  key : String\nend\nLog.info(App.api_key, key: App.api_key, box: \
         Box.new(key: App.api_key))"
    );
    for value in ["a\"b\\c", "x\ny", "1"] {
        let run = || with(&[("API_KEY", value)]);
        let text = "[info] [hidden] key=\"[hidden]\" box=Box(key: \"[hidden]\")\n";
        run().logs(&source, text);
        let json = r#"{"level":"info","text":"[hidden]","values":{"key":"[hidden]","box":"Box(key: \"[hidden]\")"}}"#;
        run().at("production").logs(&source, &format!("{json}\n"));
    }
    // A number that looks like a secret.
    let source = format!("{SECRET}Log.info(\"a\", n: 1234)");
    let json = "{\"level\":\"info\",\"text\":\"a\",\"values\":{\"n\":\"[hidden]\"}}\n";
    with(&[("API_KEY", "1234")])
        .at("production")
        .logs(&source, json);
}

#[test]
fn empty_secret() {
    with(&[("API_KEY", "")]).logs(&format!("{SECRET}Log.info(\"paid\")"), "[info] paid\n");
}

// `prefix` and mixins

const DATABASE: &str = "mixin DatabaseSettings\n  url : String = env(\"URL\")\n  pool : Int = env(\"POOL\", default: 5)\nend\n";

#[test]
fn prefix_of_variables() {
    let source =
        "config MainDb, prefix: \"MAIN_DB_\"\n  url : String = env(\"URL\")\nend\nputs MainDb.url";
    with(&[("MAIN_DB_URL", "a"), ("URL", "b")]).prints(source, "a\n");
    let errors = with(&[("URL", "b")]).fails(source);
    assert!(errors[0].1.contains("`MAIN_DB_URL`"), "{errors:?}");
}

#[test]
fn wrong_prefix() {
    for (after, code) in [
        ("prefix: \"\"", "\"\""),
        ("prefix: \"a=b\"", "\"a=b\""),
        ("prefix: NAME", "NAME"),
        ("\"A_\"", "\"A_\""),
        ("name: \"A_\"", "name"),
        ("prefix: \"A\", b: 1", ","),
    ] {
        let source = format!("config A, {after}\n  x : Int = 1\nend");
        wrong(&source, code, &["prefix: \"MAIN_DB_\""]);
    }
}

#[test]
fn two_databases() {
    let source = format!(
        "{DATABASE}config MainDb, prefix: \"MAIN_DB_\"\n  include DatabaseSettings\nend\nconfig \
         ReportsDb, prefix: \"REPORTS_DB_\"\n  include DatabaseSettings\nend\nputs MainDb\nputs \
         ReportsDb\ndef connect(db : DatabaseSettings) : String\n  db.url\nend\nputs connect(ReportsDb)"
    );
    with(&[
        ("MAIN_DB_URL", "a"),
        ("REPORTS_DB_URL", "b"),
        ("REPORTS_DB_POOL", "7"),
    ])
    .prints(
        &source,
        "MainDb(url: \"a\", pool: 5)\nReportsDb(url: \"b\", pool: 7)\nb\n",
    );
    let errors = with(&[]).fails(&source);
    let names: Vec<_> = errors
        .iter()
        .map(|(code, text)| (&**code, text.contains("_DB_URL`")))
        .collect();
    assert_eq!(names, [("url", true), ("url", true)]);
}

#[test]
fn mixin_in_a_mixin() {
    prints(
        "mixin A\n  include B\n  a : Int = 1\nend\nmixin B\n  b : Int = env(\"B\", default: 2)\nend\n\
         config App\n  include A\nend\nputs App.a\nputs App.b",
        "1\n2\n",
    );
}

#[test]
fn on_for_a_field_of_a_mixin() {
    prints(
        &format!(
            "{DATABASE}config Db\n  include DatabaseSettings\n  on :development\n    url = \"local\"\n  \
             end\nend\nputs Db.url"
        ),
        "local\n",
    );
}

#[test]
fn mixins_that_do_not_fit() {
    for body in [
        "def f : Int\n    1\n  end",
        "lazy a : Int = 1",
        "writable a : Int = 1",
        "private a : Int = 1",
    ] {
        let source = format!("mixin A\n  {body}\nend\nconfig App\n  include A\nend");
        wrong(&source, "A", &["only have fields"]);
    }
    for name in ["Json", "Comparable"] {
        let source = format!("config App\n  include {name}\n  a : Int = 1\nend");
        wrong(&source, name, &["only have fields"]);
    }
    wrong(
        "mixin A\n  name : String\nend\nconfig App\n  include A\nend",
        "A",
        &["`name : String = ...`"],
    );
    prints(
        "mixin A\n  name : String\nend\nconfig App\n  include A\n  name : String = \"b\"\nend\nputs App.name",
        "b\n",
    );
    wrong(
        "config App\n  include Nothing\nend",
        "Nothing",
        &["`Nothing`"],
    );
}

#[test]
fn wrong_fields_of_a_mixin() {
    let config = "config App\n  include A\nend\n";
    // Told once, and also when nobody includes the mixin.
    for after in [
        "",
        config,
        &format!("{config}{}", config.replace("App", "Other")),
    ] {
        let source = |field: &str| format!("mixin A\n  {field}\nend\n{after}");
        wrong(
            &source("a : Array(String) = env(\"A\")"),
            "Array(String)",
            &["`String`"],
        );
        wrong(
            &source("a : Int = env(\"A\", default: \"5\")"),
            "\"5\"",
            &["`Int`"],
        );
        wrong(&source("secret a : Int = env(\"A\")"), "Int", &["`String`"]);
    }
    wrong(
        &format!("mixin A\n  a : Array(Int) = []\nend\n{config}"),
        "Array(Int)",
        &["`String`"],
    );
    wrong(
        &format!("mixin A\n  a : Int = 1 + 1\nend\n{config}"),
        "1 + 1",
        &["right here"],
    );
}

#[test]
fn field_declared_again() {
    let source = |field: &str| {
        format!(
            "{DATABASE}config Db, prefix: \"REPORTS_DB_\"\n  include DatabaseSettings\n  {field}\nend\n"
        )
    };
    let again = source("pool : Int = env(\"POOL\", default: 20)");
    with(&[("REPORTS_DB_URL", "a")]).prints(&format!("{again}puts Db.pool"), "20\n");
    with(&[("REPORTS_DB_URL", "a"), ("REPORTS_DB_POOL", "3")])
        .prints(&format!("{again}puts Db.pool"), "3\n");
    wrong(
        &source("pool : String = \"5\""),
        "pool : String = \"5\"",
        &["`pool : Int`"],
    );
    let secret = "mixin A\n  secret key : String = env(\"KEY\")\nend\nconfig App\n  include A\n  ";
    wrong(
        &format!("{secret}key : String = \"abc\"\nend"),
        "key",
        &["`secret`"],
    );
}

#[test]
fn settings_only_in_a_config() {
    for host in ["class", "struct"] {
        let source = format!("{DATABASE}{host} A\n  include DatabaseSettings\nend");
        wrong(&source, "DatabaseSettings", &["`config`"]);
        let source = format!(
            "{DATABASE}mixin B\n  include DatabaseSettings\nend\n{host} A\n  include B\nend"
        );
        wrong(&source, "B", &["`config`"]);
    }
}

#[test]
fn secret_in_a_mixin() {
    let source = "mixin A\n  secret password : String = env(\"PASSWORD\")\nend\nconfig Db\n  include \
                  A\nend\nputs Db\nLog.info(Db.password)";
    let run = || with(&[("PASSWORD", "abc")]);
    run().prints(source, "Db(password: [hidden])\n");
    run().logs(source, "[info] [hidden]\n");
}

#[test]
fn fall_of_an_actor_in_the_log() {
    let source = "config App\n  secret key : String = env(\"KEY\")\nend\nactor Worker\n  def go\n    \
                  panic(\"no access with #{App.key}\")\n  end\nend\nw = Worker.spawn\nw.go rescue nil";
    let run = || with(&[("KEY", "abc")]);
    let (_, log, _) = run().launch(source);
    assert!(log.contains("[hidden]") && !log.contains("abc"), "{log}");
    let (_, log, _) = run().at("production").launch(source);
    assert!(
        log.starts_with("{\"level\":\"error\",\"text\":\"actor down\",\"values\":{"),
        "{log}"
    );
    assert!(log.contains("[hidden]") && !log.contains("abc"), "{log}");
}
