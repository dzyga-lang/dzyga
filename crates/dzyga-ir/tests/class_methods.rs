//! Ошибки в `def self.`, которые видны до запуска.

use dzyga_ir::lower;
use dzyga_syntax::{Sources, parse};

/// Код, на который указывает каждая ошибка, и её текст.
fn errors(source: &str) -> Vec<(&str, String)> {
    let tree =
        parse(source).unwrap_or_else(|e| panic!("{}", e[0].render(&Sources::one("test", source))));
    let errors = lower(&tree).program.err();
    let errors = errors.unwrap_or_else(|| panic!("ошибок нет:\n{source}"));
    errors
        .into_iter()
        .map(|e| (&source[e.span.start..e.span.end], e.message))
        .collect()
}

#[track_caller]
fn check_error(source: &str, place: &str, message: &str) {
    assert_eq!(errors(source), [(place, message.to_string())], "\n{source}");
}

#[track_caller]
fn check_ok(source: &str) {
    if let Err(errors) = lower(&parse(source).unwrap()).program {
        panic!("{}", errors[0].render(&Sources::one("test", source)));
    }
}

const USER: &str = "def voice : String
  \"file\"
end
def guest : Int
  1
end
class User
  name : String
  def voice : String
    \"\"
  end
  def self.guest : User
    create(name: \"a\")
  end
  private def self.create(name : String) : User
    new(name: name)
  end
  def label : String
    \"\"
  end
";

/// `USER` с этим кодом в конце класса и после него.
#[track_caller]
fn user(inside: &str, after: &str, place: &str, message: &str) {
    check_error(&format!("{USER}{inside}\nend\n{after}"), place, message);
}

// Вызов

#[test]
fn wrong_calls() {
    user(
        "  def self.free(name : String) : User\n    new(name: name)\n  end",
        "User.free",
        "User.free",
        "в вызове `User.free` не хватает аргумента `name`",
    );
    user(
        "",
        "User.voice",
        "User.voice",
        "`voice` это метод объекта класса `User`, его вызывают у объекта",
    );
    user(
        "",
        "User.name",
        "User.name",
        "`name` это поле класса `User`, его читают у объекта",
    );
    user(
        "",
        "User.other",
        "User.other",
        "у класса `User` нет метода `other`",
    );
}

// Имена

#[test]
fn wrong_names() {
    for (def, message) in [
        (
            "def self.guest\n  end",
            "метод самого класса `guest` уже есть",
        ),
        (
            "def self.new : User\n  end",
            "`new` у класса уже есть, он создаётся сам",
        ),
        (
            "def self.name=(value : String)\n  end",
            "сеттер бывает только у объекта, `self.` перед ним не пишут",
        ),
        (
            "def self.+(other : User) : User\n    other\n  end",
            "оператор бывает только у объекта, `self.` перед ним не пишут",
        ),
    ] {
        user(&format!("  {def}"), "", def, message);
    }
}

// Что видно внутри

#[test]
fn no_object_inside() {
    let none = "объекта в `def self.` нет";
    for (body, place, message) in [
        ("puts name", "name", format!("`name` это поле, а {none}")),
        ("name(1)", "name(1)", format!("`name` это поле, а {none}")),
        (
            "voice",
            "voice",
            format!("`voice` это метод объекта, а {none}"),
        ),
        (
            "self",
            "self",
            format!("`self` здесь писать нельзя: {none}"),
        ),
        (
            "self.create(\"a\")",
            "self",
            format!("`self` здесь писать нельзя: {none}"),
        ),
        (
            "name = \"a\"",
            "name",
            format!("`name` это поле, а {none}. Назови переменную иначе"),
        ),
        (
            "->() { name }",
            "name",
            format!("`name` это поле, а {none}"),
        ),
    ] {
        user(
            &format!("  def self.f\n    {body}\n  end"),
            "",
            place,
            &message,
        );
    }
}

#[test]
fn names_of_parent_fields_inside() {
    let admin = |def: &str| format!("class Admin < User\n  {def}\n  end\nend");
    user(
        "",
        &admin("def self.f\n    name = \"a\""),
        "name",
        "`name` это поле, а объекта в `def self.` нет. Назови переменную иначе",
    );
    user(
        "",
        &admin("def self.f(name : String)\n    name = \"a\""),
        "name",
        "`name` здесь параметр, менять его нельзя. Заведи переменную с другим именем",
    );
}

#[test]
fn bare_name_in_a_method() {
    // Функция `guest` в файле тоже есть, но молча её не берём.
    let message = "`guest` это метод самого класса, пиши `User.guest`";
    for body in ["guest", "guest()", "self.guest"] {
        user(&format!("  def f\n    {body}\n  end"), "", body, message);
    }
    user("  other : User = guest", "", "guest", message);
    check_error(
        "class A\n  def self.next_code : Int\n    1\n  end\n  def f\n    next_code\n  end\nend",
        "next_code",
        "`next_code` это метод самого класса, пиши `A.next_code`",
    );
}

// `private`

#[test]
fn private_def_self() {
    let message = "`create` это `private` метод класса `User`, вызвать его можно только из текста \
                   этого класса";
    let call = "User.create(\"a\")";
    user("", call, call, message);
    user(
        "",
        &format!("class Admin < User\n  def self.f\n    {call}\n  end\nend"),
        call,
        message,
    );
    user(
        &format!("  class Item\n    def f\n      {call}\n    end\n  end"),
        "",
        call,
        message,
    );
    for body in ["create", "create(\"a\")"] {
        user(
            "",
            &format!("class Admin < User\n  def self.f\n    {body}\n  end\nend"),
            body,
            "`create` это `private` метод класса `User`, наследнику он не виден",
        );
    }
}

// Свой `def self.` вместо родительского

#[test]
fn wrong_override() {
    let need = "должен быть как у класса `User`: `def self.guest : User`";
    for (def, place, message) in [
        (
            "def self.guest : Admin\n    new(name: \"a\")\n  end",
            "Admin",
            format!("тип результата `guest` {need}"),
        ),
        (
            "def self.guest(name : String) : User\n    new(name: name)\n  end",
            "",
            "параметры `guest` должны быть как у класса `User`: `def self.guest : User`".into(),
        ),
        (
            "def self.create : User\n    guest\n  end",
            "",
            "`create` это `private` метод класса `User`, назови метод иначе".into(),
        ),
    ] {
        let place = if place.is_empty() { def } else { place };
        let class = format!("class Admin < User\n  {def}\nend");
        user("", &class, place, &message);
    }
    let def = "def self.guest : User\n    new(name: \"a\")\n  end";
    user(
        "",
        &format!("class Admin < User\n  private {def}\nend"),
        def,
        "`guest` это открытый метод класса `User`, `private` здесь лишний",
    );
}

#[test]
fn methods_of_the_object_are_checked_separately() {
    check_ok(&format!(
        "{USER}  def self.title : String\n    \"\"\n  end\nend
class Admin < User
  def title(short : Bool) : String
    \"\"
  end
  def self.label(n : Int) : Int
    n
  end
end"
    ));
}

// `super`

#[test]
fn wrong_super() {
    let admin = |name: &str| {
        format!("class Admin < User\n  def self.{name} : String\n    super\n  end\nend")
    };
    for name in ["label", "to_s", "name"] {
        let message = format!("у класса `User` и его предков нет метода `self.{name}`");
        user("", &admin(name), "super", &message);
    }
    for (word, title) in [("class", "класса"), ("struct", "структуры")] {
        check_error(
            &format!("{word} A\n  def self.f\n    super\n  end\nend"),
            "super",
            &format!("у {title} `A` нет родителя, `super` вызвать нечего"),
        );
    }
}
