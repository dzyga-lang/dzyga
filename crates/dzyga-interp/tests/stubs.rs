//! `stub`: a function of a module or of a class is replaced until the end of the test.

use std::io;

use dzyga_interp::{Env, Sequences, TestEnv, run, run_test};
use dzyga_ir::{Program, lower, lower_file_tests, lower_project_tests, lower_tests};
use dzyga_syntax::{Sources, parse, parse_one};

fn program(source: &str) -> Program {
    let tree = parse_one(source, 0).unwrap();
    let lowered = lower_file_tests(&tree, &Sources::one("a.dzg", source));
    lowered
        .checked()
        .unwrap_or_else(|e| panic!("{e:?}\n{source}"))
}

/// The output of the test and its failures: the marked code and the text.
fn launch(source: &str, test: usize) -> (String, Vec<(&str, String)>) {
    let mut out = Vec::new();
    let mut failures = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &Sources::one("a.dzg", source),
        settings: &dzyga_interp::Settings::default(),
        out: &mut out,
        errors: &mut io::sink(),
        failed: &mut |error| {
            failures.push(error);
            Ok(())
        },
    };
    run_test(&program(source), test, env).unwrap();
    let failures = failures.into_iter();
    let failures = failures.map(|e| (&source[e.span.start..e.span.end], e.message));
    (String::from_utf8(out).unwrap(), failures.collect())
}

/// The failure of a test from `test.dzg` next to `lib.dzg`: the marked code and the text.
fn failure(lib: &str, test: &str) -> (String, String) {
    let mut sources = Sources::one("lib.dzg", lib);
    sources.add("test.dzg", test);
    let trees = sources.files().iter();
    let trees: Vec<_> = trees
        .map(|file| parse_one(&file.text, file.start).unwrap())
        .collect();
    let lowered = lower_project_tests(&trees, &sources);
    let program = lowered.checked().unwrap_or_else(|e| panic!("{e:?}"));
    let mut failures = Vec::new();
    let env = TestEnv {
        sequences: &mut Sequences::default(),
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        out: &mut io::sink(),
        errors: &mut io::sink(),
        failed: &mut |error| {
            failures.push((sources.text(error.span).to_string(), error.message));
            Ok(())
        },
    };
    run_test(&program, 0, env).unwrap();
    failures.pop().expect("the test must fail")
}

/// The tests print this and pass.
#[track_caller]
fn check(source: &str, expected: &[&str]) {
    let count = program(source).tests.len();
    let outcomes: Vec<_> = (0..count).map(|test| launch(source, test)).collect();
    let expected = expected.iter().map(|out| (out.to_string(), Vec::new()));
    assert_eq!(outcomes, expected.collect::<Vec<_>>(), "{source}");
}

/// The first test prints this and fails at this place with these words.
#[track_caller]
fn check_failed(source: &str, output: &str, place: &str, words: &[&str]) {
    let (out, failures) = launch(source, 0);
    let [(at, message)] = &failures[..] else {
        panic!("{source}\n{failures:?}");
    };
    assert_eq!((&*out, *at), (output, place), "{source}\n{message}");
    for word in words {
        assert!(message.contains(word), "no {word:?}: {message}");
    }
}

/// The only error before the run, in an ordinary run too.
#[track_caller]
fn check_error(source: &str, place: &str, words: &[&str]) {
    let tree = parse(source).unwrap();
    for lowered in [lower(&tree), lower_tests(&tree)] {
        let errors = lowered.checked().err();
        let errors = errors.unwrap_or_else(|| panic!("no error:\n{source}"));
        let [error] = &errors[..] else {
            panic!("{source}\n{errors:?}");
        };
        let at = &source[error.span.start..error.span.end];
        assert_eq!(at, place, "{error:?}");
        for word in words {
            assert!(error.message.contains(word), "no {word:?}: {error:?}");
        }
    }
}

const HTTP: &str = r#"error Timeout
end
error Lost
end
module Http
  def get(url : String) : String
    "real #{url}"
  end
  def post(url : String, body : String = "") : Int
    0
  end
  def slow(url : String) : String raises Timeout
    url
  end
  def page : String
    get("a")
  end
  def id(x : T) : T forall T
    x
  end
end
"#;

const USER: &str = r#"class User
  name : String
  def self.find(id : Int) : User?
    User.new(name: "real")
  end
  private def self.secret : Int
    1
  end
  def hello : String
    "hello"
  end
end
class Admin < User
end
class Box(T)
  value : T
  def self.size : Int
    1
  end
end
enum Color
  red
end
"#;

