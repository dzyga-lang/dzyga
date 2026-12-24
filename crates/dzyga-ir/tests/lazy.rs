//! Ошибки в полях `lazy`, которые видны до запуска.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// Код, на который указывает каждая ошибка, его номер строки и её текст.
fn errors(source: &str) -> Vec<(usize, &str, String)> {
    let errors = lower(&parse(source).unwrap()).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
    errors
        .into_iter()
        .map(|e| {
            let line = source[..e.span.start].lines().count().max(1);
            (line, &source[e.span.start..e.span.end], e.message)
        })
        .collect()
}

#[track_caller]
fn check_error(source: &str, line: usize, place: &str, message: &str) {
    assert_eq!(errors(source), [(line, place, message.to_string())]);
}

#[track_caller]
fn check_ok(source: &str) {
    if let Err(errors) = lower(&parse(source).unwrap()).program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
}

// «`lazy` при создании»

#[test]
fn argument_of_new() {
    let class = "class Order\n  price : Int = 1\n  lazy total : Int = 5\nend\n";
    let message = "поле `total` это `lazy`, в `Order.new` его не передают";
    check_error(&format!("{class}Order.new(total: 7)"), 5, "7", message);
    check_ok(&format!("{class}Order.new(price: 7)"));

    let private = class.replace("lazy", "private lazy");
    check_error(&format!("{private}Order.new(total: 7)"), 5, "7", message);
    // Поле родителя.
    let gift = "class Gift < Order\nend\nGift.new(total: 7)";
    let message = "поле `total` это `lazy`, в `Gift.new` его не передают";
    check_error(&format!("{class}{gift}"), 7, "7", message);
}

#[test]
fn value_of_another_field() {
    let message = "поле `total` это `lazy`, в значении другого поля его писать нельзя: объект \
                   ещё не готов";
    let source = "class A\n  lazy total : Int = 5\n  double : Int = total * 2\nend";
    check_error(source, 3, "total", message);
    // Порядок полей и чьё это поле не важны.
    let source = "class A\n  double : Int = total * 2\n  lazy total : Int = 5\nend";
    check_error(source, 2, "total", message);
    let source =
        "class A\n  lazy total : Int = 5\nend\nclass B < A\n  double : Int = total * 2\nend";
    check_error(source, 5, "total", message);
}

// «Что видно в выражении `lazy`»

#[test]
fn return_and_super() {
    let class = |value: &str| {
        format!("class Order\n  prices : Array(Int) = []\n  lazy total : Int = {value}\nend")
    };
    let message = "`return` вне функции и лямбды";
    let source = class("prices.each { |n| return n }");
    check_error(&source, 3, "return n", message);
    let message = "`super` в выражении `lazy` писать нельзя";
    check_error(&class("super"), 3, "super", message);
    check_error(&class("super()"), 3, "super()", message);
    // У лямбды `return` свой.
    check_ok("class A\n  lazy f : () -> Int = ->() { return 5 }\nend");
}

#[test]
fn variable_of_the_file() {
    let source = "rate = 2\nclass Order\n  lazy total : Int = rate\nend";
    let errors = errors(source);
    let [(3, "rate", message)] = errors.as_slice() else {
        panic!("{errors:?}");
    };
    assert!(message.contains("`rate`"), "{message}");
}

#[test]
fn everything_of_the_object_is_visible() {
    check_ok(
        "class Base
  name : String = \"\"
  def hello : String
    name
  end
end
class Order < Base
  lazy label : String = \"#{self.title}: #{size} #{name} #{hello}\"
  lazy tax : Int = total / 5
  lazy total : Int = size
  size : Int
  private def title : String
    \"\"
  end
end",
    );
}

// «Запись в `lazy`»

#[test]
fn setter() {
    let message = "`total` это поле `lazy`, сеттера у него не бывает: снаружи его только читают";
    let setter = "def total=(value : Int)\n    total = value\n  end";
    let source = format!("class Order\n  lazy total : Int = 5\n  {setter}\nend");
    check_error(&source, 3, setter, message);
    let source = source.replace("def", "private def");
    check_error(
        &source,
        3,
        &setter.replace("def", "private def")[8..],
        message,
    );
    let heir = "class Order\n  lazy total : Int = 5\nend\nclass Gift < Order\n  \
         def total=(value : Int)\n    self.total = value\n  end\nend"
        .to_string();
    let place = &heir[heir.find("def").unwrap()..heir.len() - "\nend".len()];
    check_error(&heir, 5, place, message);
}

// «`lazy` и наследник»

#[test]
fn repeated_field_keeps_its_marks() {
    let cases = [
        // «Обычное поле вместо `lazy`»
        (
            "lazy total : Int = 5",
            "total : Int = 0",
            "lazy total : Int",
        ),
        ("total : Int = 5", "lazy total : Int = 0", "total : Int"),
        (
            "writable total : Int = 5",
            "lazy total : Int = 0",
            "writable total : Int",
        ),
        (
            "lazy total : Int = 5",
            "private lazy total : Int = 0",
            "lazy total : Int",
        ),
        (
            "lazy total : Int = 5",
            "lazy total : Float = 0",
            "lazy total : Int",
        ),
    ];
    for (parent, own, need) in cases {
        let source = format!("class Order\n  {parent}\nend\nclass Gift < Order\n  {own}\nend");
        let place = &own[own.find("total").unwrap()..];
        let message = format!(
            "поле `total` уже есть у класса `Order`, тип и пометка должны быть как там: `{need}`"
        );
        check_error(&source, 5, place, &message);
    }
    let source = "class Order\n  private lazy total : Int = 5\nend\nclass Gift < Order\n  \
                  lazy total : Int = 0\nend";
    let message = "`total` это `private` поле класса `Order`, назови поле иначе";
    check_error(source, 5, "total : Int = 0", message);
    check_ok(
        "class Order\n  lazy total : Int = 5\nend\nclass Gift < Order\n  \
         lazy total : Int = 0\nend",
    );
}

#[test]
fn write_from_an_heir() {
    let source = |code: &str| {
        format!(
            "class Order\n  lazy total : Int = 5\nend\nclass Gift < Order\n  def f\n    \
             {code}\n  end\nend"
        )
    };
    check_ok(&source("self.total = 5"));
    let source = source("total = 5");
    let errors = errors(&source);
    let [(6, _, message)] = errors.as_slice() else {
        panic!("{errors:?}");
    };
    assert!(message.contains("`self.total"), "{message}");
}
