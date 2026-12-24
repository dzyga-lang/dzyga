//! Спека `nil`: `?.`, `??` и `??=`. В комментариях имена сценариев.

mod common;

use common::{check, check_panic, execute};

const USER: &str = "class User
  name : String = \"\"
  city : String? = nil
  def rename(to : String) : String
    to
  end
end
def load : String
  puts \"load\"
  \"x\"
end
def nobody : User?
  nil
end
def find(id : Int) : User?
  puts \"find\"
  return User.new(city: \"Киев\") if id == 1
  nil
end
";

fn user(code: &str) -> String {
    format!("{USER}{code}")
}

const POINT: &str = "struct Point
  x : Int
  y : Int = 0
  def move(by : Int)
    x += by
  end
  def <<(by : Int)
    x += by
  end
end
";

fn point(code: &str) -> String {
    format!("{POINT}{code}")
}

const STATUS: &str = "enum Status\n  ok\n  bad\nend\n";

fn status(code: &str) -> String {
    format!("{STATUS}{code}")
}

// Безопасный вызов

#[test]
fn safe_call() {
    // Поле.
    check(
        &user("a = User.new(city: \"Киев\")\nb = nobody\nputs [a?.city, b?.city]"),
        "[\"Киев\", nil]\n",
    );
    // Аргументы.
    check(&user("x = nobody\nputs [x?.rename(load)]"), "[nil]\n");
    check(
        &user("x = User.new\nputs [x?.rename(load)]"),
        "load\n[\"x\"]\n",
    );
    // Блок.
    check(
        "items : Array(Int)? = nil\nputs [items?.map { |n| puts n * 2 }]\nitems = [1, 2]\nputs items?.map { |n| n * 2 }",
        "[nil]\n[2, 4]\n",
    );
    // Слева вызов.
    check(&user("puts find(1)?.city"), "find\nКиев\n");
    // `false`.
    check("x : Bool? = false\nputs [x?.to_s]", "[\"false\"]\n");
    // Нет метода.
    check_panic("x = 5\nx?.run", "x?.run", "у `Int` нет метода `run`");
}

// Лямбда.
#[test]
fn safe_call_of_a_lambda() {
    check(
        "def apply(change : (Float -> Float)?) : Float?
  change?.call(3)
end
puts [apply(->(x) { x / 2 }), apply(nil)]",
        "[1.5, nil]\n",
    );
}

// Метод меняет структуру.
#[test]
fn safe_call_changes_a_struct_in_place() {
    check(
        &point("p : Point? = Point.new(x: 1)\np?.move(3)\nputs p"),
        "Point(x: 4, y: 0)\n",
    );
    // Поле в середине цепочки и слева от `<<` тоже остаётся на месте.
    check(
        &point(
            "class User
  writable at : Point
end
user : User? = User.new(at: Point.new(x: 1))
user?.at.move(3)
user?.at << 5
(user?.at).move(10)
puts user?.at.x",
        ),
        "19\n",
    );
}

#[test]
fn safe_call_of_self() {
    check(
        "class A\n  speed : Float? = nil\n  def show\n    puts [self?.speed, self?.speed ?? 2]\n  end\nend\nA.new.show",
        "[nil, 2.0]\n",
    );
}

// Цепочка после `nil`

#[test]
fn chain_after_nil() {
    let order = "class Order\n  items : Array(Int) = [7]\nend\n";
    // Точка дальше.
    check(&user("a = nobody\nputs [a?.b.c(load)]"), "[nil]\n");
    // Индекс.
    check(
        &format!(
            "{order}order : Order? = nil\nputs [order?.items[0]]\norder = Order.new\nputs order?.items[0]"
        ),
        "[nil]\n7\n",
    );
    // `nil` в середине.
    check_panic(
        &user("user = User.new\nuser?.city.size"),
        "user?.city.size",
        "у `nil` нет метода `size`",
    );
    // Два `?.`.
    check(&user("user = User.new\nputs [user?.city?.size]"), "[nil]\n");
    // Скобки кончают цепочку.
    check_panic("a = nil\n(a?.b).c", "(a?.b).c", "у `nil` нет метода `c`");
    // Оператор кончает цепочку.
    let (_, panic) = execute("a = nil\na?.count + 1");
    let (place, message) = panic.unwrap();
    assert_eq!(place, "a?.count + 1");
    assert!(
        message.contains("`+`") && message.contains("nil"),
        "{message}"
    );
    // Добавление в массив.
    let (_, panic) = execute("a = nil\na?.items << 1");
    let (place, message) = panic.unwrap();
    assert_eq!(place, "a?.items << 1");
    assert!(
        message.contains("`<<`") && message.contains("nil"),
        "{message}"
    );
}

#[test]
fn chain_inside_an_argument_of_another_chain() {
    let source = |a: &str, b: &str| {
        user(&format!(
            "a : User? = {a}\nb : User? = {b}\nputs [a?.rename(b?.city ?? \"нет\").size]\nputs [a?.rename(\"#{{b?.city}}!\").size]"
        ))
    };
    let someone = "User.new(city: \"Киев\")";
    check(&source(someone, someone), "[4]\n[5]\n");
    // `nil` внутри кончает только внутреннюю цепочку.
    check(&source(someone, "nil"), "[3]\n[1]\n");
    check(&source("nil", someone), "[nil]\n[nil]\n");
}

#[test]
fn chain_inside_a_block_and_a_loop() {
    check(
        &user(
            "for id in 1..2
  puts [find(id)?.city.size]
end
users : Array(User?) = [nil, User.new(city: \"Львов\")]
puts users.map { |u| u?.city?.size }",
        ),
        "find\n[4]\nfind\n[nil]\n[nil, 5]\n",
    );
}

// Значение вместо `nil`

#[test]
fn coalesce() {
    // `nil` и значение.
    check(
        "items : Array(Int) = []\nputs items.first ?? 0, [3].first ?? 0",
        "0\n3\n",
    );
    // `false`.
    check("x : Bool? = false\nputs x ?? true", "false\n");
    check("x : String? = \"\"\nputs [x ?? \"a\"]", "[\"\"]\n");
    // Правая часть не нужна.
    check(&user("u = find(1) ?? load\nputs u.city"), "find\nКиев\n");
    // Несколько подряд.
    check("a = nil\nb = nil\nputs a ?? b ?? 5", "5\n");
    // После цепочки.
    check(
        &user("puts find(3)?.city ?? \"не указан\""),
        "find\nне указан\n",
    );
    // `panic` справа.
    check_panic(
        "x = nil\nputs x ?? panic(\"пусто\")",
        "panic(\"пусто\")",
        "пусто",
    );
    // Структура.
    check(
        &point(
            "p : Point? = Point.new(x: 1)\nq = p ?? Point.new(x: 0, y: 0)\nq.x = 5\nputs p?.x, q.x",
        ),
        "1\n5\n",
    );
}

#[test]
fn coalesce_does_not_call_own_equality() {
    let source = "class A
  n : Int? = nil
  writable a : A? = nil
  def ==(other : A) : Bool
    puts \"==\"
    true
  end
  def hash : Int
    1
  end
end
a : A? = A.new
puts (a ?? A.new(n: 5)).n ?? 1
puts a?.n ?? 2
a ??= A.new(n: 5)
puts a.n ?? 3";
    check(source, "1\n2\n3\n");
}

// Число и символ рядом с `??`

#[test]
fn literals_near_coalesce() {
    // Тип места.
    check("n = \"abc\".to_i\nx : Float = n ?? 2\nputs x", "2.0\n");
    check("x : Float = 5 ?? 2\nputs x", "5.0\n");
    // Тип слева.
    check(
        &status(
            "price : Float? = nil\nstatus : Status? = nil\nputs price ?? 2\nputs [status ?? :ok]",
        ),
        "2.0\n[ok]\n",
    );
    // Функция слева.
    check(
        "def rate(n : Int) : Float?\n  nil\nend\nputs (rate(1) ?? 3) / 2",
        "1.5\n",
    );
    // Несколько подряд.
    check(
        "price : Float? = nil\nold : Float? = nil\nputs price ?? old ?? 2",
        "2.0\n",
    );
    // После точки.
    check(
        "class Car\n  speed : Float? = nil\nend\ncar = Car.new\nputs car.speed ?? 2",
        "2\n",
    );
}

#[test]
fn place_is_more_important_than_the_left_side() {
    check(
        &status("n : Float? = nil\ns : Status = n ?? :ok\nputs [s]"),
        "[ok]\n",
    );
}

#[test]
fn literal_takes_the_type_of_the_left_side() {
    // Параметр.
    check(
        "def f(n : Float?) : String\n  \"#{n ?? 2}\"\nend\nputs f(nil)",
        "2.0\n",
    );
    check(
        "class Car
  speed : Float? = nil
  def limit : Float?
    nil
  end
  def top(n : Int) : Float?
    nil
  end
  def self.usual : Float?
    nil
  end
  def self.own : String
    \"#{usual ?? 1}\"
  end
  def show
    puts [speed ?? 1, self.speed ?? 2, limit ?? 3, self.limit ?? 4, top(1) ?? 5]
  end
end
module Shop
  def rate : Float?
    nil
  end
end
def rate : Float?
  nil
end
Car.new.show
puts Car.usual ?? 6, Car.own, Shop.rate ?? 7, rate ?? 8",
        "[1.0, 2.0, 3.0, 4.0, 5.0]\n6.0\n1.0\n7.0\n8.0\n",
    );
}

// Запись вместо `nil`

#[test]
fn assign_to_a_variable() {
    // Два раза.
    check(
        "port : Int? = nil\nport ??= 8080\nport ??= 3000\nputs port",
        "8080\n",
    );
    // Правая часть не нужна.
    check(&user("port = 1\nport ??= load\nputs port"), "1\n");
    // `false`.
    check(
        "ready : Bool? = false\nready ??= true\nputs ready",
        "false\n",
    );
    // Переменная снаружи блока и лямбды.
    check(
        "found : Int? = nil\n[1].each { |n| found ??= 5 }\nputs found",
        "5\n",
    );
    check(
        "found : Int? = nil\nf = ->() { found ??= 5 }\nputs f.call\nputs found",
        "5\n5\n",
    );
}

// Запомнить результат.
#[test]
fn assign_remembers_the_result() {
    check(
        "class A
  cache : Int? = nil
  def count_all : Int
    puts \"считаем\"
    42
  end
  def total : Int
    cache ??= count_all
  end
end
a = A.new
puts a.total, a.total",
        "считаем\n42\n42\n",
    );
}

// `??=` в конце функции (спека `execution`).
#[test]
fn assign_at_the_end_of_a_function() {
    let source = |old: &str| format!("def f : Int\n  x : Int? = {old}\n  x ??= 7\nend\nputs f");
    check(&source("5"), "5\n");
    check(&source("nil"), "7\n");
}

#[test]
fn assigned_struct_is_a_copy() {
    check(
        &point(
            "def f(p : Point?) : Point
  q = p
  q ??= Point.new(x: 1)
end
a = Point.new(x: 9)
b = f(a)
b.x = 5
puts a.x, f(nil).x",
        ),
        "9\n1\n",
    );
}

// `??=` у поля

/// Геттер и сеттер `city` говорят, что их вызвали.
const TOWN: &str = "class User
  city : String? = nil
  def city : String?
    puts \"get\"
    city
  end
  def city=(value : String?)
    puts \"set\"
    city = value
  end
end
def find(user : User) : User
  puts \"find\"
  user
end
";

#[test]
fn assign_to_a_field() {
    // Геттер и сеттер.
    check(
        &format!("{TOWN}u = User.new(city: nil)\nfind(u).city ??= \"Киев\"\nputs u.city"),
        "set\nfind\nget\nset\nget\nКиев\n",
    );
    // Уже есть значение.
    check(
        &format!("{TOWN}u = User.new(city: \"Львов\")\nu.city ??= \"Киев\"\nputs u.city"),
        "set\nget\nget\nЛьвов\n",
    );
    // Закрытое поле.
    check_panic(
        &user("user = User.new\nuser.city ??= \"Киев\""),
        "user.city",
        "поле `city` класса `User` снаружи менять нельзя: оно не `writable`",
    );
    // Закрытое поле со значением.
    check(
        &user("user = User.new(city: \"Львов\")\nuser.city ??= load\nputs user.city"),
        "Львов\n",
    );
    // Через `self`.
    check(
        &user(
            "class Admin < User\n  def fix\n    self.city ??= \"Киев\"\n    self.city ??= \"Львов\"\n  end\nend\na = Admin.new\na.fix\nputs a.city",
        ),
        "Киев\n",
    );
}

#[test]
fn assign_to_self_calls_the_setter_of_the_heir() {
    check(
        "class A
  writable n : Int? = nil
  def fix : Int
    self.n ??= 5
  end
end
class B < A
  def n=(value : Int?)
    puts \"set\"
    super
  end
end
b = B.new(n: nil)
puts b.fix, b.fix",
        "set\nset\n5\n5\n",
    );
}

// Значение `??=` у поля с сеттером (спека `fields`)

#[test]
fn value_of_assign_to_a_field_with_a_setter() {
    let source = |email: &str, new: &str| {
        format!(
            "class User
  email : String? = nil
  def email=(value : String?)
    puts \"set\"
    email = value?.strip
  end
end
def f(user : User) : String
  user.email ??= {new}
end
user = User.new(email: {email})
puts [f(user), user.email]"
        )
    };
    // Записи не было. Первый `set` это `new`.
    check(&source("\"a\"", "\"b\""), "set\n[\"a\", \"a\"]\n");
    // Запись была.
    check(&source("nil", "\" b \""), "set\nset\n[\" b \", \"b\"]\n");
}

// `??=` у элемента

const GRID: &str = "class Grid
  cell : Int?
  def [](row : Int, column : Int) : Int?
    puts \"[]\"
    cell
  end
  def []=(row : Int, column : Int, value : Int)
    puts \"[]=\"
    cell = value
  end
end
";

#[test]
fn assign_to_an_item() {
    // Элемент `nil`.
    check(
        "items : Array(Int?) = [nil, 2]\nitems[0] ??= 5\nitems[1] ??= 7\nputs items",
        "[5, 2]\n",
    );
    // Индекс один раз.
    check(
        "def next_index : Int\n  puts \"index\"\n  0\nend\nitems : Array(Int?) = [nil]\nitems[next_index()] ??= 1\nputs items",
        "index\n[1]\n",
    );
    // За концом.
    let (_, panic) = execute("items = [1, 2]\nitems[2] ??= 1");
    let (place, message) = panic.unwrap();
    assert_eq!(place, "items[2]");
    let (_, read) = execute("items = [1, 2]\nitems[2]");
    assert_eq!(message, read.unwrap().1);
    assert_eq!(message.matches('2').count(), 2, "{message}");
    // Свой `[]`.
    check(
        &format!("{GRID}grid = Grid.new(cell: 3)\ngrid[0, 1] ??= 5"),
        "[]\n",
    );
    check(
        &format!("{GRID}grid = Grid.new(cell: nil)\ngrid[0, 1] ??= 5\nputs grid[0, 1]"),
        "[]\n[]=\n[]\n5\n",
    );
}

// `??=` без записи (спека `operators`).
#[test]
fn value_of_assign_to_an_item() {
    check(
        &format!(
            "{GRID}def f(grid : Grid) : Int\n  grid[0, 1] ??= 7\nend\nputs f(Grid.new(cell: 5))\nputs f(Grid.new(cell: nil))"
        ),
        "[]\n5\n[]\n[]=\n7\n",
    );
}

// Число и символ в `??=`

#[test]
fn literals_in_assign() {
    // Переменная.
    check(
        &status(
            "speed : Float? = nil\nstatus : Status? = nil\nspeed ??= 2\nstatus ??= :ok\nputs speed\nputs [status]",
        ),
        "2.0\n[ok]\n",
    );
    // Через точку.
    let car = "class Car\n  writable speed : Float? = nil\n  def fix\n    speed ??= 6\n  end\n  def fix_self\n    self.speed ??= 7\n  end\nend\ncar = Car.new\n";
    check(&format!("{car}car.speed ??= 5\nputs car.speed"), "5.0\n");
    check(&format!("{car}car.fix\nputs car.speed"), "6.0\n");
    check(&format!("{car}car.fix_self\nputs car.speed"), "7.0\n");
    // Элемент массива.
    check(
        "prices : Array(Float?) = [nil]\nprices[0] ??= 2\nputs prices",
        "[2]\n",
    );
    // Опечатка через точку.
    check_panic(
        &status(
            "class Order\n  writable status : Status? = nil\nend\norder = Order.new\norder.status ??= :okk",
        ),
        "order.status",
        "в `enum Status` нет варианта `okk`",
    );
}

#[test]
fn literal_for_a_setter_and_own_index() {
    check(
        &status(
            "class Order
  private saved : Status? = nil
  private sum : Float? = nil
  def status : Status?
    saved
  end
  def status=(value : Status)
    saved = value
  end
  def [](i : Int) : Float?
    sum
  end
  def []=(i : Int, value : Float)
    sum = value
  end
end
order = Order.new
order.status ??= :ok
order[0] ??= 3
puts [order.status, order[0]]",
        ),
        "[ok, 3.0]\n",
    );
}
