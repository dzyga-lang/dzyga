//! Numbers work as in the interpreter.

use super::*;

const INT_MIN: &str = "(-9223372036854775807 - 1)";

#[test]
fn all_operations_with_int() {
    let numbers = [
        "0",
        "1",
        "-1",
        "7",
        "-7",
        "3",
        "-3",
        "9223372036854775807",
        INT_MIN,
    ];
    let operators = [
        "+", "-", "*", "/", "%", "+%", "-%", "*%", "&", "|", "^", "<<", ">>", "==", "!=", "<",
        "<=", ">", ">=", "<=>",
    ];
    let value = |text: &str| match text {
        INT_MIN => i128::from(i64::MIN),
        text => text.parse().unwrap(),
    };
    let mut source = HIDE.to_string();
    for a in numbers {
        for b in numbers {
            for op in operators {
                let (x, y) = (value(a), value(b));
                let wide = match op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" | "%" if y == 0 => continue,
                    "/" => x / y,
                    "<<" | ">>" if y < 0 => continue,
                    "<<" if y > 7 && x != 0 => continue,
                    "<<" => x << y.min(7),
                    _ => 0,
                };
                if i64::try_from(wide).is_ok() {
                    source += &format!("puts int({a}) {op} int({b})\n");
                }
            }
        }
        let methods = if a == INT_MIN {
            ""
        } else {
            "puts(-int(N))\nputs int(N).abs\n"
        };
        source += &format!("{methods}puts ~int(N)\nputs int(N).to_f\n").replace('N', a);
    }
    let (code, output, _) = same("all_int", &source);
    assert_eq!(code, Some(0));
    assert!(output.lines().count() > 1300, "{}", output.lines().count());
}

#[test]
fn all_operations_with_float() {
    let numbers = [
        "0.0",
        "-0.0",
        "0.1",
        "-2.5",
        "1e16",
        "5e-324",
        "1.7976931348623157e308",
        "2.5",
        "-0.5",
    ];
    let operators = [
        "+", "-", "*", "/", "%", "==", "!=", "<", "<=", ">", ">=", "<=>",
    ];
    let mut source = HIDE.to_string();
    for a in numbers {
        for b in numbers {
            for op in operators {
                let (x, y): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
                let result = match op {
                    "+" => x + y,
                    "-" => x - y,
                    "*" => x * y,
                    "/" => x / y,
                    "%" => x % y,
                    _ => 0.0,
                };
                if result.is_finite() {
                    source += &format!("puts num({a}) {op} num({b})\n");
                }
            }
        }
        source += &format!("puts(-num({a}))\nputs num({a}).abs\n");
        if a != "1.7976931348623157e308" {
            source += "puts num(N).to_i\nputs num(N).floor\nputs num(N).round\n"
                .replace('N', a)
                .as_str();
        }
        for n in ["3", "-1", "9007199254740993"] {
            source += &format!("puts num({a}) < int({n})\nputs int({n}) == num({a})\n");
            source += &format!("puts num({a}) - int({n})\nputs int({n}) <=> num({a})\n");
        }
    }
    let (code, output, _) = same("all_float", &source);
    assert_eq!(code, Some(0));
    assert!(output.lines().count() > 900, "{}", output.lines().count());
}

