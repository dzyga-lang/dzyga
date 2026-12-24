mod common;

use common::{check, check_panic, execute};

const POINT: &str = "struct Point
  x : Int
  y : Int
  def +(other : Point) : Point
    Point.new(x: x + other.x, y: y + other.y)
  end
end
p = Point.new(x: 1, y: 2)
q = Point.new(x: 10, y: 2)
";

#[track_caller]
fn check_point(code: &str, expected: &str) {
    check(&format!("{POINT}{code}"), expected);
}

// Какие операторы можно определить

#[test]
fn plus() {
    check_point("puts p + q", "Point(x: 11, y: 4)\n");
}

#[test]
fn push_in_a_class() {
    check(
        "class Log
  lines : Array(String) = []
  def <<(line : String) : Log
    lines << line
    self
  end
end
log = Log.new\nlog << \"a\" << \"b\"\nputs log.lines",
        "[\"a\", \"b\"]\n",
    );
}

#[test]
fn all_arithmetic() {
    check(
        "class A
  def -(n : Int) : String
    \"-#{n}\"
  end
  def *(n : Int) : String
    \"*#{n}\"
  end
  def /(n : Int) : String
    \"/#{n}\"
  end
  def %(n : Int) : String
    \"%#{n}\"
  end
end
a = A.new\nputs a - 1, a * 2, a / 3, a % 4",
        "-1\n*2\n/3\n%4\n",
    );
}

// Вызов оператора

#[test]
fn number_on_a_side() {
    let vec = "struct Vec\n  x : Float\n  def *(k : Float) : Vec\n    puts k
    Vec.new(x: x * k)\n  end\nend\nv = Vec.new(x: 1.5)\n";
    check(&format!("{vec}puts v * 2"), "2.0\nVec(x: 3.0)\n");
    check(&format!("{vec}v *= 2\nputs v"), "2.0\nVec(x: 3.0)\n");
    check(&format!("{vec}n = 2\nv * n"), "2\n");
    check_panic(
        &format!("{vec}2 * v"),
        "2 * v",
        "`*` не подходит для `Int` и `Vec`",
    );
}

#[test]
fn compound_assignment() {
    check_point(
        "p += q\nputs p, q",
        "Point(x: 11, y: 4)\nPoint(x: 10, y: 2)\n",
    );
}

#[test]
fn no_operator() {
    for (code, message) in [
        ("p - q", "`-` не подходит для `Point` и `Point`"),
        ("p < q", "`<` не подходит для `Point` и `Point`"),
        ("p <=> q", "`<=>` не подходит для `Point` и `Point`"),
        ("p << q", "`<<` не подходит для `Point` и `Point`"),
        ("p[0]", "`[]` не подходит для `Point`"),
    ] {
        check_panic(&format!("{POINT}{code}"), code, message);
    }
}

#[test]
fn unary_minus() {
    check_panic(
        "struct Point\n  def -(other : Point) : Point\n    self\n  end\nend\np = Point.new\n-p",
        "-p",
        "`-` не подходит для `Point`",
    );
}

#[test]
fn operator_calls_itself() {
    let deep = "слишком глубокая рекурсия";
    check_panic(
        "struct Point\n  def +(other : Point) : Point\n    self + other\n  end\nend
Point.new + Point.new",
        "self + other",
        deep,
    );
    check_panic(
        "class A\n  def ==(other : A) : Bool\n    self == other\n  end\n  def hash : Int\n    1\n  end\nend\nA.new == A.new",
        "self == other",
        deep,
    );
}

// Свой ==

const USER: &str = "class User
  id : Int
  name : String = \"\"
  def ==(other : User) : Bool
    puts \"==\" if name == \"громкий\"
    id == other.id
  end
  def hash : Int
    id.hash
  end
