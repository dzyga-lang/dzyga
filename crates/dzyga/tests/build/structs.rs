//! Structs.

use super::floats::Random;
use super::*;

const POINT: &str = "struct Point\n  x : Float = 0\n  y : Float = 0\n  def move(dx : Float)\n    \
    x += dx\n  end\n  def sum : Float\n    x + y\n  end\nend\n\
    struct Line\n  from : Point\n  to : Point\n  def shift\n    from.move(1)\n  end\n  \
    def twice\n    shift\n    shift\n  end\nend\n\
    def make : Point\n  Point.new(x: 1)\nend\n\
    def make_line : Line\n  Line.new(from: make, to: make)\nend\n\
    ORIGIN = Point.new(x: 1)\nBORDER = make_line\n";

/// `place` is counted from the line after the common code.
#[track_caller]
fn struct_error(name: &str, code: &str, place: &str, text: &str) {
    let (line, column) = place.split_once(':').unwrap();
    let line = line.parse::<usize>().unwrap() + POINT.lines().count();
    let place = format!("{line}:{column}");
    check_errors(name, &format!("{POINT}{code}"), &[(&*place, text)]);
}

#[test]
fn copy_of_a_struct_cannot_be_changed() {
    let copy = "it is a copy, the change would be lost";
    struct_error("copy_field", "make().x = 5", "1:1", copy);
    struct_error("copy_method", "make().move(3)", "1:1", copy);
    struct_error("copy_deep", "make_line().twice", "1:1", copy);
    struct_error("copy_nested", "make_line().from.x = 5", "1:1", copy);
    struct_error("copy_with", "ORIGIN.with(x: 5).move(1)", "1:1", copy);
    let getter = "struct Box\n  from : Point\n  def from : Point\n    from\n  end\nend\n\
                  box = Box.new(from: make)\nbox.from.x = 5";
    struct_error("copy_getter", getter, "8:1", copy);
}

#[test]
fn constant_struct_cannot_be_changed() {
    let constant = "the struct is in constant";
    struct_error("constant_method", "ORIGIN.move(3)", "1:1", constant);
    struct_error("constant_nested", "BORDER.from.move(3)", "1:1", "`BORDER`");
    struct_error("constant_shift", "BORDER.twice", "1:1", "`BORDER`");
    let folder = save("constant_field", &format!("{POINT}BORDER.from.x = 5"));
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1), "{errors}");
    assert!(errors.contains("`BORDER`"), "{errors}");
}

/// The same changes stop `run` too, and in a dynamic file it is a `panic`.
#[test]
fn run_panics_when_a_copy_is_changed() {
    let sum = "struct Sum\n  x : Int\n  def +(o : Sum) : Sum\n    x += o.x\n    o\n  end\nend\n\
               s = Sum.new(x: 1)\nputs s + s";
    for (i, code) in [
        "make().x = 5",
        "make().move(3)",
        "ORIGIN.move(3)",
        "BORDER.from.x = 5",
        sum,
    ]
    .into_iter()
    .enumerate()
    {
        for (kind, first, is_panic) in [("ordinary", "", false), ("dynamic", "# dynamic\n", true)] {
            let folder = save(
                &format!("run_change_{kind}_{i}"),
                &format!("{first}{POINT}{code}"),
            );
            let (status, output, errors) = dzyga(&folder, &["run", "a.dzg"]);
            assert_eq!((status, &*output), (Some(1), ""), "{code}: {errors}");
            assert_eq!(errors.contains("Error: "), is_panic, "{code}: {errors}");
        }
    }
}

#[test]
fn copies_and_constants_can_be_read() {
    let code = "puts make().x, make().sum, ORIGIN.sum, ORIGIN.with(x: 5), ORIGIN\n\
                puts make_line().from.sum, BORDER.to.x";
    assert_eq!(
        same_done("read_copy", &format!("{POINT}{code}")),
        "1.0\n1.0\n1.0\nPoint(x: 5.0, y: 0.0)\nPoint(x: 1.0, y: 0.0)\n1.0\n1.0\n"
    );
}

/// A dynamic file panics only when it gets to the change.
#[test]
fn change_under_a_condition() {
    let source = "struct Point\n  x : Int\n  def move(dx : Int)\n    if false\n      x += dx\n    \
                  end\n  end\nend\ndef make : Point\n  Point.new(x: 1)\nend\nmake().move(3)\nputs 1";
    check_errors("change_condition", source, &[("12:1", "it is a copy")]);
    let folder = save("change_condition_run", source);
    let (status, output, errors) = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!((status, &*output), (Some(1), ""));
    assert!(errors.starts_with("a.dzg:12:1: ") && errors.contains("copy"));
    let folder = save("change_condition_dynamic", &format!("# dynamic\n{source}"));
    assert_eq!(dzyga(&folder, &["run", "a.dzg"]), done("1\n"));
}