#[test]
fn everything_that_can_be_built() {
    let source = "\
def grade(n : Int) : Int
  return 0 if n < 0
  if n > 90
    5
  elsif n > 50
    4
  else
    n.even_or_not(n)
  end
end
";
    // Methods of `Int` cannot be added, so the last branch is an ordinary call.
    let source = source.replace("n.even_or_not(n)", "small(n)");
    let source = format!(
        "{source}\
def small(n : Int, half : Float = 0.5) : Int
  (n * half).round
end
def report(n : Int, ok : Bool)
  puts \"n = #{{n}}, half = #{{n / 2.0}}, ok = #{{ok}}, done\"
  puts
  puts \"\"
end
total = 0
for n in 1..10
  next if n == 3
  break if n > 8
  total += n
end
for n in 1...4
  total += n * (n % 2 == 0 ? 10 : 1)
end
for n in 5..1
  puts n
end
i = 10
while i > 0 && total != 0
  i -= 3
  next if i == 4
  puts i, i.to_f, i > 5
  break if i < 0
end
puts total
puts grade(-1), grade(95), grade(60), grade(7)
report(total, !(total > 5) || total == 47)
x = if total > 10 then 1.5 else 2.0 end
x += 1
puts x, x.to_i, x.floor, (-x).round, (-3).abs, ~5, 7 >> 1, 1 << 4, 6 & 3, 6 | 3, 6 ^ 3
y : Float = 3
puts y, \"έξοδος \\\"quotes\\\" \\\\ end\"
z = 9223372036854775807 +% 1
puts z, z -% 1, z *% 3
puts true == false, true != false
if total != 0
  puts 100
end
"
    );
    let (code, output, errors) = same("everything", &source);
    assert_eq!(code, Some(0), "{errors}");
    assert_eq!(output.lines().count(), 36);
    assert!(output.starts_with("7\n7.0\ntrue\n1\n1.0\nfalse\n-2\n-2.0\nfalse\n57\n"));
}

#[test]
fn order_of_evaluation() {
    let source = "\
def yes(n : Int) : Bool
  puts n
  true
end
def no(n : Int) : Bool
  puts n
  false
end
def num(n : Int) : Int
  puts n
  n
end
puts no(1) && yes(2), yes(3) || no(4), yes(5) && no(6), no(7) || yes(8)
puts yes(9) ? num(10) : num(11)
puts num(12) + num(13) * num(14)
def sum(a : Int, b : Int) : Int
  a + b
end
puts sum(b: num(15), a: num(16))";
    assert_eq!(same("order", source).0, Some(0));
}

#[test]
fn default_values() {
    let source = "def area(a : Int, b : Int = a * 2) : Int\n  a * b\nend\n\
                  puts area(3), area(3, 5), area(b: 1, a: 4)";
    assert_eq!(same("defaults", source), done("18\n15\n4\n"));
}

#[test]
fn end_of_a_range() {
    let source = "for n in 9223372036854775806..9223372036854775807\n  puts n\nend\n\
                  for n in 1...1\n  puts n\nend";
    let expected = "9223372036854775806\n9223372036854775807\n";
    assert_eq!(same("range_end", source), done(expected));
}

#[test]
fn branch_that_leaves() {
    let source = "def f(n : Int) : Int\n  x = if n > 0 then n else panic(\"too small\") end\n  \
                  x\nend\ndef g(n : Int) : Int\n  y = n > 0 ? n : f(n)\n  \
                  if y > 5\n    return 5\n  else\n    return y\n  end\nend\nputs f(1), g(9), g(2), f(0)";
    let (code, output, errors) = same("leaves", source);
    assert_eq!((code, &*output), (Some(1), ""), "{errors}");
    assert!(errors.starts_with("a.dzg:2:28: PanicError: "), "{errors}");
}

#[test]
fn unless() {
    let source = "\
def size(n : Int) : Int
  return 0 unless n > 0
  unless n > 9 || n == 5
    1
  else
    2
  end
end
for n in 0..10
  next unless n % 5 == 0 || n == 1
  puts size(n)
end
x = unless 1 > 2 then 1.5 else 2.5 end
puts x
";
    assert_eq!(same_done("unless", source), "0\n1\n2\n2\n1.5\n");
}

