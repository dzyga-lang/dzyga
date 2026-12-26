//! Several operations with `Float` share one check.

use super::*;

/// `code` is computed in a function from `a`, `b`, `c`, `d` and `zero`.
fn float_code(code: &str, values: [&str; 4]) -> String {
    format!(
        "def f(a : Float, b : Float, c : Float, d : Float, zero : Float) : Float\n  {code}\nend\n\
         puts 1\nputs f({}, 0.0)\nputs 2",
        values.join(", ")
    )
}

#[test]
fn first_float_overflow_is_reported() {
    let multiply = "`Float` overflow: 1e200 * 1e200";
    for (i, (code, values, place, reason)) in [
        // The first operation, the middle one and the last one.
        (
            "a * b + c * d",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:3",
            multiply,
        ),
        (
            "a * b + c * d",
            ["1.0", "1.0", "1e200", "1e200"],
            "2:11",
            multiply,
        ),
        (
            "a * b + c * d",
            ["1e154", "1.7e154", "1.7e154", "1e154"],
            "2:3",
            "`Float` overflow: 1.7e308 + 1.7e308",
        ),
        // Both are too big, with different signs too: the sum of the checks is `NaN`.
        (
            "a * b + c * d",
            ["1e200", "1e200", "-1e200", "1e200"],
            "2:3",
            multiply,
        ),
        // Infinity disappears in a divisor.
        (
            "1.0 / (a * b)",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:9",
            multiply,
        ),
        (
            "1.0 % (a * b)",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:9",
            multiply,
        ),
        (
            "-1.0 % -(a * b)",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:11",
            multiply,
        ),
        (
            "1.0 / (a * b).abs + c",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:9",
            multiply,
        ),
        (
            "a * b % c",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:3",
            multiply,
        ),
        // Zero.
        (
            "a / zero * 0.0 + 1.0",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:3",
            "division by zero",
        ),
        (
            "a / -zero * 0.0 + 1.0",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:3",
            "division by zero",
        ),
        (
            "b + zero / zero",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:7",
            "division by zero",
        ),
        (
            "b + a % zero",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:7",
            "division by zero",
        ),
        (
            "1.0 / (a - b) * c",
            ["1.0", "1.0", "1.0", "1.0"],
            "2:3",
            "division by zero",
        ),
        // The result is not used, or it is used only in a comparison.
        (
            "x = a * b\n  c",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "x = a * b\n  x = c\n  x",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "x = a * b > c\n  d",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "return c if a * b > c\n  d",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:15",
            multiply,
        ),
        // Another panic below does not get ahead.
        (
            "x = a * b\n  y = 1 / c.to_i\n  d",
            ["1e200", "1e200", "0.0", "1.0"],
            "2:7",
            multiply,
        ),
        (
            "(a * b).to_i.to_f",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:3",
            multiply,
        ),
        (
            "x = a * b\n  panic \"own\"",
            ["1e200", "1e200", "1.0", "1.0"],
            "2:7",
            multiply,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let source = float_code(code, values);
        same_panic(&format!("float_group_{i}"), &source, place, reason);
    }
}

#[test]
fn only_the_sum_of_checks_overflows() {
    // Three results that nothing else uses: each one fits, all together do not.
    let source = "\
def f(a : Float, b : Float) : Float
  x = a * b
  y = a * b
  z = b * a
  puts x, y, z
  x - y
end
total = 0.0
for n in 1..1000
  total += n
end
puts f(1.7e154, 1e154), f(-1.7e154, 1e154), total";
    let (code, output, errors) = same("sum_of_checks", source);
    assert_eq!(code, Some(0), "{errors}");
    assert!(output.starts_with("1.7e308\n1.7e308\n1.7e308\n"));
}

#[test]
fn output_between_float_operations() {
    let source = "def show(a : Float, b : Float)\n  x = a + 1\n  puts x\n  y = a * b * b\n  \
                  puts b\nend\nshow(1.0, 1e200)";
    let (code, output, errors) = same("between", source);
    assert_eq!((code, &*output), (Some(1), "2.0\n"));
    assert!(errors.starts_with("a.dzg:4:7: OverflowError: "), "{errors}");
}

#[test]
fn many_float_operations_in_a_row() {
    let mut source = "def f(a : Float, b : Float) : Float\n  x = a\n".to_string();
    for i in 0..300 {
        source += &format!("  y{i} = b + {i}\n  x += y{i}\n");
    }
    source += "  x * b\nend\nputs f(1.0, 2.0)\nputs f(1.0, 1e200)";
    let (code, _, errors) = same("many_floats", &source);
    assert_eq!(code, Some(1));
    assert!(
        errors.starts_with("a.dzg:603:3: OverflowError: "),
        "{errors}"
    );
}

/// Random programs with `Float`, the same ones every time.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 20) % limit as u64).unwrap()
    }

    pub fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }

    fn number(&mut self) -> &'static str {
        if self.below(5) > 0 {
            return self.pick(&["1.0", "-2.5", "0.1", "3.0", "-1.0", "7.25", "1e5", "-1e-5"]);
        }
        self.pick(&[
            "0.0", "-0.0", "1e200", "-1e200", "1.7e308", "-1.7e308", "1e-200", "5e-324", "9e153",
        ])
    }

    /// An expression with `Float`: `vars` are variables it can use.
    fn float(&mut self, vars: &[String], depth: usize) -> String {
        if depth == 0 || self.below(6) == 0 {
            return match self.below(8) {
                0 => self.number().into(),
                1 => "n.to_f".into(),
                _ => vars[self.below(vars.len())].clone(),
            };
        }
        let a = self.float(vars, depth - 1);
        match self.below(16) {
            0 => format!("-({a})"),
            1 => format!("({a}).abs"),
            2 => format!("num({a})"),
            3 => format!("({a} * n)"),
            4 => format!("({a} > n ? {a} : n.to_f)"),
            _ => {
                let op = self.pick(&["+", "-", "*", "*", "/", "/", "%"]);
                format!("({a} {op} {})", self.float(vars, depth - 1))
            }
        }
    }

    fn function(&mut self, id: usize) -> String {
        let mut vars: Vec<String> = ["a", "b", "c"].map(Into::into).into();
        let mut code = format!("def f{id}(a : Float, b : Float, c : Float, n : Int) : Float\n");
        for i in 0..2 + self.below(8) {
            let value = self.float(&vars, 3);
            match self.below(12) {
                0 => code += &format!("  puts({value})\n"),
                1 => code += &format!("  k{i} = ({value}).to_i + n\n"),
                2 => code += &format!("  k{i} = {value} < c\n"),
                3 => code += &format!("  k{i} = n / (n - {})\n", self.below(20)),
                4 => code += &format!("  if {value} > a\n    b = {value}\n  end\n"),
                5 => code += &format!("  a += {value}\n"),
                6 => code += &format!("  for i in 1..3\n    c = (c + {value}) / 2\n  end\n"),
                _ => {
                    code += &format!("  v{i} = {value}\n");
                    vars.push(format!("v{i}"));
                }
            }
        }
        code + &format!("  {}\nend\n", self.float(&vars, 2))
    }

    fn program(&mut self) -> String {
        let mut source = HIDE.to_string();
        for id in 0..6 {
            source += &self.function(id);
        }
        for i in 0..30 {
            let (a, b, c) = (self.number(), self.number(), self.number());
            source += &format!("puts f{}({a}, {b}, {c}, {})\n", i % 6, self.below(20));
        }
        source
    }
}

/// `RANDOM_PROGRAMS=1000 cargo test` checks more of them.
#[test]
fn random_programs_with_float() {
    let count = std::env::var("RANDOM_PROGRAMS").map_or(24, |count| count.parse().unwrap());
    let panics = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let panics = &panics;
            scope.spawn(move || {
                for i in (thread..count).step_by(4) {
                    let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1) << 32);
                    for _ in 0..10 {
                        random.below(2);
                    }
                    let source = random.program();
                    let (code, ..) = same(&format!("random_{thread}"), &source);
                    if code == Some(1) {
                        panics.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let panics = panics.into_inner();
    assert!(panics * 2 > count, "only {panics} of {count} panic");
}