#[test]
fn operator_cannot_change_its_struct() {
    let sum = "struct Sum\n  x : Int\n  def +(other : Sum) : Sum\n    x += other.x\n    \
               Sum.new(x: x)\n  end\nend\ns = Sum.new(x: 1)\n";
    // Nobody has to call it.
    check_errors("operator_unused", sum, &[("4:5", "`+` works with a copy")]);
    check_errors(
        "operator_change",
        &format!("{sum}puts s + s"),
        &[("4:5", "`+` works with a copy")],
    );
}

#[test]
fn structs_that_are_not_supported() {
    for (i, (ty, value)) in [
        ("Hash(Int, Int)", "{1 => 2}"),
        ("Array(Hash(Int, Int))", "[]"),
        ("nil", "nil"),
    ]
    .into_iter()
    .enumerate()
    {
        let source =
            format!("struct Point\n  a : Int = 0\n  b : {ty}\nend\nq = Point.new(b: {value})");
        let folder = save(&format!("field_type_{i}"), &source);
        let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
        assert_eq!(code, Some(1), "{errors}");
        let expected = format!("a.dzg:3:7: not supported yet: type `{ty}`");
        assert!(errors.contains(&expected), "{errors}");
    }

    let setter = "struct Point\n  x : Int = 0\n  def x=(value : Int)\n    x = value\n  end\nend\n";
    check_errors(
        "own_setter",
        &format!("{setter}p = Point.new\np.x = 5"),
        &[
            ("7:5", "own setter `x=` of struct `Point`"),
            ("8:1", "own setter `x=`"),
        ],
    );
    let plain = "struct Point\n  x : Int = 0\nend\np = Point.new\n";
    check_errors(
        "struct_hash",
        &format!("{plain}puts p.hash"),
        &[("5:6", "method `hash`")],
    );
}

#[test]
fn nil_parameter_is_not_supported() {
    check_errors(
        "nil_parameter",
        "def f(x : nil)\n  puts 1\nend\nf(nil)",
        &[("1:11", "type `nil`")],
    );
}

const RANDOM_STRUCTS: &str = "\
struct P
  x : Float = 0
  y : Float = x + 1
  n : Int = 2
  b : Bool = true
  private code : Int = 7
  def move(dx : Float, dn : Int = n + 1) : Int
    x += dx
    n += dn
    n
  end
  def bump
    move(1)
    code += 1
  end
  def sum : Float
    x + y
  end
  def mixed(k : Int, f : Float = x * 2, g : Float = f + k) : Float
    f * k - g
  end
  def secret : Int
    code
  end
  def +(o : P) : P
    P.new(x: x + o.x, y: y - o.y, n: n + o.n)
  end
  def *(k : Float) : P
    self.with(x: x * k, b: !b)
  end
  def <=>(o : P) : Int
    x <=> o.x
  end
  def [](i : Int) : Float
    i == 0 ? x : y
  end
  def []=(i : Int, value : Float)
    if i == 0
      x = value
    else
      y = value
    end
  end
  def <<(k : Int) : Int
    n += k
    n
  end
end
struct Q
  w : Float = 1
  z : Int = 0
  def ==(o : Q) : Bool
    puts \"eq\"
    w == o.w
  end
  def hash : Int
    z
  end
end
struct L
  from : P
  to : P = from
  q : Q = Q.new
  k : Int = 3
  def shift(d : Float) : P
    from.move(d)
    to = from
    to.bump
    to
  end
  def turned : L
    L.new(from: to, to: from, k: k)
  end
  def reset(p : P) : Float
    from = p
    from.sum
  end
end
struct B
  l : L
  r : L = l.turned
  p : P = r.from + l.to
  c : Int = 0
  def fix(d : Float)
    l.from.x += d
    r.shift(d)
    c += p << 2
  end
  def pick(left : Bool) : L
    left ? l : r
  end
  def grown(p : P) : B
    self.with(p: p, c: c + 1)
  end
end
CP = P.new(x: 1.5, n: 4)
CL = L.new(from: CP, to: P.new)
CB = B.new(l: CL)
";

/// Random programs with structs. Only a variable, a parameter or their field is changed.
struct RandomStructs {
    random: Random,
    names: usize,
    /// Variables with their types.
    vars: Vec<(String, &'static str)>,
    /// Functions written so far: the type of the result.
    functions: Vec<&'static str>,
}

impl RandomStructs {
    fn var(&mut self, ty: &str) -> Option<String> {
        let vars = self.vars.iter().filter(|(_, of)| *of == ty);
        let vars: Vec<String> = vars.map(|(name, _)| name.clone()).collect();
        if vars.is_empty() {
            return None;
        }
        Some(vars[self.random.below(vars.len())].clone())
    }

    /// Something that can be changed.
    fn place(&mut self, ty: &str) -> Option<String> {
        let nested = self.random.below(2) == 0;
        match ty {
            "P" if nested => {
                if self.random.below(3) == 0 {
                    return Some(format!("{}.p", self.var("B")?));
                }
                let field = self.random.pick(&["from", "to"]).to_string();
                Some(format!("{}.{field}", self.place("L")?))
            }
            "L" if nested => {
                let field = self.random.pick(&["l", "r"]).to_string();
                Some(format!("{}.{field}", self.var("B")?))
            }
            ty => self.var(ty),
        }
    }

