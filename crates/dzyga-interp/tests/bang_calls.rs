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

const RAISES: &str = "error NotFound
  id : Int
  message : String = \"нет пользователя #{id}\"
end
error Invalid
  field : String
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  \"user#{id}\"
end
";

/// `code` останавливается на вызове `call`, который получил `NotFound` с `id` 5.
#[track_caller]
fn check_raised(code: &str, call: &str) {
    let source = format!("{RAISES}{code}");
    check_panic(&source, call, "NotFound: нет пользователя 5");
}

#[test]
fn error_becomes_a_panic() {
    // Функция.
    check(&format!("{RAISES}puts find!(1)"), "user1\n");
    // Ошибка.
    check_raised("find!(5)", "find!(5)");
    check_raised("def run\n  find!(5)\nend\nrun", "find!(5)");
    // Поймать нельзя.
    check_raised("x = find!(5) rescue \"гость\"", "find!(5)");
    check_raised("begin\n  find!(5)\nrescue Error\n  puts 1\nend", "find!(5)");
    // Имя вместо текста.
    let source = "error Empty\nend\ndef f raises Empty\n  raise Empty.new\nend\nf!";
    check_panic(source, "f!", "Empty");
}

// Ошибка и `nil`, без результата.
#[test]
fn error_and_nil() {
    let source = "class Repo
  def find(id : Int) : String? raises NotFound
    raise NotFound.new(id: id) if id > 2
    nil
  end
  def save(id : Int) raises NotFound
    raise NotFound.new(id: id) if id > 2
  end
  def self.save(id : Int) raises NotFound
  end
  def bare
    puts [save!(1), self.save!(1)]
  end
end
def load(id : Int) : String? raises NotFound
  raise NotFound.new(id: id) if id > 2
  nil
end
def save(id : Int) raises NotFound
  raise NotFound.new(id: id) if id > 2
end
repo = Repo.new
";
    let source = |code: &str| format!("{RAISES}{source}{code}");
    for (one, five, name) in [
        ("load!(1)", "load!(5)", "load!"),
        ("repo.find!(1)", "repo.find!(5)", "find!"),
    ] {
        check_panic(&source(one), one, &got_nil(name));
        check_panic(&source(five), five, "NotFound: нет пользователя 5");
    }
    check(
        &source("x = save!(1)\nputs [x, repo.save!(1), Repo.save!(1)]\nrepo.bare"),
        "[nil, nil, nil]\n[nil, nil]\n",
    );
}

// Через точку.
#[test]
fn raises_after_a_dot() {
    let body = "    raise NotFound.new(id: id)\n  end\n";
    let source = format!(
        "class Repo\n  def find(id : Int) : Int raises NotFound\n{body}\
         \x20 def bare\n    find!(5)\n  end\n  def through_self\n    self.find!(5)\n  end\nend\n\
         class User\n  def self.find(id : Int) : Int raises NotFound\n{body}end\n\
         module Shop\n  def find(id : Int) : Int raises NotFound\n{body}end\n\
         repo = Repo.new\n"
    );
    for call in ["repo.find!(5)", "User.find!(5)", "Shop.find!(5)"] {
        check_raised(&format!("{source}{call}"), call);
    }
    check_raised(&format!("{source}repo.bare"), "find!(5)");
    check_raised(&format!("{source}repo.through_self"), "self.find!(5)");
}

const REPO: &str = "class Repo
  def find : Int raises NotFound
    raise NotFound.new(id: 5)
  end
  def self.load : Int raises NotFound
    raise NotFound.new(id: 5)
  end
  def bare : Int
    find!
  end
end
";

