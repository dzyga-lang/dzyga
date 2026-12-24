//! Спека `bang-calls`: вызовы с `!`. В комментариях имена сценариев.

mod common;

use common::{check, check_panic};

/// Текст `panic`, когда вместо значения там `nil`.
fn got_nil(name: &str) -> String {
    format!("`{name}` вместо значения получил `nil`")
}

fn useless(name: &str) -> String {
    format!("`!` после `{name}` ничего не меняет: тип там не `T?`. Пиши `{name}`")
}

const RAISES: &str = "пока не умею `!` у функции с `raises`";

const FIND: &str = "class User
  name : String
end
def find(id : Int) : User?
  return User.new(name: \"Борис\") if id == 2
  nil
end
";

// Вызов с `!`

#[test]
fn function() {
    // Есть значение.
    check(&format!("{FIND}puts find!(2).name"), "Борис\n");
    // Вместо значения `nil`.
    check_panic(
        &format!("{FIND}puts find!(3).name"),
        "find!(3)",
        &got_nil("find!"),
    );
    // `false`.
    check("def ready : Bool?\n  false\nend\nputs ready!", "false\n");
}

// Метод, `def self.` и модуль.
#[test]
fn method_and_module() {
    let source = "class User
  def self.find(id : Int) : Int?
    nil
  end
  def find(id : Int) : Int?
    nil
  end
end
module Shop
  def find(id : Int) : Int?
    nil
  end
end
repo = User.new
";
    for call in ["repo.find!(1)", "User.find!(1)", "Shop.find!(1)"] {
        check_panic(&format!("{source}{call}"), call, &got_nil("find!"));
    }
}

// Внутри класса.
#[test]
fn inside_a_class() {
    for call in ["find!(3)", "self.find!(3)"] {
        check_panic(
            &format!(
                "class A\n  def find(id : Int) : Int?\n    nil\n  end\n  def run\n    {call}\n  end\nend\nA.new.run"
            ),
            call,
            &got_nil("find!"),
        );
    }
}

// Аргументы и блок.
#[test]
fn arguments_and_block() {
    let pick = "def pick(from : Float, step : Int = 1, &block : Float -> Bool) : Float?
  return from if try block.call(from)
  nil
end
";
    check(&format!("{pick}puts pick!(3) {{ |n| n > 1 }}"), "3.0\n");
    check_panic(
        &format!("{pick}pick!(3) {{ |n| n > 5 }}"),
        "pick!(3) { |n| n > 5 }",
        &got_nil("pick!"),
    );
    // То же у метода объекта.
    check(
        &format!("class A\n{pick}end\nputs A.new.pick!(3) {{ |n| n > 1 }}"),
        "3.0\n",
    );
}

// После `?.`.
#[test]
fn after_a_safe_dot() {
    check("items : Array(Int)? = nil\nputs [items?.first!]", "[nil]\n");
    check_panic(
        "items : Array(Int)? = []\nputs [items?.first!]",
        "items?.first!",
        &got_nil("first!"),
    );
}

// `!` вызывает текущий метод

#[test]
fn current_method() {
    let source = "class Repo
  def find : Int?
    nil
  end
  def bare : Int
    find!
  end
  def through_self : Int
    self.find!
  end
  def self.find : Int?
    nil
  end
end
class Cache < Repo
  def find : Int?
    5
  end
  def self.find : Int?
    6
  end
end
cache = Cache.new
";
    // Наследник.
    check(&format!("{source}puts cache.find!"), "5\n");
    // Из кода родителя.
    check(
        &format!("{source}puts cache.bare, cache.through_self"),
        "5\n5\n",
    );
    check_panic(
        &format!("{source}Repo.new.bare"),
        "find!",
        &got_nil("find!"),
    );
    // `def self.` наследника.
    check(&format!("{source}puts Cache.find!"), "6\n");
}

// `!` у встроенных методов

#[test]
fn builtin_methods() {
    // Есть значение.
    check(
        "puts [3, 4].first!, [3, 4].last!, \"42\".to_i!, \"1.5\".to_f!",
        "3\n4\n42\n1.5\n",
    );
    // Вместо значения `nil`.
    for (call, name) in [
        ("items.first!", "first!"),
        ("items.last!", "last!"),
        ("\"abc\".to_i!", "to_i!"),
        ("\"abc\".to_f!", "to_f!"),
    ] {
        let source = format!("items : Array(Int) = []\n{call}");
        check_panic(&source, call, &got_nil(name));
    }
}

// `!` у поля

#[test]
fn field() {
    // Значение и `nil`.
    let user = "class User
  city : String?
  private token : String? = nil
  def bare : String
    city!
  end
  def through_self : String
    self.city!
  end
end
a = User.new(city: \"Киев\")
b = User.new(city: nil)
";
    check(
        &format!("{user}puts a.city!, a.bare, a.through_self"),
        "Киев\nКиев\nКиев\n",
    );
    check_panic(&format!("{user}b.city!"), "b.city!", &got_nil("city!"));
    // Внутри класса.
    check_panic(&format!("{user}b.bare"), "city!", &got_nil("city!"));
    check_panic(
        &format!("{user}b.through_self"),
        "self.city!",
        &got_nil("city!"),
    );
    // `private` поле.
    check_panic(
        &format!("{user}a.token!"),
        "a.token!",
        "`token` это `private` поле класса `User`, снаружи оно не видно",
    );
}

// Мимо геттера.
#[test]
fn bare_field_is_read_without_the_getter() {
    let source = "class User
  city : String?
  def city : String?
    nil
  end
  def show
    puts city!
    puts self.city!
  end
end
User.new(city: \"Киев\").show";
    let (out, panic) = common::execute(source);
    assert_eq!(out, "Киев\n");
    let panic = panic.unwrap();
    assert_eq!(
        panic,
        ("self.city!", format!("panic: {}", got_nil("city!")))
    );
}

// Структура.
#[test]
fn field_with_a_struct_is_a_copy() {
    let source = "struct Point
  x : Int
end
class User
  writable position : Point?
  def move
    position!.x = 5
  end
end
user = User.new(position: Point.new(x: 1))
";
    for (code, place) in [
        ("user.position!.x = 5", "user.position!.x"),
        ("user.move", "position!.x"),
    ] {
        let source = format!("{source}{code}");
        let (found, message) = common::execute(&source).1.unwrap();
        assert_eq!(found, place);
        assert!(message.contains("копи"), "{message}");
    }
    check(
        &format!("{source}p = user.position!\np.x = 5\nputs user.position!.x"),
        "1\n",
    );
}

#[test]
fn field_and_method_in_a_lambda() {
    check(
        "class User
  city : String? = \"Киев\"
  def find : Int?
    7
  end
  def later : (() -> String)
    ->() { \"#{city!} #{find!}\" }
  end
end
puts User.new.later.call",
        "Киев 7\n",
    );
}

// `!`, который ничего не меняет

#[test]
fn useless_bang_after_a_dot() {
    let calc = "class Calc
  name : String = \"\"
  def add(n : Int) : Int
    puts n
    n
  end
  def show
    puts 1
  end
end
calc = Calc.new
";
    // Через точку.
    for (call, name) in [
        ("calc.add!(1)", "add"),
        ("calc.show!", "show"),
        // Поле через точку.
        ("calc.name!", "name"),
        ("calc.to_s!", "to_s"),
    ] {
        let source = format!("{calc}{call}");
        assert_eq!(common::execute(&source).0, "", "{call}");
        check_panic(&source, call, &useless(name));
    }
    // Встроенный метод.
    for (call, name) in [
        ("[3].size!", "size"),
        ("2.5.to_i!", "to_i"),
        ("5.to_s!", "to_s"),
        ("[1].map! { |n| n }", "map"),
        ("[2, 1].sort_in_place!", "sort_in_place"),
        ("[2].include?(2).to_s!", "to_s"),
    ] {
        check_panic(call, call, &useless(name));
    }
    check_panic(
        "struct P\n  x : Int\nend\np = P.new(x: 1)\np.with!(x: 2)",
        "p.with!(x: 2)",
        &useless("with"),
    );
}

// `!` у переменной, лямбды и блока

// Тип не написан.
#[test]
fn lambda_without_a_type() {
    let source = "handlers = [->(x : Int) { puts x }]\nhandlers[0].call!(1)";
    assert_eq!(common::execute(source).0, "");
    check_panic(
        source,
        "handlers[0].call!(1)",
        "у `call` не бывает `!`, пиши `f.call(...) ?? panic(\"...\")`",
    );
}

#[test]
fn own_method_named_call() {
    check(
        "class A\n  def call(n : Int) : Int?\n    n\n  end\nend\na = A.new\nputs a.call!(4)",
        "4\n",
    );
}

// `!` у функции с `raises`

// Через точку.
#[test]
fn raises_after_a_dot() {
    let source = "class Repo
  def find(id : Int) : Int? raises NotFound
    puts id
    id
  end
end
repo = Repo.new
repo.find!(1)";
    assert_eq!(common::execute(source).0, "");
    check_panic(source, "repo.find!(1)", RAISES);
}

#[test]
fn raises_only_in_the_heir() {
    let source = "class Repo
  def find : Int?
    1
  end
  def bare : Int
    find!
  end
  def through_self : Int
    self.find!
  end
end
class Cache < Repo
  def find : Int? raises NotFound
    puts 2
    2
  end
end
";
    check(&format!("{source}puts Repo.new.bare"), "1\n");
    for (call, place) in [("bare", "find!"), ("through_self", "self.find!")] {
        let source = format!("{source}Cache.new.{call}");
        assert_eq!(common::execute(&source).0, "");
        check_panic(&source, place, RAISES);
    }
}

// Неверный вызов с `!`

#[test]
fn wrong_call() {
    // Нет метода.
    check_panic("[1].frst!", "[1].frst!", "у `Array` нет метода `frst`");
    check_panic("nil.first!", "nil.first!", "у `nil` нет метода `first`");
    // `private` метод.
    let repo = "class Repo\n  private def find : Int?\n    1\n  end\n  def get(n : Int) : Int?\n    n\n  end\nend\nrepo = Repo.new\n";
    check_panic(
        &format!("{repo}repo.find!"),
        "repo.find!",
        "`find` это `private` метод класса `Repo`, снаружи его вызвать нельзя",
    );
    check_panic(
        &format!("{repo}repo.get!"),
        "repo.get!",
        "в вызове `get` класса `Repo` не хватает аргумента `n`",
    );
}