    /// A place or a constant.
    fn source(&mut self, ty: &str) -> String {
        if self.random.below(6) > 0
            && let Some(place) = self.place(ty)
        {
            return place;
        }
        match ty {
            "P" => self.random.pick(&["CP", "CL.from", "CB.r.to"]).into(),
            "L" => self.random.pick(&["CL", "CB.l"]).into(),
            _ => "CB".into(),
        }
    }

    fn simple(&mut self, ty: &str) -> String {
        if self.random.below(4) > 0
            && let Some(var) = self.var(ty)
        {
            return var;
        }
        match ty {
            "Int" => self.random.pick(&["0", "1", "-3", "7", "40"]).into(),
            "Float" => self.random.pick(&["0.5", "-1.25", "3.0", "1e300"]).into(),
            "Bool" => self.random.pick(&["true", "false"]).into(),
            ty => self.source(ty),
        }
    }

    fn expr(&mut self, ty: &'static str, depth: usize) -> String {
        if depth == 0 {
            return self.simple(ty);
        }
        let depth = depth - 1;
        let called: Vec<usize> = (0..self.functions.len())
            .filter(|id| self.functions[*id] == ty)
            .collect();
        if !called.is_empty() && self.random.below(5) == 0 {
            let id = called[self.random.below(called.len())];
            return self.call(id, depth);
        }
        if self.random.below(9) == 0 {
            let condition = self.expr("Bool", depth);
            let (yes, no) = (self.expr(ty, depth), self.expr(ty, depth));
            return format!("({condition} ? {yes} : {no})");
        }
        let case = self.random.below(8);
        let mut new = |ty| self.expr(ty, depth);
        match (ty, case) {
            ("Int", 0) => format!("({} + {})", new("Int"), new("Int")),
            ("Int", 1) => format!("({} * {})", new("Int"), new("Int")),
            ("Int", 2) => format!("({} <=> {})", new("P"), new("P")),
            ("Int", 3) => format!("{}.secret", self.source("P")),
            ("Int", 4) => format!("{}.n", self.source("P")),
            ("Int", 5) => format!("{}.k", self.source("L")),
            ("Int", 6) => format!("{}.c", self.source("B")),
            ("Float", 0) => format!("({} + {})", new("Float"), new("Float")),
            ("Float", 1) => format!("({} * {})", new("Float"), new("Float")),
            ("Float", 2) => format!("({} / {})", new("Float"), new("Float")),
            ("Float", 3) => {
                let args = format!("({}, f: {})", new("Int"), new("Float"));
                format!("{}.mixed{args}", self.source("P"))
            }
            ("Float", 4) => {
                let arg = new("Int");
                format!("{}.mixed({arg})", self.source("P"))
            }
            ("Float", 5) => {
                let index = new("Int");
                format!("{}[{index}]", self.source("P"))
            }
            ("Float", 6) => format!("{}.sum", self.source("P")),
            ("Float", _) => format!("{}.x", self.source("P")),
            ("Bool", 0) => format!("({} == {})", new("P"), new("P")),
            ("Bool", 1) => format!("({} != {})", new("L"), new("L")),
            ("Bool", 2) => format!("({} == {})", new("B"), new("B")),
            ("Bool", 3) => format!("({} < {})", new("P"), new("P")),
            ("Bool", 4) => format!("({} >= {})", new("P"), new("P")),
            ("Bool", 5) => format!("({} < {})", new("Int"), new("Int")),
            ("Bool", 6) => format!("{}.b", self.source("P")),
            ("P", 0) => format!("P.new(x: {}, n: {})", new("Float"), new("Int")),
            ("P", 1) => format!("P.new(y: {}, x: 2)", new("Float")),
            ("P", 2) => format!("({} + {})", new("P"), new("P")),
            ("P", 3) => format!("({} * {})", new("P"), new("Float")),
            ("P", 4) => {
                let args = format!("(y: {}, x: {})", new("Float"), new("Float"));
                format!("{}.with{args}", self.source("P"))
            }
            ("P", 5) => {
                let arg = new("Float");
                match self.place("L") {
                    Some(place) => format!("{place}.shift({arg})"),
                    None => format!("P.new(x: {arg})"),
                }
            }
            ("P", 6) => format!("{}.to", self.source("L")),
            ("L", 0) => format!("L.new(from: {}, to: {})", new("P"), new("P")),
            ("L", 1) => format!("L.new(from: {}, k: 5)", new("P")),
            ("L", 2) => {
                let args = format!("(to: {}, k: {})", new("P"), new("Int"));
                format!("{}.with{args}", self.source("L"))
            }
            ("L", 3) => format!("{}.turned", self.source("L")),
            ("L", 4) => {
                let arg = new("Bool");
                format!("{}.pick({arg})", self.source("B"))
            }
            ("B", 0) => format!("B.new(l: {})", new("L")),
            ("B", 1) => format!("B.new(l: {}, r: {})", new("L"), new("L")),
            ("B", 2) => {
                let arg = new("P");
                format!("{}.grown({arg})", self.source("B"))
            }
            ("B", 3) => {
                let arg = new("L");
                format!("{}.with(r: {arg})", self.source("B"))
            }
            (ty, _) => self.simple(ty),
        }
    }

