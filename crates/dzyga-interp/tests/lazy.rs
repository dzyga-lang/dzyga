mod common;

use common::{check, check_panic, execute};

/// `total` это 60 и говорит, что его считают.
const ORDER: &str = "class Order
  prices : Array(Int) = [10, 20, 30]
  lazy total : Int = sum
  def sum : Int
    puts \"считаю\"
    prices.sum
  end
  def inside : Int
    total + self.total
  end
  def set
    total = 5
  end
  def add
    total += 1
  end
  def push(price : Int)
    prices << price
  end
end
order = Order.new
";

#[track_caller]
fn check_order(code: &str, expected: &str) {
    check(&format!("{ORDER}{code}"), expected);
}

// «Когда считается `lazy`»

#[test]
fn computed_once() {
    // «Два чтения»
    check_order("puts order.total\nputs order.total", "считаю\n60\n60\n");
    // «Чтение внутри класса»
    check_order("puts order.inside\nputs order.total", "считаю\n120\n60\n");
    // Чтение посреди выражения не повторяет то, что уже выполнили.
    check_order(
        "def one : Int\n  puts \"один\"\n  1\nend\nputs one + order.total + one",
        "один\nсчитаю\nодин\n62\n",
    );
    // «Данные изменились»
    check_order(
        "puts order.total\norder.push(5)\nputs order.total",
        "считаю\n60\n60\n",
    );
}

#[test]
fn not_read() {
    check(
        "class A\n  name : String = \"a\"\n  lazy total : Int = 1 / 0\nend\nputs A.new.name",
        "a\n",
    );
}