#[test]
fn odd_programs() {
    for (i, source) in [
        "",
        "# only a comment",
        "panic \"at once\"",
        "panic \"at once\"\nputs 1",
        "def f : Int\n  panic \"a #{1 + 1}\"\nend\nputs f() + f()",
        "def f(n : Int)\n  return if n == 0\n  puts n\n  f(n - 1)\nend\nf(3)",
        "def a?(n : Int) : Bool\n  n == 0 ? true : b?(n - 1)\nend\n\
         def b?(n : Int) : Bool\n  n == 0 ? false : a?(n - 1)\nend\nputs a?(10), a?(7)",
        "while true\n  break\nend\nputs 1",
        "x = 5\nx = x\nputs(-x, -(-x), !!true)",
        "puts \"a\\nb\", \"tab\\t|\"",
        "puts(\"x: #{\"in #{1.5} side\"}\")",
        "puts panic(\"in puts\")",
        "x = 1 + panic(\"in sum\")\nputs x",
        "if panic(\"in if\")\n  puts 1\nend",
        "for n in 1..panic(\"in range\")\n  puts n\nend",
        "def f : Int\n  while true\n    return 5\n  end\n  6\nend\nputs f()",
        "for a in 1..3\n  for b in a..3\n    next if b == 2\n    puts a * b\n  end\nend",
        "n = 0\nn += 1 if n < 5\nputs n",
    ]
    .into_iter()
    .enumerate()
    {
        same(&format!("odd_{i}"), source);
    }
}

#[test]
fn panics_with_int() {
    let max = "9223372036854775807";
    for (i, (code, reason)) in [
        (format!("int({max}) + int(1)"), "`Int` overflow"),
        (format!("int(-{max}) - int(2)"), "`Int` overflow"),
        (format!("int({max}) * int(2)"), "`Int` overflow"),
        ("int(1) << int(63)".into(), "`Int` overflow"),
        ("int(1) << int(64)".into(), "`Int` overflow"),
        ("int(1) << int(-1)".into(), "shift `<<`"),
        ("int(1) >> int(-1)".into(), "shift `>>`"),
        (format!("0 + -int{INT_MIN}"), "`Int` overflow: -("),
        (format!("int{INT_MIN}.abs"), "`Int` overflow"),
        (format!("int{INT_MIN} / int(-1)"), "`Int` overflow"),
        ("int(1) / int(0)".into(), "division by zero"),
        ("int(1) % int(0)".into(), "division by zero"),
        // `clang` can compute these in advance.
        (format!("{max} + 1"), "`Int` overflow"),
        ("1 / 0".into(), "division by zero"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{HIDE}puts 1\nputs {code}");
        let place = if code.starts_with("0 + ") {
            "8:10"
        } else {
            "8:6"
        };
        same_panic(&format!("int_panic_{i}"), &source, place, reason);
    }
    let source = format!("{HIDE}puts int{INT_MIN} % int(-1)");
    assert_eq!(same("min_rem", &source), done("0\n"));
}

#[test]
fn panics_with_float() {
    for (i, (code, reason)) in [
        ("num(1.0) / 0", "division by zero"),
        ("num(1.0) % 0", "division by zero"),
        ("num(1.0) / -0.0", "division by zero"),
        ("num(1e300) * 1e300", "`Float` overflow"),
        ("num(1e308) + 1e308", "`Float` overflow"),
        ("num(-1e308) - 1e308", "`Float` overflow"),
        ("num(1e300) / 1e-300", "`Float` overflow"),
        ("num(1e300).to_i", "`to_i`: 1e300"),
        ("num(-1e300).floor", "`floor`: -1e300"),
        ("num(1e300).round", "`round`: 1e300"),
        ("num(9223372036854775808.0).to_i", "`to_i`"),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!("{HIDE}puts 1\nputs {code}");
        same_panic(&format!("float_panic_{i}"), &source, "8:6", reason);
    }
    let source = format!("{HIDE}puts num(-9223372036854775808.0).to_i, num(1e18).to_i");
    let expected = "-9223372036854775808\n1000000000000000000\n";
    assert_eq!(same("float_edges", &source), done(expected));
}
