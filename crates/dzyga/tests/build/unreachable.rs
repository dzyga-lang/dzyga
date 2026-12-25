//! Variables that get a value only in code the program cannot get to.

use super::*;

#[test]
fn value_after_a_panic() {
    let point = "struct P\n  x : Int\nend\n";
    for (i, code) in [
        "x = panic(\"a\")\nx = true ? x : 5",
        "x = panic(\"a\")\nx = x > 1 ? x : 3\nputs \"#{x} #{x + 1}\"",
        "x = panic(\"a\")\nx = true ? x : 1.5\nputs(-x)",
        "x = panic(\"a\")\nx = !(true ? x : false)\nputs x",
        "x = panic(\"a\")\nwhile x < 3\n  y = x\n  x = y + 1\nend\nputs x",
        "a = panic(\"a\")\na = true ? a : [1, 2]\nputs a",
        "a = panic(\"a\")\nif true\n  b = a\nend\na = [1]\na << 2\nputs a[0], a",
        "p = panic(\"a\")\np = true ? p : P.new(x: 1)\nq = p\np.x = 5\nputs q.x, p",
        "p = panic(\"a\")\nif true\n  q = p\n  puts q\nend\np = P.new(x: 1)\nputs p",
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{point}{code}");
        same_panic(&format!("after_a_panic_{i}"), &source, "4:5", "a");
    }
}

#[test]
fn value_after_every_branch_left() {
    let source = "def ternary : Int
  x = if true then return 1 else return 2 end
  x = (x > 1 ? x : 3)
  x
end
def loop_after(n : Int) : Int
  x = if n > 0 then return 1 else return 2 end
  while x < 5
    y = x
    x = y + 1
  end
  x
end
def array(n : Int) : Int
  a = if n > 0 then return 1 else return 2 end
  a = n > 5 ? a : [1, 2]
  for i in a
    puts i
  end
  a[0]
end
def inside(n : Int) : Int
  for i in 1..5
    x = if i > n then return i else next end
    x = x > 1 ? x : 3
    puts x
  end
  0
end
puts ternary, loop_after(1), loop_after(0), array(1), array(0), inside(2), inside(9)
x = 1
while true
  y = if x > 2 then break else x end
  x = y + 1
end
puts x";
    let output = same_done("every_branch_left", source);
    assert_eq!(output, "1\n1\n2\n1\n2\n3\n0\n3\n");
}
