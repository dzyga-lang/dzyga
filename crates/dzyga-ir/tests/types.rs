//! Types of values and type errors.

use dzyga_ir::{Program, lower, type_name};
use dzyga_syntax::{Error, parse};

/// Type errors: the code each one points at and its text.
fn errors(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    assert!(lowered.program.is_ok(), "{source}");
    let errors = lowered.type_errors.into_iter();
    errors.map(|found| at(source, found)).collect()
}

fn at(source: &str, error: Error) -> (&str, String) {
    (&source[error.span.start..error.span.end], error.message)
}

/// What only `dzyga build` complains about: the program has no type errors.
#[track_caller]
fn unsupported(source: &str) -> Vec<(&str, String)> {
    let lowered = lower(&parse(source).unwrap());
    assert_eq!(lowered.type_errors, [], "{source}");
    let found = lowered.unsupported.into_iter();
    found.map(|found| at(source, found.error)).collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    assert_eq!(errors(source), [(place, message.to_string())], "{source}");
}

#[track_caller]
fn check_ok(source: &str) {
    assert_eq!(errors(source), [], "{source}");
}

/// Types of variables of the file: `x: Int`.
fn variables(source: &str) -> Vec<String> {
    let program = lower(&parse(source).unwrap()).program.unwrap();
    let vars = &program.functions[Program::MAIN].vars;
    let vars = vars.iter().filter_map(|var| {
        let name = var.name.as_ref()?;
        let ty = type_name(&program.classes, &program.arrays, var.ty);
        Some(format!("{name}: {ty}"))
    });
    vars.collect()
}

#[test]
fn types_of_operations() {
    let source = "a = 1 + 1.5\nb = 1 == 1.0\nc = 7 / 2\nd = 1 <=> 2.5\ne = true != false\n\
                  f = 1 << 3\ng = -2.5\nh = !b\ni = 2.5.round\nj = c.to_f.abs\nk = [1]";
    let expected = [
        "a: Float",
        "b: Bool",
        "c: Int",
        "d: Int",
        "e: Bool",
        "f: Int",
        "g: Float",
        "h: Bool",
        "i: Int",
        "j: Float",
        "k: Array(Int)",
    ];
    assert_eq!(variables(source), expected);
    check_ok(source);
}

#[test]
fn operations_with_wrong_types() {
    for (code, op, left, right) in [
        ("1 + true", "+", "Int", "Bool"),
        ("1 == true", "==", "Int", "Bool"),
        ("true < false", "<", "Bool", "Bool"),
        ("1.5 & 2", "&", "Float", "Int"),
        ("1.5 +% 2", "+%", "Float", "Int"),
        ("1 + \"a\"", "+", "Int", "String"),
    ] {
        let message = format!("`{op}` does not work with `{left}` and `{right}`");
        check_error(&format!("x = {code}"), code, &message);
    }
    check_error("x = ~1.5", "~1.5", "`~` does not work with `Float`");
    check_error("t = true\nx = -t", "-t", "`-` does not work with `Bool`");
}

#[test]
fn methods_that_do_not_exist() {
    for (code, ty, name) in [
        ("7.round", "Int", "round"),
        ("7.to_i", "Int", "to_i"),
        ("1.5.to_f", "Float", "to_f"),
        ("true.abs", "Bool", "abs"),
    ] {
        let message = format!("`{ty}` has no method `{name}`");
        check_error(&format!("x = {code}"), code, &message);
    }
    let message = "method `abs` takes no arguments";
    check_error("x = 5.abs(1)", "5.abs(1)", message);
}

#[test]
fn signature_without_types() {
    let message = "parameter `x` has no type, write it: `x : Int`";
    check_error("def double(x) : Int\n  x * 2\nend\ndouble(1)", "x", message);
    let message = "`+` does not work with `nil` and `Int`";
    let source = "def report(n : Int)\n  puts n\nend\nx = report(1) + 1";
    check_error(source, "report(1) + 1", message);
}

