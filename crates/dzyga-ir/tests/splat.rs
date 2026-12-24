//! `*parts` и `*items`: то, что видно до запуска.

use dzyga_ir::lower;
use dzyga_syntax::parse;

#[track_caller]
fn check_errors(source: &str, expected: &[(&str, &str)]) {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
    let found: Vec<_> = errors
        .iter()
        .map(|e| (&source[e.span.start..e.span.end], e.message.as_str()))
        .collect();
    assert_eq!(found, expected, "{source}");
}

const TYPES: &str = "error NotFound
  id : Int
end
enum Payment
  pending
  paid(sum : Int)
end
class User
  name : String = \"\"
end
struct Point
  x : Int = 0
end
def add(a : Int, b : Int) : Int
  a + b
end
def join(*parts : String, mark : String = \"-\") : String
  \"#{parts}#{mark}\"
end
def f(*a : Int, b : Int)
end
items = [1]
";

#[track_caller]
fn wrong(code: &str, place: &str, message: &str) {
    check_errors(&format!("{TYPES}{code}"), &[(place, message)]);
}

// `*parts`

#[test]
fn required_after_rest() {
    let message = "в вызове `f` не хватает аргумента `b`. Его передают по имени: `b: ...`";
    wrong("f(1, 2)", "f(1, 2)", message);
    // `*items` параметр после `*a` тоже не заполнит.
    wrong("f(*items)", "f(*items)", message);
}

#[test]
fn rest_by_name() {
    let message =
        "`*parts` по имени не передать, пиши сами значения или массив со звёздочкой: `*list`";
    wrong("join(parts: [\"a\"])", "parts", message);
}

#[test]
fn rest_in_special_methods() {
    for (def, name, param) in [
        ("def +(*other : Money) : Money", "+", "*other : Money"),
        ("def [](*i : Int) : Int", "[]", "*i : Int"),
        ("def []=(i : Int, *v : Int)", "[]=", "*v : Int"),
        ("def name=(*value : String)", "name=", "*value : String"),
        ("def to_s(*a : Int) : String", "to_s", "*a : Int"),
        ("def hash(*a : Int) : Int", "hash", "*a : Int"),
    ] {
        let source = format!("class Money\n  {def}\n  end\nend");
        let message = format!("у `{name}` не бывает параметра с `*`");
        check_errors(&source, &[(param, &message)]);
    }
}

#[test]
fn other_signature_of_a_child() {
    for (parent, child) in [
        ("*food : String", "food : String"),
        ("food : String", "*food : String"),
        ("a : Int, *food : String", "*a : Int, food : String"),
    ] {
        let method = format!("def feed({child})\n  end");
        let source = format!(
            "class Animal\n  def feed({parent})\n  end\nend\nclass Dog < Animal\n  {method}\nend"
        );
        let message =
            format!("параметры `feed` должны быть как у класса `Animal`: `def feed({parent})`");
        check_errors(&source, &[(&method, &message)]);
    }
}

// `*items`

#[test]
fn extra_argument_near_a_splat() {
    let extra = "лишний аргумент: у `add` параметров 2";
    wrong("add(1, 2, 3, *items)", "3", extra);
    wrong("add(1, *items, 2, 3)", "3", extra);
    wrong("add(*items, c: 1)", "c", "у `add` нет параметра `c`");
    wrong("add(5, *items, a: 1)", "1", "аргумент `a` уже есть");
}

#[test]
fn extra_argument_of_a_lambda_near_a_splat() {
    wrong(
        "g : (Int -> Int) = ->(n) { n }\ng.call(1, 2, *items)",
        "2",
        "лишний аргумент: у лямбды `g` параметров 1",
    );
}

#[test]
fn no_splat_in_new() {
    for name in ["User", "NotFound", "Point"] {
        let message = format!("в `{name}.new` нужно имя поля: `имя: значение`");
        wrong(&format!("{name}.new(*items)"), "*items", &message);
    }
    wrong(
        "Payment.paid(*items)",
        "*items",
        "в вызове `Payment.paid` не бывает `*`, пиши аргументы по одному",
    );
    wrong(
        "Payment.pending(*items)",
        "*items",
        "в вызове `Payment.pending` не бывает `*`, пиши аргументы по одному",
    );
}

#[test]
fn no_splat_in_builtin_functions() {
    wrong(
        "panic(*items)",
        "*items",
        "в вызове `panic` не бывает `*`, пиши аргументы по одному",
    );
    wrong(
        "loop(*items) { break }",
        "*items",
        "у `loop` нет аргументов",
    );
    wrong("puts(*items, to: 1)", "1", "у `puts` нет параметра `to`");
}

#[test]
fn no_splat_in_own_with() {
    check_errors(
        "struct P\n  x : Int\n  def f(*a : Int) : P\n    self.with(*a)\n  end\nend",
        &[("*a", "в `with` нужно имя поля: `имя: значение`")],
    );
}

#[test]
fn no_splat_in_super_of_a_setter() {
    check_errors(
        "class A\n  name : String = \"\"\nend\nclass B < A\n  def name=(v : String)\n    super(*[v])\n  end\nend",
        &[("super(*[v])", "у `name=` один аргумент: `super(v)`")],
    );
}

/// Вызов без `*` остаётся обычным: массив собирают до него.
#[test]
fn call_without_a_splat_is_ordinary() {
    let source = "def f(a : Int, *n : Float)\nend\nf(1, 2)\nf(1, *[2])";
    let text = lower(&parse(source).unwrap()).program.unwrap().to_string();
    assert!(text.contains("= [%1]"), "{text}");
    assert!(text.contains("= call f(%0, %2)"), "{text}");
    assert!(text.contains(", *%"), "{text}");
}
