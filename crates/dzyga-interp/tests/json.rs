//! `include Json`, `to_json` and `JSON.parse`.

use std::io;

use dzyga_interp::{Env, Stop, run};
use dzyga_ir::lower_files;
use dzyga_syntax::{Sources, check_together, parse_one};

/// The errors before the run, each with its code, or the output and why the program stopped.
#[derive(Debug, PartialEq)]
enum End {
    Errors(Vec<(String, String)>),
    Output(String, Option<(String, String)>),
}

/// Runs `main.dzg` together with other files of the project.
#[track_caller]
fn launch(others: &[&str], main: &str) -> End {
    let mut sources = Sources::default();
    for (i, text) in others.iter().enumerate() {
        sources.add(format!("lib{i}.dzg"), *text);
    }
    sources.add("main.dzg", main);
    let trees = sources.files().iter().map(|file| {
        parse_one(&file.text, file.start).unwrap_or_else(|e| panic!("{}", e[0].render(&sources)))
    });
    let trees: Vec<_> = trees.collect();
    let show =
        |error: &dzyga_syntax::Error| (sources.text(error.span).to_string(), error.message.clone());
    if let Err(errors) = check_together(&trees) {
        return End::Errors(errors.iter().map(show).collect());
    }
    let lowered = lower_files(&trees, others.len(), &sources);
    let program = match lowered.program {
        Ok(program) if lowered.type_errors.is_empty() => program,
        Ok(_) => return End::Errors(lowered.type_errors.iter().map(show).collect()),
        Err(errors) => return End::Errors(errors.iter().map(show).collect()),
    };
    let mut out = Vec::new();
    let env = Env {
        sources: &sources,
        settings: &dzyga_interp::Settings::default(),
        args: Vec::new(),
        input: &mut io::empty(),
        out: &mut out,
        errors: &mut io::sink(),
    };
    let stop = run(&program, env).err().map(|stop| match stop {
        Stop::Panic(error) | Stop::Raised(error) => show(&error),
        stop => panic!("{stop:?}"),
    });
    End::Output(String::from_utf8(out).unwrap(), stop)
}

#[track_caller]
fn check_files(others: &[&str], main: &str, expected: &str) {
    let end = launch(others, main);
    assert_eq!(end, End::Output(expected.into(), None), "{main}");
}

#[track_caller]
fn check(source: &str, expected: &str) {
    check_files(&[], source, expected);
}

/// The errors before the run: each points at this code and has these words.
#[track_caller]
fn check_errors(others: &[&str], main: &str, expected: &[(&str, &[&str])]) {
    let End::Errors(errors) = launch(others, main) else {
        panic!("there are no errors: {main}");
    };
    assert_eq!(errors.len(), expected.len(), "{errors:?}\n{main}");
    for ((code, message), (place, words)) in errors.iter().zip(expected) {
        assert_eq!(code, place, "{message}\n{main}");
        for word in *words {
            assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
        }
    }
}

#[track_caller]
fn check_error(source: &str, code: &str, words: &[&str]) {
    check_errors(&[], source, &[(code, words)]);
}

/// The program stops here.
#[track_caller]
fn check_panic(main: &str, output: &str, code: &str, words: &[&str]) {
    let end = launch(&[], main);
    let End::Output(out, Some((place, message))) = end else {
        panic!("no panic: {end:?}\n{main}");
    };
    assert_eq!((&*out, &*place), (output, code), "{message}\n{main}");
    for word in words {
        assert!(message.contains(word), "no {word:?} in {message:?}\n{main}");
    }
}

/// Every line of `texts` goes to `JSON.parse` with this type. Prints the value or the message.
fn reading(declared: &str, ty: &str, texts: &[&str]) -> String {
    let mut source = format!(
        "{declared}def go(text : String)\n  puts try JSON.parse(text, {ty})\n\
         rescue e : JsonError\n  puts \"error: #{{e.message}}\"\nend\n"
    );
    for text in texts {
        let text = text.replace('\\', "\\\\").replace('"', "\\\"");
        let text = text.replace('\n', "\\n").replace('#', "\\#");
        source += &format!("go(\"{text}\")\n");
    }
    source
}