#[test]
fn types_in_a_signature_that_are_not_supported() {
    let source = "def f(name : String) : Int?\n  5\nend\nf(\"a\")";
    let expected = [
        ("String", "not supported yet: type `String`".to_string()),
        ("Int?", "not supported yet: type `Int?`".to_string()),
    ];
    assert_eq!(unsupported(source), expected);
    let source = "x : Hash(String, Array(Int)) = {}";
    let message = "not supported yet: type `Hash(String, Array(Int))`";
    let expected = [("Hash(String, Array(Int))", message.to_string())];
    assert_eq!(unsupported(source), expected);
}

#[test]
fn type_of_a_variable_does_not_change() {
    let advice = ", write `.round`, `.floor` or `.to_i`";
    let message = format!("`x` is `Int`, but the new value is `Float`{advice}");
    check_error("x = 1\nx = 2.5", "x = 2.5", &message);
    let message = format!("`count` is `Int`, but the new value is `Float`{advice}");
    check_error("count = 1\ncount += 0.5", "count += 0.5", &message);
    let message = "`x` is `Bool`, but the new value is `Int`";
    check_error("x = true\nwhile x\n  x = 0\nend", "x = 0", message);
    check_ok("x = 1.5\nx += 1");
    check_ok("x : Float = 1.5\nx = 3");
    check_ok("x : Int = 1\nx = 2");
}

#[test]
fn integer_where_a_float_is_needed() {
    let half = "def half(x : Float) : Float\n  x / 2\nend\nn = 3\n";
    let message = "expected `Float`, but this is `Int`, write `.to_f`";
    check_ok(&format!("{half}half(3)\nhalf(-3)\nhalf(n.to_f)"));
    check_error(&format!("{half}half(n)"), "n", message);
    check_error(&format!("{half}half(x: n)"), "n", message);
    check_error("x : Float = 1 + 2", "1 + 2", message);
    let source = "def f(a : Int, b : Float = a * 2) : Float\n  b\nend\nf(1)";
    check_error(source, "a * 2", message);
    let message = "expected `Int`, but this is `Float`, write `.round`, `.floor` or `.to_i`";
    check_error("def f : Int\n  1.5\nend\nf()", "1.5", message);
}

#[test]
fn conditions_are_bool() {
    let not_bool = |ty: &str| format!("a condition must be `Bool`, but this is `{ty}`");
    for (source, place, ty) in [
        ("if 0\nend", "0", "Int"),
        ("while 1.5\nend", "1.5", "Float"),
        ("x = 1 && true", "1", "Int"),
        ("x = true || 2.5", "2.5", "Float"),
        ("x = !5", "5", "Int"),
        ("x = 5 ? 1 : 2", "5", "Int"),
    ] {
        check_error(source, place, &not_bool(ty));
    }
}

#[test]
fn types_of_branches() {
    let source = "ready = true\nx = if ready then 1 else 2.5 end";
    let message = "branches have different types: `Int` and `Float`";
    check_error(source, "if ready then 1 else 2.5 end", message);
    check_ok("x : Float = if true then 1 else 2.5 end");
    let source = "def f(n : Int) : Int\n  if n > 0\n    5\n  end\nend\nf(1)";
    let message = "this can be `nil`: not every branch gives `Int`. Add `else` with a value";
    check_error(source, "if n > 0\n    5\n  end", message);
}

#[test]
fn branch_that_leaves_does_not_change_the_type() {
    let source = "def f(n : Int) : Int\n  x = if n > 0 then n else panic(\"no\") end\n  \
                  y = if n > 1 then n else return 2 end\n  x + y\nend\nz = f(1)";
    check_ok(source);
    assert_eq!(variables(source), ["z: Int"]);
    // The value is after `if`, and `if` itself is only a command.
    check_ok("def f(n : Int) : Int\n  if n > 0\n    puts n\n  end\n  n\nend\nf(1)");
}

#[test]
fn wrong_return() {
    let message = "expected `Int`, but this is `Bool`";
    check_error("def f : Int\n  return true\nend\nf()", "true", message);
}