end
a = User.new(id: 1)
b = User.new(id: 1)
c = User.new(id: 2)
loud = User.new(id: 3, name: \"громкий\")
";

#[test]
fn own_equality() {
    for (code, expected) in [
        (
            "a == b, a != b, a == c, a != c",
            "true\nfalse\nfalse\ntrue\n",
        ),
        (
            "[a] == [b], [a].include?(b), [a, c] == [b, b], [a] != [c]",
            "true\ntrue\nfalse\ntrue\n",
        ),
        (
            "[c, nil, a].include?(b), [c, c].include?(a), [[a]].include?([b])",
            "true\nfalse\ntrue\n",
        ),
        (
            "loud == nil, nil == loud, loud != nil",
            "false\nfalse\ntrue\n",
        ),
        // Слева направо, до первого отличия.
        ("[a, loud] == [c, a], [loud] == [a, b]", "false\nfalse\n"),
        ("[a, 1] == [c, \"x\"]", "false\n"),
        ("[loud, 1] == [loud, 2]", "==\nfalse\n"),
    ] {
        check(&format!("{USER}puts({code})"), expected);
    }
    check_panic(
        &format!("{USER}a == 5"),
        "a == 5",
        "`==` не подходит для `User` и `Int`",
    );
    check_panic(
        &format!("{USER}[a, 1] == [b, \"x\"]"),
        "[a, 1] == [b, \"x\"]",
        "`==` не подходит для `Int` и `String`",
    );
}

#[test]
fn own_equality_inside_a_struct() {
    let card = "struct Card\n  owner : User\nend\n";
    check(
        &format!(
            "{USER}{card}puts Card.new(owner: a) == Card.new(owner: b), \
             Card.new(owner: a) == Card.new(owner: c), [Card.new(owner: a)].include?(Card.new(owner: b))"
        ),
        "true\nfalse\ntrue\n",
    );
}

#[test]
fn own_equality_of_a_struct() {
    check(
        "struct A\n  x : Int\n  y : Int\n  def ==(other : A) : Bool\n    x == other.x\n  end\n  def hash : Int\n    x.hash\n  end\nend
a = A.new(x: 1, y: 1)\nb = A.new(x: 1, y: 2)\nputs a == b, [a] == [b], [a].include?(b)",
        "true\ntrue\ntrue\n",
    );
}

#[test]
fn include_uses_the_items_from_the_start() {
    check(
        "class A
  id : Int
  items : Array(A)
  def ==(other : A) : Bool
    items << A.new(id: 5, items: [])
    id == other.id
  end
  def hash : Int
    id.hash
  end
end
items : Array(A) = []
items << A.new(id: 1, items: items) << A.new(id: 2, items: items)
puts items.include?(A.new(id: 5, items: [])), items.size",
        "false\n4\n",
    );
}

#[test]
fn equality_returns_not_a_bool() {
    check_panic(
        "class User\n  def ==(other : User) : Bool\n    5\n  end\n  def hash : Int\n    1\n  end\nend\na = User.new\na == User.new",
        "a == User.new",
        "`==` класса `User` вернул `Int`, а нужен `Bool`",
    );
}

// Свой <=>

const VERSION: &str = "struct Version
  number : Int
  def <=>(other : Version) : Int
    number <=> other.number
  end
end
a = Version.new(number: 1)
b = Version.new(number: 2)
";

#[test]
fn own_order() {
    check(
        &format!("{VERSION}puts a < b, a >= b, a <=> b, a <= b, a > b, b <=> a, a <= a"),
        "true\nfalse\n-1\ntrue\nfalse\n1\ntrue\n",
    );
    // На `==` не влияет.
    check(
        "class A\n  def <=>(other : A) : Int\n    0\n  end\nend\nputs A.new == A.new",
        "false\n",
    );
    let wrong = "class A\n  def <=>(other : A) : Int\n    \"\"\n  end\nend\na = A.new\n";
    for code in ["a < a", "a <=> a"] {
        check_panic(
            &format!("{wrong}{code}"),
            code,
            "`<=>` класса `A` вернул `String`, а нужен `Int`",
        );
    }
}

#[test]
fn sort_does_not_use_own_order() {
    for method in ["sort", "sort_in_place"] {
        let code = format!("[b, a].{method}");
        check_panic(
            &format!("{VERSION}{code}"),
            &code,
            "`<` не подходит для `Version` и `Version`",
        );
    }
}

// Свои [] и []=

const GRID: &str = "class Grid
  cells : Array(Int) = [0, 0, 0, 0]
  def [](row : Int, column : Int) : Int
    puts \"чтение\"
    cells[row * 2 + column]
  end
  def []=(row : Int, column : Int, value : Int)
    puts \"запись\"
    cells[row * 2 + column] = value
  end
end
grid = Grid.new
def next_index : Int
  puts \"индекс\"
  1
end
";

#[test]
fn own_indexes() {
    check(
        &format!("{GRID}grid[0, 1] = 5\nputs grid[0, 1]"),
        "запись\nчтение\n5\n",
    );
    check(
        &format!("{GRID}grid[0, next_index()] += 1\nputs grid.cells"),
        "индекс\nчтение\nзапись\n[0, 1, 0, 0]\n",
    );
    // Значение присваивания это правая часть.
    check(
        &format!("{GRID}x = if true then grid[0, 1] = 7 end\nputs x"),
        "запись\n7\n",
    );
    check_panic(
        &format!("{GRID}grid[0]"),
        "grid[0]",
        "у `[]` класса `Grid` индексов 2, а здесь 1",
    );
    check_panic(
        &format!("{GRID}grid[0] = 1"),
        "grid[0]",
        "у `[]=` класса `Grid` индексов 2, а здесь 1",
    );
    check(
        "class A\n  def [](k : Float) : Float\n    k\n  end\n  def []=(k : Int, v : Float)\n    puts v
  end\nend\na = A.new\nputs a[1]\na[0] = 2",
        "1.0\n2.0\n",
    );
}

const BOARD: &str = "struct Cell
  x : Int = 0
end
struct Board
  last : Int = 0
  def [](i : Int) : Cell
    last = i
    Cell.new
  end
  def []=(i : Int, value : Int)
    last = value
  end
end
board = Board.new
";

#[test]
fn indexes_and_the_fields_of_a_struct() {
    check(
        &format!("{BOARD}board[3]\nputs board.last\nboard[0] = 5\nputs board.last"),
        "3\n5\n",
    );
    check_panic(
        &format!("{BOARD}board[0].x = 5"),
        "board[0].x",
        "поле `x` структуры `Cell` менять нельзя: это копия, изменение пропадёт",
    );
    check_panic(
        &format!("{BOARD}BOARD = Board.new\nBOARD[0] = 5"),
        "last = value",
        "поле `last` структуры `Board` менять нельзя: она лежит в константе `BOARD`",
    );
}

// Оператор и поля структуры

#[test]
fn push_changes_a_field() {
    check(
        "struct Total\n  sum : Int = 0\n  def <<(n : Int)\n    sum += n\n  end\nend
total = Total.new\ntotal << 5\nputs total.sum\nall = [total]\nall[0] << 1\nputs all[0].sum, total.sum",
        "5\n6\n5\n",
    );
}

#[test]
fn other_operators_work_with_a_copy() {
    let source = |def: &str| {
        format!(
            "struct Point\n  x : Int\n  def {def}\n    x += 1\n    {}\n  end\n  def hash : Int\n    1\n  end\nend
p = Point.new(x: 1)\n",
            match def {
                "to_s : String" => "\"\"",
                "==(other : Point) : Bool" => "true",
                "<=>(other : Point) : Int" => "0",
                _ => "self",
            }
        )
    };
    for (def, name, code) in [
        ("+(other : Point) : Point", "+", "p + p"),
        ("==(other : Point) : Bool", "==", "p == p"),
        ("<=>(other : Point) : Int", "<=>", "p < p"),
        ("to_s : String", "to_s", "puts p"),
        ("to_s : String", "to_s", "p.to_s"),
        ("to_s : String", "to_s", "puts [p]"),
    ] {
        check_panic(
            &format!("{}{code}", source(def)),
            "x += 1",
            &format!("поле `x` структуры `Point` менять нельзя: `{name}` работает с копией"),
        );
    }
    let (out, _) = execute(&format!(
        "{}puts p.x\np + p",
        source("+(other : Point) : Point")
    ));
    assert_eq!(out, "1\n");
}

// <=> у чисел и строк

#[test]
fn order_of_simple_values() {
    check(
        "puts 1 <=> 2, 2 <=> 2.0, \"b\" <=> \"a\", 2.5 <=> 1, \"а\" <=> \"а\", 1.5 <=> 2.5",
        "-1\n0\n1\n1\n0\n-1\n",
    );
    for (code, types) in [
        ("1 <=> \"a\"", "`Int` и `String`"),
        ("nil <=> nil", "`nil` и `nil`"),
        ("[1] <=> [1]", "`Array` и `Array`"),
    ] {
        check_panic(code, code, &format!("`<=>` не подходит для {types}"));
    }
}

// Вывод структуры

#[test]
fn text_of_a_struct() {
    check_point(
        "puts p, [p], \"#{p}\"",
        "Point(x: 1, y: 2)\n[Point(x: 1, y: 2)]\nPoint(x: 1, y: 2)\n",
    );
}

#[test]
fn own_shift_in_a_compound_assignment() {
    check(
        "class Log
  lines : Array(String) = []

  def <<(line : String) : Log
    lines << line
    self
  end
end
log = Log.new
same = log
log <<= \"a\"
puts same.lines",
        "[\"a\"]\n",
    );
    // Структуру тоже можно: результат записываем обратно.
    check(
        "struct Total
  sum : Int = 0

  def <<(n : Int) : Total
    sum += n
    self
  end
end
total = Total.new
old = total
total <<= 5
list = [total]
list[0] <<= 1
puts total.sum, old.sum, list[0].sum",
        "5\n0\n6\n",
    );
}
