//! Random correct programs for the interpreter: collections, objects, blocks, errors.
//!
//! Every program has a twin that must print the same: some of its values go through something that
//! changes nothing, like `[value][0]` or `->() { value }.call`.

use std::collections::BTreeSet;

use crate::rng::Rng;

#[derive(Clone, PartialEq, Debug)]
enum Ty {
    Int,
    Float,
    Bool,
    Str,
    /// `T?`
    Opt(Box<Ty>),
    Arr(Box<Ty>),
    Hash(Box<Ty>, Box<Ty>),
    Set(Box<Ty>),
    Pair(Box<Ty>, Box<Ty>),
    /// These are always the same, see `HEADER`.
    Point,
    Box,
    Shape,
    /// `Int -> Int`
    Fun,
}

impl Ty {
    fn text(&self) -> String {
        match self {
            Self::Int => "Int".into(),
            Self::Float => "Float".into(),
            Self::Bool => "Bool".into(),
            Self::Str => "String".into(),
            Self::Opt(of) => format!("{}?", of.text()),
            Self::Arr(of) => format!("Array({})", of.text()),
            Self::Hash(key, value) => format!("Hash({}, {})", key.text(), value.text()),
            Self::Set(of) => format!("Set({})", of.text()),
            Self::Pair(a, b) => format!("({}, {})", a.text(), b.text()),
            Self::Point => "Point".into(),
            Self::Box => "Box".into(),
            Self::Shape => "Shape".into(),
            Self::Fun => "(Int -> Int)".into(),
        }
    }

    fn is_small(&self) -> bool {
        matches!(self, Self::Int | Self::Float | Self::Bool)
    }
}

const HEADER: &str = "\
struct Point
  x : Int
  y : Int = 7

  def +(other : Point) : Point
    Point.new(x: x +% other.x, y: y +% other.y)
  end

  def <=>(other : Point) : Int
    x <=> other.x
  end

  def moved(by : Int) : Point
    self.with(x: x +% by)
  end
end

class Box
  value : Int
  writable note : String = \"-\"
  items : Array(Int) = []
  lazy twice : Int = value *% 2

  def add(n : Int = 1) : Int
    value = value +% n
    items << n
    value
  end

  def weight : Int
    items.size
  end
end

class BigBox < Box
  extra : Point = Point.new(x: 0)

  def weight : Int
    super + extra.y
  end
end

enum Shape
  empty
  circle(r : Int)
  named(name : String, at : Point)
end

error Small
  n : Int
end

error Large
  message : String = \"too large\"
end

def same(x : Int) : Int
  x
end

def risky(n : Int) : Int raises Small, Large
  raise Small.new(n: n) if n < 0
  raise Large.new if n > 9
  n
end

def area(shape : Shape) : Int
  in :empty then 0
  in :circle(r) if r > 5 then r
  in :circle(r)
    r *% r
  in :named(name, Point(x: 0, y:)) then name.size + y
  in :named(_, at) then at.x
end

def grade(n : Int) : String
  in ..0 then \"low\"
  in 1..9 then \"mid\"
  in x if x % 2 == 0 then \"even #{x}\"
  in _ then \"high\"
end

def twice(n : Int, &block : Int -> Int) : Int
  first = try block.call(n)
  try block.call(first)
end

def leave(limit : Int) : Int
  for k in 1..5
    begin
      return k if k == limit
      next if k == 2
      break if k > 3
    finally
      puts \"left #{k}\"
    end
  end
  -1
end
";

#[derive(Clone)]
struct Var {
    name: String,
    ty: Ty,
    fixed: bool,
}

/// A random function.
#[derive(Clone)]
struct Func {
    name: String,
    params: Vec<Ty>,
    result: Ty,
    raises: bool,
}

struct Gen<'a> {
    rng: Rng,
    funcs: Vec<Func>,
    /// What `return` gives if it is allowed here.
    result: Option<Ty>,
    /// Whether an error can go further from here.
    raises: bool,
    lines: Vec<String>,
    indent: usize,
    vars: Vec<Var>,
    names: usize,
    loops: usize,
    /// Inside a block or a lambda: `break`, `next` and `return` mean something else there.
    in_block: usize,
    /// Do not read collections: they would grow without limit in a loop.
    fresh: bool,
    /// The values of the twin that go through something else.
    twists: Twists<'a>,
    twist: usize,
    seed: u64,
}

/// Which values of a program are changed.
#[derive(Clone, Copy)]
pub enum Twists<'a> {
    None,
    All,
    Only(&'a BTreeSet<usize>),
}