/// `stub` with this body in a test, then this code.
fn stubbed(signature: &str, body: &str, code: &str) -> String {
    format!("{HTTP}{USER}test \"a\" do\nsent = stub {signature}\n{body}\nend\n{code}\nend\n")
}

const GET: &str = "Http.get(url : String) : String";

#[test]
fn the_body_sees_the_test() {
    let code = "Http.get(\"a\")\nHttp.get(\"b\")\nputs count";
    let source = format!(
        "{HTTP}test \"a\" do\ncount = 0\nstub {GET}\ncount += 1\n\"x\"\nend\n{code}\nend\n"
    );
    check(&source, &["2\n"]);
}

#[test]
fn a_parameter_hides_let() {
    let test = "it \"a\" do\nstub Http.get(url : String) : String\nurl\nend\n\
                puts Http.get(\"b\")\nputs url\nend";
    let source = format!("{HTTP}describe \"g\" do\nlet url = \"a\"\n{test}\nend\n");
    check(&source, &["b\na\n"]);
    let variable = "url = \"a\"\nstub Http.get(url : String) : String\nurl = \"#{url}!\"\nurl\nend";
    let source = format!("{HTTP}test \"a\" do\n{variable}\nputs Http.get(\"b\")\nputs url\nend\n");
    check(&source, &["b!\na\n"]);
}

#[test]
fn return_leaves_the_body() {
    let body = "return \"short\" if url.size < 2\n\"long\"";
    let code = "puts Http.get(\"a\")\nputs Http.get(\"abc\")";
    check(&stubbed(GET, body, code), &["short\nlong\n"]);
}

#[test]
fn an_ordinary_name() {
    let source = "def stub(x : Int) : Int\n  x\nend\ntest \"a\" do\n  puts stub(5)\nend";
    check(source, &["5\n"]);
}

#[test]
fn methods_of_a_class() {
    let find = "User.find(id : Int) : User?";
    let code = "puts User.find(1) == nil\nputs Admin.find(1) == nil";
    check(&stubbed(find, "nil", code), &["true\ntrue\n"]);
    let code = "User.find(1) ?? raise NoUser.new";
    check_failed(
        &format!("error NoUser\nend\n{}", stubbed(find, "nil", code)),
        "",
        "raise NoUser.new",
        &["NoUser"],
    );
    let source = "class User\n  def self.find! : Int\n    1\n  end\nend\ntest \"a\" do\n  \
                  stub User.find! : Int\n    2\n  end\n  puts User.find!\nend\n";
    check(source, &["2\n"]);
}

#[test]
fn what_cannot_be_replaced() {
    for (signature, place, word) in [
        (
            "Http.gett(url : String) : String",
            "gett",
            "maybe you meant `get`",
        ),
        (
            "User.new(name : String) : User",
            "new",
            "`User.new` cannot be replaced",
        ),
        (
            "User.secret : Int",
            "secret",
            "`private` method of class `User`",
        ),
        (
            "User.nope : Int",
            "nope",
            "class `User` has no method `self.nope`",
        ),
        (
            "User.hello : Int",
            "hello",
            "not supported yet: `stub` of an object method",
        ),
        ("Admin.find(id : Int) : User?", "find", "`stub User.find`"),
        (
            "Log.info(text : String)",
            "info",
            "`Log.info` is built into the language",
        ),
        (
            "JSON.parse(text : String)",
            "parse",
            "is built into the language",
        ),
        (
            "Int.parse(text : String)",
            "parse",
            "is built into the language",
        ),
        ("Color.red", "red", "`Color` is an `enum`"),
        ("Box.size : Int", "size", "not supported yet"),
        (
            "Http.id(x : Int) : Int",
            "id",
            "not supported yet: `stub` of a function with `forall`",
        ),
        ("Nope.a", "Nope", "there is no constant `Nope`"),
        ("Http::Nope.a", "Http::Nope", "there is no name `Nope`"),
    ] {
        check_error(
            &stubbed(signature, "raise Lost.new(message: \"\")", ""),
            place,
            &[word],
        );
    }
}