const ORDER: &str =
    "struct Order\n  include Json\n  id : Int\n  size : Int = 5\n  note : String?\nend\n";

// Types with `Json`

#[test]
fn field_without_json() {
    check_error(
        "class Money\n  sum : Int\nend\nclass Order\n  include Json\n  price : Money\nend",
        "price : Money",
        &["`Money`", "add `include Json`"],
    );
    let json =
        "enum Payment\n  cash\n  paid(sum : Int)\nend\nmixin Shape\nend\nclass A\n  include Json\n";
    for (field, word) in [
        ("at : Range", "`Range`"),
        ("tags : Set(String)", "`Set(String)`"),
        ("counts : Hash(Int, Int)", "keys in JSON are strings"),
        ("result : Payment", "`paid` has data"),
        ("pair : (Int, Int)", "`(Int, Int)`"),
        ("deep : Hash(String, Array(Range?))", "`Range`"),
        ("shape : Shape", "`Shape`"),
        ("name : Symbol", "`Symbol`"),
        ("f : Int -> Int", "`Int -> Int`"),
        ("any : Dynamic", "`Dynamic`"),
    ] {
        check_error(&format!("{json}  {field}\nend"), field, &[word]);
        // The same in a dynamic file, and a subclass does not repeat it.
        let source = format!("# dynamic\n{json}  {field}\nend\nclass B < A\nend");
        check_error(&source, field, &[word]);
    }
    check_error(
        "class Box(T)\n  include Json\n  item : T\nend",
        "item : T",
        &["`T`"],
    );
    // Fields of a mixin get into JSON too.
    check_error(
        "mixin Tagged\n  tags : Set(Int)\nend\nclass A\n  include Tagged\n  include Json\nend",
        "tags : Set(Int)",
        &["class `A`"],
    );
}

#[test]
fn closed_fields_can_be_anything() {
    check(
        "class A\n  include Json\n  private at : Range = 1..2\n  lazy s : Set(Int) = Set[1]\n  \
         n : Int = 1\nend\nputs A.new.to_json",
        "{\"n\":1}\n",
    );
}

#[test]
fn own_to_json() {
    check_error(
        "class A\n  include Json\n  def to_json : String\n    \"x\"\n  end\nend",
        "to_json",
        &["class `A`", "`include Json`"],
    );
    check_error(
        "class A\n  include Json\nend\nclass B < A\n  def to_json : String\n    \"x\"\n  end\nend",
        "to_json",
        &["class `B`"],
    );
    check_error(
        "class A\n  include Json\n  to_json : String\nend",
        "to_json : String",
        &["choose another name"],
    );
}

#[test]
fn subclass() {
    check(
        "class User\n  include Json\n  name : String\nend\nclass Admin < User\n  level : Int\nend\n\
         struct Box\n  include Json\n  user : User\nend\n\
         admin = Admin.new(name: \"Anya\", level: 1)\nputs admin.to_json\n\
         puts Box.new(user: admin).to_json\nputs JSON.parse!(admin.to_json, Admin)",
        "{\"name\":\"Anya\",\"level\":1}\n{\"user\":{\"name\":\"Anya\",\"level\":1}}\n\
         Admin(name: \"Anya\", level: 1)\n",
    );
}

#[test]
fn not_in_an_extension() {
    for target in ["User", "Int"] {
        check_error(
            &format!("class User\nend\nextend {target}\n  include Json\nend"),
            "Json",
            &["not supported yet"],
        );
    }
}

/// A type can contain itself and have types in parentheses.
#[test]
fn types_of_all_kinds() {
    check(
        "class Node\n  include Json\n  children : Array(Node) = []\n  after : Node? = nil\nend\n\
         class Box(T)\n  include Json\n  sizes : Hash(String, Int)\n  def f(x : T)\n  end\nend\n\
         class All\n  include Json\n  box : Box(Int)\n  node : Node\nend\n\
         text = Node.new(children: [Node.new], after: Node.new).to_json\nputs text\n\
         puts JSON.parse!(text, Node).to_json == text\nall = All.new(node: Node.new, \
         box: Box(Int).new(sizes: { \"a\" => 1 }))\nputs JSON.parse!(all.to_json, All)",
        "{\"children\":[{\"children\":[],\"after\":null}],\"after\":{\"children\":[],\"after\":null}}\n\
         true\nAll(box: Box(sizes: {\"a\" => 1}), node: Node(children: [], after: nil))\n",
    );
}