#[test]
fn several_errors() {
    let found = errors("x = 1 + true\ny : Int = 1.5");
    let places: Vec<&str> = found.iter().map(|(place, _)| *place).collect();
    assert_eq!(places, ["1 + true", "1.5"]);
}

/// The build needs to know if the program can reach the place.
#[test]
fn unsupported_place_knows_its_function() {
    let source = "def bad(x : Int?)\nend\ny : Int? = 5";
    let lowered = lower(&parse(source).unwrap());
    let program = lowered.program.unwrap();
    let names = lowered.unsupported.iter();
    let names = names.map(|found| &*program.functions[found.func].name);
    assert_eq!(names.collect::<Vec<_>>(), ["<main>", "bad"]);
}

/// Every example becomes IR without type errors.
#[test]
fn examples_become_ir() {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut count = 0;
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ending| ending != "dzg") || path.ends_with("decorators.dzg")
        {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        let lowered = lower(&parse(&source).unwrap());
        assert!(lowered.program.is_ok(), "{path:?}");
        let found = lowered.type_errors.into_iter();
        wrong.extend(found.map(|error| format!("{path:?}: {:?}", at(&source, error))));
        count += 1;
    }
    assert!(count > 15, "{count}");
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn type_of_a_constant() {
    let source = "MAX = 5\nmodule Shop\n  RATE : Float = 2\n  ON = MAX > 3\nend\n\
                  a = MAX\nb = Shop::RATE\nc = Shop::ON\nd = MAX * Shop::RATE";
    assert_eq!(
        variables(source),
        ["a: Int", "b: Float", "c: Bool", "d: Float"]
    );
    check_ok(source);
    let message = "expected `Float`, but this is `Int`, write `.to_f`";
    check_error("MAX = 5\nx : Float = MAX", "MAX", message);
    check_error(
        "module A\n  MAX = 5\nend\nx : Float = A::MAX",
        "A::MAX",
        message,
    );
    // The function can stand above the constant.
    let source = "def f : Float\n  MAX\nend\nMAX = 5";
    check_error(source, "MAX", message);
}

#[test]
fn written_type_of_a_constant() {
    let message = "expected `Float`, but this is `Int`, write `.to_f`";
    check_error("n = 1\nRATE : Float = n", "n", message);
    check_error("N = 1\nmodule A\n  RATE : Float = N\nend", "N", message);
    check_error("ON : Bool = 1", "1", "expected `Bool`, but this is `Int`");
    check_ok("RATE : Float = 2\nx : Float = RATE");
    // The written type is used even when the value is wrong.
    check_error("n = 1\nRATE : Float = n\nx : Float = RATE", "n", message);
}

const POINT: &str = "struct Point\n  x : Float = 0\n  y : Float = 0\n  private code : Int = 0\n\n  \
    def move(dx : Float, dy : Float = 0)\n    x += dx\n    y += dy\n  end\n\n  \
    def sum : Float\n    x + y + code\n  end\n\n  \
    private def reset\n    x = 0\n  end\nend\n\
    struct Size\n  x : Float\nend\n\
    struct Line\n  from : Point\n  to : Point\nend\n\
    p = Point.new(x: 1)\nq = Point.new\nsize = Size.new(x: 1)\nn = 3\n";