#[test]
fn another_signature() {
    let real = "`get(url : String) : String`";
    let body = "panic \"\"";
    for (signature, place) in [
        ("Http.get(path : String) : String", "get"),
        ("Http.get(url : String, n : Int) : String", "get"),
        ("Http.get(*url : String) : String", "get"),
        ("Http.get(url : String, &f : Int -> nil) : String", "get"),
        ("Http.get : String", "get"),
        ("Http.get(url : Int) : String", "Int"),
        ("Http.get(url : String) : Int", "Int"),
        ("Http.get(url : String)", "get"),
    ] {
        check_error(&stubbed(signature, body, ""), place, &[real]);
    }
    let real = "`go(a : borrow mut Array(Int), *n : Int, &f : Int -> Int) raises Lost`";
    let module = "error Lost\nend\nmodule A\n  \
                  def go(a : borrow mut Array(Int), *n : Int, &f : Int -> Int) raises Lost\n    \
                  raise Lost.new(message: \"\")\n  end\nend\n";
    for (signature, place) in [
        ("(a : Array(Int), *n : Int, &f : Int -> Int)", "Array(Int)"),
        (
            "(a : borrow mut Array(Int), *n : Int, &f : Int -> String)",
            "Int -> String",
        ),
        ("(a : borrow mut Array(Int), *n : Int)", "go"),
    ] {
        let source = format!("{module}test \"a\" do\nstub A.go{signature}\nend\nend\n");
        check_error(&source, place, &[real]);
    }
}

#[test]
fn defaults_of_the_real_function() {
    let post = "Http.post(url : String, body : String) : Int";
    let code = "Http.post(\"a\", body: \"x\")\nHttp.post(\"b\")\n\
                puts sent.calls.map(&:url)\nputs sent.calls[1].body == \"\"";
    let output = "[\"a\", \"b\"]\ntrue\n";
    check(&stubbed(post, "1", code), &[output]);
}

#[test]
fn errors_from_the_body() {
    let slow = "Http.slow(url : String) : String raises Timeout";
    let body = "raise Timeout.new(message: url)";
    let code = "e = assert_raises(Timeout) { Http.slow(\"b\") }\n\
                puts e.message\nputs sent.calls.size";
    check(&stubbed(slow, body, code), &["b\n1\n"]);
    // The real function cannot raise it.
    let other = "Http.get(url : String) : String raises Lost";
    let source = stubbed(other, "raise Lost.new(message: \"\")", "");
    check_error(
        &source,
        "Lost",
        &["cannot raise `Lost`", "`get(url : String) : String`"],
    );
    // The first line of `stub` has to name it too.
    let source = stubbed("Http.slow(url : String) : String", body, "");
    check_error(&source, body, &["`Timeout`"]);
}

#[test]
fn any_call_is_replaced() {
    check(&stubbed(GET, "\"stub\"", "puts Http.page"), &["stub\n"]);
    let body = "return \"end\" if url == \"\"\nHttp.get(\"\")";
    let code = "puts Http.get(\"a\")\nputs sent.calls.size";
    check(&stubbed(GET, body, code), &["end\n2\n"]);
    let source = stubbed(GET, "Http.get(url)", "Http.get(\"a\")");
    check_failed(&source, "", "Http.get(url)", &["recursion is too deep"]);
}

#[test]
fn until_the_end_of_the_test() {
    let source = format!(
        "{HTTP}describe \"g\" do\nafter do\nputs Http.get(\"after\")\nend\n\
         it \"a\" do\nputs Http.get(\"1\")\nstub {GET}\n\"stub\"\nend\nputs Http.get(\"2\")\nend\n\
         it \"b\" do\nend\nend\n"
    );
    check(&source, &["real 1\nstub\nstub\n", "real after\n"]);
}

#[test]
fn an_ordinary_run_does_not_replace() {
    let source = format!("{}puts Http.get(\"a\")\n", stubbed(GET, "\"stub\"", ""));
    let program = lower(&parse(&source).unwrap()).checked().unwrap();
    let mut out = Vec::new();
    let env = Env {
        sources: &Sources::one("a.dzg", &source),
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    run(&program, env).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "real a\n");
}

#[test]
fn the_second_stub() {
    let source = format!(
        "{HTTP}describe \"g\" do\nbefore do\nstub {GET}\n\"a\"\nend\nend\n\
         it \"a\" do\nputs Http.get(\"\")\nstub {GET}\n\"b\"\nend\nputs Http.get(\"\")\nend\nend\n"
    );
    check(&source, &["a\nb\n"]);
}

#[test]
fn stubs_in_blocks_and_hooks() {
    let source = format!(
        "{HTTP}test_setup do\nbefore do\nstub {GET}\n\"setup\"\nend\nend\nend\n\
         describe \"g\" do\naround do |example|\nputs Http.get(\"\")\n\
         stub {GET}\n\"around\"\nend\nexample.run\nend\n\
         it \"a\" do\nputs Http.get(\"\")\n[1, 2].each do |n|\nstub {GET}\n\"#{{n}}\"\nend\nend\n\
         puts Http.get(\"\")\nend\nend\n"
    );
    check(&source, &["real \nsetup\n2\n"]);
}