// Наследник без `raises`.
#[test]
fn heir_without_raises() {
    let source = format!(
        "{RAISES}{REPO}class Cache < Repo
  def find : Int
    5
  end
  def self.load : Int
    6
  end
  def own : Int
    self.find!
  end
end
class Last < Cache
  def find : Int
    7
  end
end
cache = Cache.new
puts cache.find!, cache.bare, cache.own, Cache.load!, Last.new.find!, Last.new.bare"
    );
    check(&source, "5\n5\n5\n6\n7\n7\n");
    check_raised(&format!("{REPO}Repo.new.bare"), "find!");
}

/// `private` метод предка здесь не виден, это другой метод.
#[test]
fn private_method_of_the_parent_says_nothing() {
    let source = "class A
  private def self.find : Int raises NotFound
    1
  end
  def size : Int
    1
  end
end
class B < A
  def size : Int
    2
  end
end
B.new.size!";
    check_panic(
        &format!("{RAISES}{source}"),
        "B.new.size!",
        &useless("size"),
    );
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
    raise NotFound.new(id: 5)
  end
end
";
    check(&format!("{RAISES}{source}puts Repo.new.bare"), "1\n");
    for (call, place) in [("bare", "find!"), ("through_self", "self.find!")] {
        check_raised(&format!("{source}Cache.new.{call}"), place);
    }
}

// Ошибка из блока.
#[test]
fn error_from_a_block() {
    let each_id = "def each_id(&block : Int -> nil) raises NotFound
  try block.call(5)
end
";
    let call = "each_id! { |id| try find(id) }";
    check_raised(&format!("{each_id}{call}"), call);
    // `break` и `return` из такого блока работают как обычно.
    check(
        &format!(
            "{RAISES}{each_id}def f : Int\n  each_id! {{ |id| return id }}\n  0\nend\n\
             puts f\nx = each_id! {{ |id| break 7 }}\nputs x"
        ),
        "5\n7\n",
    );
}

// Ошибка из аргумента.
#[test]
fn error_from_an_argument() {
    let source = "def next_id : Int raises Invalid
  raise Invalid.new(field: \"id\")
end
class Repo
  def find(id : Int) : Int raises NotFound
    id
  end
  def with_block(&block : Int -> Int) : Int raises NotFound
    try block.call(1)
  end
end
def with_block(&block : Int -> Int) : Int raises NotFound
  try block.call(1)
end
def later : (Int -> Int) raises Invalid
  raise Invalid.new(field: \"block\")
end
repo = Repo.new
";
    for call in [
        "find!(try next_id)",
        "repo.find!(try next_id)",
        "with_block!(&(try later))",
        "repo.with_block!(&(try later))",
    ] {
        check(
            &format!(
                "{RAISES}{source}begin\n  {call}\nrescue e : Invalid\n  puts \"поймали\"\nend"
            ),
            "поймали\n",
        );
    }
}

/// Значение по умолчанию в вызове не написано, поэтому ошибка из него выходит из `show`.
#[test]
fn error_from_a_default_value() {
    let show = "  def show(name : String = find(5)) : String raises NotFound\n    name\n  end\n";
    check_raised(&format!("{show}show!"), "show!");
    check_raised(&format!("class A\n{show}end\nA.new.show!"), "A.new.show!");
}

// `finally`.
#[test]
fn finally_runs_before_the_panic() {
    let source = format!(
        "{RAISES}def load : String raises NotFound
  try find(5)
finally
  puts \"закрыли\"
end
begin
  load!
rescue Error
  puts \"не здесь\"
finally
  puts \"снаружи\"
end"
    );
    assert_eq!(common::execute(&source).0, "закрыли\nснаружи\n");
    check_panic(&source, "load!", "NotFound: нет пользователя 5");
}

/// После `panic` обходы и цикл вокруг ни на что не влияют, а без ошибки цикл идёт дальше.
#[test]
fn bang_in_a_loop() {
    check(
        &format!("{RAISES}for id in [1, 2]\n  next if id == 1\n  puts find!(id)\nend"),
        "user2\n",
    );
    check_raised("for id in [1, 5]\n  find!(id)\nend", "find!(id)");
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
