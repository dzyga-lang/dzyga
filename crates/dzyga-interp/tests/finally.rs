//! Сценарии спеки `finally`: когда он выполняется, в каком порядке и что будет, если из него
//! выйти.

mod common;

use common::{check, check_exit, check_panic, execute};

/// Функции те же, что в `examples/errors.dzg`.
const START: &str = "error NotFound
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
def rename(id : Int, name : String) : String raises NotFound, Invalid
  raise Invalid.new(field: \"name\") if name == \"\"
  user = try find(id)
  \"#{user} -> #{name}\"
end
def report(id : Int, name : String)
  puts try rename(id, name)
rescue NotFound
  puts \"нет такого\"
rescue e : Error
  puts \"ошибка: #{e.message}\"
finally
  puts \"готово\"
end
def visit(id : Int) : String raises NotFound
  puts \"открыли\"
  return try find(id)
finally
  puts \"закрыли\"
end
class Counter
  writable count : Int = 0
end
";

#[track_caller]
fn shows(code: &str, expected: &str) {
    check(&format!("{START}{code}"), expected);
}

/// Программа остановилась: вывод до этого, место и текст ошибки.
#[track_caller]
fn stops(code: &str, expected: &str, place: &str, text: &str) {
    let source = format!("{START}{code}");
    let (out, stop) = execute(&source);
    assert_eq!(out, expected, "{code}");
    assert_eq!(stop, Some((place, text.to_string())), "{code}");
}

// Когда выполняется `finally`

#[test]
fn runs_without_an_error() {
    shows("report(1, \"Аня\")", "user1 -> Аня\nготово\n");
}

#[test]
fn runs_once_after_rescue() {
    shows("report(9, \"Аня\")", "нет такого\nготово\n");
    shows("report(1, \"\")", "ошибка: Invalid\nготово\n");
}

#[test]
fn runs_before_the_outer_rescue() {
    shows(
        "begin
  begin
    raise Invalid.new(field: \"a\")
  rescue NotFound
    puts \"не тот\"
  finally
    puts \"закрыли\"
  end
  puts \"дальше\"
rescue Invalid
  puts \"снаружи\"
end",
        "закрыли\nснаружи\n",
    );
}

#[test]
fn runs_after_an_error_from_rescue() {
    shows(
        "begin
  begin
    try find(7)
  rescue e : NotFound
    puts \"ловим\"
    raise e
  finally
    puts \"закрыли\"
  end
rescue e : NotFound
  puts e.id
end",
        "ловим\nзакрыли\n7\n",
    );
}

#[test]
fn runs_after_return() {
    shows("puts try visit(2)", "открыли\nзакрыли\nuser2\n");
    shows(
        "puts (visit(7) rescue \"никто\")",
        "открыли\nзакрыли\nникто\n",
    );
    // `return` из `rescue`.
    shows(
        "def f : Int\n  try find(7)\n  1\nrescue Error\n  return 2\nfinally\n  puts \"закрыли\"\nend\nputs f",
        "закрыли\n2\n",
    );
    // Функция без результата.
    shows(
        "def f(n : Int)\n  return if n == 1\n  puts \"дальше\"\nfinally\n  puts \"закрыли\"\nend\nf(1)\nf(2)",
        "закрыли\nдальше\nзакрыли\n",
    );
}

#[test]
fn runs_after_break_and_next() {
    let body = "  begin
    next if n == 1
    break if n == 2
    puts \"тело\"
  finally
    puts n
  end
";
    shows(&format!("for n in 1..3\n{body}end"), "1\n2\n");
    shows(&format!("for n in [1, 2, 3]\n{body}end"), "1\n2\n");
    shows(
        &format!("n = 0\nwhile n < 3\n  n += 1\n{body}end\nputs \"конец\""),
        "1\n2\nконец\n",
    );
}

/// Цикл целиком внутри `begin`: его `break` и `next` через `finally` не проходят.
#[test]
fn loop_inside_does_not_run_it() {
    shows(
        "begin
  for n in 1..3
    next if n == 1
    break if n == 2
  end
  puts \"дальше\"
finally
  puts \"закрыли\"
end",
        "дальше\nзакрыли\n",
    );
}

#[test]
fn runs_after_next_in_a_block() {
    shows(
        "items = [1, 2]
items.each do |n|
  next if n == 1
  puts \"дальше\"
finally
  puts n
end
items = items.map do |n|
  next 5 if n == 1
  n
finally
  9
end
puts items",
        "1\nдальше\n2\n[5, 2]\n",
    );
}

#[test]
fn runs_after_return_in_a_lambda() {
    shows(
        "f = ->() do\n  return 5\nfinally\n  puts \"закрыли\"\nend\nputs f.call",
        "закрыли\n5\n",
    );
}

#[test]
fn runs_in_methods() {
    shows(
        "class Door
  writable name : String
  def open : Int
    return 1
  finally
    puts \"open\"
  end
  def self.make : Door
    return Door.new(name: \"a\")
  finally
    puts \"make\"
  end
  def +(other : Int) : Int
    other
  finally
    puts \"plus\"
  end
end
door = Door.make
puts door.open
puts door + 3",
        "make\nopen\n1\nplus\n3\n",
    );
}

// `finally` не меняет значение

#[test]
fn value_of_finally_is_not_used() {
    shows("x = begin\n  1\nfinally\n  2\nend\nputs x", "1\n");
    shows("def f : Int\n  1\nfinally\n  2\nend\nputs f", "1\n");
    shows(
        "x = begin\n  try find(7)\nrescue Error\n  3\nfinally\n  2\nend\nputs x",
        "3\n",
    );
    shows("x = begin\nfinally\n  2\nend\nputs x == nil", "true\n");
    shows("x = begin\n  1\nfinally\nend\nputs x", "1\n");
}

#[test]
fn value_is_ready_before_finally() {
    shows(
        "def f : Int\n  x = 1\n  begin\n    return x\n  finally\n    x = 5\n  end\nend\nputs f",
        "1\n",
    );
    // Переменную видит лямбда, поэтому она лежит в ячейке.
    shows(
        "def f : Int
  x = 1
  g = ->() { x = 7 }
  begin
    return x
  finally
    g.call
    x += 1
    puts x
  end
end
puts f",
        "8\n1\n",
    );
    shows(
        "x = 1\ny = begin\n  x\nfinally\n  x = 5\nend\nputs y\nputs x",
        "1\n5\n",
    );
    shows(
        "x = 1
y = [1].each do |n|
  break x
finally
  x = 5
end
puts y
z = [1].map do |n|
  next x
finally
  x = 6
end
puts z",
        "1\n[5]\n",
    );
}

#[test]
fn all_parts_change_outer_variables() {
    shows(
        "count = 0
begin
  count += 1
  try find(7)
rescue NotFound
  count += 1
finally
  count += 1
end
puts count",
        "3\n",
    );
}

// Выход через чужую функцию

const CALLS_BLOCK: &str = "def f(&block : Int -> Int) : Int
  try block.call(1)
finally
  puts \"закрыли\"
end
";

#[test]
fn break_runs_finally_of_the_function() {
    shows(
        &format!("{CALLS_BLOCK}x = try f do |n|\n  break 7\nend\nputs x"),
        "закрыли\n7\n",
    );
}

#[test]
fn return_runs_finally_of_every_call() {
    shows(
        &format!(
            "{CALLS_BLOCK}def g : Int
  begin
    try f do |n|
      return 5
    finally
      puts \"блок\"
    end
    puts \"дальше\"
  finally
    puts \"g\"
  end
  1
end
puts g"
        ),
        "блок\nзакрыли\ng\n5\n",
    );
}

// Порядок

#[test]
fn inner_finally_is_first() {
    let nested = |code: &str| {
        format!("begin\n  begin\n    {code}\n  finally\n    puts 1\n  end\nfinally\n  puts 2\nend")
    };
    shows(&format!("{} rescue 0", nested("try find(7)")), "1\n2\n");
    shows(&nested("puts 0"), "0\n1\n2\n");
    shows(
        &format!("def f : Int\n{}\n  1\nend\nputs f", nested("return 5")),
        "1\n2\n5\n",
    );
    for code in ["next", "break"] {
        shows(
            &format!("for i in 1..1\n{}\nend\nputs 3", nested(code)),
            "1\n2\n3\n",
        );
    }
}

#[test]
fn last_call_is_first() {
    shows(
        "def a\n  try b\nfinally\n  puts \"a\"\nend
def b\n  try find(7)\nfinally\n  puts \"b\"\nend
begin\n  try a\nrescue e : NotFound\n  puts e.id\nend",
        "b\na\n7\n",
    );
}

// Выход из самого `finally`

#[test]
fn return_replaces_an_error() {
    shows(
        "def f : Int\n  try find(7)\n  1\nfinally\n  return 5\nend\nputs f",
        "5\n",
    );
}

#[test]
fn return_replaces_return() {
    shows(
        "def f : Int\n  return 1\nfinally\n  return 2\nend\nputs f",
        "2\n",
    );
    // `return` из блока, который вызвали в `finally`.
    shows(
        "def f : Int\n  return 1\nfinally\n  [3].each { |n| return n }\nend\nputs f",
        "3\n",
    );
}

#[test]
fn error_replaces_an_error() {
    shows(
        "begin
  begin
    try find(7)
  finally
    raise Invalid.new(field: \"a\")
  end
rescue NotFound
  puts \"старая\"
rescue e : Invalid
  puts e.field
end",
        "a\n",
    );
    // И прежний `return`.
    shows(
        "def f : Int\n  return 1\nfinally\n  try find(7)\nend\nputs (f() rescue 5)",
        "5\n",
    );
}

#[test]
fn break_and_next_replace_an_error() {
    shows(
        "while true\n  begin\n    try find(7)\n  finally\n    break\n  end\nend\nputs \"дальше\"",
        "дальше\n",
    );
    shows(
        "for n in 1..2
  begin
    try find(7)
  finally
    puts n
    next
  end
  puts \"не здесь\"
end
puts \"дальше\"",
        "1\n2\nдальше\n",
    );
    shows(
        "a = try [1, 2].map do |n|\n  try find(7)\nfinally\n  next n * 2\nend
puts a
b = try [1, 2].each do |n|\n  try find(7)\nfinally\n  break 9\nend
puts b",
        "[2, 4]\n9\n",
    );
}

/// `break` и `next` цикла, который целиком лежит в `finally`, ничего не заменяют.
#[test]
fn loop_in_finally_replaces_nothing() {
    shows(
        "def f : Int
  return 1
finally
  for n in [1, 2, 3]
    next if n == 1
    break if n == 2
  end
  puts \"закрыли\"
end
puts f",
        "закрыли\n1\n",
    );
}

#[test]
fn error_caught_in_finally_changes_nothing() {
    shows(
        "def close\n  raise Invalid.new(field: \"a\")\nend
begin
  begin
    try find(7)
  finally
    close() rescue nil
    begin
      close()
    rescue Invalid
      puts \"закрыли\"
    finally
      puts \"совсем\"
    end
  end
rescue e : NotFound
  puts e.id
end",
        "закрыли\nсовсем\n7\n",
    );
}

/// После выхода из внутреннего `finally` внешний помнит свой.
#[test]
fn finally_in_finally() {
    shows(
        "def f : Int
  return 1
finally
  while true
    begin
      try find(7)
    finally
      break
    end
  end
  puts \"закрыли\"
end
puts f",
        "закрыли\n1\n",
    );
}

// `panic`

#[test]
fn panic_runs_every_finally() {
    stops(
        "def f : Int\n  1 / 0\nfinally\n  puts \"f\"\nend
begin
  f
rescue Error
  puts \"поймали\"
finally
  puts \"снаружи\"
end
puts \"дальше\"",
        "f\nснаружи\n",
        "1 / 0",
        "panic: деление на ноль",
    );
}

#[test]
fn panic_is_not_cancelled() {
    for exit in [
        "return 5",
        "raise Invalid.new(field: \"a\")",
        "panic \"второй\"",
        "[1].each { |n| return n }",
        "x = [1][5]",
    ] {
        stops(
            &format!(
                "def f : Int\n  panic \"первый\"\n  1\nfinally\n  puts \"f\"\n  {exit}\nend
begin\n  puts f\nrescue Error\n  puts \"поймали\"\nfinally\n  puts \"снаружи\"\nend"
            ),
            "f\nснаружи\n",
            "panic \"первый\"",
            "panic: первый",
        );
    }
    for exit in ["break", "next"] {
        stops(
            &format!(
                "for n in [1, 2]\n  begin\n    panic \"первый\"\n  finally\n    puts n\n    {exit}\n  end\nend\nputs 5"
            ),
            "1\n",
            "panic \"первый\"",
            "panic: первый",
        );
        stops(
            &format!(
                "[1, 2].each do |n|\n  panic \"первый\"\nfinally\n  puts n\n  {exit}\nend\nputs 5"
            ),
            "1\n",
            "panic \"первый\"",
            "panic: первый",
        );
    }
}

#[test]
fn panic_replaces_an_error() {
    stops(
        "begin
  begin
    try find(7)
  finally
    panic \"стоп\"
  end
rescue Error
  puts \"поймали\"
end",
        "",
        "panic \"стоп\"",
        "panic: стоп",
    );
}

#[test]
fn endless_recursion_runs_finally() {
    // Столько вызовов поместилось, и `finally` выполнился в каждом.
    stops(
        "counter = Counter.new
def f(counter : Counter)
  f(counter)
finally
  counter.count += 1
end
begin
  f(counter)
finally
  puts counter.count
end",
        "10000\n",
        "f(counter)",
        "panic: слишком глубокая рекурсия",
    );
}

/// Остальное про `exit` в `exit.rs`.
#[test]
fn exit_runs_finally() {
    check_exit(
        "begin\n  exit 3\nfinally\n  puts \"закрыли\"\nend\nputs \"дальше\"",
        "закрыли\n",
        3,
    );
}

// Непойманная ошибка

#[test]
fn uncaught_error_runs_finally() {
    stops(
        "begin\n  raise NotFound.new(id: 7)\nfinally\n  puts \"закрыли\"\nend\nputs \"дальше\"",
        "закрыли\n",
        "raise NotFound.new(id: 7)",
        "NotFound: нет пользователя 7",
    );
    // Пока `finally` не закончился, ошибка может смениться.
    stops(
        "begin\n  try find(7)\nfinally\n  raise Invalid.new(field: \"a\")\nend",
        "",
        "raise Invalid.new(field: \"a\")",
        "Invalid",
    );
}

// Код, который вызвал сам язык

#[test]
fn runs_in_the_code_called_by_the_language() {
    let class = |fail: &str| {
        format!(
            "class Key
  id : Int
  def to_s : String
    {fail} if id == 7
    \"key\"
  finally
    puts \"to_s\"
  end
  def hash : Int
    {fail} if id == 7
    1
  finally
    puts \"hash\"
  end
  def ==(other : Key) : Bool
    {fail} if id == 8
    id == other.id
  finally
    puts \"==\"
  end
end
keys = Set[Key.new(id: 1)]
bad = Key.new(id: 7)
puts \"начали\"
"
        )
    };
    for (code, shown) in [
        ("puts bad", "to_s\n"),
        ("puts [bad]", "to_s\n"),
        ("puts \"#{bad}\"", "to_s\n"),
        ("keys << bad", "hash\n"),
        ("keys.include?(bad)", "hash\n"),
        ("Key.new(id: 8) == bad", "==\n"),
        ("[Key.new(id: 8)] == [bad]", "==\n"),
        ("keys << Key.new(id: 8)", "hash\n==\n"),
    ] {
        shows(
            &format!(
                "{}begin\n  {code}\n  puts \"дальше\"\nrescue NotFound\n  puts \"поймали\"\nfinally\n  puts \"конец\"\nend",
                class("try find(7)")
            ),
            &format!("hash\nначали\n{shown}поймали\nконец\n"),
        );
        stops(
            &format!(
                "{}begin\n  {code}\nrescue Error\n  puts \"поймали\"\nfinally\n  puts \"конец\"\nend",
                class("panic \"стоп\"")
            ),
            &format!("hash\nначали\n{shown}конец\n"),
            "panic \"стоп\"",
            "panic: стоп",
        );
    }
    // Обычное значение тоже доходит.
    shows(
        &format!(
            "{}puts Key.new(id: 2)\nputs keys.include?(Key.new(id: 1))",
            class("try find(7)")
        ),
        "hash\nначали\nto_s\nkey\nhash\n==\ntrue\n",
    );
}

// Коллекции

/// В `finally` обходы, начатые в теле, уже закончены, а внешние ещё идут.
#[test]
fn collections_are_free_after_the_exit() {
    for exit in ["return", "try find(7)", "panic \"стоп\""] {
        let source = format!(
            "{START}def f(items : Array(Int))
  begin
    for a in items
      for b in items
        {exit}
      end
    end
  finally
    items << 5
    puts items
  end
end
f([1, 2]) rescue 0"
        );
        assert_eq!(execute(&source).0, "[1, 2, 5]\n", "{exit}");
    }
    for exit in ["next", "break", "try find(7) rescue 0", "0"] {
        shows(
            &format!(
                "items = [1, 2]
for a in items
  begin
    for b in items
      break
    end
    {exit}
  finally
    for c in items
      break
    end
  end
end
items << 5
puts items"
            ),
            "[1, 2, 5]\n",
        );
    }
    // Из `finally` ушли по-своему.
    shows(
        "items = [1, 2]
for a in items
  begin
    for b in items
      try find(7)
    end
  finally
    break
  end
end
items << 5
puts items",
        "[1, 2, 5]\n",
    );
}

/// Внешний обход ещё идёт, поэтому в `finally` коллекцию менять нельзя.
#[test]
fn outer_walk_goes_on() {
    check_panic(
        "items = [1, 2]
for a in items
  begin
    for b in [1]
      next
    end
    next
  finally
    items << 5
  end
end",
        "items << 5",
        "`<<` меняет размер массива, а его сейчас обходят",
    );
}

// Глубина

#[test]
fn deep_recursion() {
    for (bottom, last) in [("try find(7)", "7"), ("return", "0")] {
        shows(
            &format!(
                "counter = Counter.new
def deep(n : Int, counter : Counter)
  {bottom} if n == 0
  deep(n - 1, counter)
finally
  counter.count += 1
end
id = 0
begin
  try deep(5000, counter)
rescue e : NotFound
  id = e.id
end
puts counter.count
puts id"
            ),
            &format!("5001\n{last}\n"),
        );
    }
}