    fn call(&mut self, id: usize, depth: usize) -> String {
        let args = ["P", "B", "Float"].map(|ty| self.expr(ty, depth));
        let default = self.random.below(2) == 0;
        let more = if default { "" } else { ", n: 5" };
        format!("f{id}({}{more})", args.join(", "))
    }

    fn name(&mut self) -> String {
        self.names += 1;
        format!("v{}", self.names)
    }

    fn any_type(&mut self) -> &'static str {
        ["Int", "Float", "Bool", "P", "P", "L", "B"][self.random.below(7)]
    }

    fn statements(&mut self, count: usize, indent: &str, text: &mut String) {
        for _ in 0..count {
            self.statement(indent, text);
        }
    }

    /// Variables from inside are not visible after `end`.
    fn body(&mut self, count: usize, indent: &str, text: &mut String) {
        let known = self.vars.len();
        self.statements(count, &format!("{indent}  "), text);
        self.vars.truncate(known);
    }

    fn statement(&mut self, indent: &str, text: &mut String) {
        let line = match self.random.below(13) {
            0..3 => {
                let ty = self.any_type();
                let value = self.expr(ty, 2);
                let name = self.name();
                self.vars.push((name.clone(), ty));
                format!("{name} = {value}")
            }
            3 => {
                let ty = self.any_type();
                let value = self.expr(ty, 2);
                match self.place(ty) {
                    Some(place) => format!("{place} = {value}"),
                    None => format!("puts({value})"),
                }
            }
            4 => {
                let value = self.expr("Float", 2);
                let op = self.random.pick(&["=", "+=", "*="]).to_string();
                match self.place("P") {
                    Some(place) => format!("{place}.x {op} {value}"),
                    None => format!("puts({value})"),
                }
            }
            5 => {
                let value = self.expr("Float", 1);
                let method = self.random.below(4);
                match self.place("P") {
                    Some(place) if method == 0 => format!("puts {place}.move({value})"),
                    Some(place) if method == 1 => format!("{place}.bump"),
                    Some(place) if method == 2 => format!("{place}[1] = {value}"),
                    Some(place) => format!("{place} << 3"),
                    None => format!("puts({value})"),
                }
            }
            6 => {
                let value = self.expr("P", 1);
                match self.place("L") {
                    Some(place) => format!("puts {place}.reset({value})"),
                    None => format!("puts({value})"),
                }
            }
            7 => match self.var("B") {
                Some(place) => format!("{place}.fix({})", self.simple("Float")),
                None => "puts CB".into(),
            },
            // The variable is replaced while the value is computed.
            8 => {
                let (Some(var), number) = (self.var("P"), self.simple("Float")) else {
                    return;
                };
                let (condition, new) = (self.expr("Bool", 1), self.expr("P", 1));
                let write = self.random.pick(&["x = ", "move("]).to_string();
                let end = if write == "move(" { ")" } else { "" };
                format!(
                    "{var}.{write}if {condition}\n{indent}  {var} = {new}\n{indent}  \
                     {number}\n{indent}else\n{indent}  2.5\n{indent}end{end}"
                )
            }
            9 => {
                let condition = self.expr("Bool", 2);
                writeln!(text, "{indent}if {condition}").unwrap();
                self.body(2, indent, text);
                writeln!(text, "{indent}else").unwrap();
                self.body(1, indent, text);
                "end".into()
            }
            10 => {
                let name = self.name();
                writeln!(text, "{indent}for {name} in 1..3").unwrap();
                self.body(2, indent, text);
                "end".into()
            }
            11 => {
                let (a, b) = (self.expr("P", 1), self.simple("L"));
                format!("puts \"#{{{a}}} and #{{{b}}}\"")
            }
            _ => {
                let ty = self.any_type();
                format!("puts({})", self.expr(ty, 2))
            }
        };
        writeln!(text, "{indent}{line}").unwrap();
    }

    fn function(&mut self, id: usize, text: &mut String) {
        let params = [("p", "P"), ("b", "B"), ("f", "Float"), ("n", "Int")];
        self.vars = params.map(|(name, ty)| (name.to_string(), ty)).to_vec();
        let result = self.any_type();
        let default = ["1", "p.n", "p.move(f)", "p << 1", "b.p.move(1)"];
        let default = self.random.pick(&default).to_string();
        writeln!(
            text,
            "def f{id}(p : P, b : B, f : Float, n : Int = {default}) : {result}"
        )
        .unwrap();
        self.statements(3, "  ", text);
        let value = self.expr(result, 2);
        writeln!(text, "  {value}\nend").unwrap();
        self.functions.push(result);
    }

