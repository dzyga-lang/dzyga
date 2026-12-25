//! `error Timeout < HttpError`: fields of the parent, `message`, `rescue` of a group, and heirs
//! where the parent is written.

mod common;

use common::{check, check_dynamic, check_dynamic_panic, execute};

const ERRORS: &str = "error HttpError
  url : String
end
error Timeout < HttpError
  seconds : Int
end
error ReadTimeout < Timeout
end
error SslError < HttpError
end
def load(n : Int) : Int raises HttpError
  raise Timeout.new(url: \"/a\", seconds: 5) if n == 1
  raise SslError.new(url: \"/s\") if n == 2
  raise HttpError.new(url: \"/h\") if n == 3
  raise ReadTimeout.new(url: \"/r\", seconds: 1) if n == 4
  n
end
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{ERRORS}{code}"), expected);
}

/// The error flies past everything: its place and its text.
#[track_caller]
fn uncaught(code: &str, expected: &str, place: &str, text: &str) {
    let source = format!("{ERRORS}{code}");
    let (out, stop) = execute(&source);
    assert_eq!((&*out, stop), (expected, Some((place, text.to_string()))));
}

// The parent

#[test]
fn parent_below() {
    check(
        "puts Timeout.new(url: \"/a\").url
error Timeout < HttpError
end
error HttpError
  url : String
end",
        "/a\n",
    );
}

#[test]
fn parent_in_a_module() {
    check(
        "module Http
  error Failed
    url : String
  end
  error Timeout < Failed
  end
end
error Lost < Http::Failed
end
puts Http::Timeout.new(url: \"/a\").message, Lost.new(url: \"/b\").url",
        "Http::Timeout\n/b\n",
    );
}

#[test]
fn parent_error() {
    check(
        "error Timeout < Error\nend\nputs Timeout.new.message",
        "Timeout\n",
    );
    check(
        "error A < Error
  message : String
end
error B < Error
  message : String = \"b\"
  text : String = message
end
puts A.new(message: \"a\"), B.new.text",
        "a\nb\n",
    );
}

#[test]
fn error_of_the_library() {
    check(
        "error BadOrder < JsonError
end
begin
  raise BadOrder.new(message: \"no items\")
rescue e : JsonError
  puts e
end
puts BadOrder.new",
        "no items\nBadOrder\n",
    );
}

// Fields

#[test]
fn fields_of_both() {
    let source = format!("{ERRORS}case Timeout.new(seconds: 5, url: \"/a\")\nin nil then 1\nend");
    check_dynamic_panic(
        &source,
        "case",
        &["Timeout(url: \"/a\", seconds: 5, message: \"Timeout\")"],
    );
    shows(
        "e = ReadTimeout.new(seconds: 5, url: \"/a\")\nputs e.url, e.seconds, e.message",
        "/a\n5\nReadTimeout\n",
    );
}

#[test]
fn parent_field_in_a_value() {
    check(
        "error HttpError
  url : String
end
error Timeout < HttpError
  text : String = \"to #{url}\"
end
puts Timeout.new(url: \"/a\").text",
        "to /a\n",
    );
}

#[test]
fn another_value_of_a_field() {
    check(
        "error HttpError
  url : String
  code : Int = 500
  text : String = \"code #{code}\"
end
error Timeout < HttpError
  code : Int = 504
end
puts Timeout.new(url: \"/a\").text, HttpError.new(url: \"/a\").text",
        "code 504\ncode 500\n",
    );
}

#[test]
fn equality() {
    shows(
        "puts SslError.new(url: \"/a\") == HttpError.new(url: \"/a\")
puts SslError.new(url: \"/a\") == SslError.new(url: \"/a\")
puts SslError.new(url: \"/a\") == SslError.new(url: \"/b\")",
        "false\ntrue\nfalse\n",
    );
}

// `message`

const TEXTS: &str = "error HttpError
  url : String
  message : String = \"no answer from #{url}\"
end
error SslError < HttpError
  code : Int = 1
end
error Timeout < HttpError
  message : String = \"#{url}: #{seconds} seconds\"
  seconds : Int
end
error ReadTimeout < Timeout
  bytes : Int = 7
end
error WriteTimeout < ReadTimeout
  message : String = \"#{seconds} seconds, #{bytes} bytes\"
end
";

#[test]
fn message_of_the_parent() {
    check(
        &format!("{TEXTS}puts SslError.new(url: \"/a\").message"),
        "no answer from /a\n",
    );
}

#[test]
fn own_message() {
    check(
        &format!(
            "{TEXTS}puts Timeout.new(seconds: 5, url: \"/a\").message
puts ReadTimeout.new(seconds: 5, url: \"/a\").message
puts WriteTimeout.new(seconds: 5, url: \"/a\").message
puts Timeout.new(seconds: 5, url: \"/a\", message: \"slow\").message"
        ),
        "/a: 5 seconds\n/a: 5 seconds\n5 seconds, 7 bytes\nslow\n",
    );
}

/// `message` stays where the parent has it, and without a declaration it is always the last one.
#[test]
fn place_of_message() {
    let new = "WriteTimeout.new(seconds: 5, url: \"/a\")";
    check_dynamic_panic(
        &format!("{TEXTS}case {new}\nin nil then 1\nend"),
        "case",
        &["WriteTimeout(url: \"/a\", message: \"5 seconds, 7 bytes\", seconds: 5, bytes: 7)"],
    );
    check_dynamic_panic(
        "error A
  a : Int = 1
end
error B < A
  message : String = \"#{a} #{b}\"
  b : Int = 2
end
error C < B
  c : Int = 3
end
case C.new
in nil then 1
end",
        "case",
        &["C(a: 1, b: 2, c: 3, message: \"1 2\")"],
    );
}

/// The parent of the parent has no `message` either: the name is always of the error itself.
#[test]
fn message_without_a_declaration() {
    shows(
        "puts HttpError.new(url: \"\"), Timeout.new(url: \"\", seconds: 1), ReadTimeout.new(url: \"\", seconds: 1)",
        "HttpError\nTimeout\nReadTimeout\n",
    );
}

// `rescue`

#[test]
fn rescue_of_an_ancestor() {
    shows(
        "begin\n  puts try load(4)\nrescue e : HttpError\n  puts e\nend",
        "ReadTimeout\n",
    );
    shows(
        "begin\n  puts try load(4)\nrescue e : Error\n  puts e\nend",
        "ReadTimeout\n",
    );
}

#[test]
fn heir_above_its_parent() {
    shows(
        "[1, 2, 3].each do |n|
  puts try load(n)
rescue e : Timeout
  puts \"waited #{e.seconds}\"
rescue e : HttpError
  puts \"failed #{e.url}\"
end",
        "waited 5\nfailed /s\nfailed /h\n",
    );
}

#[test]
fn rescue_of_an_heir_does_not_catch_the_parent() {
    uncaught(
        "begin\n  puts try load(3)\nrescue Timeout\n  puts \"no\"\nend",
        "",
        "raise HttpError.new(url: \"/h\")",
        "HttpError",
    );
}

#[test]
fn several_groups_in_one_rescue() {
    check(
        &format!(
            "{ERRORS}error Other
end
def go(n : Int) raises Other, HttpError
  raise Other if n == 0
  try load(n)
end
[0, 2].each do |n|
  try go(n)
rescue e : Other, HttpError
  puts \"caught #{{e}}\"
end"
        ),
        "caught Other\ncaught SslError\n",
    );
}

#[test]
fn raised_again() {
    shows(
        "begin
  begin
    puts try load(1)
  rescue e : HttpError
    raise e
  end
rescue e : Timeout
  puts e.seconds
end",
        "5\n",
    );
}

// Where the parent is written

#[test]
fn methods_and_lambdas() {
    shows(
        "class Loader
  def get : Int raises HttpError
    1
  end
end
class Slow < Loader
  def get : Int raises Timeout
    raise Timeout.new(url: \"/slow\", seconds: 2)
  end
end
def run(n : Int, f : Int -> Int raises HttpError) : Int raises HttpError
  try f.call(n)
end
def twice(&block : Int -> Int raises HttpError) : Int raises HttpError
  (try block.call(1)) + (try block.call(2))
end
def show(loader : Loader)
  puts try loader.get
rescue e : HttpError
  puts e.url
end
show(Loader.new)
show(Slow.new)
f = ->(n : Int) do
  raise Timeout.new(url: \"/f\", seconds: n) if n > 1
  n
end
begin
  puts try run(1, f)
  puts try run(2, f)
rescue e : HttpError
  puts e.url
end
begin
  puts try twice { |n| try load(n + 1) }
rescue e : HttpError
  puts e.url
end",
        "1\n/slow\n1\n/f\n/s\n",
    );
}

#[test]
fn values() {
    shows(
        "def show(e : HttpError)
  puts e.url
end
show(SslError.new(url: \"/a\"))
all : Array(HttpError) = [SslError.new(url: \"/b\"), Timeout.new(url: \"/c\", seconds: 1)]
all.each { |e| show(e) }
puts [Timeout.new(url: \"/d\", seconds: 1), HttpError.new(url: \"/e\")].map { |e| e.url }",
        "/a\n/b\n/c\n[\"/d\", \"/e\"]\n",
    );
}

/// Types are checked while the program runs too.
#[test]
fn dynamic_file() {
    let show = "def show(e : HttpError)\n  puts e.url\nend\n";
    check_dynamic(
        &format!("{ERRORS}{show}show(Timeout.new(url: \"/a\", seconds: 1))"),
        "/a\n",
    );
}

#[test]
fn actors_and_futures() {
    shows(
        "actor Loader
  def get(n : Int) : Int raises HttpError
    try load(n)
  end
end
a = Loader.spawn
begin
  puts try a.get(1)
rescue e : Timeout
  puts e.seconds
rescue e : HttpError
  puts e.url
end
f = a.async.get(2)
begin
  puts try f.await
rescue e : HttpError
  puts e.url
end
begin
  puts try [0, 4].parallel_map(limit: 2) { |n| try load(n) }
rescue e : HttpError
  puts e
end",
        "5\n/s\nReadTimeout\n",
    );
}

/// An own group next to the errors that the program raises itself.
#[test]
fn fall_of_an_actor_is_not_in_the_group() {
    let source = format!(
        "{ERRORS}actor Loader
  def get(n : Int) : Int raises HttpError
    try load(10 / n)
  end
end
a = Loader.spawn
begin
  puts try a.get(0)
rescue HttpError
  puts \"group\"
rescue ActorDown
  puts \"down\"
end"
    );
    let (out, stop) = execute(&source);
    assert_eq!((&*out, stop), ("down\n", None));
}

// `assert_raises`

#[test]
fn assert_raises_with_the_parent() {
    shows(
        "e = assert_raises(HttpError) { try load(1) }\nputs e, e.url",
        "Timeout\n/a\n",
    );
    let code = "assert_raises(Timeout) { try load(2) }";
    uncaught(
        code,
        "",
        code,
        "assert_raises failed\n  expected: Timeout\n  got:      SslError\n  line:     13",
    );
}

#[test]
fn raise_under_unless() {
    let code = r##"error Failed
  code : Int
end
error Slow < Failed
end
def load(ready : Bool) : String raises Failed
  raise Slow.new(code: 5) unless ready
  "page"
end
def show(ready : Bool)
  unless ready
    puts "wait"
  end
  puts try load(ready)
rescue e : Failed
  puts "#{e}: #{e.code}" unless e.code == 0
end
show(true)
show(false)"##;
    check(code, "page\nwait\nSlow: 5\n");
}