#[test]
fn remembers_nil_and_false() {
    check(
        "class A
  lazy city : String? = say(\"город\", nil)
  lazy ready : Bool = say(\"готов\", false)
end
def say(text : String, value : Bool?) : Bool?
  puts text
  value
end
a = A.new
p = [a.city, a.city, a.ready, a.ready]
puts p",
        "город\nготов\n[nil, nil, false, false]\n",
    );
}

#[test]
fn every_object_has_its_own() {
    check(
        "class A\n  lazy items : Array(Int) = []\nend
a = A.new
b = A.new
a.items << 1
puts a.items, b.items",
        "[1]\n[]\n",
    );
}

#[test]
fn method_name_and_bang() {
    let class = "class Order
  n : Int
  lazy total : Int = n * 2
  lazy city : String? = nil
end
orders = [Order.new(n: 1), Order.new(n: 2)]
";
    check(&format!("{class}puts orders.map(&:total)"), "[2, 4]\n");
    check_panic(
        &format!("{class}orders[0].city!"),
        "orders[0].city!",
        "`city!` вместо значения получил `nil`",
    );
}

#[test]
fn read_with_empty_splat_and_safe_dot() {
    check_order(
        "puts order?.total\nputs order.total(*[])",
        "считаю\n60\n60\n",
    );
}

// «Что видно в выражении `lazy`»

#[test]
fn fields_and_methods_below() {
    check(
        "class A
  lazy label : String = \"#{self.title}: #{size}\"
  size : Int
  def title : String
    \"размер\"
  end
end
puts A.new(size: 3).label",
        "размер: 3\n",
    );
}

#[test]
fn another_lazy() {
    check(
        "class A
  lazy tax : Int = say(\"налог\", total / 5)
  lazy total : Int = say(\"сумма\", 60)
  def say(text : String, n : Int) : Int
    puts text
    n
  end
end
a = A.new
puts a.tax, a.total, a.tax",
        "сумма\nналог\n12\n60\n12\n",
    );
}

#[test]
fn written_type() {
    check(
        "enum Status
  ok
  bad
end
class A
  lazy rate : Float = 2
  lazy status : Status = :ok
end
a = A.new
puts a.rate, a.status == Status.ok, a.status",
        "2.0\ntrue\nok\n",
    );
}

#[test]
fn blocks_and_lambdas_in_the_value() {
    check(
        "class A
  prices : Array(Int) = [1, 2, 3]
  lazy big : Int = prices.select { |n| n >= limit }.map { |n| n * limit }.sum
  lazy limit : Int = 2
  lazy first : Int? = prices.each { |n| break n if n > 1 }
  lazy later : () -> Int = ->() { big }
end
a = A.new
puts a.later.call, a.big, a.first",
        "10\n10\n2\n",
    );
}

// «`lazy` при создании»

#[test]
fn setter_during_new() {
    let class = |fields: &str| {
        format!(
            "class A
  {fields}
  lazy label : String = \"#{{name}}\"
  def email=(value : String)
    email = \"#{{label}} #{{value}}\"
  end
end
a = A.new(name: \"Аня\", email: \"x\")
puts a.email"
        )
    };
    check_panic(
        &class("email : String\n  name : String"),
        "name",
        "у поля `name` класса `A` ещё нет значения",
    );
    check(&class("name : String\n  email : String"), "Аня x\n");
}

// «Запись в `lazy`»

#[test]
fn write_from_outside() {
    let message = "поле `total` класса `Order` снаружи менять нельзя: оно `lazy`";
    let source = format!("{ORDER}order.total = 5");
    assert_eq!(
        execute(&source),
        (
            String::new(),
            Some(("order.total", format!("panic: {message}")))
        )
    );
    check_panic(&format!("{ORDER}order.total += 5"), "order.total", message);
}

#[test]
fn write_before_reading() {
    check_order("order.set\nputs order.total", "5\n");
    check(
        "class A
  lazy total : Int = 1 / 0
  def copy(other : A)
    other.total = 7
  end
end
a = A.new
A.new.copy(a)
puts a.total",
        "7\n",
    );
}

#[test]
fn compound_write() {
    check_order("order.add\nputs order.total", "считаю\n61\n");
    // У `??=` посчитанное значение остаётся.
    check(
        "class A
  lazy a : Int? = nil
  lazy b : Int? = 1
  def f
    a ??= 5
    self.b ??= 5
  end
end
x = A.new
x.f
puts x.a, x.b",
        "5\n1\n",
    );
}

#[test]
fn structure_in_a_lazy_field() {
    let source = "struct Point
  x : Int
  y : Int
end
class Order
  lazy position : Point = Point.new(x: 1, y: 2)
  def move
    position.x = 5
  end
end
class Gift < Order
  def shift
    self.position.x = 6
  end
end
order = Order.new
order.move
puts order.position
gift = Gift.new
gift.shift
puts gift.position
order.position.x = 7";
    let message = "panic: поле `x` структуры `Point` менять нельзя: она лежит в поле `position` \
                   класса `Order`, а оно `lazy`";
    assert_eq!(
        execute(source),
        (
            "Point(x: 5, y: 2)\nPoint(x: 6, y: 2)\n".into(),
            Some(("order.position.x", message.into()))
        )
    );
}

// «`private lazy`»

#[test]
fn private_lazy() {
    for class in [
        "class Order\n  private lazy total : Int = 1 / 0\nend\n",
        "class Order\n  private\n  lazy total : Int = 1 / 0\nend\n",
    ] {
        check_panic(
            &format!("{class}Order.new.total"),
            "Order.new.total",
            "`total` это `private` поле класса `Order`, снаружи оно не видно",
        );
    }
    check(
        "class Order
  def show : Int
    total
  end
  private
  lazy total : Int = 5
end
puts Order.new.show",
        "5\n",
    );
}

// «Геттер к `lazy`»

#[test]
fn getter() {
    check(
        "class Order
  lazy total : Int = 5
  def total : Int
    total * 2
  end
end
order = Order.new
puts order.total, order.total",
        "10\n10\n",
    );
    check(
        "class Order
  lazy total : Int = 5
end
class Gift < Order
  def total : Int
    super + 1
  end
end
puts Gift.new.total, Order.new.total",
        "6\n5\n",
    );
}

// «`lazy` и наследник»

#[test]
fn field_of_the_parent() {
    let gift = "class Gift < Order\nend\nputs Gift.new(prices: [1, 2]).total";
    check_order(gift, "считаю\n3\n");
}

#[test]
fn another_value_in_an_heir() {
    check(
        "class Order
  lazy total : Int = 1 / 0
  def show : Int
    total
  end
  def show_self : Int
    self.total
  end
end
class Gift < Order
  lazy total : Int = 0
end
class Big < Gift
end
puts Gift.new.show, Gift.new.show_self, Gift.new.total, Big.new.show",
        "0\n0\n0\n0\n",
    );
}

#[test]
fn write_from_an_heir() {
    check_order(
        "class Gift < Order\n  def f
    self.total = 5
  end\nend\ngift = Gift.new\ngift.f\nputs gift.total",
        "5\n",
    );
}

// «Выражение вызывает само себя»

#[test]
fn reads_itself() {
    let message = |name: &str| {
        format!(
            "поле `{name}` класса `Order` ещё считается, а его выражение снова читает это же поле"
        )
    };
    check_panic(
        "class Order\n  lazy total : Int = total + 1\nend\nOrder.new.total",
        "total",
        &message("total"),
    );
    let circle = "class Order\n  lazy a : Int = b\n  lazy b : Int = a\nend\nOrder.new.a";
    check_panic(circle, "a", &message("a"));
}

/// Записанное во время вычисления читать можно, а останется результат выражения.
#[test]
fn written_while_computing() {
    check(
        "class Order
  lazy total : Int = begin
    total = 5
    puts total
    total + 1
  end
end
order = Order.new
puts order.total, order.total",
        "5\n6\n6\n",
    );
}

const NODE: &str = "class Node
  tail : Node?
  lazy depth : Int = (tail?.depth ?? 0) + 1
end
";

#[test]
fn same_field_of_another_object() {
    check(
        &format!(
            "{NODE}node = Node.new(tail: Node.new(tail: Node.new(tail: nil)))\nputs node.depth"
        ),
        "3\n",
    );
}

// «Прерванное вычисление»

const FIND: &str = "error NotFound
  id : Int
  message : String = \"нет #{id}\"
end
def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id)
end
";

#[test]
fn error_from_the_value() {
    let source = format!(
        "{FIND}class A
  lazy user : String = try find(7)
end
begin
  A.new.user
rescue NotFound
  puts \"поймали\"
finally
  puts \"конец\"
end"
    );
    let message = "panic: из `lazy` поля `user` класса `A` вышла ошибка `NotFound: нет 7`. \
                   Поймай её в самом выражении или сделай поле методом";
    let place = "raise NotFound.new(id: id)";
    assert_eq!(
        execute(&source),
        ("конец\n".into(), Some((place, message.into())))
    );
    // `rescue` в конце строки снаружи её тоже не ловит.
    let source = format!(
        "{FIND}class A
  lazy user : String = try find(7)
end
puts A.new.user rescue \"гость\""
    );
    assert_eq!(
        execute(&source),
        (String::new(), Some((place, message.into())))
    );
}

#[test]
fn error_caught_inside() {
    check(
        &format!(
            "{FIND}class A
  lazy user : String = find(7) rescue \"гость\"
end
a = A.new
puts a.user, a.user"
        ),
        "гость\nгость\n",
    );
}

#[test]
fn read_again_in_finally() {
    let class = "class Order
  tries : Array(Int) = []
  lazy total : Int = count
  def count : Int
    tries << 1
    panic(\"первый\") if tries.size == 1
    5
  end
end
order = Order.new
";
    let source = format!("{class}begin\n  order.total\nfinally\n  puts order.total\nend");
    let (out, panic) = execute(&source);
    assert_eq!(out, "5\n");
    assert_eq!(panic.unwrap().1, "panic: первый");
}

/// Ошибка тоже снимает состояние «считается», и `finally` внутри выражения выполняется.
#[test]
fn read_again_after_an_error() {
    let source = format!(
        "{FIND}class Order
  tries : Array(Int) = []
  lazy total : String = begin
    tries << 1
    if tries.size == 1
      try find(1)
    else
      \"второй\"
    end
  finally
    puts \"внутри\"
  end
end
order = Order.new
begin
  order.total
finally
  puts order.total
end"
    );
    let (out, panic) = execute(&source);
    assert_eq!(out, "внутри\nвнутри\nвторой\n");
    assert!(panic.unwrap().1.contains("NotFound"));
}

/// Когда вызов выражения не поместился в стек, поле тоже остаётся пустым.
#[test]
fn too_deep_read_leaves_the_field_empty() {
    let source = format!(
        "{NODE}node = Node.new(tail: nil)
last = node
for _ in 1..20_000
  node = Node.new(tail: node)
end
begin
  node.depth
finally
  puts last.depth
  middle = node
  for _ in 1..15_000
    middle = middle.tail!
  end
  puts middle.depth
  puts node.tail!.tail
end"
    );
    let source = source.replace("  puts node.tail!.tail\n", "");
    let (out, panic) = execute(&source);
    assert_eq!(out, "1\n5001\n");
    assert_eq!(panic.unwrap().1, "panic: слишком глубокая рекурсия");
}

// «Поле `lazy`» из «Вывод объекта»

#[test]
fn text_of_an_object() {
    check(
        "class Order
  price : Int
  lazy total : Int = price * 2
end
order = Order.new(price: 5)
puts order, order
order.total
puts order, [order]",
        "Order(price: 5)\nOrder(price: 5)\nOrder(price: 5, total: 10)\n[Order(price: 5, total: 10)]\n",
    );
    // Первое поле ещё не посчитали: лишней запятой нет.
    check(
        "class A\n  lazy a : Int = 1\n  b : Int = 2\nend\nputs A.new",
        "A(b: 2)\n",
    );
    // Вывод во время вычисления.
    check(
        "class A\n  lazy a : String = \"<#{self}>\"\nend\nputs A.new.a",
        "<A()>\n",
    );
}

// «Сравнение и ключи с `lazy`»

#[test]
fn key_and_equality() {
    check_order(
        "set = Set[order]
puts order == order, order == Order.new, set.include?(order)
puts order.total
puts set.include?(order), order == order",
        "true\nfalse\ntrue\nсчитаю\n60\ntrue\ntrue\n",
    );
}