/// The program and how many of its values can be changed.
pub fn generate(seed: u64, twists: Twists) -> (String, usize) {
    let mut generator = Gen {
        rng: Rng::new(seed),
        funcs: Vec::new(),
        result: None,
        raises: false,
        lines: HEADER.lines().map(String::from).collect(),
        indent: 0,
        vars: Vec::new(),
        names: 0,
        loops: 0,
        in_block: 0,
        fresh: false,
        twists,
        twist: 0,
        seed,
    };
    for _ in 0..generator.rng.below(4) {
        generator.function();
    }
    generator.block(12);
    for var in generator.vars.clone() {
        if var.ty != Ty::Fun {
            generator.line(&format!("puts({})", var.name));
        }
    }
    (generator.lines.join("\n") + "\n", generator.twist)
}

/// Whether `sort` works with these values.
fn has_order(ty: &Ty) -> bool {
    matches!(ty, Ty::Int | Ty::Str | Ty::Float | Ty::Point)
}

fn boxed(ty: Ty) -> Box<Ty> {
    Box::new(ty)
}

impl Gen<'_> {
    fn line(&mut self, text: &str) {
        let indent = "  ".repeat(self.indent);
        self.lines.push(format!("{indent}{text}"));
    }

    fn name(&mut self, start: &str) -> String {
        self.names += 1;
        format!("{start}{}", self.names)
    }

    /// The type of a key: everything here has `hash`.
    fn key(&mut self) -> Ty {
        match self.rng.below(7) {
            0 | 1 => Ty::Int,
            2 | 3 => Ty::Str,
            4 => Ty::Point,
            5 => Ty::Shape,
            _ => Ty::Pair(boxed(Ty::Int), boxed(Ty::Str)),
        }
    }

    fn ty(&mut self, depth: usize) -> Ty {
        if depth == 0 {
            let simple = [
                Ty::Int,
                Ty::Int,
                Ty::Float,
                Ty::Bool,
                Ty::Str,
                Ty::Point,
                Ty::Shape,
            ];
            return self.rng.pick(&simple).clone();
        }
        match self.rng.below(16) {
            0 | 1 => Ty::Arr(boxed(self.ty(depth - 1))),
            2 | 3 => Ty::Hash(boxed(self.key()), boxed(self.ty(depth - 1))),
            4 => Ty::Set(boxed(self.key())),
            5 => Ty::Pair(boxed(self.ty(depth - 1)), boxed(self.ty(depth - 1))),
            6 | 7 => Ty::Opt(boxed(self.ty(0))),
            8 | 9 => Ty::Box,
            10 => Ty::Fun,
            _ => self.ty(0),
        }
    }

    // Statements

    fn function(&mut self) {
        let name = self.name("g");
        let result = self.ty(1);
        let raises = self.rng.percent(50);
        let mut texts = Vec::new();
        let mut params = Vec::new();
        for _ in 0..self.rng.below(3) {
            let (name, ty) = (self.name("p"), self.ty(1));
            texts.push(format!("{name} : {}", ty.text()));
            params.push(ty.clone());
            let fixed = false;
            self.vars.push(Var { name, ty, fixed });
        }
        let texts = if texts.is_empty() {
            String::new()
        } else {
            format!("({})", texts.join(", "))
        };
        let tail = if raises { " raises Small, Large" } else { "" };
        self.line(&format!("def {name}{texts} : {}{tail}", result.text()));
        (self.result, self.raises) = (Some(result.clone()), raises);
        if raises {
            self.indent += 1;
            self.risky();
            self.indent -= 1;
        }
        let visible = self.vars.len();
        self.indent += 1;
        self.block(5);
        let value = self.expr(&result, 2);
        self.line(&value);
        self.indent -= 1;
        self.vars.truncate(visible);
        (self.result, self.raises) = (None, false);
        if self.rng.percent(40) {
            self.line("finally");
            self.line(&format!("  puts(\"end of {name}\")"));
        }
        self.line("end");
        self.vars.clear();
        self.funcs.push(Func {
            name,
            params,
            result,
            raises,
        });
    }

    /// A statement that can raise an error.
    fn risky(&mut self) {
        let (name, n) = (self.name("v"), self.expr(&Ty::Int, 1));
        self.line(&format!("{name} = try risky({n} % 14 - 2)"));
        let (ty, fixed) = (Ty::Int, false);
        self.vars.push(Var { name, ty, fixed });
    }

    /// A call of a random function. They do not call each other, so everything ends.
    fn call(&mut self, ty: &Ty, depth: usize) -> Option<String> {
        let fits = self.funcs.iter().filter(|func| func.result == *ty);
        let fits: Vec<Func> = fits.cloned().collect();
        if fits.is_empty() || self.result.is_some() || self.fresh {
            return None;
        }
        let func = self.rng.pick(&fits).clone();
        let args: Vec<String> = func.params.iter().map(|ty| self.expr(ty, depth)).collect();
        let call = format!("{}({})", func.name, args.join(", "));
        Some(if func.raises {
            format!("({call} rescue {})", self.expr(ty, 0))
        } else {
            call
        })
    }

    fn block(&mut self, count: usize) {
        for _ in 0..=self.rng.below(count) {
            self.statement();
        }
    }

    fn inside(&mut self, count: usize) {
        let visible = self.vars.len();
        self.indent += 1;
        self.block(count);
        self.indent -= 1;
        self.vars.truncate(visible);
    }

    fn statement(&mut self) {
        let nested = self.indent > 3;
        if self.raises && self.rng.percent(10) {
            return self.risky();
        }
        match self.rng.below(if nested { 11 } else { 21 }) {
            0..=2 => self.new_variable(),
            3 | 4 => self.change(),
            5 | 6 => self.puts(),
            7 | 8 => self.mutate(),
            9 => self.leave(),
            10 => self.unpack(),
            11 | 12 => self.condition(),
            13 | 14 => self.for_loop(),
            15 => self.while_loop(),
            16 | 17 => self.block_call(),
            18 | 19 => self.rescue(),
            _ => self.case(),
        }
    }

    fn new_variable(&mut self) {
        let ty = self.ty(2);
        let value = self.expr(&ty, 3);
        let name = self.name("v");
        // `[]` and `nil` say nothing about the type.
        let written = if ty.is_small() || ty == Ty::Str {
            String::new()
        } else {
            format!(" : {}", ty.text())
        };
        self.line(&format!("{name}{written} = {value}"));
        self.vars.push(Var {
            name,
            ty,
            fixed: false,
        });
    }

    fn change(&mut self) {
        let free: Vec<Var> = self.vars.iter().filter(|var| !var.fixed).cloned().collect();
        if free.is_empty() {
            return self.new_variable();
        }
        let Var { name, ty, .. } = self.rng.pick(&free).clone();
        self.fresh = !ty.is_small();
        let value = self.expr(&ty, 2);
        self.fresh = false;
        self.line(&format!("{name} = {value}"));
    }

    fn puts(&mut self) {
        let mut args = Vec::new();
        for _ in 0..=self.rng.below(3) {
            let ty = self.ty(2);
            if ty != Ty::Fun {
                args.push(self.expr(&ty, 3));
            }
        }
        self.line(&format!("puts({})", args.join(", ")));
    }

    /// Changes something inside a value.
    fn mutate(&mut self) {
        let fits = |var: &&Var| {
            matches!(
                var.ty,
                Ty::Arr(_) | Ty::Hash(..) | Ty::Set(_) | Ty::Point | Ty::Box
            ) && !var.fixed
        };
        let vars: Vec<Var> = self.vars.iter().filter(fits).cloned().collect();
        if vars.is_empty() {
            return self.new_variable();
        }
        let Var { name, ty, .. } = self.rng.pick(&vars).clone();
        self.fresh = true;
        let text = match &ty {
            Ty::Arr(of) => {
                let value = self.expr(of, 1);
                match self.rng.below(3) {
                    0 => format!("{name}[0] = {value} if {name}.size > 0"),
                    _ => format!("{name} << {value}"),
                }
            }
            Ty::Hash(key, value) => {
                let key = self.expr(key, 1);
                match self.rng.below(3) {
                    0 => format!("{name}.delete({key})"),
                    _ => format!("{name}[{key}] = {}", self.expr(value, 1)),
                }
            }
            Ty::Set(of) => {
                let value = self.expr(of, 1);
                match self.rng.below(3) {
                    0 => format!("{name}.delete({value})"),
                    _ => format!("{name} << {value}"),
                }
            }
            Ty::Point => format!("{name}.x = {}", self.expr(&Ty::Int, 1)),
            _ => match self.rng.below(3) {
                0 => format!("{name}.note = {}", self.expr(&Ty::Str, 1)),
                1 => format!("{name}.add"),
                _ => format!("{name}.add({})", self.expr(&Ty::Int, 1)),
            },
        };
        self.fresh = false;
        self.line(&text);
    }

    fn leave(&mut self) {
        if let Some(result) = self.result.clone()
            && self.rng.percent(50)
        {
            // From a block too: it leaves the function.
            let (value, condition) = (self.expr(&result, 1), self.expr(&Ty::Bool, 2));
            self.line(&format!("return {value} if {condition}"));
            return;
        }
        if self.loops == 0 || self.in_block > 0 {
            return self.puts();
        }
        let way = *self.rng.pick(&["break", "next"]);
        let condition = self.expr(&Ty::Bool, 2);
        self.line(&format!("{way} if {condition}"));
    }

    fn unpack(&mut self) {
        let (a, b) = (self.name("v"), self.name("v"));
        if self.rng.percent(50) {
            let (first, second) = (self.ty(1), self.ty(1));
            let ty = Ty::Pair(boxed(first.clone()), boxed(second.clone()));
            let value = self.expr(&ty, 2);
            self.line(&format!("{a}, {b} = {value}"));
            self.vars.push(Var {
                name: a,
                ty: first,
                fixed: false,
            });
            self.vars.push(Var {
                name: b,
                ty: second,
                fixed: false,
            });
            return;
        }
        let of = self.ty(0);
        let ty = Ty::Arr(boxed(of.clone()));
        let (first, rest) = (self.expr(&of, 1), self.expr(&ty, 2));
        self.line(&format!("{a}, *{b} = [{first}, *{rest}]"));
        self.vars.push(Var {
            name: a,
            ty: of,
            fixed: false,
        });
        self.vars.push(Var {
            name: b,
            ty,
            fixed: false,
        });
    }

    fn condition(&mut self) {
        let condition = self.expr(&Ty::Bool, 2);
        self.line(&format!("if {condition}"));
        self.inside(3);
        if self.rng.percent(50) {
            self.line("else");
            self.inside(3);
        }
        self.line("end");
    }

    fn for_loop(&mut self) {
        let name = self.name("i");
        let (head, vars) = match self.rng.below(4) {
            0 | 1 => {
                let last = self.rng.below(4);
                (format!("{name} in 1..{last}"), vec![(name, Ty::Int)])
            }
            2 => {
                let of = self.ty(0);
                let items = self.literal_array(&of);
                (format!("{name} in {items}"), vec![(name, of)])
            }
            _ => {
                let value = self.name("i");
                let (key, of) = (self.key(), self.ty(0));
                let (a, b) = (self.expr(&key, 1), self.expr(&of, 1));
                let head = format!("{name}, {value} in {{{a} => {b}}}");
                (head, vec![(name, key), (value, of)])
            }
        };
        self.line(&format!("for {head}"));
        let visible = self.vars.len();
        let vars = vars.into_iter();
        self.vars.extend(vars.map(|(name, ty)| Var {
            name,
            ty,
            fixed: true,
        }));
        self.loops += 1;
        let outside = std::mem::take(&mut self.in_block);
        self.inside(3);
        self.in_block = outside;
        self.loops -= 1;
        self.vars.truncate(visible);
        self.line("end");
    }

    fn while_loop(&mut self) {
        let name = self.name("w");
        self.line(&format!("{name} = 0"));
        self.vars.push(Var {
            name: name.clone(),
            ty: Ty::Int,
            fixed: true,
        });
        let raises = self.raises;
        if self.rng.percent(50) {
            self.line(&format!("while {name} < 3"));
            self.line(&format!("  {name} += 1"));
        } else {
            // `loop` is a method with a block, no errors leave it.
            self.raises = false;
            self.line("loop do");
            self.line(&format!("  {name} += 1"));
            self.line(&format!("  break if {name} > 3"));
        }
        self.loops += 1;
        let outside = std::mem::take(&mut self.in_block);
        self.inside(3);
        self.in_block = outside;
        self.loops -= 1;
        self.raises = raises;
        self.line("end");
    }

    /// `v = items.map do |x| ... end` on several lines.
    fn block_call(&mut self) {
        let (name, param) = (self.name("v"), self.name("b"));
        let of = self.ty(0);
        let items = self.literal_array(&of);
        let (method, last, ty) = match self.rng.below(8) {
            0 => ("map", Ty::Int, Ty::Arr(boxed(Ty::Int))),
            1 => ("select", Ty::Bool, Ty::Arr(boxed(of.clone()))),
            2 => ("reject", Ty::Bool, Ty::Arr(boxed(of.clone()))),
            3 => ("sort_by", Ty::Int, Ty::Arr(boxed(of.clone()))),
            4 => ("count", Ty::Bool, Ty::Int),
            5 => ("any?", Ty::Bool, Ty::Bool),
            _ => ("each", Ty::Int, Ty::Arr(boxed(of.clone()))),
        };
        // An error in the block interrupts the method too.
        let outside = self.raises;
        self.raises &= self.rng.percent(50);
        let word = if self.raises { "try " } else { "" };
        self.line(&format!("{name} = {word}{items}.{method} do |{param}|"));
        let visible = self.vars.len();
        self.vars.push(Var {
            name: param,
            ty: of,
            fixed: true,
        });
        self.in_block += 1;
        if self.raises {
            self.indent += 1;
            self.risky();
            self.indent -= 1;
        }
        self.inside(3);
        let value = self.expr(&last, 1);
        if self.rng.percent(30) {
            let (value, condition) = (self.expr(&last, 1), self.expr(&Ty::Bool, 1));
            self.line(&format!("  next {value} if {condition}"));
        }
        self.line(&format!("  {value}"));
        self.in_block -= 1;
        self.raises = outside;
        self.vars.truncate(visible);
        self.line("end");
        self.vars.push(Var {
            name,
            ty,
            fixed: false,
        });
    }

    fn rescue(&mut self) {
        let (name, error) = (self.name("v"), self.name("e"));
        self.line(&format!("{name} = begin"));
        let outside = std::mem::replace(&mut self.raises, true);
        self.inside(2);
        self.raises = outside;
        let n = self.expr(&Ty::Int, 1);
        self.line(&format!("  try risky({n} % 14 - 2)"));
        match self.rng.below(3) {
            0 => {
                self.line(&format!("rescue {error} : Small"));
                self.line(&format!("  {error}.n"));
                self.line("rescue Large");
            }
            1 => {
                self.line(&format!("rescue {error} : Error"));
                self.line(&format!("  puts({error}.message, {error})"));
            }
            _ => self.line("rescue Small, Large"),
        }
        self.inside(2);
        let value = self.expr(&Ty::Int, 1);
        self.line(&format!("  {value}"));
        if self.rng.percent(50) {
            self.line("finally");
            // `break` and `next` cannot leave `finally`.
            let loops = std::mem::take(&mut self.loops);
            let result = self.result.take();
            let raises = std::mem::replace(&mut self.raises, false);
            // Functions are not called from here if the code is inside one.
            let funcs = std::mem::take(&mut self.funcs);
            self.inside(2);
            (self.loops, self.result, self.raises) = (loops, result, raises);
            self.funcs = funcs;
        }
        self.line("end");
        self.vars.push(Var {
            name,
            ty: Ty::Int,
            fixed: false,
        });
    }

    fn case(&mut self) {
        let name = self.name("v");
        let ty = self.ty(0);
        let value = self.expr(&Ty::Int, 2);
        self.line(&format!("{name} = case {value} % 10"));
        for pattern in ["0", "1..3", "4", "_"] {
            let result = self.expr(&ty, 2);
            self.line(&format!("  in {pattern} then {result}"));
        }
        self.line("end");
        self.vars.push(Var {
            name,
            ty,
            fixed: false,
        });
    }

    // Values

    fn literal_array(&mut self, of: &Ty) -> String {
        let items: Vec<String> = (0..1 + self.rng.below(3))
            .map(|_| self.expr(of, 1))
            .collect();
        format!("[{}]", items.join(", "))
    }

    fn expr(&mut self, ty: &Ty, depth: usize) -> String {
        let value = self.plain(ty, depth);
        self.twisted(ty, value)
    }

    /// The same value, but in the twin it can go through something that changes nothing.
    fn twisted(&mut self, ty: &Ty, value: String) -> String {
        let id = self.twist;
        self.twist += 1;
        let mut rng = Rng::new(self.seed ^ (id as u64 + 1).wrapping_mul(0x1234_5678_9ABC_DEF1));
        let on = match self.twists {
            Twists::None => false,
            Twists::All => rng.percent(15),
            Twists::Only(ids) => ids.contains(&id),
        };
        // `Rng` must give the same after it in both cases.
        let mut rng = Rng::new(rng.next() ^ id as u64);
        if !on {
            return value;
        }
        let some = !matches!(ty, Ty::Opt(_));
        let own = format!("z{id}");
        let mut ways = vec![
            format!("(if true then {value} else panic(\"no\") end)"),
            format!("(true ? {value} : panic(\"no\"))"),
            format!("(false ? panic(\"no\") : {value})"),
            format!("[{value}][0]"),
            format!("[*[{value}]][0]"),
            format!("->() {{ {value} }}.call"),
            format!("->({own} : {}) {{ {own} }}.call({value})", ty.text()),
            format!("[{value}].map {{ |{own}| {own} }}[0]"),
            format!("[0].map {{ |{own}| {value} }}[0]"),
            format!("(begin {value} end)"),
        ];
        if some {
            ways.push(format!("[{value}].first!"));
            ways.push(format!("(({{0 => {value}}})[0] ?? panic(\"no\"))"));
            ways.push(format!("({value} ?? panic(\"no\"))"));
            ways.push(format!("(nil ?? {value})"));
        }
        match ty {
            Ty::Int => ways.extend([format!("same({value})"), format!("({value} +% 0)")]),
            Ty::Str => ways.push(format!("\"#{{{value}}}\"")),
            Ty::Bool => ways.extend([
                format!("({value} && true)"),
                format!("(false || {value})"),
                format!("(!!{value})"),
            ]),
            Ty::Point => ways.push(format!("{value}.with()")),
            _ => {}
        }
        rng.pick(&ways).clone()
    }

    fn variable(&mut self, ty: &Ty) -> Option<String> {
        if self.fresh && !ty.is_small() {
            return None;
        }
        let fits: Vec<&Var> = self.vars.iter().filter(|var| var.ty == *ty).collect();
        if fits.is_empty() {
            return None;
        }
        Some(self.rng.pick(&fits).name.clone())
    }

    fn plain(&mut self, ty: &Ty, depth: usize) -> String {
        if self.rng.percent(if depth == 0 { 80 } else { 30 })
            && let Some(name) = self.variable(ty)
        {
            return name;
        }
        if depth > 0 {
            let deeper = depth - 1;
            if self.rng.percent(12)
                && let Some(call) = self.call(ty, deeper)
            {
                return call;
            }
            match self.rng.below(16) {
                0 => {
                    let condition = self.expr(&Ty::Bool, deeper);
                    let (a, b) = (self.expr(ty, deeper), self.expr(ty, deeper));
                    return format!("({condition} ? {a} : {b})");
                }
                1 => {
                    let of = Ty::Opt(boxed(ty.clone()));
                    if !matches!(ty, Ty::Opt(_)) {
                        let (a, b) = (self.expr(&of, deeper), self.expr(ty, deeper));
                        return format!("({a} ?? {b})");
                    }
                }
                _ => {}
            }
        }
        let deeper = depth.saturating_sub(1);
        match ty {
            Ty::Int => self.int(depth),
            Ty::Float => self.float(depth),
            Ty::Bool => self.bool(depth),
            Ty::Str => self.string(depth),
            Ty::Opt(of) => match self.rng.below(4) {
                0 => "nil".into(),
                1 if depth > 0 => {
                    let items = self.expr(&Ty::Arr(of.clone()), deeper);
                    let ends: &[&str] = if has_order(of) {
                        &["first", "last", "max", "min"]
                    } else {
                        &["first", "last"]
                    };
                    format!("{items}.{}", self.rng.pick(ends))
                }
                2 if depth > 0 => {
                    let table = self.expr(&Ty::Hash(boxed(Ty::Int), of.clone()), deeper);
                    let key = self.expr(&Ty::Int, 0);
                    format!("({table})[{key}]")
                }
                _ => self.expr(of, deeper),
            },
            Ty::Arr(of) => self.array(of, depth),
            Ty::Hash(key, value) => {
                let mut pairs = Vec::new();
                for _ in 0..self.rng.below(3) {
                    let (key, value) = (self.expr(key, deeper), self.expr(value, deeper));
                    pairs.push(format!("{key} => {value}"));
                }
                format!("({{{}}})", pairs.join(", "))
            }
            Ty::Set(of) => {
                let count = self.rng.below(4);
                let mut items: Vec<String> = (0..count).map(|_| self.expr(of, deeper)).collect();
                if depth > 0 && self.rng.percent(20) {
                    items.push(format!("*{}", self.expr(&Ty::Arr(of.clone()), deeper)));
                }
                format!("Set[{}]", items.join(", "))
            }
            Ty::Pair(a, b) => {
                let (a, b) = (self.expr(a, deeper), self.expr(b, deeper));
                format!("({a}, {b})")
            }
            Ty::Point => {
                let x = self.expr(&Ty::Int, deeper);
                match self.rng.below(4) {
                    0 if depth > 0 => format!("{}.moved({x})", self.expr(ty, deeper)),
                    1 if depth > 0 => {
                        let (a, b) = (self.expr(ty, deeper), self.expr(ty, deeper));
                        format!("({a} + {b})")
                    }
                    2 => format!("Point.new(x: {x})"),
                    _ => format!("Point.new(x: {x}, y: {})", self.expr(&Ty::Int, deeper)),
                }
            }
            Ty::Box => {
                let value = self.expr(&Ty::Int, deeper);
                match self.rng.below(3) {
                    0 => format!("BigBox.new(value: {value})"),
                    1 => format!("Box.new(value: {value}, note: {})", self.expr(&Ty::Str, 0)),
                    _ => format!("Box.new(value: {value})"),
                }
            }
            Ty::Shape => match self.rng.below(3) {
                0 => "Shape.empty".into(),
                1 => format!("Shape.circle({})", self.expr(&Ty::Int, deeper)),
                _ => {
                    let (a, b) = (self.expr(&Ty::Str, deeper), self.expr(&Ty::Point, deeper));
                    format!("Shape.named({a}, {b})")
                }
            },
            Ty::Fun => {
                let name = self.name("a");
                let var = Var {
                    name: name.clone(),
                    ty: Ty::Int,
                    fixed: true,
                };
                self.vars.push(var);
                let value = self.expr(&Ty::Int, deeper);
                self.vars.pop();
                format!("->({name} : Int) {{ {value} }}")
            }
        }
    }

    /// A block on one line: the names of its parameters and its value.
    fn short_block(&mut self, params: &[&Ty], result: &Ty) -> String {
        let visible = self.vars.len();
        let names: Vec<String> = params.iter().map(|_| self.name("b")).collect();
        for (name, ty) in names.iter().zip(params) {
            let (name, ty) = (name.clone(), (*ty).clone());
            self.vars.push(Var {
                name,
                ty,
                fixed: true,
            });
        }
        let value = self.expr(result, 1);
        self.vars.truncate(visible);
        format!("{{ |{}| {value} }}", names.join(", "))
    }

    fn array(&mut self, of: &Ty, depth: usize) -> String {
        let ty = Ty::Arr(boxed(of.clone()));
        if depth == 0 {
            return self.literal_or_empty(of, 0);
        }
        let deeper = depth - 1;
        match self.rng.below(8) {
            0 => {
                let items = self.expr(&ty, deeper);
                let block = self.short_block(&[of], &Ty::Bool);
                format!("{items}.select {block}")
            }
            1 => {
                let from = self.ty(0);
                let items = self.expr(&Ty::Arr(boxed(from.clone())), deeper);
                let block = self.short_block(&[&from], of);
                format!("{items}.map {block}")
            }
            2 if has_order(of) => {
                format!("{}.sort", self.expr(&ty, deeper))
            }
            3 => {
                let items = self.expr(&ty, deeper);
                let part = self.rng.pick(&["0..1", "0...1", "..0", "0..", "5.."]);
                format!("({items})[{part}]")
            }
            4 => {
                let table = self.expr(&Ty::Hash(boxed(Ty::Int), boxed(of.clone())), deeper);
                format!("({table}).values")
            }
            5 => format!("[*{}, {}]", self.expr(&ty, deeper), self.expr(of, deeper)),
            _ => self.literal_or_empty(of, deeper),
        }
    }

    fn literal_or_empty(&mut self, of: &Ty, depth: usize) -> String {
        let items: Vec<String> = (0..self.rng.below(4))
            .map(|_| self.expr(of, depth))
            .collect();
        format!("[{}]", items.join(", "))
    }

    fn int(&mut self, depth: usize) -> String {
        if depth == 0 {
            return (self.rng.below(31) as i64 - 9).to_string();
        }
        let deeper = depth - 1;
        match self.rng.below(17) {
            0 | 1 => {
                let (a, b) = (self.expr(&Ty::Int, deeper), self.expr(&Ty::Int, deeper));
                let op = self.rng.pick(&["+%", "-%", "*%", "&", "|", "^", "<=>"]);
                format!("({a} {op} {b})")
            }
            2 => {
                let a = self.expr(&Ty::Int, deeper);
                format!(
                    "({a} {} {})",
                    self.rng.pick(&["/", "%"]),
                    self.rng.pick(&["3", "-7"])
                )
            }
            3 => {
                let ty = [Ty::Str, Ty::Arr(boxed(Ty::Int)), Ty::Set(boxed(Ty::Int))];
                let ty = self.rng.pick(&ty).clone();
                format!("{}.size", self.expr(&ty, deeper))
            }
            4 => format!(
                "{}.{}",
                self.expr(&Ty::Point, deeper),
                self.rng.pick(&["x", "y"])
            ),
            5 | 6 => {
                let object = self.expr(&Ty::Box, deeper);
                let what = self
                    .rng
                    .pick(&["value", "twice", "weight", "add", "add(2)"]);
                format!("{object}.{what}")
            }
            7 => format!("area({})", self.expr(&Ty::Shape, deeper)),
            8 => {
                let n = self.expr(&Ty::Int, deeper);
                let block = self.short_block(&[&Ty::Int], &Ty::Int);
                format!("(twice({n}) {block})")
            }
            9 => {
                let (n, or) = (self.expr(&Ty::Int, deeper), self.expr(&Ty::Int, deeper));
                format!("(risky({n}) rescue {or})")
            }
            10 | 11 => {
                let lambda = self.expr(&Ty::Fun, deeper);
                format!("({lambda}).call({})", self.expr(&Ty::Int, deeper))
            }
            12 => format!("leave({})", self.rng.below(7)),
            13 => format!(
                "({}.to_i ?? {})",
                self.expr(&Ty::Str, deeper),
                self.expr(&Ty::Int, 0)
            ),
            14 => {
                let ty = self.key();
                format!("({}.hash % 2 * 0)", self.expr(&ty, deeper))
            }
            15 => {
                let items = self.literal_array(&Ty::Int);
                let block = self.short_block(&[&Ty::Int], &Ty::Bool);
                let found = self.name("b");
                let test = format!("[{found}].select {block}.empty?");
                format!("[{items}.each {{ |{found}| break [5] if {test} }}][0].size")
            }
            _ => self.int(0),
        }
    }

    fn float(&mut self, depth: usize) -> String {
        if depth == 0 {
            return (*self
                .rng
                .pick(&["0.0", "-0.0", "0.5", "1.5", "-2.25", "1e20"]))
            .to_string();
        }
        let a = self.expr(&Ty::Float, depth - 1);
        match self.rng.below(4) {
            0 => format!("({a} + {})", self.expr(&Ty::Int, 0)),
            1 => format!("({a} / 3)"),
            2 => format!("(-{a})"),
            _ => format!("({}).to_f", self.expr(&Ty::Int, depth - 1)),
        }
    }

    fn bool(&mut self, depth: usize) -> String {
        if depth == 0 {
            return (*self.rng.pick(&["true", "false"])).to_string();
        }
        let deeper = depth - 1;
        match self.rng.below(8) {
            0..=2 => {
                let ty = self.ty(1);
                let ty = if matches!(ty, Ty::Fun | Ty::Box) {
                    Ty::Int
                } else {
                    ty
                };
                let (a, b) = (self.expr(&ty, deeper), self.expr(&ty, deeper));
                format!("({a} {} {b})", self.rng.pick(&["==", "!="]))
            }
            3 | 4 => {
                let ty = self.rng.pick(&[Ty::Int, Ty::Float, Ty::Str]).clone();
                let (a, b) = (self.expr(&ty, deeper), self.expr(&ty, deeper));
                format!("({a} {} {b})", self.rng.pick(&["<", "<=", ">", ">="]))
            }
            5 => {
                let (a, b) = (self.expr(&Ty::Bool, deeper), self.expr(&Ty::Bool, deeper));
                format!("({a} {} {b})", self.rng.pick(&["&&", "||"]))
            }
            6 => {
                let of = self.key();
                let set = self.expr(&Ty::Set(boxed(of.clone())), deeper);
                format!("{set}.include?({})", self.expr(&of, deeper))
            }
            _ => format!("(!{})", self.expr(&Ty::Bool, deeper)),
        }
    }

    fn string(&mut self, depth: usize) -> String {
        if depth == 0 {
            let texts = [
                "\"\"",
                "\"a\"",
                "\"é🦀\"",
                "\" b \"",
                "\"12\"",
                "\"\\n\\\"\"",
                "\"Z\"",
            ];
            return (*self.rng.pick(&texts)).to_string();
        }
        let deeper = depth - 1;
        match self.rng.below(6) {
            0 | 1 => {
                let ty = self.ty(1);
                let ty = if ty == Ty::Fun { Ty::Int } else { ty };
                let (a, b) = (self.expr(&ty, deeper), self.expr(&Ty::Str, deeper));
                format!("\"#{{{a}}}-#{{{b}}}\"")
            }
            2 => format!("grade({})", self.expr(&Ty::Int, deeper)),
            3 => {
                let method = self.rng.pick(&["strip", "downcase", "to_s"]);
                format!("{}.{method}", self.expr(&Ty::Str, deeper))
            }
            4 => format!("{}.note", self.expr(&Ty::Box, deeper)),
            _ => format!("({}).to_s", self.expr(&Ty::Int, deeper)),
        }
    }
}