#[test]
fn the_list_of_calls() {
    let code = "puts sent.calls\nHttp.get(\"a\")\nfirst = sent.calls\nHttp.get(\"b\")\n\
                first << sent.calls[0]\nputs first.size\nputs sent.calls\nputs sent";
    let output = "[]\n2\n[Http.get(url: \"a\"), Http.get(url: \"b\")]\nstub Http.get()\n";
    check(&stubbed(GET, "\"\"", code), &[output]);
}

#[test]
fn the_rest_and_a_block() {
    let source = "module Shop\n  def log(*parts : Int, &block : Int -> nil)\n    puts \"real\"\n  \
                  end\nend\ntest \"a\" do\n  sent = stub Shop.log(*parts : Int, &block : Int -> \
                  nil)\n    block.call(parts.size)\n  end\n  Shop.log(1, 2) { |n| puts n }\n  \
                  items = [3]\n  Shop.log(*items) { |n| puts n }\n  \
                  puts sent.calls\nend\n";
    let output = "2\n1\n[Shop.log(parts: [1, 2]), Shop.log(parts: [3])]\n";
    check(source, &[output]);
    let source = source.replace("puts sent.calls\n", "puts sent.calls[0].block\n");
    let place = "sent.calls[0].block";
    check_error(&source, place, &["`Shop.log` has no method `block`"]);
}

#[test]
fn a_struct_in_the_list_is_a_copy() {
    let source = "struct Point\n  x : Int\nend\nmodule A\n  def go(p : Point, _ : Int)\n  end\nend\n\
                  test \"a\" do\n  sent = stub A.go(p : Point, _ : Int)\n    p.x\n  end\n  \
                  p = Point.new(x: 1)\n  A.go(p, 2)\n  p.x = 5\n  puts sent.calls\nend\n";
    check(source, &["[A.go(p: Point(x: 1))]\n"]);
}

#[test]
fn only_calls_and_only_reading() {
    for (code, place, word) in [
        ("puts sent.calls[0].link", "sent.calls[0].link", "`link`"),
        ("sent.calls[0].url = \"b\"", "sent.calls[0].url", "`url`"),
        ("sent.calls = []", "sent.calls", "`calls`"),
        ("sent.size", "sent.size", "`size`"),
    ] {
        check_error(&stubbed(GET, "\"\"", code), place, &[word]);
        // In a dynamic file it is a `panic`.
        let source = format!(
            "# dynamic\n{}",
            stubbed(GET, "\"\"", &format!("Http.get(\"\")\n{code}"))
        );
        check_failed(&source, "", place, &[word]);
    }
}

/// Types are checked on the border with dynamic files, as in calls of the real function.
#[test]
fn stubs_and_dynamic_files() {
    let page = "module Page\n  def show : String\n    Http.get(\"a\")\n  end\nend\n";
    let lib = format!("{HTTP}{page}");
    let result = format!("# dynamic\ntest \"a\" do\nstub {GET}\n5\nend\nPage.show\nend\n");
    let (place, message) = failure(&lib, &result);
    assert_eq!(place, "Http.get(\"a\")");
    assert_eq!(
        message,
        "TypeError: the result of `Http.get`: expected String, got Int 5"
    );
    let error = result.replace("\n5\n", "\nraise Lost.new(message: \"\")\n");
    let (place, message) = failure(&lib, &error);
    assert_eq!(place, "Http.get(\"a\")");
    assert!(
        message.starts_with("TypeError: `Http.get` raised error `Lost"),
        "{message}"
    );

    let lib = "# dynamic\nmodule Page\n  def show(x) : Dynamic\n    Shop.price(x)\n  end\nend\n";
    let shop = "module Shop\n  def price(id : Int) : Int\n    1\n  end\nend\n";
    let test = "test \"a\" do\nstub Shop.price(id : Int) : Int\n2\nend\nPage.show(\"b\")\nend\n";
    let (place, message) = failure(lib, &format!("{shop}{test}"));
    assert_eq!(place, "Shop.price(x)");
    let expected = "TypeError: argument `id` of `Shop.price`: expected Int, got String \"b\"";
    assert_eq!(message, expected);
}

#[test]
fn a_stub_gets_the_struct_of_the_caller() {
    let types = "struct Point\n  x : Int = 0\nend\nclass Svc\n  \
                 def self.go(p : borrow mut Point) : Int\n    p.x += 1\n  end\nend\n";
    let test = "test \"a\" do\nstub Svc.go(p : borrow mut Point) : Int\np.x += 40\nend\n\
                p = Point.new\nputs Svc.go(p), p.x\nend\n";
    check(&format!("{types}{test}"), &["40\n40\n"]);
}