// Writing

#[test]
fn object() {
    check(
        "struct Order\n  include Json\n  id : Int\n  total : Float\n  note : String?\n  \
         private key : String\nend\n\
         puts Order.new(id: 1, total: 2, note: nil, key: \"x\").to_json",
        "{\"id\":1,\"total\":2.0,\"note\":null}\n",
    );
}

#[test]
fn string() {
    check(
        r##"puts "say \"hi\"\n\\ Аня\t".to_json"##,
        "\"say \\\"hi\\\"\\n\\\\ Аня\\t\"\n",
    );
    // There are other control characters only in a text from outside.
    check(
        &reading("", "String", &[r#""\u0001\u001f\r\b/\/\u007f""#])
            .replace("puts try", "x = try")
            .replace("rescue e", "  puts x.to_json\nrescue e"),
        "\"\\u0001\\u001f\\r\\u0008//\u{7f}\"\n",
    );
}

#[test]
fn values() {
    check(
        "enum Status\n  draft\n  paid(sum : Int)\nend\nh = { \"a\" => [1] }\nputs h.to_json\n\
         puts [1, nil].to_json, nil.to_json, 1.to_json, 2.0.to_json, true.to_json\n\
         puts Status.draft.to_json, [Status.draft].to_json\nx : Int? = nil\nputs x?.to_json == nil",
        "{\"a\":[1]}\n[1,null]\nnull\n1\n2.0\ntrue\n\"draft\"\n[\"draft\"]\ntrue\n",
    );
    check(
        "# dynamic\nputs [1, nil, true].to_json\nputs [].to_json\nh = {}\nputs h.to_json\n\
         puts 1.respond_to?(:to_json), (1..2).respond_to?(:to_json), [1].send(:to_json)",
        "[1,null,true]\n[]\n{}\ntrue\nfalse\n[1]\n",
    );
}

/// The stored value is written, so it can be read back.
#[test]
fn getter_is_not_called() {
    check(
        "class A\n  include Json\n  name : String\n  def name : String\n    name.upcase\n  end\n  \
         def to_s : String\n    \"no\"\n  end\nend\nputs A.new(name: \"anya\").to_json",
        "{\"name\":\"anya\"}\n",
    );
}

#[test]
fn value_without_json() {
    let user = "class User\nend\nenum P\n  paid(sum : Int)\nend\n";
    for (value, words) in [
        ("[1..2]", ["`Range`", "to_json"]),
        ("{ 1 => 2 }", ["Int", "keys in JSON are strings"]),
        ("[User.new]", ["`User`", "`include Json`"]),
        ("[[Set[1]]]", ["Set", "to_json"]),
    ] {
        let main = format!("{user}x = {value}\nputs x.to_json");
        check_error(&main, "x.to_json", &words);
        check_panic(&format!("# dynamic\n{main}"), "", "x.to_json", &words);
    }
    let main = format!("{user}puts [P.paid(sum: 1)].to_json");
    check_panic(&main, "", "[P.paid(sum: 1)].to_json", &["`paid` has data"]);
    for value in ["User.new", "(1..2)", ":a", "Set[1]"] {
        let main = format!("{user}x = {value}\nputs x.to_json");
        check_error(&main, "x.to_json", &["has no method `to_json`"]);
        let main = format!("# dynamic\n{main}");
        check_panic(&main, "", "x.to_json", &["has no method `to_json`"]);
    }
    check_error("puts [1].to_json(1)", "[1].to_json(1)", &["`to_json`"]);
    check_error("puts [1].to_json!", "[1].to_json!", &["`to_json`"]);
}

#[test]
fn circle() {
    let friends = "class A\n  include Json\n  writable friend : A? = nil\nend\n\
                   a = A.new\nb = A.new(friend: a)\nputs b.to_json\na.friend = b\nputs a.to_json";
    check_panic(
        friends,
        "{\"friend\":{\"friend\":null}}\n",
        "a.to_json",
        &["`to_json`", "1000"],
    );
    check_panic(
        "# dynamic\na = []\na << a\nputs a.to_json",
        "",
        "a.to_json",
        &["`to_json`"],
    );
}

#[test]
fn longest_nesting() {
    let deep = |depth: usize| "[".repeat(depth) + &"]".repeat(depth);
    let node = "class Node\n  include Json\n  after : Array(Node)\nend\n";
    let nodes = |depth: usize| "{\"after\":[".repeat(depth) + &"]}".repeat(depth);
    let good = [nodes(500)];
    let source = reading(node, "Node", &[&good[0], &nodes(501)]);
    let source = source
        .replace("puts try", "x = try")
        .replace("rescue e", "  puts x.to_json == text\nrescue e");
    check(
        &source,
        "true\nerror: line 1, column 5001: values are nested deeper than 1000\n",
    );
    let extra = format!("{{\"id\": 1, \"note\": null, \"x\": {}}}", deep(5000));
    let End::Output(out, None) = launch(&[], &reading(ORDER, "Order", &[&extra])) else {
        panic!("it has to run");
    };
    assert!(
        out.starts_with("error: line 1, column 1") && out.contains("deeper"),
        "{out}"
    );
}

// Reading

#[test]
fn simple_types() {
    check(
        r#"puts JSON.parse!("[1, 2]", Array(Int)), JSON.parse!("2", Float)
puts JSON.parse!("null", String?) == nil
puts JSON.parse!("{\"a\": true}", Hash(String, Bool)), JSON.parse!(" -5 ", Int)
puts JSON.parse!("[-1.5e2, 0.25, 0, null]", Array(Float?))
x = JSON.parse! "{\"b\": 1, \"a\": 2, \"b\": 3}", Hash(String, Int)
puts x
"#,
        "[1, 2]\n2.0\ntrue\n{\"a\" => true}\n-5\n[-150.0, 0.25, 0.0, nil]\n{\"b\" => 3, \"a\" => 2}\n",
    );
}

#[test]
fn there_and_back() {
    check(
        "enum Status\n  draft\n  paid\nend\nstruct Order\n  include Json\n  id : Int\n  \
         total : Float\n  status : Status\n  note : String?\n  parts : Hash(String, Array(Int?))\nend\n\
         order = Order.new(id: 1, total: 0.1, status: :paid, note: \"\\\"a\\\\\\n\\tя\", \
         parts: { \"\" => [1, nil] })\nputs JSON.parse!(order.to_json, Order) == order",
        "true\n",
    );
}

#[test]
fn characters() {
    check(
        &reading("", "String", &[r#""\u0410\n\ud83d\ude00\"\\\/""#]),
        "А\n😀\"\\/\n",
    );
}

#[test]
fn missing_key() {
    check(
        &reading(
            ORDER,
            "Order",
            &[r#"{"id": 1, "note": null}"#, r#"{"id": 1}"#],
        ),
        "Order(id: 1, size: 5, note: nil)\n\
         error: note: expected String?, got nothing: there is no such key\n",
    );
    // `null` is a value: the default one is not taken.
    check(
        "struct A\n  include Json\n  a : String? = \"x\"\nend\nputs JSON.parse!(\"{\\\"a\\\": null}\", A), \
         JSON.parse!(\"{}\", A)",
        "A(a: nil)\nA(a: \"x\")\n",
    );
}

#[test]
fn extra_and_repeated_keys() {
    check(
        &reading(
            ORDER,
            "Order",
            &[
                r#"{"id": 1, "x": [1], "note": null, "id": 2}"#,
                // Only the last one is checked.
                r#"{"id": "a", "note": null, "id": 2}"#,
            ],
        ),
        &"Order(id: 2, size: 5, note: nil)\n".repeat(2),
    );
}

/// The same as `new`: the order of calls, default values that see other fields, setters.
#[test]
fn created_as_with_new() {
    let class = "class A\n  include Json\n  id : Int\n  size : Int = id * 2\n  \
         private note : String = \"n#{size}\"\n  lazy big : Int = size + 1\n  email : String\n  \
         def email=(value : String)\n    puts \"set #{id}\"\n    email = value.downcase\n  end\n  \
         def to_s : String\n    \"#{id} #{size} #{note} #{big} #{email}\"\n  end\nend\n\
         class B < A\n  tags : Array(String) = [email]\nend\n";
    let texts = r#"text = "{\"id\": 1, \"email\": \"A@B\", \"note\": \"zz\", \"big\": 7}"
"#;
    for class_name in ["A", "B"] {
        let new = format!("{class}{texts}puts {class_name}.new(id: 1, email: \"A@B\")");
        let parse = format!("{class}{texts}puts JSON.parse!(text, {class_name})");
        check(&new, "set 1\n1 2 n2 3 a@b\n");
        check(&parse, "set 1\n1 2 n2 3 a@b\n");
    }
    // Everything is checked before the first setter.
    check(
        &reading(
            class,
            "Array(A)",
            &[
                r#"[{"id": 1, "email": "a"}, {"id": 2}]"#,
                r#"[{"id": 1, "email": "a"}, {"id": 2, "email": "b"}]"#,
            ],
        ),
        "error: [1].email: expected String, got nothing: there is no such key\n\
         set 1\nset 2\n[1 2 n2 3 a, 2 4 n4 5 b]\n",
    );
}

#[test]
fn setter_that_fails() {
    let class = "struct A\n  include Json\n  email : String\n  def email=(value : String)\n    \
                 panic(\"bad\") if value == \"x\"\n    email = value if value != \"y\"\n  end\nend\n";
    check_panic(
        &format!("{class}JSON.parse!(\"{{\\\"email\\\": \\\"x\\\"}}\", A)"),
        "",
        "panic(\"bad\")",
        &["bad"],
    );
    let call = "JSON.parse!(\"{\\\"email\\\": \\\"y\\\"}\", A)";
    let words = ["`email` has no value", "`A.new`"];
    check_panic(&format!("{class}{call}"), "", call, &words);
    check_panic(
        &format!("{class}A.new(email: \"y\")"),
        "",
        "A.new(email: \"y\")",
        &words,
    );
}

/// Values remember their types, and a dynamic file cannot spoil them.
#[test]
fn with_dynamic_files() {
    let dynamic = "# dynamic\ndef add(items)\n  items << \"a\"\nend\n\
                   struct Loose\n  include Json\n  a : Int = 1\n  b : Int\n  \
                   def b=(value : Int)\n    raise Bad if value == 0\n    b = value\n  end\nend\n\
                   error Bad\nend\ndef load(text)\n  JSON.parse!(text, Array(Loose))\nend\n";
    let End::Output(out, Some((_, message))) = launch(
        &[dynamic],
        "x = JSON.parse!(\"{\\\"a\\\": [[1]]}\", Hash(String, Array(Array(Int))))\nputs x\n\
         first = x[\"a\"] ?? []\nadd(first[0])\nputs x",
    ) else {
        // The way of catching does not matter here.
        return check_files(&[dynamic], "puts JSON.parse!(\"[1]\", Array(Int))", "[1]\n");
    };
    assert!(out.starts_with("{\"a\" => [[1]]}"), "{out}{message}");
    // `new` of such a type can raise any error, and so can `JSON.parse`.
    let main = "def go(text : String)\n  puts try JSON.parse(text, Loose)\nrescue e : JsonError\n  \
                puts \"json\"\nrescue e : Error\n  puts \"other\"\nend\n\
                go(\"{\\\"b\\\": 2}\")\ngo(\"{\\\"b\\\": 0}\")\ngo(\"{}\")";
    check_files(&[dynamic], main, "Loose(a: 1, b: 2)\nother\njson\n");
}

// Errors

#[test]
fn path() {
    check(
        &reading(
            ORDER,
            "Array(Order)",
            &[
                r#"[{"id": 1, "note": null}, {"id": "x", "note": null}]"#,
                "{}",
                "[null]",
                r#"[{"id": 1.0, "note": null}]"#,
            ],
        ),
        "error: [1].id: expected Int, got a string\n\
         error: expected Array(Order), got an object\n\
         error: [0]: expected Order, got null\n\
         error: [0].id: expected Int, got a fractional number\n",
    );
    check(
        &reading("", "Hash(String, Array(Int))", &[r#"{"a b": [1, true]}"#]),
        "error: [\"a b\"][1]: expected Int, got true\n",
    );
}

#[test]
fn wrong_text() {
    for (text, message) in [
        (
            "[1, 2",
            "line 1, column 6: expected `,` or `]`, the text ends here",
        ),
        ("[1,]", "line 1, column 4: expected a value, found `]`"),
        (
            "{a: 1}",
            "line 1, column 2: expected a key in double quotes, found `a`",
        ),
        ("'a'", "line 1, column 1: expected a value, found `'`"),
        (
            "1 2",
            "line 1, column 3: expected the end of the text, found `2`",
        ),
        ("NaN", "line 1, column 1: expected a value, found `N`"),
        ("", "line 1, column 1: expected a value, the text ends here"),
        (
            "[\n \"я\" 1]",
            "line 2, column 6: expected `,` or `]`, found `1`",
        ),
        ("{\"a\" 1}", "line 1, column 6: expected `:`, found `1`"),
        (
            "{\"a\": 1 1}",
            "line 1, column 9: expected `,` or `}`, found `1`",
        ),
        ("[01]", "line 1, column 3: a number cannot start with `0`"),
        ("[-]", "line 1, column 3: expected a digit, found `]`"),
        ("[1.]", "line 1, column 4: expected a digit, found `]`"),
        ("[+1]", "line 1, column 2: expected a value, found `+`"),
        ("\"a", "line 1, column 3: expected `\"`, the text ends here"),
        (
            "\"\\ud83d\"",
            "line 1, column 2: there is only a half of a character here",
        ),
        (
            "\"\\ude00\"",
            "line 1, column 2: there is only a half of a character here",
        ),
        (
            "\"\\u00g0\"",
            "line 1, column 2: `\\u` needs four hexadecimal digits",
        ),
        (
            "\"\\ua",
            "line 1, column 2: `\\u` needs four hexadecimal digits",
        ),
        (
            "\"\\uяя",
            "line 1, column 2: `\\u` needs four hexadecimal digits",
        ),
        (
            "\"\\q\"",
            "line 1, column 2: there is no such character after `\\` in JSON",
        ),
        ("nullx", "line 1, column 1: expected a value, found `n`"),
        (
            "\u{a0}1",
            "line 1, column 1: expected a value, found `\u{a0}`",
        ),
    ] {
        check(
            &reading("", "Int?", &[text]),
            &format!("error: {message}\n"),
        );
    }
    let line = reading("", "String", &["\"a\nb\""]);
    check(
        &line,
        "error: line 1, column 3: a line break and other control characters are written in a \
         string with `\\`\n",
    );
}

#[test]
fn no_variant() {
    check(
        &reading(
            "enum Status\n  draft\nend\nstruct A\n  include Json\n  status : Status\nend\n",
            "A",
            &[r#"{"status": "lost"}"#, r#"{"status": 1}"#],
        ),
        "error: status: `Status` has no variant `lost`\n\
         error: status: expected Status, got a number\n",
    );
}

#[test]
fn big_numbers() {
    let text = "1234567890".repeat(4);
    check(
        &reading(
            "",
            "Int",
            &[&text, "9223372036854775807", "9223372036854775808"],
        ),
        "error: expected Int, got a number that is too big\n9223372036854775807\n\
         error: expected Int, got a number that is too big\n",
    );
    check(
        &reading("", "Float", &["1e999", "1e300", "1e-999"]),
        "error: expected Float, got a number that is too big\n1e300\n0.0\n",
    );
}

#[test]
fn bang_and_try() {
    check_panic(
        "JSON.parse!(\"[\", Int)",
        "",
        "JSON.parse!(\"[\", Int)",
        &["JsonError: line 1"],
    );
    check_error(
        "def f : Int\n  JSON.parse(\"[\", Int)\nend",
        "JSON.parse(\"[\", Int)",
        &["`raises JsonError`"],
    );
    check(
        "x = JSON.parse(\"[\", Int) rescue 2\nputs x\n\
         def f(text : String) : Int raises JsonError\n  try JSON.parse(text, Int)\nend\nputs f!(\"1\")\n\
         e = assert_raises(JsonError) { try f(\"a\") }\nputs e.message",
        "2\n1\nline 1, column 1: expected a value, found `a`\n",
    );
}

// Wrong calls

#[test]
fn type_in_another_call() {
    let show = "def show(x : Int)\n  puts x\nend\n";
    for call in [
        "show(Array(Int))",
        "puts(Array(Int))",
        "[1].push(Array(Int))",
    ] {
        check_error(
            &format!("{show}{call}"),
            "Array(Int)",
            &["is a type, not a value"],
        );
    }
}

#[test]
fn wrong_calls() {
    for (call, code, word) in [
        ("JSON.parse!(\"1\")", "", "a text and a type"),
        ("JSON.parse!(\"1\", Int, 2)", "2", "a text and a type"),
        ("JSON.parse!(\"1\", 5)", "5", "is a type"),
        ("JSON.parse!(\"1\", Ordr)", "Ordr", "`Ordr`"),
        ("JSON.parse!(\"1\", LIMIT)", "LIMIT", "is a type"),
        ("JSON.parse!(\"1\", Set(Int))", "Set(Int)", "no JSON"),
        ("JSON.parse!(\"1\", Array(Set(Int)))", "Set(Int)", "no JSON"),
        ("JSON.parse!(\"1\", Dynamic)", "Dynamic", "no JSON"),
        ("JSON.parse!(\"1\", nil)", "nil", "no JSON"),
        ("JSON.parse!(\"1\", Plain?)", "Plain", "`include Json`"),
        ("JSON.parse!(\"1\", type: Int)", "Int", "named"),
        ("JSON.dump(1)", "", "`dump`"),
        ("JSON", "", "is not a value"),
        ("JSON.parse!(5, Int)", "5", "expected `String`"),
        ("JSON.parse!(\"1\", Int) { 1 }", "{ 1 }", "`JSON.parse`"),
    ] {
        let main = format!("LIMIT = 1\nclass Plain\nend\nputs({call})");
        let code = if code.is_empty() { call } else { code };
        check_error(&main, code, &[word]);
    }
    let call = "JSON.parse!(5, Int)";
    check_panic(
        &format!("# dynamic\nputs {call}"),
        "",
        call,
        &["`String`", "`Int`"],
    );
    check_error(
        "def f(x : T) forall T\n  JSON.parse!(\"1\", Array(T))\nend",
        "T",
        &["`T`"],
    );
}

#[test]
fn closed_field_without_value() {
    let user = "class User\n  include Json\n  private token : String\nend\n\
                struct Team\n  include Json\n  users : Array(User)\nend\n";
    for (ty, code) in [("User", "User"), ("Array(User)", "User"), ("Team?", "Team")] {
        let main = format!("{user}puts JSON.parse!(\"1\", {ty})");
        check_error(&main, code, &["`token`", "class `User`"]);
    }
    check(
        &format!("{user}puts Team.new(users: [User.new(token: \"a\")]).to_json"),
        "{\"users\":[{}]}\n",
    );
}

#[test]
fn in_a_condition() {
    let order = "struct A\n  include Json\n  n : Int\n  k : Int = 2\nend\n";
    check(
        &format!(
            "{order}x = 1\ncase x\nin n if JSON.parse!(\"{{\\\"n\\\": 1}}\", A).to_json != \"\"\n  \
             puts \"a\"\nin _\n  puts \"b\"\nend"
        ),
        "a\n",
    );
}

// Names

#[test]
fn own_names() {
    check(
        "mixin Json\n  def to_json : String\n    \"mine\"\n  end\nend\nclass A\n  include Json\n  \
         tags : Set(Int)\nend\nputs A.new(tags: Set[1]).to_json",
        "mine\n",
    );
    check(
        "module JSON\n  def parse(a : Int) : Int\n    a\n  end\nend\nputs JSON.parse(5)",
        "5\n",
    );
    // The language still raises its own error.
    check(
        "error JsonError\nend\nbegin\n  puts try JSON.parse(\"[\", Int)\nrescue e : Error\n  \
         puts e.message\nend",
        "line 1, column 2: expected a value, the text ends here\n",
    );
    check_error(
        "error JsonError\nend\nbegin\n  puts try JSON.parse(\"[\", Int)\nrescue e : JsonError\n  \
         puts e\nend",
        "rescue e : JsonError",
        &["cannot come from here"],
    );
}

/// Functions that take a type: `Type(T)`.
const TYPED: &str = "\
class User
  include Json
  id : Int
end
def load(text : String, type : Type(T)) : T raises JsonError forall T
  try JSON.parse(text, type)
end
def through(text : String, type : Type(T)) : T raises JsonError forall T
  try load(text, type)
end
def load_all(text : String, type : Type(T)) : Array(T) raises JsonError forall T
  try JSON.parse(text, Array(T))
end
def pick(type : Type(T), a : T) : T forall T
  a
end
";

/// Scenarios "Свой разбор" and "Массив из `T`"
#[test]
fn own_parse_takes_a_type() {
    let main = format!(
        "{TYPED}puts load!(\"{{\\\"id\\\": 5}}\", User).id, load!(\"[1, 2]\", Array(Int))\n\
         puts through!(\"[1, 2]\", Array(Float))\n\
         users : Array(User) = load_all!(\"[{{\\\"id\\\": 1}}]\", User)\n\
         puts users.size, users.map {{ |user| user.id }}\nputs pick(Float, 1)"
    );
    check(&main, "5\n[1, 2]\n[1.0, 2.0]\n1\n[1]\n1.0\n");
}

/// Blocks and lambdas know `T` of the function around them.
#[test]
fn type_argument_in_blocks_and_lambdas() {
    let main = format!(
        "{TYPED}def many(text : String, type : Type(T)) : Array(T) raises JsonError forall T\n  \
         result : Array(T) = []\n  try [1, 2].each {{ |x| result << (try JSON.parse(text, type)) }}\n  \
         read = ->() {{ try JSON.parse(text, T) }}\n  result << (try read.call)\n  result\nend\n\
         puts many!(\"7\", Int), many!(\"1\", Float)"
    );
    check(&main, "[7, 7, 7]\n[1.0, 1.0, 1.0]\n");
}

/// `super` gives the type to the method of the parent.
#[test]
fn super_passes_the_type() {
    let read = "def read(text : String, type : Type(T)) : T raises JsonError forall T\n    try";
    let main = format!(
        "class A\n  {read} JSON.parse(text, type)\n  end\nend\n\
         class B < A\n  {read} super\n  end\nend\n\
         class C < A\n  {read} super(text, type)\n  end\nend\n\
         puts B.new.read!(\"[1]\", Array(Float)), C.new.read!(\"2\", Int)"
    );
    check(&main, "[1.0]\n2\n");
}

/// Scenario "Текст не подошёл"
#[test]
fn wrong_text_for_a_type_argument() {
    let main = format!(
        "{TYPED}begin\n  try load(\"{{\\\"id\\\": \\\"x\\\"}}\", User)\n\
         rescue e : JsonError\n  puts e.message\nend"
    );
    check(&main, "id: expected Int, got a string\n");
}

/// Scenario "Вызов из динамического файла"
#[test]
fn type_argument_from_a_dynamic_file() {
    let main = "# dynamic\nputs pick(Int, 5), pick(Float, 1), load!(\"{\\\"id\\\": 3}\", User).id\n\
                puts load_all!(\"[1]\", Int)\npick(Int, \"a\")";
    let End::Output(out, Some((_, message))) = launch(&[TYPED], main) else {
        panic!("there is no panic");
    };
    assert_eq!(out, "5\n1.0\n3\n[1]\n");
    assert!(
        message.contains("Int") && message.contains("String"),
        "{message}"
    );
}
