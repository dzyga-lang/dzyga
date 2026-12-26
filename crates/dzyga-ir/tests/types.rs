//! Types of values and type errors.

use dzyga_ir::{Program, lower, lower_files, lower_project_tests, type_name};
use dzyga_syntax::{Error, Sources, parse, parse_one};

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
        let ty = type_name(&program.classes, &program.enums, &program.types, var.ty);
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
    for (code, ty, name) in [("7.round", "Int", "round"), ("true.abs", "Bool", "abs")] {
        let message = format!("`{ty}` has no method `{name}`");
        check_error(&format!("x = {code}"), code, &message);
    }
    let advice = "`Int` has no method `to_i`, maybe you meant `to_f`";
    check_error("x = 7.to_i", "7.to_i", advice);
    let advice = "`Float` has no method `to_f`, maybe you meant `to_i`";
    check_error("x = 1.5.to_f", "1.5.to_f", advice);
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
    let source = "def f(name : String) : String?\n  nil\nend\nf(\"a\")";
    assert_eq!(unsupported(source), []);
    let source = "def f(ages : Hash(Int, Int)) : Set(Int)?\n  nil\nend\nf({})";
    let expected = [
        (
            "Hash(Int, Int)",
            "not supported yet: type `Hash(Int, Int)`".to_string(),
        ),
        (
            "Set(Int)?",
            "not supported yet: type `Set(Int)?`".to_string(),
        ),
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

/// Nobody needs what the block gives, but the variable still needs a type.
#[test]
fn types_of_branches_at_the_end_of_a_block() {
    let message = "branches have different types: `Int` and `String`";
    for code in [
        "[1].each { |n| x = if n > 0 then 1 else \"a\" end }",
        "[1].map { |n| x = if n > 0 then 1 else \"a\" end }",
        "[1].each do |n|\n  x = case n\n    in 1 then 1\n    in other then \"a\"\n  end\nend",
        "f = ->(n : Int) { x = if n > 0 then 1 else \"a\" end }",
        "loop { x = if true then 1 else \"a\" end }",
        "[1].each do |n|\n  x = if n > 0 then 1 else \"a\" end\n  x\nend",
        "[1].each do |n|\n  x = if n > 0 then 1 else \"a\" end\n  next x\nend",
        "loop do\n  x = if true then 1 else \"a\" end\n  break x\nend",
    ] {
        check_error(code, "\"a\"", message);
    }
    check_ok("[1].each { |n| if n > 0 then 1 else \"a\" end }");
    check_ok("[1].each { |n| x = if n > 0 then 1 else nil end }");
}

#[test]
fn types_of_branches() {
    let source = "ready = true\nx = if ready then 1 else 2.5 end";
    let message = "branches have different types: `Int` and `Float`";
    check_error(source, "2.5", message);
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
    let source = "def bad(x : Set(Int)?)\nend\ny : Set(Int)? = nil";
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
        if path.extension().is_none_or(|ending| ending != "dzg") {
            continue;
        }
        let source = std::fs::read_to_string(&path).unwrap();
        // Macros are expanded before the IR, the test of `dzyga run` checks this example.
        if source
            .lines()
            .any(|line| line.trim_start().starts_with("macro "))
        {
            continue;
        }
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

/// `Float` holds only some of such integers.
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
        "j: Array(Array(Int))",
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
    let element = &["`Int`", "`Float`"];
    check_array("items = [1]\nitems = [1.5]", "1.5", element);
    check_array("items = true ? [1] : [1.5]", "[1.5]", both);
}

#[test]
fn integers_in_an_array_of_floats() {
    let prices = "prices : Array(Float) = [1, 2.5]\n";
    check_array_ok(&format!("{prices}prices << 3\nprices[0] = 4"));
    let ready = "ready = true\nprices << -3\nprices << (ready ? 3 : 4)";
    check_array_ok(&format!("{prices}{ready}"));
    check_array_ok("show([1, 2])");
    // The type is not written, but it is known.
    check_array_ok("p = [1.5]\np << 3\np[0] = 3");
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
    assert_eq!(unsupported(source), []);
    let source = "def f(items : borrow Array(Array(Int)))\nend\nf([])";
    let message = "not supported yet: type `Array(Array(Int))`";
    let expected = [("Array(Array(Int))", message.to_string())];
    assert_eq!(unsupported(source), expected);
}

// Names of types

/// Constants of a file that is not run are computed in their own functions.
#[test]
fn written_type_of_a_constant_from_another_file() {
    let none = Some(("Status", "there is no type `Status`"));
    let wrong = Some(("\"x\"", "expected `Int`, but this is `String`"));
    for (source, expected) in [
        ("START : Status = :ok", none),
        ("START : Status? = nil", none),
        ("START : Array(Status) = []", none),
        ("module A\n  START : Status = :ok\nend", none),
        ("LIMIT : Int = \"x\"", wrong),
        ("class A\n  LIMIT : Int = \"x\"\nend", wrong),
        ("LIMIT : Int = 5", None),
        ("LIMIT : Array(Int) = []", None),
        ("enum Status\n  ok\nend\nSTART : Status = :ok", None),
    ] {
        let mut sources = Sources::default();
        sources.add("main.dzg", "x = 1");
        sources.add("other.dzg", source);
        let files = sources.files().iter();
        let trees = files.map(|file| parse_one(&file.text, file.start).unwrap());
        let trees: Vec<_> = trees.collect();
        for lowered in [
            lower_files(&trees, 0, &sources),
            lower_project_tests(&trees, &sources),
        ] {
            assert!(lowered.program.is_ok(), "{source}");
            let errors = lowered.type_errors.iter();
            let errors = errors.map(|error| (sources.text(error.span), &*error.message));
            assert_eq!(
                errors.collect::<Vec<_>>(),
                Vec::from_iter(expected),
                "{source}"
            );
        }
    }
}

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

/// `run` runs values that can be `nil`, the build cannot do it yet.
#[test]
fn build_with_values_that_can_be_nil() {
    let source = "ready = true\nx = if ready then 1 end\nputs x if x";
    assert_eq!(unsupported(source), []);
    let source = "x : Int? = nil\nx = 5\nputs x";
    assert_eq!(unsupported(source), []);
    let source = "x : String? = nil\nx = \"a\"";
    assert_eq!(unsupported(source), []);
    let source = "x : Set(Int)? = nil";
    assert!(!unsupported(source).is_empty());
}

/// The type of an empty collection comes from the other value of `==`. A debug build stops if it
/// stays unknown.
#[test]
fn empty_collection_deep_in_a_comparison() {
    for code in [
        "puts Set[(1, \"Z\")] != Set[]",
        "puts({(1, \"Z\") => [1]} == {})",
        "x : Array((Int, Array(Int))) = [(1, [])]\nputs x == [(1, [])]",
        "puts [(1, \"a\")] == [(1, nil)]",
        "x : Hash(String, Int?) = {}\nputs x == {\"a\" => nil}",
    ] {
        assert_eq!(errors(code), [], "{code}");
    }
}

// `T?`

const SHOP: &str = "\
class User
  name : String = \"\"
  city : String? = nil
  writable speed : Float? = nil
end
class Calc
  def add(n : Int) : Int
    n
  end
  def find(n : Int) : User?
    nil
  end
  def save raises Bad
    puts 1
  end
end
error Bad
end
enum Status
  ok
  bad
end
def find(id : Int) : User?
  User.new if id == 1
end
def half(n : Int) : Int
  n / 2
end
ready = true
x : Int? = nil
flag : Bool? = nil
price : Float? = nil
status : Status? = nil
calc = Calc.new
";

#[track_caller]
fn shop_ok(code: &str) {
    check_ok(&format!("{SHOP}{code}"));
}

#[track_caller]
fn shop_error(code: &str, place: &str, words: &[&str]) {
    check_words(&format!("{SHOP}{code}"), place, words);
}

#[test]
fn value_that_can_be_nil() {
    let words = &["`User?`", "`?.name`", "can be `nil`"];
    shop_error("puts find(1).name", "find(1)", words);
    shop_error("puts half(x)", "x", &["`Int`", "`Int?`", "`??`"]);
    shop_error("User.new(name: nil)", "nil", &["`String`", "`nil`"]);
    shop_error("y = nil", "nil", &["`y : Int? = nil`"]);
    shop_ok("puts x == 5, x != nil, 5 == x, price == 2, status == :ok, find(1) == nil");
    shop_ok("puts x, find(1), \"#{x} #{price}\"\ny : Int? = 5\ny = x\ny = nil");
    shop_ok("user : User? = User.new\nusers : User? = find(1)");
    shop_error("puts x == \"a\"", "x == \"a\"", &["`Int`", "`String`"]);
    for (code, place) in [
        ("puts x + 1", "x"),
        ("puts 1 + x", "x"),
        ("puts x < 1", "x"),
        ("puts(-x)", "x"),
        ("puts find(1).city", "find(1)"),
        ("puts [1, 2][x]", "x"),
        ("puts \"abc\"[x]", "x"),
        ("puts calc.find(1).name", "calc.find(1)"),
        ("puts calc.add(x)", "x"),
        ("find(1).speed = 5", "find(1)"),
        ("y : Int = x", "x"),
        ("puts 1..x", "x"),
        ("exit x", "x"),
        (
            "items : Array(Int)? = nil\nfor item in items\n  puts item\nend",
            "items",
        ),
        ("items : Array(Int)? = nil\nputs items[0]", "items"),
        ("items : Array(Int)? = nil\nitems[0] = 5", "items"),
        ("items : Array(Int)? = nil\nitems << 5", "items"),
        ("e : Error? = nil\nraise e", "e"),
    ] {
        shop_error(code, place, &["`nil`"]);
    }
    shop_error("y = 5\ny = nil", "y = nil", &["`y : Int? = ...`"]);
    shop_ok("items : Array(Int)? = []\nputs items == [], items == nil");
}

#[test]
fn input_can_be_nil() {
    shop_error(
        "line = try gets\nputs line.size",
        "line",
        &["`String?`", "`if line`"],
    );
    shop_ok("line = try gets\nwhile line\n  puts line.size\n  line = try gets\nend");
    shop_error("puts \"5\".to_i + 1", "\"5\".to_i", &["`Int?`"]);
    shop_ok("puts gets!.size + \"5\".to_i!");
}

#[test]
fn branches_with_nil() {
    shop_ok("speed = if ready then \"fast\" end\nputs speed ?? \"slow\"");
    assert_eq!(
        variables("a = true\nb = if a then 5 end\nc = if a then 5 else nil end\nd = a ? nil : b"),
        ["a: Bool", "b: Int?", "c: Int?", "d: Int?"]
    );
    let source = "class Animal\nend\nclass Dog < Animal\nend\nclass Cat < Animal\nend\na = 1\n";
    let branches = "if a == 1 then Dog.new elsif a == 2 then Cat.new end";
    check_ok(&format!("{source}x : Animal? = {branches}"));
    check_words(
        &format!("{source}x = {branches}"),
        "Cat.new",
        &["`Dog`", "`Cat`"],
    );
    check_words(
        &format!("{source}x : Animal = {branches}"),
        "if a == 1 then Dog.new elsif a == 2 then Cat.new end",
        &["`Animal`", "`nil`"],
    );
    let source =
        format!("{source}x = if a == 1 then Dog.new elsif a == 2 then nil else Animal.new end");
    assert_eq!(variables(&source), ["a: Int", "x: Animal?"]);
}

#[test]
fn conditions_with_nil() {
    shop_ok("if x\n  puts 1\nend\nputs !x, x && ready, x || price");
    for code in [
        "if flag\nend",
        "puts flag && ready",
        "puts ready || flag",
        "puts !flag",
    ] {
        shop_error(code, "flag", &["`flag == true`"]);
    }
    shop_ok("if flag != nil\n  puts 1 if flag\nend");
    shop_error(
        "y : User? = find(1) && find(2)",
        "find(1) && find(2)",
        &["`User?`", "`Bool`"],
    );
    shop_error("puts 1 if 0", "0", &["`Bool`", "`Int`"]);
    shop_error("unless 0\n  puts 1\nend", "0", &["`Bool`", "`Int`"]);
    shop_error("puts 1 unless 5", "5", &["`Bool`", "`Int`"]);
    shop_error("puts 1 unless flag", "flag", &["`flag == true`"]);
    shop_ok("unless x || ready\n  puts 1\nend");
    shop_ok("def check(age : Int) raises Bad\n  age > 0 || raise Bad\nend");
}

#[test]
fn chains_and_values_for_nil() {
    shop_error(
        "user = find(1)\nputs user?.city.size",
        ".size",
        &["`?.size`"],
    );
    shop_ok("user = find(1)\nputs user?.city?.size ?? 0");
    shop_ok("name : String = find(1)?.name ?? \"guest\"");
    shop_error("puts x ?? \"none\"", "\"none\"", &["`Int`", "`String`"]);
    shop_ok("port : Int? = nil\nport ??= 8080\nputs port + 1");
    shop_ok("y : Int? = 5\nputs (x ?? y) == nil, (x ?? panic(\"no\")) + 1");
    shop_error("y = \"5\".to_i\nputs (x ?? y) + 1", "(x ?? y)", &["`Int?`"]);
    shop_ok("puts (price ?? 2) / 2, [status ?? :ok]\nhalf(5 ?? 6)");
    shop_ok("user = User.new\nuser.speed ??= 5\nputs (user.speed ?? 2) + 1, user?.name");
    shop_error("x ??= \"a\"", "x ??= \"a\"", &["`Int?`", "`String`"]);
}

/// In a dynamic file each of these is a `panic`.
#[test]
fn errors_instead_of_a_panic() {
    let class = "class Box\n  city : String? = nil\n  count : Int = 0\n  items : Array(Int) = []\nend\n\
                 a : Box? = nil\nb = Box.new\n";
    for (code, place, word) in [
        ("puts (a?.city).size", "(a?.city)", "`?.size`"),
        ("puts a?.count + 1", "a?.count", "`+`"),
        ("a?.items << 1", "a?.items", "`<<`"),
        ("b.city ??= \"Kyiv\"", "b.city", "writable"),
        ("puts [3].size!", "[3].size!", "`!`"),
        ("puts 2.5.to_i!", "2.5.to_i!", "`!`"),
        ("puts 5.to_s!", "5.to_s!", "`!`"),
        ("puts [1].map! { |n| n }", "[1].map! { |n| n }", "`!`"),
        ("puts 5.hash!", "5.hash!", "`!`"),
        ("puts 1 if \"\"", "\"\"", "`Bool`"),
        ("puts 1 if 0", "0", "`Bool`"),
        ("n = \"abc\".to_i\nx : Float = n ?? 2", "n ?? 2", "`Int`"),
    ] {
        check_words(&format!("{class}{code}"), place, &[word]);
    }
}

#[test]
fn bang_takes_nil_away() {
    shop_ok("puts find!(1).name, calc.find!(1).name\ncalc.save!");
    let words = &["`!`", "`add`"];
    shop_error("calc.add!(1)", "calc.add!(1)", words);
    shop_error(
        "user = User.new\nuser.name!",
        "user.name!",
        &["`!`", "`name`"],
    );
}

#[test]
fn endless_loop_gives_no_value() {
    check_ok("def f(n : Int) : Int\n  while true\n    return n if n > 0\n  end\nend\nf(1)");
    let source = "def f(n : Int) : Int\n  while true\n    break if n > 0\n  end\nend\nf(1)";
    let message = "expected `Int`, but this is `nil`";
    check_error(source, "while true\n    break if n > 0\n  end", message);
}

// Classes, enums and errors

const PEOPLE: &str = "\
class User
  name : String = \"\"
  writable age : Int = 5
  position : Spot = Spot.new
  lazy total : Int = 5
  private password : String = \"\"
  private code : Int = 1
  def password=(value : String)
    password = value
  end
  def rename_later
    f = ->() { name = \"x\" }
    f.call
    [1].each { |_| name = \"y\" }
  end
  def same?(other : User) : Bool
    code == other.code && other.secret == secret
  end
  def rename(other : User)
    other.name = \"z\"
    other.position.move(1)
  end
  private
  def secret : Int
    1
  end
end
class Admin < User
  level : Int = 1
  def rename_user(other : User)
    other.name = \"z\"
  end
end
class Order
  writable status : Status = :ok
  sum : Int = 0
  def total : Int
    sum
  end
  def mark(status : Status)
    puts status
  end
end
class Animal
  age : Int = 1
end
class Dog < Animal
  def bark
    puts age
  end
end
class Cat < Animal
end
class Calc
  def add(x : Int) : Int
    x
  end
  def half(x : Float, *more : Float) : Float
    x / 2
  end
  def each_one(&block : Int -> nil)
    try block.call(1)
  end
end
struct Spot
  x : Int = 0
  def move(dx : Int)
    x += dx
  end
  def sum : Int
    x
  end
end
struct Slot
  owner : User
end
struct Vec
  x : Int = 0
  def +(other : Vec) : Vec
    Vec.new(x: x + other.x)
  end
end
error NotFound
  id : Int
  at : Spot = Spot.new
end
error Bad
end
enum Status
  ok
  failed
end
enum Payment
  pending
  paid(sum : Int)
end
enum Seat
  empty
  taken(by : User)
end
user = User.new
order = Order.new
calc = Calc.new
v = Vec.new
ready = true
payment = Payment.pending
gone = NotFound.new(id: 7)
pet : Animal = Dog.new
";

#[track_caller]
fn people_ok(code: &str) {
    check_ok(&format!("{PEOPLE}{code}"));
}

/// One error at `place`, its text has all of `words`.
#[track_caller]
fn people_error(code: &str, place: &str, words: &[&str]) {
    check_words(&format!("{PEOPLE}{code}"), place, words);
}

#[test]
fn heir_instead_of_a_parent() {
    let greet = "def greet(user : User)\n  puts user.name\nend\n\
                 def ban(admin : Admin)\n  puts admin.level\nend\n";
    people_ok(&format!(
        "{greet}greet(Admin.new(name: \"Anya\"))\ngreet(user)"
    ));
    people_error(
        &format!("{greet}ban(User.new(name: \"Anya\"))"),
        "User.new(name: \"Anya\")",
        &["`Admin`", "`User`"],
    );
    people_error("user = order", "user = order", &["`User`", "`Order`"]);
    people_ok("user = Admin.new");
}

#[test]
fn error_as_a_value() {
    let show = "def show(e : Error)\n  puts e.message, e.to_s, e\nend\n";
    people_ok(&format!("{show}show(NotFound.new(id: 1))\nshow(Bad.new)"));
    people_error(&format!("{show}show(user)"), "user", &["`Error`", "`User`"]);
    let code = "def f(e : Error)\n  puts e.id\nend";
    people_error(code, "e.id", &["`Error`", "`id`"]);
    people_error("bad : Bad = gone", "gone", &["`Bad`", "`NotFound`"]);
}

#[test]
fn type_from_a_module() {
    let source = "module Shop\n  class Order\n  end\nend\nclass Order\nend\n\
                  def pay(order : Shop::Order)\nend\n";
    check_ok(&format!("{source}pay(Shop::Order.new)"));
    check_words(
        &format!("{source}pay(Order.new)"),
        "Order.new",
        &["`Shop::Order`", "`Order`"],
    );
}

#[test]
fn types_of_self() {
    let class = "class A\n  def me : A\n    self\n  end\n  def wrong : Int\n    self\n  end\nend";
    let words = &["`Int`", "`A`"];
    let found = errors(class);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, "self");
    assert!(words.iter().all(|word| found[0].1.contains(word)));
}

#[test]
fn common_type_of_branches() {
    people_ok("x = if ready then Admin.new else User.new end\nputs x.name");
    for code in ["Admin.new else User.new", "User.new else Admin.new"] {
        let code = format!("x = if ready then {code} end\nputs x.level");
        people_error(&code, "x.level", &["`level`", "`User`", "only `Admin`"]);
    }
    let words = &["`Dog`", "`Cat`"];
    people_error(
        "x = if ready then Dog.new else Cat.new end",
        "Cat.new",
        words,
    );
    people_error("x = ready ? Dog.new : Cat.new", "Cat.new", words);
    people_ok("x : Animal = if ready then Dog.new else Cat.new end\nputs x.age");
    // The type gets wider in the last branch.
    let three =
        "x = if ready\n  Dog.new\nelsif 1 == 2\n  Cat.new\nelse\n  Animal.new\nend\nputs x.age";
    people_ok(three);
    // Every branch is compared with the written type.
    let animal = "def f(a : Animal)\n  puts a.age\nend\n";
    people_ok(&format!("{animal}f(ready ? Dog.new : Cat.new)"));
    people_error(
        &format!("{animal}f(ready ? Dog.new : user)"),
        "user",
        &["`Animal`", "`User`"],
    );
    people_ok("def g(a : Bool) : Animal\n  if a then Dog.new else Cat.new end\nend");
    people_ok("def g(a : Bool) : Animal\n  a ? Dog.new : (a ? Cat.new : Dog.new)\nend");
}

#[test]
fn names_through_a_dot() {
    people_error(
        "puts user.nmae",
        "user.nmae",
        &["`nmae`", "`User`", "maybe you meant `name`"],
    );
    people_error("pet.bark", "pet.bark", &["`bark`", "only `Dog`"]);
    people_ok("puts pet.age, user.to_s, user.hash, payment.to_s, gone.message");
    people_error("puts user.code", "user.code", &["`code`", "`private`"]);
    people_error(
        "puts user.secret",
        "user.secret",
        &["`secret`", "`private`"],
    );
    people_error("user.name(1)", "user.name(1)", &["`name`", "field"]);
    people_error(
        "puts user.with(age: 1)",
        "user.with(age: 1)",
        &["`with`", "`User`"],
    );
}

#[test]
fn arguments_through_a_dot() {
    let words = &["`add`", "`x`", "`Int`", "`String`"];
    people_error("calc.add(\"1\")", "\"1\"", words);
    for (call, place) in [
        ("calc.add", "calc.add"),
        ("calc.add(1, 2)", "2"),
        ("calc.add(y: 1)", "1"),
        ("calc.add(1, x: 2)", "2"),
        ("calc.add(1) { 1 }", "calc.add(1) { 1 }"),
    ] {
        people_error(call, place, &["add`"]);
    }
    people_error(
        "calc.each_one",
        "calc.each_one",
        &["`Calc.each_one`", "block"],
    );
    let block = "calc.each_one { |m, n| puts m, n }";
    people_error(block, "{ |m, n| puts m, n }", &["`each_one`", "1", "2"]);
    people_ok("calc.each_one { |n| puts n }\nputs calc.half(1), calc.half(1, 2, 3.5)");
    let words = &["`age`", "`Int`", "`String`"];
    people_error("User.new(age: \"5\")", "\"5\"", words);
    people_error(
        "name : String = order.total",
        "order.total",
        &["`String`", "`Int`"],
    );
    people_error("v + 1", "1", &["`Vec`", "`Int`"]);
    people_error("v - v", "v - v", &["`-`", "`Vec`"]);
}

#[test]
fn literals_through_a_dot() {
    people_ok("puts calc.half(3), calc.half(x: -3)\norder.mark(:ok)\norder.status = :failed");
    people_error("n = 3\nputs calc.half(n)", "n", &["`Float`", ".to_f"]);
    let advice = "write the type of the variable: `name : Status = ...`";
    people_error("s = :ok\norder.mark(s)", "s", &["`Symbol`", advice]);
    people_error("s = :ok\norder.status = s", "s", &["`Symbol`", advice]);
}

#[test]
fn writes_from_outside() {
    people_error(
        "user.name = \"Boris\"",
        "user.name",
        &["`name`", "`User`", "`writable`"],
    );
    let source = "def nobody(u : User)\n  u.name = \"Boris\"\nend";
    people_error(source, "u.name", &["`name`", "`User`"]);
    people_ok("user.password = \"secret\"\nuser.age = 6\nuser.age += 1");
    people_error("user.age = \"5\"", "\"5\"", &["`age`", "`Int`", "`String`"]);
    people_error("user.total = 5", "user.total", &["`total`", "`lazy`"]);
    people_error("user.nope = 5", "user.nope", &["`nope`", "`User`"]);
    people_error("gone.id = 8", "gone.id", &["`id`", "`NotFound`"]);
    people_error("gone.message = \"a\"", "gone.message", &["`message`"]);
    people_error("payment.sum = 5", "payment.sum", &["`sum`", "`Payment`"]);
    people_error(
        "puts payment.sum",
        "payment.sum",
        &["`sum`", "`Payment`", "`in`"],
    );
    // `level` is declared below `User`.
    let parent = "class A\n  def up(b : B)\n    b.level = 5\n  end\nend\n\
                  class B < A\n  level : Int = 1\nend";
    check_words(parent, "b.level", &["`level`", "`writable`"]);
}

#[test]
fn structs_in_closed_fields() {
    let words = &["`position`", "`User`", "`writable`"];
    people_error("user.position.x = 5", "user.position.x", words);
    people_error("user.position.move(5)", "user.position.move(5)", words);
    people_ok("puts user.position.sum, user.position.x");
    people_error("gone.at.x = 5", "gone.at.x", &["errors never change"]);
    let class = "class Line\n  writable from : Spot = Spot.new\n  spots : Array(Spot) = []\nend\n\
                 line = Line.new\n";
    people_ok(&format!(
        "{class}line.from.x = 5\nline.from.move(1)\nline.spots[0].x = 5"
    ));
}

/// What the build alone checked before.
#[test]
fn changes_of_copies() {
    let common = "struct Line\n  from : Spot\n  def shift\n    from.move(1)\n  end\n  \
                  def twice\n    shift\n  end\nend\n\
                  def make : Spot\n  Spot.new\nend\ndef make_line : Line\n  \
                  Line.new(from: make)\nend\nORIGIN = make\nBORDER = make_line\n";
    for (code, place, word) in [
        ("make().x = 5", "make().x", "copy"),
        ("make().move(3)", "make().move(3)", "copy"),
        ("make_line().twice", "make_line().twice", "copy"),
        ("ORIGIN.move(3)", "ORIGIN.move(3)", "`ORIGIN`"),
        ("BORDER.from.x = 5", "BORDER.from.x", "`BORDER`"),
    ] {
        people_error(&format!("{common}{code}"), place, &[word]);
    }
    people_ok(&format!(
        "{common}puts make().x, make().sum, ORIGIN.sum, ORIGIN.with(x: 5)"
    ));
    let sum = "struct Sum\n  x : Int\n  def +(other : Sum) : Sum\n    x += other.x\n    \
               other\n  end\nend";
    people_error(sum, "x += other.x", &["`+`"]);
    let getter = "struct Box\n  from : Spot\n  def from : Spot\n    from\n  end\nend\n\
                  box = Box.new(from: Spot.new)\nbox.from.x = 5";
    people_error(getter, "box.from.x", &["copy"]);
}

#[test]
fn own_getters_and_setters() {
    let words = &["`age`", "`Int`", "`String`"];
    for def in [
        "def age : String\n    \"a\"\n  end",
        "def age=(value : String)\n  end",
    ] {
        people_error(&format!("class Puppy < Animal\n  {def}\nend"), def, words);
    }
    people_ok("class Puppy < Animal\n  def age : Int\n    7\n  end\nend");
    let class = "class Card\n  age : Int = 5\n  def age=(value : String)\n  end\nend\n";
    check_words(class, "5", &["`String`", "`Int`"]);
    let class = class.replace(" = 5", "");
    check_words(
        &format!("{class}Card.new(age: 5)"),
        "5",
        &["`age`", "`String`", "`Int`"],
    );
    check_ok(&format!("{class}Card.new(age: \"5\")"));
    let getter = "class Card\n  age : Int = 5\n  def age : String\n    \"a\"\n  end\nend\n";
    check_words(
        &format!("{getter}x : Int = Card.new.age"),
        "Card.new.age",
        &["`Int`", "`String`"],
    );
}

#[test]
fn comparison_of_own_types() {
    people_ok(
        "puts user == Admin.new, pet == Dog.new, v == v, payment == :pending, \
         :pending == payment, gone == gone, gone == Bad.new, user == nil, payment != nil",
    );
    people_error(
        "puts user == order",
        "user == order",
        &["`User`", "`Order`"],
    );
    let source = "puts payment == Status.ok";
    people_error(source, "payment == Status.ok", &["`Payment`", "`Status`"]);
    people_error(
        "puts payment == :pendng",
        ":pendng",
        &["`pendng`", "`enum Payment`"],
    );
    people_error("puts payment == :paid", ":paid", &["`in :paid(_)`"]);
    let words = &["`Symbol`", "`name : Payment = ...`"];
    people_error("t = :pending\nputs payment == t", "t", words);
    people_error("puts user < user", "user < user", &["`<`", "`User`"]);
    people_error("puts gone == 7", "gone == 7", &["`NotFound`", "`Int`"]);
}

#[test]
fn objects_in_constants() {
    let object = "User.new(name: \"Anya\")";
    people_error(&format!("ADMIN = {object}"), object, &["`ADMIN`", "`User`"]);
    let slot = "Slot.new(owner: user)";
    let source = format!("def make : Slot\n  user = User.new\n  {slot}\nend\nFIRST = make");
    people_error(&source, "make", &["`FIRST`", "`owner`", "`User`"]);
    people_ok("FREE = Seat.empty\nMISSING = NotFound.new(id: 0)\nputs FREE, MISSING.id");
    // Only the value says whether there is an object.
    people_ok("TAKEN = Seat.taken(User.new)");
}
