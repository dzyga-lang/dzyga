//! Errors about `async`, `await` and `Future` that are seen before the run.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

const USERS: &str = "error NotFound
end
actor Users
  size : Int = 0
  def find(id : Int) : Int raises NotFound
    raise NotFound if id > size
    id
  end
  def first : Int?
    nil
  end
  def total : Int
    size
  end
  def add(n : Int)
    self.size += n
  end
  private def secret : Int
    size
  end
end
users = Users.spawn
";

/// The program has exactly one error, it points to the last `place` in it and has these words.
#[track_caller]
fn check_program(source: &str, place: &str, words: &[&str]) {
    let lowered = lower(&parse(source).unwrap());
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let [error] = &errors[..] else {
        panic!("{source}\n{errors:?}");
    };
    let start = source.rfind(place).unwrap();
    let span = error.span;
    assert_eq!(
        (span.start, &source[span.start..span.end]),
        (start, place),
        "{source}\n{error:?}"
    );
    for word in words {
        assert!(error.message.contains(word), "{source}\n{error:?}");
    }
}

#[track_caller]
fn check_error(code: &str, place: &str, words: &[&str]) {
    check_program(&format!("{USERS}{code}\n"), place, words);
}

#[track_caller]
fn check_ok(code: &str) {
    let source = format!("{USERS}{code}\n");
    let lowered = lower(&parse(&source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    if let Err(errors) = lowered.program {
        panic!("{}", errors[0].render(&Sources::one("test", &source)));
    }
}

/// The error is the same as without `async`.
#[test]
fn wrong_calls() {
    let message = |source: &str| {
        let lowered = lower(&parse(source).unwrap());
        let errors = lowered.program.err().unwrap_or(lowered.type_errors);
        let [error] = &errors[..] else {
            panic!("{source}\n{errors:?}");
        };
        error.message.clone()
    };
    for call in [
        "nope",
        "add(\"x\")",
        "add",
        "add(1, 2)",
        "secret",
        "size",
        "add(m: 1)",
    ] {
        let plain = message(&format!("{USERS}users.{call}\n"));
        let sent = message(&format!("{USERS}users.async.{call}\n"));
        assert_eq!(sent, plain, "{call}");
    }
}

#[test]
fn async_raises_nothing() {
    check_ok("f = users.async.find(1)\ng = try users.async.find(1)");
    check_ok("def f(users : Users)\n  x = users.async.find(1)\nend");
}

#[test]
fn no_call_after_async() {
    let words = &["`acc.async.name(...)`"];
    check_error("x = users.async", "users.async", words);
    check_error("users.async", "users.async", words);
    check_error("puts users.async", "users.async", words);
    check_error("users.async(1).total", "users.async(1)", words);
    check_error("users.async.async.total", "users.async.async", words);
}

#[test]
fn bang_after_the_method() {
    let words = &["`acc.async.first(...).await!`"];
    check_error("users.async.first!", "users.async.first!", words);
    check_error(
        "x = users.async.find!(1)",
        "users.async.find!(1)",
        &["await!"],
    );
    check_ok("x = users.async.find(1).await!\ny = users.async.first.await!\nputs x + y");
    check_error(
        "users.async.total.await!",
        "users.async.total.await!",
        &["`!`", "`await`"],
    );
}

#[test]
fn own_text_and_hash() {
    for name in ["to_s", "hash"] {
        let call = format!("users.async.{name}");
        check_error(&call, &call, &["not supported yet", name]);
    }
}

#[test]
fn an_actor_cannot_have_its_own_async() {
    let words = &["an actor already has `async`"];
    check_program(
        "actor A\n  def async : Int\n    1\n  end\nend\n",
        "async",
        words,
    );
    check_program(
        "actor A\n  async : Int = 1\nend\n",
        "async : Int = 1",
        words,
    );
}

#[test]
fn a_class_can_have_its_own_async() {
    check_ok("class A\n  def async : Int\n    1\n  end\nend\nputs A.new.async + 1");
}

#[test]
fn await_can_raise() {
    let code = |body: &str| format!("def get(users : Users) : Int\n  {body}\nend");
    let words = &["`NotFound`", "`get` does not say so"];
    let call = "users.async.find(1).await";
    check_error(&code(call), call, words);
    check_error(&code(&format!("try {call}")), call, words);
    let two = "f = users.async.find(1)\n  f.await";
    check_error(&code(two), "f.await", words);
    check_ok(&code("users.async.find(2).await rescue 0"));
    check_ok("puts try users.async.find(1).await\nputs users.async.find(1).await");
    check_ok("puts try users.async.total.await");
}

#[test]
fn await_in_a_method_with_raises() {
    for before in ["", "try "] {
        for (error, call) in [("NotFound", "find(1)"), ("ActorDown", "total")] {
            check_ok(&format!(
                "def get(users : Users) : Int raises {error}\n  \
                 {before}users.async.{call}.await\nend"
            ));
        }
    }
}

#[test]
fn the_result_has_its_type() {
    check_ok("puts users.async.total.await + 1");
    check_error(
        "puts users.async.first.await + 1",
        "users.async.first.await",
        &["`nil`"],
    );
    let call = "puts [1].map { |id| users.async.total }.first.await + 1";
    check_error(
        call,
        "[1].map { |id| users.async.total }.first",
        &["`Future(Int)?`"],
    );
}

#[test]
fn written_type_can_raise() {
    let code = |raises: &str, call: &str| {
        format!(
            "def get(f : Future(Int)) : Int{raises}\n  {call}\nend\n\
             puts get(users.async.total)\nputs try get(users.async.find(1))"
        )
    };
    check_ok(&code(" raises Error", "f.await"));
    check_ok(&code(" raises Error", "try f.await"));
    check_error(&code("", "f.await"), "f.await", &["`raises Error`"]);
}

#[test]
fn another_type() {
    let words = &["`Future(String)`", "`Future(Int)`"];
    let code = "x : Future(String) = users.async.total";
    check_error(code, "users.async.total", words);
}

#[test]
fn type_without_the_answer() {
    for ty in ["Future", "Future(Int, Int)"] {
        let code = format!("def get(f : {ty})\n  nil\nend");
        check_error(&code, ty, &["Future(Int)"]);
    }
}

#[test]
fn unknown_method_of_a_future() {
    let code = "f = users.async.total\nf.size";
    check_error(code, "f.size", &["`size`", "`f.await.size`"]);
    check_error(
        "f = users.async.total\nf.await(1)",
        "f.await(1)",
        &["`await`"],
    );
}

#[test]
fn own_type_future() {
    check_error(
        "class Future\nend",
        "Future",
        &["`Future` is a built-in type"],
    );
}

#[test]
fn a_future_is_not_a_key() {
    let code = "f = users.async.total\nh = {f => 1}";
    check_error(code, "f", &["`Future(Int)`", "key"]);
}

// `within`

#[test]
fn within_is_checked_as_the_call_after_it() {
    check_ok("puts users.within(9.seconds).total, users.within(9.seconds).async.total.await");
    let call = "users.within(9.seconds).find(1)";
    let code = format!("def get(users : Users) : Int\n  {call}\nend");
    check_error(&code, call, &["`raises NotFound`"]);
    check_ok(call);
    let call = "users.within(9.seconds).nope";
    check_error(call, call, &["`nope`"]);
    check_error("users.within(9).total", "9", &["`Duration`", "`Int`"]);
    let words = &["acc.within(30.seconds).name(...)"];
    check_error("users.within.total", "users.within", words);
    let code = "users.within(1.seconds, 2.seconds).total";
    check_error(code, "users.within(1.seconds, 2.seconds)", words);
}

#[test]
fn no_call_after_within() {
    let words = &["acc.within(30.seconds).name(...)"];
    let within = "users.within(9.seconds)";
    check_error(&format!("x = {within}"), within, words);
    let code = "users.async.within(9.seconds)";
    check_error(&format!("{code}.total"), code, words);
    let twice = format!("{within}.within(1.seconds)");
    check_error(&format!("{twice}.total"), &twice, words);
}

#[test]
fn own_within() {
    let method = "actor A\n  def within : Int\n    1\n  end\nend";
    check_error(method, "within", &["already has `within`"]);
    let field = "actor A\n  within : Int = 1\nend";
    let lowered = lower(&parse(field).unwrap());
    let error = &lowered.program.unwrap_err()[0];
    assert!(error.message.contains("already has `within`"), "{error:?}");
    check_ok("class A\n  def within : Int\n    1\n  end\nend\nputs A.new.within");
}