/// One error in the code after the common structs.
#[track_caller]
fn check_struct(code: &str, place: &str, words: &[&str]) {
    let source = format!("{POINT}{code}");
    let found = errors(&source);
    let [(at, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(*at, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

#[track_caller]
fn check_struct_ok(code: &str) {
    check_ok(&format!("{POINT}{code}"));
}

#[test]
fn types_of_fields() {
    check_struct("a : Int = p.x", "p.x", &["`Int`", "`Float`"]);
    check_struct_ok("r = Point.new(x: 1)\ns = p.with(x: 1)\np.x = 1\np.x += 1\ns.x = -1");
    check_struct("r = Point.new(x: n)", "n", &["`Float`", ".to_f"]);
    check_struct("r = p.with(x: n)", "n", &["`Float`", ".to_f"]);
    check_struct("p.x = n", "n", &["`Float`", ".to_f"]);
    let line = "line = Line.new(from: p, to: q)\n";
    check_struct(&format!("{line}line.from = 5"), "5", &["`Point`", "`Int`"]);
    check_struct(
        "line = Line.new(from: true, to: q)",
        "true",
        &["`Point`", "`Bool`"],
    );
    check_struct_ok(&format!(
        "{line}line.from = q\nline.from.x = 1\nx : Float = line.to.x"
    ));
    check_struct("a = p.z", "p.z", &["`z`", "`Point`"]);
    check_struct("p.z = 5", "p.z", &["`z`", "`Point`"]);
    check_struct("r = p.with(z: 5)", "5", &["`z`", "`Point`"]);
}

/// `Float` holds only some of such integers, and `run` would keep this one as it is.
#[test]
fn big_integer_in_a_float_field() {
    check_struct("p.x = 9007199254740993", "9007199254740993", &[".to_f"]);
    check_struct_ok("p.x = 9007199254740992");
}

#[test]
fn field_with_a_wrong_default() {
    check_error(
        "struct Point\n  x : Int = 1.5\nend",
        "1.5",
        "expected `Int`, but this is `Float`, write `.round`, `.floor` or `.to_i`",
    );
}

#[test]
fn different_structs() {
    let function = "def f(p : Point) : Float\n  p.x\nend\n";
    check_struct(
        &format!("{function}a = f(size)"),
        "size",
        &["`Point`", "`Size`"],
    );
    check_struct(
        "p = Size.new(x: 1)",
        "p = Size.new(x: 1)",
        &["`p`", "`Point`", "`Size`"],
    );
    check_error(
        "module A\n  struct Size\n    x : Int\n  end\nend\nmodule B\n  struct Size\n    x : Int\n  \
         end\n  def make : A::Size\n    Size.new(x: 1)\n  end\nend",
        "Size.new(x: 1)",
        "expected `A::Size`, but this is `B::Size`",
    );
    check_struct("if p\n  puts 1\nend", "p", &["`Bool`", "`Point`"]);
}

#[test]
fn types_of_method_calls() {
    check_struct("p.move(n)", "n", &["`Float`", ".to_f"]);
    check_struct_ok("p.move(1)\np.move(dy: 1, dx: 2)\np.move(1.5, 2)\na : Float = p.sum");
    for (call, place) in [
        ("p.move", "p.move"),
        ("p.move(1, 2, 3)", "3"),
        ("p.move(dz: 1)", "1"),
        ("p.move(1, dx: 2)", "2"),
    ] {
        check_struct(call, place, &["`move`"]);
    }
    check_struct("p.fly", "p.fly", &["`fly`", "`Point`"]);
    check_struct("a = p.move(1) + 1", "p.move(1) + 1", &["`nil`"]);
    check_struct("a = p.x(1)", "p.x(1)", &["`x`", "field"]);
    for (code, place, name) in [
        ("a = p.code", "p.code", "`code`"),
        ("p.code = 1", "p.code", "`code`"),
        ("r = p.with(code: 1)", "1", "`code`"),
        ("p.reset", "p.reset", "`reset`"),
    ] {
        check_struct(code, place, &[name, "`private`"]);
    }
}

#[test]
fn types_of_own_operators() {
    let vec = "struct Vec\n  x : Float\n  def *(k : Float) : Vec\n    Vec.new(x: x * k)\n  end\n  \
               def [](i : Int) : Float\n    x\n  end\n  def []=(i : Int, value : Float)\n    \
               x = value\n  end\n  def <=>(other : Vec) : Int\n    x <=> other.x\n  end\nend\n\
               v = Vec.new(x: 1)\n";
    check_struct_ok(&format!(
        "{vec}v = v * 2\nv[0] = 1\na : Float = v[0]\nb : Bool = v < v\nc : Int = v <=> v"
    ));
    check_struct(&format!("{vec}v = v * n"), "n", &["`Float`", ".to_f"]);
    check_struct(&format!("{vec}v[0] = n"), "n", &["`Float`", ".to_f"]);
    check_struct(&format!("{vec}a = v[1.5]"), "1.5", &["`Int`", "`Float`"]);
    check_struct(&format!("{vec}a = v[1, 2]"), "v[1, 2]", &["`[]`", "2"]);
    check_struct(&format!("{vec}a = v < 5"), "5", &["`Vec`", "`Int`"]);
    for (code, op) in [
        ("p - q", "`-`"),
        ("p < q", "`<`"),
        ("-p", "`-`"),
        ("2 * p", "`*`"),
        ("p[0]", "`[]`"),
    ] {
        check_struct(&format!("a = {code}"), code, &[op, "`Point`"]);
    }
    check_struct("p[0] = 1", "p[0]", &["`[]=`", "`Point`"]);
    check_struct("a = p == size", "p == size", &["`==`", "`Point`", "`Size`"]);
    check_struct("a = p == 5", "p == 5", &["`==`", "`Point`", "`Int`"]);
    check_struct_ok("a : Bool = p == q\nb : Bool = p != q");
    let sum = "struct Pair\n  a : Int\n  def +(other : Pair) : Size\n    Size.new(x: 1)\n  end\n\
               end\nr = Pair.new(a: 1)\n";
    check_struct(&format!("{sum}r += r"), "r += r", &["`Pair`", "`Size`"]);
}

// Arrays

const ARRAYS: &str = "\
def total(items : borrow Array(Int)) : Int
  items.size
end
def show(items : borrow Array(Float))
  puts items
end
";

/// One type error in this code after `ARRAYS`: its place and words from the text.
#[track_caller]
fn check_array(code: &str, place: &str, words: &[&str]) {
    let source = format!("{ARRAYS}{code}");
    let found = errors(&source);
    let [(found_place, message)] = &found[..] else {
        panic!("{code}: {found:?}");
    };
    assert_eq!(*found_place, place, "{code}: {message}");
    for word in words {
        assert!(message.contains(word), "{code}: {message}");
    }
}

#[track_caller]
fn check_array_ok(code: &str) {
    check_ok(&format!("{ARRAYS}{code}"));
}

#[test]
fn type_of_an_array_by_its_elements() {
    check_array(
        "items = [1, 2]\nx : Float = items[0]",
        "items[0]",
        &["`.to_f`"],
    );
    let source = "struct Point\n  x : Int = 0\nend\na = [1]\nb = [1.5, 2.5]\nc = [a[0] == 1]\n\
                  d = [Point.new]\ne : Array(Float) = []\nf = d[0]\ng = a.size\nh = a.empty?\n\
                  i = [\"a\"]\nj = [[1]]\nk = [:a]";
    let expected = [
        "a: Array(Int)",
        "b: Array(Float)",
        "c: Array(Bool)",
        "d: Array(Point)",
        "e: Array(Float)",
        "f: Point",
        "g: Int",
        "h: Bool",
        "i: Array(String)",
        "j: Dynamic",
        "k: Array(Symbol)",
    ];
    assert_eq!(variables(source), expected);
    check_ok(source);
}

#[test]
fn empty_array() {
    let advice = "`items : Array(Int) = []`";
    check_array("items = []", "[]", &[advice]);
    // Later uses give no more errors and do not guess the type.
    check_array(
        "items = []\nitems << 1\nitems = [1]\nputs items[0]",
        "[]",
        &[advice],
    );
    check_array("puts []", "[]", &[advice]);
    check_array("for n in []\n  puts n\nend", "[]", &[advice]);
    let both = format!("{ARRAYS}items = true ? [] : []");
    assert_eq!(errors(&both).len(), 2);
}

#[test]
fn empty_array_in_a_place_with_a_type() {
    for code in [
        "total([])",
        "total(items: [])",
        "items = [1]\nitems = []",
        "items : Array(Int) = []",
        "items = true ? [] : [1]\ntotal(items)",
        "items = true ? [1] : []\ntotal(items)",
        "items = if true then [] else [1] end\ntotal(items)",
        "total(true ? [] : [])",
        "total([] << 1)",
        "struct A\n  def f(items : borrow Array(Int))\n  end\nend\nA.new.f([])",
    ] {
        check_array_ok(code);
    }
}

#[test]
fn elements_of_different_types() {
    check_array("items = [1, 2.5]", "2.5", &["`Int`", "`Float`"]);
    check_array("items = [1, true]", "true", &["`Int`", "`Bool`"]);
    check_array(
        "items : Array(Int) = [1, true]",
        "true",
        &["`Int`", "`Bool`"],
    );
}

#[test]
fn array_of_another_type() {
    let both = &["`Array(Float)`", "`Array(Int)`"];
    check_array("items = [1]\nshow(items)", "items", both);
    check_array("items = [1]\nitems = [1.5]", "items = [1.5]", both);
    check_array("items = true ? [1] : [1.5]", "[1.5]", both);
}

#[test]
fn integers_in_an_array_of_floats() {
    let prices = "prices : Array(Float) = [1, 2.5]\n";
    check_array_ok(&format!("{prices}prices << 3\nprices[0] = 4"));
    let ready = "ready = true\nprices << -3\nprices << (ready ? 3 : 4)";
    check_array_ok(&format!("{prices}{ready}"));
    check_array_ok("show([1, 2])");
    // The type is not written: `run` puts an integer there.
    check_array("p = [1.5]\np << 3", "3", &["`Float`", "`Int`", "`3.0`"]);
    check_array("p = [1.5]\np[0] = 3", "3", &["`Float`", "`Int`", "`3.0`"]);
    for code in [
        "prices << n",
        "prices[0] = n",
        "prices = [n]",
        "prices = [1.5, n]",
        "prices : Array(Float) = [n]",
    ] {
        check_array(&format!("{prices}n = 3\n{code}"), "n", &["`.to_f`"]);
    }
    check_array(&format!("{prices}prices << 1 + 2"), "1 + 2", &["`.to_f`"]);
}

#[test]
fn types_of_array_operations() {
    let items = |code: &str| format!("items = [1, 2]\n{code}");
    check_array_ok(&items(
        "items[0] += 1\nitems << 3 << 4\nitems[0] = items[1]\nputs items.size + items[0]\n\
         puts items.empty? || items[0] == 1\nfor n in items\n  puts n + 1\nend\nputs items",
    ));
    for (code, place, words) in [
        ("items[1.5]", "1.5", &["`Int`", "`Float`"][..]),
        ("items[true]", "true", &["`Int`", "`Bool`"]),
        ("items[0, 1]", "items[0, 1]", &["one index", "2"]),
        ("items[1.5] = 1", "1.5", &["`Int`", "`Float`"]),
        ("items << true", "true", &["`Int`", "`Bool`"]),
        ("items[0] = 1.5", "1.5", &["`Int`", "`Float`"]),
        ("items[0] += 0.5", "items[0]", &["`Int`", "`Float`"]),
        (
            "items.sort_all",
            "items.sort_all",
            &["`sort_all`", "`Array(Int)`"],
        ),
        ("items.size(1)", "items.size(1)", &["`size`"]),
        ("items + items", "items + items", &["`Array(Int)`"]),
        ("items < items", "items < items", &["`Array(Int)`"]),
        ("items == 1", "items == 1", &["`Array(Int)`", "`Int`"]),
        ("puts 1 if items", "items", &["`Array(Int)`"]),
        (
            "x = items[0] + 1.5 > 1 ? items : 1",
            "1",
            &["`Array(Int)`", "`Int`"],
        ),
        ("for n in 5\n  puts n\nend", "5", &["`Int`"]),
        (
            "for n in items\n  puts n + true\nend",
            "n + true",
            &["`Int`", "`Bool`"],
        ),
    ] {
        check_array(&items(code), place, words);
    }
    // `run` can do it, the build tells about it in its own way.
    for code in [
        "items[1..]",
        "items.sum",
        "items == items",
        "items.map { |n| n }",
    ] {
        check_array_ok(&items(code));
    }
}

#[test]
fn arrays_in_a_signature() {
    let source = "def f(items : Array(Int)) : Array(Float)\n  [1]\nend\nf([1])";
    let expected = [
        (
            "Array(Int)",
            "not supported yet: parameter of type `Array(Int)` without `borrow`, write `borrow \
             Array(Int)`"
                .to_string(),
        ),
        (
            "Array(Float)",
            "not supported yet: type `Array(Float)`".to_string(),
        ),
    ];
    assert_eq!(unsupported(source), expected);
    let source = "def f(items : borrow Array(String))\nend\nf([])";
    let message = "not supported yet: type `Array(String)`";
    let expected = [("Array(String)", message.to_string())];
    assert_eq!(unsupported(source), expected);
}

// Names of types

#[test]
fn names_of_types() {
    let none = |name: &str| format!("there is no type `{name}`");
    for (source, place, message) in [
        (
            "def f(x : Strng)\nend",
            "Strng",
            "there is no type `Strng`, maybe you meant `String`".to_string(),
        ),
        (
            "struct Point\n  x : Int\nend\ndef f(x : Pont)\nend",
            "Pont",
            "there is no type `Pont`, maybe you meant `Point`".to_string(),
        ),
        ("items : Array(Nope) = []", "Nope", none("Nope")),
        ("def f : Nope?\nend", "Nope", none("Nope")),
        ("def f(&block : Nope -> Int)\nend", "Nope", none("Nope")),
        ("def f(*parts : Nope)\nend", "Nope", none("Nope")),
        ("struct A\n  x : (Int, Nope)\nend", "Nope", none("Nope")),
        ("class A\n  x : Nope\nend", "Nope", none("Nope")),
        ("error A\n  x : Nope\nend", "Nope", none("Nope")),
        ("enum A\n  b(x : Nope)\nend", "Nope", none("Nope")),
        ("LIMIT : Nope = 5", "Nope", none("Nope")),
        ("module M\n  LIMIT : Nope = 5\nend", "Nope", none("Nope")),
        ("f = ->(x : Nope) { 1 }", "Nope", none("Nope")),
        (
            "def f(items : Array)\nend",
            "Array",
            "`Array` needs the type of its elements, for example `Array(Int)`".into(),
        ),
        (
            "x : Hash(Int) = {}",
            "Hash(Int)",
            "`Hash` needs the types of its keys and values, for example `Hash(String, Int)`".into(),
        ),
        (
            "def f(items : Set)\nend",
            "Set",
            "`Set` needs the type of its elements, for example `Set(Int)`".into(),
        ),
        (
            "def f(x : UInt8)\nend",
            "UInt8",
            "not supported yet: type `UInt8`".into(),
        ),
        (
            "module Shop\nend\ndef f(x : Shop)\nend",
            "Shop",
            "`Shop` is a module, not a type".into(),
        ),
        (
            "LIMIT = 5\ndef f(x : LIMIT)\nend",
            "LIMIT",
            "`LIMIT` is a constant, not a type".into(),
        ),
    ] {
        check_error(source, place, &message);
    }
    check_ok("def f(x : T, y : Array(T)) : T forall T\n  z : T = x\n  z\nend\nf(1, [1])");
}

#[test]
fn names_with_a_question_mark() {
    let message = "`ok?` must return `Bool` because of `?` in its name, but here is `Int`";
    check_error("def ok? : Int\n  5\nend", "ok?", message);
    let message = "`ok?` must return `Bool` because of `?` in its name, write `: Bool` after it";
    check_error("def ok?\nend", "ok?", message);
    check_error("class A\n  def ok?\n  end\nend", "ok?", message);
    check_ok("def adult?(age : Int) : Bool\n  age >= 18\nend\nputs adult?(20)");
}

// Strings, symbols and ranges

#[track_caller]
fn check_words(source: &str, place: &str, words: &[&str]) {
    let found = errors(source);
    let [(at, message)] = &found[..] else {
        panic!("{source}: {found:?}");
    };
    assert_eq!(*at, place, "{source}: {message}");
    for word in words {
        assert!(message.contains(word), "{source}: {message}");
    }
}

#[test]
fn types_of_strings() {
    check_ok(
        "x : String = \"a\" * 2\ny : Int = \"a\".size\nputs 1, x\nz = x == \"b\" && x < \"c\"",
    );
    for (source, place, words) in [
        (
            "x = \"a\" * 2.5",
            "\"a\" * 2.5",
            &["`*`", "`String`", "`Float`"][..],
        ),
        ("x = \"a\" + \"b\"", "\"a\" + \"b\"", &["#{a}#{b}"]),
        (
            "x = \"a\" == 5",
            "\"a\" == 5",
            &["`==`", "`String`", "`Int`"],
        ),
        ("x = \"a\" < 5", "\"a\" < 5", &["`<`", "`String`", "`Int`"]),
        ("x = 2 * \"a\"", "2 * \"a\"", &["`*`", "`String`", "`Int`"]),
        ("x = \"a\".round", "\"a\".round", &["`round`", "`String`"]),
        ("x = \"a\".size(1)", "\"a\".size(1)", &["`size`"]),
        (
            "x = \"a1\".include?(1)",
            "1",
            &["`include?`", "`String`", "`Int`"],
        ),
        (
            "x = \"a-b\".gsub(from: \"-\", to: \"+\")",
            "\"a-b\".gsub(from: \"-\", to: \"+\")",
            &["`gsub`"],
        ),
        (
            "x = :ok\nx = \"ok\"",
            "x = \"ok\"",
            &["`Symbol`", "`String`"],
        ),
        ("x = dbg(5)\ny : String = x", "x", &["`String`", "`Int`"]),
        ("exit \"1\"", "\"1\"", &["`Int`", "`String`"]),
        ("x : Int = ARGS", "ARGS", &["`Int`", "`Array(String)`"]),
    ] {
        check_words(source, place, words);
    }
}

#[test]
fn types_of_ranges() {
    check_ok("x : Range = 1..3\nfor n in x\n  y : Int = n\nend\nz = 1..\nw = ..5");
    for (source, place, words) in [
        ("x = 1..2.5", "2.5", &["`Int`", "`Float`"][..]),
        (
            "for n in 1..3\n  x : String = n\nend",
            "n",
            &["`String`", "`Int`"],
        ),
        ("x = (1..3)[0]", "(1..3)[0]", &["`[]`", "`Range`"]),
        ("x = (1..3) + 1", "(1..3) + 1", &["`+`", "`Range`"]),
    ] {
        check_words(source, place, words);
    }
    let places: Vec<_> = errors("x = \"a\"..\"z\"")
        .into_iter()
        .map(|e| e.0)
        .collect();
    assert_eq!(places, ["\"a\"", "\"z\""]);
}

// Constants

#[test]
fn constant_below() {
    let words = &["`Int`", "`String`"];
    let source = "f = ->() { LIMIT + \"a\" }\nLIMIT = 5";
    check_words(source, "LIMIT + \"a\"", words);
    let source = "def f\n  x : String = LIMIT\nend\nLIMIT = HALF * 2\nHALF = 5";
    check_words(source, "LIMIT", words);
    let source = "module A\n  ONE = TWO\n  TWO = ONE\nend";
    check_words(source, "TWO = ONE", &["`A::TWO`", "`TWO : Int = ...`"]);
    check_words("MAX = MAX", "MAX = MAX", &["`MAX`", "write it"]);
}

/// A value that can be `nil` waits for its own check: `run` runs it, the build cannot do it yet.
#[test]
fn values_that_can_be_nil() {
    let source = "ready = true\nx = if ready then 1 end\nputs x if x";
    assert!(!unsupported(source).is_empty());
    let source = "x = nil\nx = 5\nputs x";
    assert!(!unsupported(source).is_empty());
    check_ok("line : String? = gets\nwhile line\n  line = gets\nend");
}

#[test]
fn endless_loop_gives_no_value() {
    check_ok("def f(n : Int) : Int\n  while true\n    return n if n > 0\n  end\nend\nf(1)");
    let source = "def f(n : Int) : Int\n  while true\n    break if n > 0\n  end\nend\nf(1)";
    let message = "expected `Int`, but this is `nil`";
    check_error(source, "while true\n    break if n > 0\n  end", message);
}