    fn program(random: Random) -> String {
        let (vars, functions) = (Vec::new(), Vec::new());
        let mut new = Self {
            random,
            names: 0,
            vars,
            functions,
        };
        let mut text = RANDOM_STRUCTS.to_string();
        for id in 0..3 {
            new.function(id, &mut text);
        }
        new.vars.clear();
        text.push_str("a = P.new(x: 1)\nl = CL\nb = CB\n");
        let start = [("a", "P"), ("l", "L"), ("b", "B")];
        new.vars = start.map(|(name, ty)| (name.to_string(), ty)).to_vec();
        for _ in 0..8 {
            new.statement("", &mut text);
        }
        for (name, _) in &new.vars {
            writeln!(text, "puts {name}").unwrap();
        }
        text + "puts CP, CL, CB\n"
    }
}

/// `RANDOM_PROGRAMS=1000 cargo test` checks more of them.
#[test]
fn random_programs_with_structs() {
    let count = std::env::var("RANDOM_PROGRAMS").map_or(24, |count| count.parse().unwrap());
    let good = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let good = &good;
            scope.spawn(move || {
                for i in (thread..count).step_by(4) {
                    let mut random = Random(0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1) << 32);
                    for _ in 0..10 {
                        random.below(2);
                    }
                    let source = RandomStructs::program(random);
                    let (code, ..) = same(&format!("random_structs_{thread}"), &source);
                    if code == Some(0) {
                        good.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    let good = good.into_inner();
    assert!(good * 3 > count, "only {good} of {count} do not panic");
}

#[test]
fn copies_are_independent() {
    for count in [1, 16, 17, 40] {
        let source = wide(count)
            + "struct Box\n  w : Wide\nend\nORIGIN = Wide.new\n\
               def change(w : Wide) : Wide\n  w.a0 = 50\n  w.bump\n  w\nend\n\
               def same_one(w : Wide) : Wide\n  w\nend\n\
               w = Wide.new\nv = w\nw.a0 = 1\nputs v.a0, w.a0\n\
               box = Box.new(w: w)\nw.a0 = 2\nputs box.w.a0, w.a0\n\
               box.w.a0 = 3\nputs box.w.a0, w.a0\n\
               r = change(w)\nputs w.a0, r.a0\n\
               r = same_one(w)\nr.bump\nputs w.a0, r.a0\n\
               r = w.with(a0: 9)\nr.bump\nputs w.a0, r.a0\n\
               r = w + w\nr.bump\nputs w.a0, r.a0\n\
               p = ORIGIN\np.a0 = 5\nputs ORIGIN.a0, p.a0\n\
               other = box\nother.w = r\nother.w.bump\nputs box.w.a0, other.w.a0, r.a0\n\
               puts w == v, w == same_one(w), box == other\nputs w, box, ORIGIN";
        let output = same_done(&format!("copies_{count}"), &source);
        let expected =
            "0\n1\n1\n2\n3\n2\n2\n51\n2\n3\n2\n10\n2\n5\n0\n5\n3\n6\n5\nfalse\ntrue\nfalse\n";
        assert!(output.starts_with(expected), "{count}: {output}");
    }
}

#[test]
fn method_changes_its_struct_in_place() {
    let source = "def f(p : Point) : Float\n  p.move(5)\n  p.x\nend\n\
                  p = Point.new(x: 1)\np.move(2)\nputs p, f(p), p\n\
                  line = make_line\nline.from.move(3)\nputs line\nline.twice\nputs line";
    let output = same_done("in_place", &format!("{POINT}{source}"));
    assert!(output.starts_with("Point(x: 3.0, y: 0.0)\n8.0\nPoint(x: 3.0, y: 0.0)\n"));
    assert!(output.contains("from: Point(x: 6.0"), "{output}");
}

#[test]
fn order_with_structs() {
    for count in [2, 17] {
        let source = wide(count)
            + "def show(w : Wide, n : Int, v : Wide)\n  puts w.a0, n, v.a0\nend\n\
               w = Wide.new\nshow(w, w.bump, w)\n\
               def say(n : Int) : Int\n  puts n\n  n\nend\n\
               struct Pair\n  a : Int = say(1)\n  b : Int = say(2)\n  c : Int = say(a + b)\n  \
               def sum(x : Int, y : Int = say(x + a), z : Int = say(y)) : Int\n    x + y + z\n  \
               end\nend\n\
               pair = Pair.new(c: say(30), a: say(10))\nputs pair\nputs Pair.new\n\
               puts pair.sum(z: say(7), x: say(8))\nputs pair.sum(say(5))\n\
               puts pair.with(c: say(3), a: say(4))\n\
               pair.a = if pair.a == 10\n  pair.b = 100\n  pair.b + 1\nelse\n  0\nend\nputs pair\n\
               def late(w : Wide, n : Int = w.bump) : Int\n  w.a0 * 10 + n\nend\n\
               puts late(w), w.a0\nputs w.first + w.bump + w.first";
        same_done(&format!("struct_order_{count}"), &source);
    }
}

#[test]
fn write_goes_to_what_lies_there_now() {
    for count in [2, 17] {
        let new = "if true\n  p = Wide.new(a0: 0)\n  7\nelse\n  1\nend";
        let source = wide(count)
            + &format!(
                "struct Box\n  p : Wide\n  def put(n : Int) : Int\n    p.a0 = n\n    p.a0\n  end\n  \
                 def swap : Int\n    p = Wide.new(a0: 20)\n    7\n  end\nend\n\
                 p = Wide.new\nold = p\np.a0 = {new}\nputs p.a0, old.a0\n\
                 p.a0 += {new}\nputs p.a0\n\
                 def f(p : Wide) : Wide\n  p.a0 = {new}\n  p\nend\nputs f(p).a0, p.a0\n\
                 def g(p : Wide, n : Int = {new}) : Int\n  p.a0 * 10 + n\nend\nputs g(old), old.a0\n\
                 box = Box.new(p: p)\nbox.p.a0 = box.swap\nputs box.p.a0\nputs box.put(box.swap)\n"
            );
        same_done(&format!("replaced_{count}"), &source);
    }
}

#[test]
fn all_struct_operators() {
    for count in [1, 17] {
        let mut source = "struct Num\n  v : Int\n".to_string();
        for i in 1..count {
            writeln!(source, "  a{i} : Int = {i}").unwrap();
        }
        let ops = ["+", "-", "*", "/", "%"];
        for op in ops {
            let method = format!("  def {op}(o : Num) : Num\n    Num.new(v: v {op} o.v)\n  end\n");
            source += &method;
        }
        source += "  def <<(n : Int)\n    v += n\n  end\n  def ==(o : Num) : Bool\n    \
                   v == o.v\n  end\n  def hash : Int\n    v\n  end\n  def <=>(o : Num) : Int\n    \
                   (v <=> o.v) * 5\n  end\n  def [](i : Int, j : Int) : Int\n    v * i + j\n  end\n  \
                   def []=(i : Int, j : Int, value : Int)\n    v = value * i + j\n  end\nend\n\
                   a = Num.new(v: 13)\nb = Num.new(v: 4)\n";
        for op in ops {
            writeln!(source, "puts (a {op} b).v").unwrap();
        }
        for op in ["==", "!=", "<", "<=", ">", ">=", "<=>"] {
            writeln!(source, "puts a {op} b, b {op} a, a {op} a").unwrap();
        }
        source += "a << 3\nputs a\na += b\na *= b\na -= b\nputs a, b\nputs a[2, 3]\na[2, 3] = 5\n\
                   puts a\na[1, 0] += 10\nputs a";
        same_done(&format!("operators_{count}"), &source);
    }
}

#[test]
fn own_equality_inside() {
    let source = "struct In\n  v : Int\n  def ==(o : In) : Bool\n    puts \"eq\"\n    v == o.v\n  end\n  \
                  def hash : Int\n    v\n  end\nend\n\
                  struct Out\n  a : Int = 1\n  i : In\n  j : In\n  b : Float = 1\nend\n\
                  i = In.new(v: 1)\nk = In.new(v: 2)\no = Out.new(i: i, j: i)\n\
                  puts o == o, o != o\nputs o == o.with(a: 2)\nputs o == o.with(b: 2)\n\
                  puts o == o.with(i: k)\nputs o != o.with(j: k)";
    let output = same_done("own_equality", source);
    assert_eq!(
        output,
        "eq\neq\neq\neq\ntrue\nfalse\nfalse\neq\neq\nfalse\neq\nfalse\neq\neq\ntrue\n"
    );
}

#[test]
fn printing_structs() {
    let source = "module Shop\n  struct Size\n    x : Float\n  end\n  SMALL = Size.new(x: 1)\nend\n\
                  struct Empty\nend\nstruct Hidden\n  private a : Int = 1\nend\n\
                  struct All\n  private z : Int = 1\n  i : Int = -5\n  private s : Int = 2\n  \
                  f : Float = 1e300\n  b : Bool = true\n  \
                  size : Shop::Size = Shop::SMALL\n  e : Empty = Empty.new\nend\n\
                  p = All.new\nputs p, Empty.new, Hidden.new\nputs \"a #{p} b #{p.i}\"\n\
                  puts Shop::SMALL, Shop::Size.new(x: 2)\nputs Empty.new == Empty.new\n\
                  def f(e : Empty) : Empty\n  e\nend\nputs f(Empty.new)\npanic \"#{p}\"";
    let (code, output, _) = same("printing", source);
    assert_eq!(code, Some(1));
    assert!(
        output.starts_with(
            "All(i: -5, f: 1e300, b: true, size: Shop::Size(x: 1.0), e: Empty())\n\
             Empty()\nHidden()\n"
        ),
        "{output}"
    );
    assert!(output.contains("\nShop::Size(x: 1.0)\nShop::Size(x: 2.0)\ntrue\nEmpty()\n"));
}

#[test]
fn floats_in_structs() {
    let vec = "struct Vec\n  x : Float\n  y : Float\n  z : Float\n  \
               def *(k : Float) : Vec\n    Vec.new(x: x * k, y: y * k, z: z * k)\n  end\nend\n";
    let big = "v = Vec.new(x: 1.7e154, y: 1.7e154, z: 1.7e154)\nputs v * 1e154";
    same_done("struct_big", &format!("{vec}{big}"));
    let unused = "v = Vec.new(x: 1, y: 1e200, z: 1)\nw = v * 1e200\nputs 1";
    same_panic("struct_unused", &format!("{vec}{unused}"), "6:26", "");
    let write = "v = Vec.new(x: 1, y: 1e200, z: 1)\nv.x = v.y * 1e200\nputs v.x + 1";
    same_panic("struct_write", &format!("{vec}{write}"), "10:7", "");
}

#[test]
fn only_used_methods_are_compiled() {
    let source = "struct Point\n  x : Int\n  y : Int = 1\n  def title : String\n    \"p\"\n  end\n  \
                  def ==(o : Point) : Bool\n    x == o.x\n  end\n  def hash : Int\n    [x, y].hash\n  \
                  end\nend\nstruct Other\n  name : String\nend\n\
                  a = Point.new(x: 1)\nputs a == a.with(y: 5)";
    assert_eq!(same_done("unused_method", source), "true\n");
    for (code, place) in [
        (
            "def bad(n : Int = {1 => 2}.size) : Int\n    n\n  end",
            "3:21",
        ),
        ("def bad : Int\n    {1 => 2}.size\n  end", "4:5"),
    ] {
        let source = format!("struct Point\n  x : Int = 1\n  {code}\nend\nputs Point.new.bad");
        check_errors("bad_method", &source, &[(place, "a hash")]);
    }
    let operator = "struct Point\n  x : Int = {1 => 2}.size\n  def +(o : Point) : Point\n    \
                    puts({1 => 3})\n    o\n  end\nend\np = Point.new\np += p";
    let expected = [("2:13", "a hash"), ("4:10", "a hash")];
    check_errors("bad_operator", operator, &expected);
}

/// Methods get their own struct as an argument, for both ways to pass it.
#[test]
fn struct_is_its_own_argument() {
    for count in [2, 20] {
        let source = wide(count)
            + "struct Pair\n  w : Wide\n  v : Wide\n  def mix(o : Wide, k : Wide = o) : Wide\n    \
               w.a0 += 1\n    w.a0 += o.a0\n    o.a0 = 8\n    k.a0 += 9\n    puts w.a0, o.a0, k.a0\n    \
               w\n  end\n  def all(p : Pair) : Int\n    w.a0 = 50\n    p.w.a0 * 100 + w.a0\n  end\nend\n\
               p = Pair.new(w: Wide.new(a0: 1), v: Wide.new(a0: 2))\n\
               puts p.mix(p.w), p\np.w = p.mix(p.w, p.w)\nputs p\np.v = p.mix(p.v)\nputs p\n\
               puts p.all(p), p";
        same_done(&format!("own_argument_{count}"), &source);
    }
}

/// Forty levels of two empty structs each: a trillion of them, but no numbers.
#[test]
fn many_empty_structs() {
    let mut source = "struct E0\nend\n".to_string();
    for i in 1..=40 {
        let inner = format!("E{0} = E{0}.new", i - 1);
        writeln!(source, "struct E{i}\n  a : {inner}\n  b : {inner}\nend").unwrap();
    }
    source += "struct Last\n  n : Int\n  e : E40\nend\n\
               def f(last : Last) : Last\n  last\nend\n\
               def g(e : E40) : Int\n  f(Last.new(n: 1, e: e)).n\nend\n\
               puts 1\nputs g(E40.new) if 1 > 2";
    assert_eq!(same_done("many_empty", &source), "1\n");
}

/// Values that never appear, structs from conditions and loops, class methods.
#[test]
fn odd_programs_with_structs() {
    for (i, code) in [
        "p = Point.new(x: panic(\"a\"))",
        "p = make\np.x = panic(\"a\")",
        "p = make\np.move(panic(\"a\"))",
        "p = make.with(x: panic(\"a\"))",
        "puts make == panic(\"a\")",
        "def f : Point\n  panic \"a\"\nend\nputs f().x",
        "def f : Point\n  panic \"a\"\nend\nputs 1 if f() == f()",
        "p = if ORIGIN.x > 0 then make else ORIGIN end\nputs p\nputs (p.x > 5 ? p : ORIGIN)",
        "for i in 1..3\n  p = Point.new(x: i.to_f)\n  p.move(1)\n  puts p\nend",
        "p = make\nwhile p.x < 5\n  p.move(1)\n  next if p.x == 3\n  puts p\nend",
        "make\nmake.sum\np = make\np\np.x = 5\nputs p.x.abs, p.x.to_i",
        "struct C\n  a : Int\n  def self.one : C\n    new(a: 1)\n  end\n  def self.two : C\n    \
         one\n  end\nend\nputs C.two, C.one == C.two",
        "def f(p : Point, n : Int) : Point\n  return p if n == 0\n  p.move(1)\n  f(p, n - 1)\nend\n\
         puts f(ORIGIN, 50), ORIGIN",
        "l = make_line\nl.from = l.to\nl.to.x = 9\nl.from = l.from\nputs l\nl = l\nputs l",
        "struct Deep\n  l : Line\n  m : Line\nend\nd = Deep.new(l: BORDER, m: make_line)\n\
         d.l.from.x += 4\nd.m.shift\nputs d, BORDER, d.l == d.m",
    ]
    .into_iter()
    .enumerate()
    {
        same(&format!("odd_struct_{i}"), &format!("{POINT}{code}"));
    }
}

/// Every way to call takes as much of the call limit as in the interpreter.
#[test]
fn depth_of_struct_calls() {
    let source = "struct In\n  v : Int = 0\n  def ==(o : In) : Bool\n    true\n  end\n  \
                  def hash : Int\n    v\n  end\nend\n\
                  struct Point\n  x : Int = one()\n  i : In = In.new\n  def get : Int\n    x\n  end\n  \
                  def more(n : Int = one()) : Int\n    n\n  end\n  def plain(n : Int = 1) : Int\n    \
                  n\n  end\n  def +(o : Point) : Int\n    1\n  end\n  def <=>(o : Point) : Int\n    \
                  0\n  end\n  def [](i : Int) : Int\n    i\n  end\n  def []=(i : Int, n : Int)\n    \
                  x = n\n  end\n  def <<(n : Int)\n    x = n\n  end\nend\n\
                  def one : Int\n  1\nend\nP = Point.new\n";
    let calls = [
        "P.get",
        "P.plain",
        "P.more",
        "Point.new.x",
        "Point.new(x: 1).x",
        "P.with(x: 2).x",
        "P + P",
        "P <=> P",
        "P < P ? 1 : 2",
        "P[0]",
        "P == P ? 1 : 2",
        "P.i == P.i ? 1 : 2",
    ];
    std::thread::scope(|scope| {
        for (i, call) in calls.into_iter().enumerate() {
            scope.spawn(move || {
                let mut codes = Vec::new();
                for depth in 9994..=9999 {
                    let run = format!(
                        "def f(n : Int) : Int\n  return {call} if n == 0\n  f(n - 1)\nend\nputs f({depth})"
                    );
                    let (code, ..) = same(&format!("depth_{i}"), &format!("{source}{run}"));
                    codes.push(code);
                }
                assert_eq!(codes[0], Some(0), "{call}");
                assert_eq!(codes[5], Some(1), "{call}");
            });
        }
    });
}

/// The field is an ordinary one. The built-in `hash` is not compiled yet.
#[test]
fn field_with_the_name_hash() {
    let page = "struct Page\n  hash : String\nend\n";
    let own = format!("{page}puts Page.new(hash: \"x\").hash\n");
    assert_eq!(same_done("field_hash", &own), "x\n");
    let any = "def any(x : T) : Int forall T\n  x.hash\nend\nputs any(Page.new(hash: \"x\"))\n";
    let text = "not supported yet: method `hash`";
    check_errors("field_hash_any", &format!("{page}{any}"), &[("5:3", text)]);
}

/// Only `B` has the field, and `run` reads it through `A` too.
#[test]
fn field_with_the_name_to_s_of_an_heir() {
    let classes = "class A\nend\nclass B < A\n  to_s : String = \"h\"\nend\nb = B.new\na : A = b\n";
    let own = format!("{classes}puts b.to_s, a, \"#{{b}}\"\n");
    let shown = "B(to_s: \"h\")";
    assert_eq!(
        same_done("field_to_s", &own),
        format!("h\n{shown}\n{shown}\n")
    );
    let text = "not supported yet: `to_s` of class `A`: it is a field in class `B`";
    let heir = format!("{classes}puts a.to_s\n");
    check_errors("field_to_s_heir", &heir, &[("8:6", text)]);
}

/// The author's rule: the type of `a.hash` is `Int`, whatever the heir has.
#[test]
fn field_with_the_name_hash_of_an_heir() {
    let source = "class A\nend\nclass B < A\n  hash : String = \"h\"\nend\na : A = B.new\n\
                  n : Int = a.hash\nputs n + 1\n";
    let text = "not supported yet: method `hash` of class `A`";
    check_errors("field_hash_heir", source, &[("7:11", text)]);
}
