//! Random correct programs from everything `dzyga build` can compile. They always end: loops have
//! a counter, functions call only those written earlier or themselves with a smaller number.

use crate::rng::Rng;

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    Int,
    Float,
    Bool,
}

impl Ty {
    fn name(self) -> &'static str {
        match self {
            Self::Int => "Int",
            Self::Float => "Float",
            Self::Bool => "Bool",
        }
    }

    /// The field of `Cell` with such a type, and the end of `pick_...`.
    fn field(self) -> &'static str {
        match self {
            Self::Int => "i",
            Self::Float => "f",
            Self::Bool => "b",
        }
    }
}

/// Structs with fields that can be `nil`. The compiler does not remember checks of fields, so a
/// random program can read them in any order.
const PRELUDE: &str = "\
struct Cell
  i : Int? = nil
  f : Float? = nil
  b : Bool? = nil

  def move(n : Int?) : Int?
    old = i
    i = n
    f ??= 0.5
    old
  end
end
struct Pair
  at : Cell? = nil
  to : Cell = Cell.new

  def self.make(b : Bool, i : Int?) : Pair?
    b ? Pair.new(at: Cell.new(i: i)) : nil
  end
end
def pick_i(b : Bool, x : Int?) : Int?
  b ? x : nil
end
def pick_f(b : Bool, x : Float?) : Float?
  return x if b
end
def pick_b(b : Bool, x : Bool? = nil) : Bool?
  b ? x : nil
end";

/// Values of parts and branches with `in`. The functions print nothing, so contracts can use them.
const SHAPES: &str = "\
struct Spot
  x : Int = 0
  y : Float? = nil
end
enum Shape
  empty
  other
  num(i : Int, f : Float?)
  spot(at : Spot, b : Bool, tag : Symbol)
  pair(of : (Int, Float?), r : Range, more : Spot?)
end
struct Holder
  shape : Shape = :empty
  last : Shape? = nil
  of : (Shape, Int?) = (:other, nil)
end
def shape_i(s : Shape) : Int
  in :empty then 0
  in :num(0 | 1, nil) then 1
  in :num(-9..9, f) if f != nil then 2
  in :num(i, _) then i
  in :spot(Spot(x: 1.., y: nil), _, _) then 3
  in :spot(at, true, :a | :b) then at.x
  in :pair(of, r, _) if r.include?(first(of)) then first(of)
  in :pair(_, r, nil) if r == (1..3) then 5
  in _ then 6
end
def shape_f(s : Shape?) : Float
  in nil then -1.0
  in :num(_, f) then f ?? 0.25
  in :spot(at, _, _) then at.y ?? 0.75
  in :pair(of, _, Spot(y: 0..5)) then swap(of) == (nil, 1) ? 1.25 : 1.5
  in _ then 2.5
end
def shape_b(s : Shape, n : Int?) : Bool
  in :spot(_, b, _), _ then b
  in :other, nil then true
  in _, 1...5 then true
  in _, _ then false
end
def tag(b : Bool, n : Int) : Symbol
  in true, _ then :a
  in false, 0..3 then :b
  in _, _ then :c
end
def first(p : (Int, Float?)) : Int
  a, _ = p
  a
end
def swap(p : (Int, Float?)) : (Float?, Int)
  a, b = p
  (b, a)
end
def flat(b : Bool) : Shape
  b ? :empty : :other
end";

/// Generic code. It prints nothing, so contracts can use it.
const GENERICS: &str = "\
struct Box(T)
  value : T

  def get : T
    value
  end

  def put(other : T)
    value = other
  end

  def keep(b : Bool, other : U, last : U = other) : U forall U
    b ? other : last
  end
end
struct Two(A, B)
  left : A
  right : B

  def self.of(left : A, right : B) : Two(A, B)
    Two(A, B).new(left: left, right: right)
  end

  def swap : Two(B, A)
    Two(B, A).new(left: right, right: left)
  end
end
def choose(b : Bool, x : T, y : T = x) : T forall T
  b ? x : y
end
def alike(x : T, y : T) : Bool forall T
  x == y
end
def second(x : T, y : U) : U forall T, U
  Two(T, U).of(x, y).swap.left
end
def last_of(items : borrow Array(T), start : T) : T forall T
  found = start
  for item in items
    found = item
  end
  found
end
def maybe(b : Bool, x : T) : T? forall T
  b ? x : nil
end";

/// Functions and a method with blocks. They print nothing by themselves.
const BLOCKS: &str = "\
def run(n : Int, &block : Int -> T) : T forall T
  block.call(n)
end
def twice(n : Int, &block : Int -> nil) : nil
  block.call(n)
  block.call(n +% 1)
end
def over(items : borrow Array(Int), &block : Int -> nil) : nil
  items.each(&block)
  nil
end
def pick_first(items : borrow Array(Int), &block : Int -> Bool) : Int
  items.each { |item| return item if block.call(item) }
  -7
end
struct Step
  at : Int = 0

  def go(&block : (Int, Float) -> Int) : Int
    at = at +% 1
    found = block.call(at, 0.5)
    at = found % 100
    at
  end
end";

/// Strings in every place. Nothing here prints, except for the `to_s` of `Loud`.
const STRINGS: &str = "\
struct Named
  name : String = \"n\"
  note : String? = nil

  def full(end_with : String = name) : String
    \"#{name}#{note}#{end_with}\"
  end

  def rename(b : Bool, other : String) : Int
    note = b ? nil : name
    name = \"#{other}.\"
    name.size
  end
end
struct Loud
  text : String

  def to_s : String
    puts \"loud\"
    \"<#{text}>\"
  end
end
enum Word
  silent
  said(text : String, by : Named)
  loud(it : Loud?)
end
struct Holds(T)
  value : T
  pair : (String, T)
end
def cut(t : String, size : Int) : String
  t.size > size ? t[0...size] : t
end
def some_text(b : Bool, t : String) : String?
  return nil if b
  \"#{t}?\"
end
def grow(n : Int, t : String) : String
  return cut(t, 90) if n <= 0
  \"#{grow(n - 1, \"#{t}#{n}\")}#{n}\"
end
def word_text(w : Word) : String
  in :silent then \"\"
  in :said(\"a\" | \"b\", _) then \"ab\"
  in :said(t, by) if t == by.name then \"#{t}=\"
  in :said(t, by) then \"#{t}#{by.full}\"
  in :loud(nil) then \"none\"
  in _ then \"loud\"
end
def same(a : T, b : T) : Bool forall T
  a == b
end
def longest(items : borrow Array(String)) : String
  found = \"\"
  for item in items
    found = item if item.size > found.size
  end
  found
end";

/// Arrays with several owners. A program makes few arrays `kids`, or its output would be endless: a
/// nest can be in many others and in itself.
const NESTS: &str = "\
struct Nest
  n : Int
  items : Array(Int)
  names : Array(String)
  kids : Array(Nest)

  def grow(all : Array(Nest), m : Int) : Int
    before = n
    add_kid(all, self)
    n = n +% m
    items << before if items.size < 30
    all[0].n = all[0].n +% 1 if all.size > 0
    n
  end

  def look(all : Array(Nest), &block : Int -> nil) : Int
    block.call(n)
    all[0] = Nest.new(n: 7, items: [n], names: names, kids: all) if all.size > 0
    n
  end
end
struct Noisy
  n : Int
  log : Array(Int)

  def to_s : String
    log << n if log.size < 30
    \"~#{n}\"
  end

  def ==(other : Noisy) : Bool
    n == other.n
  end

  def hash : Int
    n
  end
end
enum Bunch
  none
  some(items : Array(Int), more : Array(Array(Int)))
end
SHARED = [1, 2, 3]
def add_kid(all : Array(Nest), kid : Nest) : nil
  all << kid if all.size < 3
  nil
end
def give(items : Array(Int)) : Array(Int)
  items << 1 if items.size < 30
  items
end
def pick_items(b : Bool, x : Array(Int), y : Array(Int)) : Array(Int)
  b ? x : y
end
def at(rows : Array(Array(Int)), n : Int) : Array(Int)
  return [n] if rows.empty?
  rows[(n % rows.size).abs]
end
def lend(from : borrow Array(Int), to : borrow mut Array(Int)) : Int
  sum = 0
  for n in from
    sum = sum +% n
    to << n if to.size < 30
  end
  sum
end
def total(*parts : Int) : Int
  sum = parts.size
  for n in parts
    sum = sum +% n
  end
  sum
end
def in_bunch(b : Bunch) : Array(Int)
  in :none then []
  in :some(items, more) if more.empty? then items
  in :some(_, more) then more[0]
end";

/// Classes whose heirs change methods, fields and the output, and an `enum` that contains itself. An
/// object can be its own friend.
const OBJECTS: &str = "\
class Animal
  writable n : Int = 1
  writable friend : Animal? = nil
  items : Array(Int) = []
  lazy size : Int = n +% items.size

  def voice(k : Int = n) : Int
    k +% items.size
  end

  def grow(k : Int) : Animal
    items << k if items.size < 9
    n = n +% voice(k)
    self
  end

  def info : String
    \"#{n}/#{voice}/#{size}\"
  end

  def +(other : Animal) : Int
    n +% other.voice(2)
  end
end
class Dog < Animal
  tail : Float = 0.5

  def n=(value : Int)
    super(value % 1000)
  end

  def voice(k : Int = n +% 1) : Int
    super(k) +% 1
  end

  def to_s : String
    items << n if items.size < 9
    \"dog #{n} #{tail} #{super}\"
  end
end
class Puppy < Dog
  old : Int

  def self.new(n : Int, old : Int = n % 7) : Puppy
    super(n: n, old: old, tail: 1.5)
  end

  def items : Array(Int)
    [old]
  end
end
class Safe < Animal
  private level : Int = 0
  invariant level < 20

  def voice(k : Int = 3) : Int
    level += (k % 3).abs
    k
  end

  def ==(other : Animal) : Bool
    n == other.n
  end

  def hash : Int
    n
  end
end
enum Tree
  leaf
  one(of : Animal?)
  two(left : Tree, right : Tree, n : Int)
end
def weight(t : Tree) : Int
  in :leaf then 0
  in :one(nil) then 1
  in :one(a) if a != nil then a.n
  in :two(left, :leaf, n) then weight(left) +% n
  in :two(left, right, _) then weight(left) +% weight(right)
  in _ then 2
end
def zoo(*all : Animal) : Array(Animal)
  all
end
def kind(a : Animal?) : Int
  case a
  in puppy : Puppy then puppy.old
  in dog : Dog then dog.voice
  in _ : Animal then 3
  in nil then 4
  end
end";

#[derive(Clone)]
struct Var {
    name: String,
    ty: Ty,
    /// The counter of a loop: only the loop changes it.
    fixed: bool,
}

struct Func {
    name: String,
    /// The type and whether there is a value by default.
    params: Vec<(String, Ty, bool)>,
    result: Option<Ty>,
    /// The first argument is how many times the function calls itself.
    recursive: bool,
    cost: usize,
}

/// How many steps a program or one function can take.
const MAIN_BUDGET: usize = 300_000;
const FUNCTION_BUDGET: usize = 3_000;

struct Gen {
    rng: Rng,
    lines: Vec<String>,
    indent: usize,
    vars: Vec<Var>,
    /// Variables of type `Pair` from `PRELUDE`.
    pairs: Vec<String>,
    /// Whether the program has `PRELUDE`.
    nils: bool,
    /// Variables of type `Shape` from `SHAPES`.
    shapes: Vec<String>,
    /// Whether the program has `SHAPES`.
    branches: bool,
    /// Variables with `Box(T)` from `GENERICS`.
    boxes: Vec<(String, Ty)>,
    /// Whether the program has `GENERICS`.
    generics: bool,
    /// Variables with `Array(Int)`.
    arrays: Vec<String>,
    /// Arrays that `over` reads now: its block cannot change them.
    read: Vec<String>,
    /// Whether the program has `BLOCKS`.
    blocks: bool,
    /// Variables with a `String`.
    texts: Vec<String>,
    /// Whether the program has `STRINGS`.
    strings: bool,
    /// Variables with `Array(Int)`, `Array(Array(Int))` and `Nest` that can have the same arrays.
    shared: Vec<String>,
    rows: Vec<String>,
    nests: Vec<String>,
    /// Whether the program has `NESTS`.
    owners: bool,
    /// Variables of types `Animal` and `Tree` from `OBJECTS`.
    animals: Vec<String>,
    trees: Vec<String>,
    /// Whether the program has `OBJECTS`.
    objects: bool,
    funcs: Vec<Func>,
    names: usize,
    /// Any numbers at all: such a program soon ends with a `panic`.
    wild: bool,
    result: Option<Ty>,
    in_func: bool,
    /// The condition of a contract: it can neither call functions that print nor stop the program.
    in_contract: bool,
    loops: usize,
    cost: usize,
    times: usize,
    budget: usize,
}

pub fn generate(rng: Rng) -> String {
    let mut generator = Gen {
        rng,
        lines: Vec::new(),
        indent: 0,
        vars: Vec::new(),
        pairs: Vec::new(),
        nils: false,
        shapes: Vec::new(),
        branches: false,
        boxes: Vec::new(),
        generics: false,
        arrays: Vec::new(),
        read: Vec::new(),
        blocks: false,
        texts: Vec::new(),
        strings: false,
        shared: Vec::new(),
        rows: Vec::new(),
        nests: Vec::new(),
        owners: false,
        animals: Vec::new(),
        trees: Vec::new(),
        objects: false,
        funcs: Vec::new(),
        names: 0,
        wild: false,
        result: None,
        in_func: false,
        in_contract: false,
        loops: 0,
        cost: 0,
        times: 1,
        budget: MAIN_BUDGET,
    };
    generator.program();
    generator.lines.join("\n") + "\n"
}

const TEXTS: &[&str] = &[
    "", " ", "a", "é", "🦀", "%d", "\\n", "\\t", "\\\"", "\\\\", "# ", "\\#{x}", "{", "'", "x = ",
];

const COMPARE: &[&str] = &["==", "!=", "<", "<=", ">", ">="];

impl Gen {
    fn program(&mut self) {
        self.wild = self.rng.percent(25);
        self.nils = self.rng.percent(60);
        if self.nils {
            self.line(PRELUDE);
        }
        self.branches = self.rng.percent(60);
        if self.branches {
            self.line(SHAPES);
        }
        self.generics = self.rng.percent(50);
        if self.generics {
            self.line(GENERICS);
        }
        self.blocks = self.rng.percent(60);
        if self.blocks {
            self.line(BLOCKS);
        }
        self.strings = self.rng.percent(60);
        if self.strings {
            self.line(STRINGS);
        }
        self.owners = self.rng.percent(60);
        if self.owners {
            self.line(NESTS);
        }
        self.objects = self.rng.percent(60);
        if self.objects {
            self.line(OBJECTS);
        }
        for _ in 0..self.rng.below(6) {
            self.function();
        }
        if self.rng.percent(20) {
            // Nobody calls it, so it does not matter that it cannot be compiled.
            self.line("def unused(names : Array(String)) : String?");
            self.line("  names.map { |name| \"#{name}!\" }.first");
            self.line("end");
            self.line("test \"numbers\" do");
            self.line("  assert [1, 2].size == 2");
            self.line("end");
        }
        self.block(6);
        // Calls can go above and below the function.
        if !self.funcs.is_empty() && self.rng.percent(30) {
            let func = self.rng.below(self.funcs.len());
            if let Some(call) = self.call(func, 1) {
                self.lines.insert(0, format!("puts {}", "\"first\""));
                if self.vars.is_empty() {
                    self.lines.insert(1, call);
                }
            }
        }
        let vars = self.vars.clone();
        for var in vars {
            self.line(&format!("puts {}", var.name));
        }
        for pair in self.pairs.clone() {
            self.line(&format!("puts {pair}"));
        }
        for shape in self.shapes.clone() {
            self.line(&format!("puts {shape}, [{shape}]"));
        }
        for (name, _) in self.boxes.clone() {
            self.line(&format!("puts {name}, {name}.get"));
        }
        for text in self.texts.clone() {
            self.line(&format!("puts {text}"));
        }
        for array in self.arrays.clone() {
            self.line(&format!("puts {array}, {array}.sort.first(3)"));
        }
        let objects = [&self.animals, &self.trees];
        let arrays = [&self.shared, &self.rows, &self.nests];
        for name in [
            arrays.map(Clone::clone).concat(),
            objects.map(Clone::clone).concat(),
        ]
        .concat()
        {
            self.line(&format!("puts {name}, \"#{{{name}}}\""));
        }
        if self.blocks && self.rng.percent(10) {
            let deep = *self
                .rng
                .pick(&["1999", "2499", "2500", "3332", "3333", "3334"]);
            let call = *self.rng.pick(&[
                "[n - 1].map { |x| 1 + sink(x) }.first ?? 0",
                "run(n - 1) { |x| 1 + sink(x) }",
                "[n - 1].reduce(1) { |sum, x| sum + sink(x) }",
                "[n - 1].count { |x| sink(x) >= 0 }",
                "[n - 1].sort_by { |x| sink(x) }.size",
            ]);
            self.line("def sink(n : Int) : Int");
            self.line("  return 0 if n <= 0");
            self.line(&format!("  {call}"));
            self.line("end");
            self.line(&format!("puts sink({deep})"));
        }
        if self.rng.percent(10) {
            let deep = *self
                .rng
                .pick(&["9998", "9999", "10000", "10001", "1000000"]);
            self.line("def deep(n : Int) : Int");
            self.line("  n == 0 ? 0 : 1 + deep(n - 1)");
            self.line("end");
            self.line(&format!("puts deep({deep})"));
        }
    }

    /// Without those hidden by the variable of a loop with the same name.
    fn visible(&self) -> impl Iterator<Item = &Var> {
        let hidden = |i: usize, name: &str| self.vars[i + 1..].iter().any(|var| var.name == name);
        let vars = self.vars.iter().enumerate();
        vars.filter(move |(i, var)| !hidden(*i, &var.name))
            .map(|(_, var)| var)
    }

    fn line(&mut self, text: &str) {
        let indent = "  ".repeat(self.indent);
        self.lines.push(format!("{indent}{text}"));
    }

    fn name(&mut self, start: &str) -> String {
        self.names += 1;
        format!("{start}{}", self.names)
    }

    fn ty(&mut self) -> Ty {
        *self.rng.pick(&[Ty::Int, Ty::Int, Ty::Float, Ty::Bool])
    }

    fn function(&mut self) {
        let recursive = self.rng.percent(25);
        let result = if recursive || self.rng.percent(80) {
            Some(self.ty())
        } else {
            None
        };
        let mut name = self.name("f");
        if result == Some(Ty::Bool) && self.rng.percent(50) {
            name.push('?');
        }
        let mut params = Vec::new();
        if recursive {
            params.push((self.name("n"), Ty::Int, false));
        }
        let mut texts = Vec::new();
        let outside = std::mem::take(&mut self.vars);
        let pairs = std::mem::take(&mut self.pairs);
        let shapes = std::mem::take(&mut self.shapes);
        let boxes = std::mem::take(&mut self.boxes);
        let arrays = std::mem::take(&mut self.arrays);
        let strings = std::mem::take(&mut self.texts);
        let owners = [&mut self.shared, &mut self.rows, &mut self.nests].map(std::mem::take);
        let objects = [&mut self.animals, &mut self.trees].map(std::mem::take);
        let mut optional = false;
        if recursive {
            texts.push(format!("{} : Int", params[0].0));
            let name = params[0].0.clone();
            self.vars.push(Var {
                name,
                ty: Ty::Int,
                fixed: true,
            });
        }
        (self.cost, self.times, self.budget) = (0, 1, FUNCTION_BUDGET);
        for _ in 0..self.rng.below(4) {
            let (name, ty) = (self.name("p"), self.ty());
            optional |= self.rng.percent(25);
            let mut text = format!("{name} : {}", ty.name());
            if optional {
                // Earlier parameters are visible here.
                let value = self.expr(ty, 1);
                text += &format!(" = {value}");
            }
            texts.push(text);
            params.push((name.clone(), ty, optional));
            self.vars.push(Var {
                name,
                ty,
                fixed: false,
            });
        }
        if self.nils && self.rng.percent(30) {
            // The arguments always have it.
            let name = self.name("q");
            texts.push(format!("{name} : Pair = Pair.new"));
            self.pairs.push(name);
        }
        if self.branches && self.rng.percent(30) {
            let (name, value) = (self.name("q"), self.shape(1));
            texts.push(format!("{name} : Shape = {value}"));
            self.shapes.push(name);
        }
        if self.objects && self.rng.percent(30) {
            let (name, value) = (self.name("q"), self.animal());
            texts.push(format!("{name} : Animal = {value}"));
            self.animals.push(name);
        }
        let head = match result {
            Some(ty) => format!("def {name}({}) : {}", texts.join(", "), ty.name()),
            None => format!("def {name}({})", texts.join(", ")),
        };
        self.line(&head.replace("()", ""));
        self.indent += 1;
        self.contracts(result);
        (self.in_func, self.result) = (true, result);
        if recursive {
            let ty = result.unwrap_or(Ty::Int);
            let stop = self.expr(ty, 1);
            self.line(&format!("return {stop} if {} <= 0", params[0].0));
        }
        self.block(3);
        if let Some(ty) = result {
            let last = if recursive {
                let mut args = vec![format!("{} - 1", params[0].0)];
                for (_, ty, _) in &params[1..] {
                    args.push(self.small(*ty, 1));
                }
                let call = format!("{name}({})", args.join(", "));
                let other = self.expr(ty, 1);
                match ty {
                    Ty::Int => format!("({call} +% {other}) % 10007"),
                    Ty::Float => format!("({call} + {other}) % 1000.5"),
                    Ty::Bool => format!("{call} != {other}"),
                }
            } else {
                self.expr(ty, 3)
            };
            self.line(&last);
        }
        self.indent -= 1;
        self.line("end");
        (self.in_func, self.result) = (false, None);
        let cost = 5 + self.cost;
        self.funcs.push(Func {
            name,
            params,
            result,
            recursive,
            cost,
        });
        self.vars = outside;
        self.pairs = pairs;
        self.shapes = shapes;
        self.boxes = boxes;
        self.arrays = arrays;
        self.texts = strings;
        [self.shared, self.rows, self.nests] = owners;
        [self.animals, self.trees] = objects;
        (self.cost, self.times, self.budget) = (0, 1, MAIN_BUDGET);
    }

    /// `requires` and `ensures` of a function. The variables are its parameters.
    fn contracts(&mut self, result: Option<Ty>) {
        self.in_contract = true;
        let params = self.vars.clone();
        for word in ["requires", "ensures"] {
            if !self.rng.percent(20) {
                continue;
            }
            if word == "ensures" {
                let old = |var: &Var| Var {
                    name: format!("old({})", var.name),
                    ..var.clone()
                };
                self.vars.extend(params.iter().map(old));
                self.vars.extend(result.map(|ty| Var {
                    name: "result".into(),
                    ty,
                    fixed: true,
                }));
            }
            let mut condition = self.expr(Ty::Bool, 2);
            // Most of them must be true, or the program would end too early.
            if self.rng.percent(85) {
                condition = format!("({condition} == {condition})");
            }
            self.line(&format!("{word} {condition}"));
        }
        self.vars = params;
        self.in_contract = false;
    }

    /// Statements in their own scope or directly in the file.
    fn block(&mut self, count: usize) {
        for _ in 0..=self.rng.below(count) {
            self.statement();
        }
    }

    fn inside(&mut self, count: usize) {
        let (visible, pairs) = (self.vars.len(), self.pairs.len());
        let shapes = self.shapes.len();
        let boxes = self.boxes.len();
        let arrays = self.arrays.len();
        let strings = self.texts.len();
        let owners = [self.shared.len(), self.rows.len(), self.nests.len()];
        let objects = [self.animals.len(), self.trees.len()];
        self.indent += 1;
        self.block(count);
        self.indent -= 1;
        self.vars.truncate(visible);
        self.pairs.truncate(pairs);
        self.shapes.truncate(shapes);
        self.boxes.truncate(boxes);
        self.arrays.truncate(arrays);
        self.texts.truncate(strings);
        self.shared.truncate(owners[0]);
        self.rows.truncate(owners[1]);
        self.nests.truncate(owners[2]);
        self.animals.truncate(objects[0]);
        self.trees.truncate(objects[1]);
    }

    fn statement(&mut self) {
        self.cost += self.times;
        let nested = self.indent > 4;
        if self.strings && self.rng.percent(25) {
            return self.with_string();
        }
        if self.owners && self.rng.percent(35) {
            return self.with_owners();
        }
        if self.objects && self.rng.percent(35) {
            return self.with_objects();
        }
        if self.nils && self.rng.percent(20) {
            return self.with_nil();
        }
        if self.branches && self.rng.percent(25) {
            return self.with_shape();
        }
        if self.generics && self.rng.percent(15) {
            return self.with_box();
        }
        if self.blocks && self.rng.percent(20) {
            return self.with_block(nested);
        }
        match self.rng.below(if nested { 9 } else { 16 }) {
            0..=2 => self.new_variable(),
            3 | 4 => self.change(),
            5 | 6 => self.puts(),
            7 => self.leave(),
            8 => self.call_statement(),
            9..=11 => self.condition(),
            12 | 13 => self.for_loop(),
            14 => self.while_loop(),
            _ => self.long_value(),
        }
    }

    /// A value of type `Shape`.
    fn shape(&mut self, depth: usize) -> String {
        if !self.shapes.is_empty() && self.rng.percent(40) {
            return self.rng.pick(&self.shapes).clone();
        }
        let ways = if depth == 0 { 2 } else { 6 };
        let deeper = depth.saturating_sub(1);
        match self.rng.below(ways) {
            0 => "Shape.empty".into(),
            1 => "Shape.other".into(),
            2 => {
                let (i, f) = (self.expr(Ty::Int, deeper), self.float_or_nil(deeper));
                format!("Shape.num({i}, {f})")
            }
            3 => {
                let (b, tag) = (self.expr(Ty::Bool, deeper), self.tag(deeper));
                format!("Shape.spot({}, {b}, {tag})", self.spot(deeper))
            }
            4 => {
                let (tuple, range) = (self.tuple(deeper), self.range(deeper));
                let more = if self.rng.percent(50) {
                    "nil".into()
                } else {
                    self.spot(deeper)
                };
                format!("Shape.pair({tuple}, {range}, {more})")
            }
            _ => format!("flat({})", self.expr(Ty::Bool, deeper)),
        }
    }

    fn spot(&mut self, depth: usize) -> String {
        let (x, y) = (self.expr(Ty::Int, depth), self.float_or_nil(depth));
        format!("Spot.new(x: {x}, y: {y})")
    }

    fn float_or_nil(&mut self, depth: usize) -> String {
        if self.rng.percent(40) {
            return "nil".into();
        }
        self.expr(Ty::Float, depth)
    }

    /// A value of type `(Int, Float?)`.
    fn tuple(&mut self, depth: usize) -> String {
        let (i, f) = (self.expr(Ty::Int, depth), self.float_or_nil(depth));
        format!("({i}, {f})")
    }

    fn tag(&mut self, depth: usize) -> String {
        if self.rng.percent(50) {
            return (*self.rng.pick(&[":a", ":b", ":c", ":empty"])).to_string();
        }
        let (b, n) = (self.expr(Ty::Bool, depth), self.expr(Ty::Int, depth));
        format!("tag({b}, {n})")
    }

    fn range(&mut self, depth: usize) -> String {
        let dots = *self.rng.pick(&["..", "..."]);
        let (start, end) = (self.expr(Ty::Int, depth), self.expr(Ty::Int, depth));
        match self.rng.below(5) {
            0 => format!("(({start}){dots})"),
            1 => format!("({dots}({end}))"),
            _ => format!("(({start}){dots}({end}))"),
        }
    }

    /// A value of type `ty` that comes from branches or parts.
    fn part_of_shape(&mut self, ty: Ty, depth: usize) -> String {
        match ty {
            Ty::Int => format!("shape_i({})", self.shape(depth)),
            Ty::Float if self.rng.percent(15) => "shape_f(nil)".into(),
            Ty::Float => format!("shape_f({})", self.shape(depth)),
            Ty::Bool => {
                let op = *self.rng.pick(&["==", "!="]);
                match self.rng.below(6) {
                    0 => {
                        let shape = self.shape(depth);
                        let number = if self.rng.percent(30) {
                            "nil".into()
                        } else {
                            self.expr(Ty::Int, depth)
                        };
                        format!("shape_b({shape}, {number})")
                    }
                    1 => format!("({} {op} {})", self.shape(depth), self.shape(depth)),
                    2 => {
                        let name = *self.rng.pick(&[":empty", ":other"]);
                        format!("({} {op} {name})", self.shape(depth))
                    }
                    3 => format!("({} {op} {})", self.tuple(depth), self.tuple(depth)),
                    4 => format!("({} {op} {})", self.tag(depth), self.tag(depth)),
                    _ => {
                        let (number, _) = self.number(depth);
                        format!("{}.include?({number})", self.range(depth))
                    }
                }
            }
        }
    }

    /// A statement with values from `SHAPES`.
    fn with_shape(&mut self) {
        if self.generics && self.rng.percent(25) {
            let (a, b) = (self.shape(1), self.shape(1));
            let (condition, tuple) = (self.expr(Ty::Bool, 1), self.tuple(1));
            let line = match self.rng.below(5) {
                0 => format!("puts choose({condition}, {a}, {b}), maybe({condition}, {tuple})"),
                1 => format!("puts Box(Shape).new(value: {a}), last_of([{a}, {b}], {b})"),
                2 => format!("puts Two((Int, Float?), Shape).of({tuple}, {a}).swap"),
                3 => format!("puts alike({a}, {b}), alike({tuple}, {tuple})"),
                _ => {
                    let range = self.range(1);
                    format!("puts second({a}, {range}), choose({condition}, {range})")
                }
            };
            return self.line(&line);
        }
        match self.rng.below(9) {
            0 | 1 => {
                let (name, value) = (self.name("e"), self.shape(2));
                self.line(&format!("{name} : Shape = {value}"));
                self.shapes.push(name);
            }
            2 if !self.shapes.is_empty() => {
                let name = self.rng.pick(&self.shapes).clone();
                let value = match self.rng.below(4) {
                    0 => ":other".into(),
                    _ => self.shape(2),
                };
                self.line(&format!("{name} = {value}"));
            }
            3 => {
                let (tuple, tag) = (self.tuple(2), self.tag(1));
                self.line(&format!("puts({tuple}, swap({tuple}), {tag}, [{tag}])"));
            }
            4 => {
                let (a, b, tuple) = (self.name("v"), self.name("m"), self.tuple(2));
                self.line(&format!("{a}, {b} = {tuple}"));
                self.line(&format!("puts {b}, {b} == {a}"));
                self.vars.push(Var {
                    name: a,
                    ty: Ty::Int,
                    fixed: false,
                });
            }
            5 => {
                let (name, start) = (self.name("r"), self.simple(Ty::Int));
                let start = if self.wild { start } else { "3".into() };
                let (count, dots) = (self.rng.below(5), self.rng.pick(&["..", "..."]));
                self.line(&format!("{name} = ({start}){dots}(({start}) +% {count})"));
                let item = self.name("i");
                self.line(&format!("puts {name}, {name}.size, {name}.sum"));
                self.line(&format!("for {item} in {name}"));
                let var = Var {
                    name: item,
                    ty: Ty::Int,
                    fixed: true,
                };
                self.body(count + 1, Some(var), None);
            }
            6 => {
                let (name, shape, last) = (self.name("h"), self.shape(1), self.shape(1));
                let number = self.rng.below(9);
                self.line(&format!(
                    "{name} = Holder.new(shape: {shape}, of: ({last}, {number}))"
                ));
                self.line(&format!("puts {name}, {name} == Holder.new, {name}.last"));
                self.line(&format!("{name}.last = {last}"));
                self.line(&format!("{name}.shape = :empty"));
                self.line(&format!("puts {name}, {name}.last == {name}.shape"));
            }
            _ => self.case(),
        }
    }

    /// `v = case ... end` with random branches.
    fn case(&mut self) {
        let (name, ty) = (self.name("v"), self.ty());
        let (value, of) = self.number(2);
        let shape = self.rng.percent(50).then(|| self.shape(1));
        let of_case = shape.as_ref().unwrap_or(&value);
        self.line(&format!("{name} = case {of_case}"));
        for _ in 0..self.rng.below(4) {
            let number = match self.rng.below(5) {
                1 => format!("{}..", self.literal(Ty::Int)),
                2 => format!("..{}", self.literal(Ty::Int)),
                3 => format!("{} | {}", self.literal(Ty::Int), self.literal(Ty::Int)),
                _ if of == Ty::Float => self.literal(Ty::Float),
                _ => self.literal(Ty::Int),
            };
            let pattern = *self.rng.pick(&[
                ":empty",
                ":empty | :other",
                ":num(_, nil)",
                ":num(-5..5, _)",
                ":spot(Spot(x: 0), _, :a)",
                ":pair(_, _, nil)",
            ]);
            let pattern = if shape.is_some() { pattern } else { &number };
            // A condition here cannot print, the same as in contracts.
            let was = std::mem::replace(&mut self.in_contract, true);
            let guard = if self.rng.percent(30) {
                format!(" if {}", self.expr(Ty::Bool, 1))
            } else {
                String::new()
            };
            self.in_contract = was;
            let result = self.small(ty, 1);
            self.line(&format!("in {pattern}{guard} then {result}"));
        }
        let result = self.small(ty, 1);
        self.line(&format!("in _ then {result}"));
        self.line("end");
        self.vars.push(Var {
            name,
            ty,
            fixed: false,
        });
    }

    /// A statement with a variable of type `Box(T)`.
    fn with_box(&mut self) {
        if self.boxes.is_empty() || self.rng.percent(30) {
            let (name, ty) = (self.name("g"), self.ty());
            let (of, value) = (ty.name(), self.expr(ty, 2));
            self.line(&format!("{name} = Box({of}).new(value: {value})"));
            self.boxes.push((name, ty));
            return;
        }
        let (name, ty) = self.rng.pick(&self.boxes).clone();
        let value = self.expr(ty, 2);
        let line = match self.rng.below(5) {
            0 => format!("{name}.put({value})"),
            1 => format!("{name}.value = {value}"),
            2 => format!("puts {name} == Box({}).new(value: {value})", ty.name()),
            3 => {
                let copy = self.name("g");
                self.line(&format!("{copy} = choose({value} == {value}, {name})"));
                self.boxes.push((copy.clone(), ty));
                format!("{copy}.put({value})")
            }
            _ => {
                let of = ty.name();
                let two = format!("Two(Box({of}), {of}).of({name}, {value})");
                format!("puts {two}.swap, last_of([{name}], {name})")
            }
        };
        self.line(&line);
    }

    /// A value of type `ty` that goes through generic code.
    fn generic(&mut self, ty: Ty, depth: usize) -> String {
        let of = ty.name();
        let own = self.boxes.iter().filter(|(_, own)| *own == ty);
        let own: Vec<String> = own.map(|(name, _)| name.clone()).collect();
        if !own.is_empty() && self.rng.percent(40) {
            return format!("{}.get", self.rng.pick(&own));
        }
        let (a, b) = (self.expr(ty, depth), self.expr(ty, depth));
        let condition = self.expr(Ty::Bool, depth);
        let other = self.ty();
        let (kind, value) = (other.name(), self.expr(other, depth));
        match self.rng.below(8) {
            0 => format!("choose({condition}, {a}, {b})"),
            1 => format!("choose({condition}, {a})"),
            2 => format!("Box({of}).new(value: {a}).get"),
            3 => format!("Box({kind}).new(value: {value}).keep({condition}, {a}, {b})"),
            4 => format!("second({value}, {a})"),
            5 => format!("last_of([{a}, {b}], {b})"),
            6 if ty == Ty::Bool => format!("alike({value}, {value})"),
            6 => format!("Two({of}, {kind}).of({a}, {value}).left"),
            _ => format!("(maybe({condition}, {a}) ?? {b})"),
        }
    }

    /// A statement with `T?`.
    fn with_nil(&mut self) {
        let ty = self.ty();
        if self.pairs.is_empty() || self.rng.percent(15) {
            let name = self.name("s");
            let (at, to) = (self.cell(), self.maybe(ty, 1));
            let field = ty.field();
            self.line(&format!(
                "{name} = Pair.new(at: {at}, to: Cell.new({field}: {to}))"
            ));
            self.pairs.push(name);
            return;
        }
        let pair = self.rng.pick(&self.pairs).clone();
        match self.rng.below(9) {
            0 => {
                let (field, value) = (ty.field(), self.maybe(ty, 2));
                self.line(&format!("{pair}.to.{field} = {value}"));
            }
            1 => {
                let (field, value) = (ty.field(), self.expr(ty, 2));
                self.line(&format!("{pair}.to.{field} ??= {value}"));
            }
            2 => {
                let cell = self.cell();
                self.line(&format!("{pair}.at = {cell}"));
            }
            3 => {
                let (pick, value) = (self.expr(Ty::Bool, 1), self.maybe(Ty::Int, 1));
                self.line(&format!("{pair}.at ??= Cell.new(i: {value}, b: {pick})"));
            }
            4 => {
                let value = self.maybe(Ty::Int, 2);
                let place = self.rng.pick(&["at?.move", "to.move"]);
                self.line(&format!("puts {pair}.{place}({value})"));
            }
            5 => {
                let other = self.rng.pick(&self.pairs).clone();
                let part = self.rng.pick(&["", ".at", ".to"]);
                self.line(&format!("{pair}{part} = {other}{part}"));
            }
            6 => {
                let value = self.maybe(ty, 2);
                self.line(&format!("puts({pair}, {value}, \"<#{{{value}}}>\")"));
            }
            7 => {
                let (name, value) = (self.name("m"), self.maybe(Ty::Int, 2));
                self.line(&format!("{name} : Int? = {value}"));
                self.line(&format!("if {name}"));
                self.line(&format!("  puts {name} % 7"));
                self.line("else");
                self.line(&format!("  puts {name} == nil"));
                self.line("end");
            }
            _ => {
                // Without a value this is a `panic`.
                let (pick, value) = (self.expr(Ty::Bool, 1), self.expr(ty, 1));
                let pick = if self.wild { pick } else { "true".into() };
                self.line(&format!(
                    "puts pick_{}({pick}, {value}) ?? panic(\"none\")",
                    ty.field()
                ));
            }
        }
    }

    /// A value of type `Cell?`.
    fn cell(&mut self) -> String {
        if !self.pairs.is_empty() && self.rng.percent(30) {
            return format!("{}.at", self.rng.pick(&self.pairs));
        }
        if self.rng.percent(40) {
            return "nil".into();
        }
        let ty = self.ty();
        let value = self.maybe(ty, 1);
        format!("Cell.new({}: {value})", ty.field())
    }

    /// A value of type `ty?`.
    fn maybe(&mut self, ty: Ty, depth: usize) -> String {
        let field = ty.field();
        if !self.pairs.is_empty() && self.rng.percent(50) {
            let pair = self.rng.pick(&self.pairs);
            let part = if self.rng.percent(50) { "at?" } else { "to" };
            return format!("{pair}.{part}.{field}");
        }
        if depth == 0 || self.rng.percent(20) {
            return "nil".into();
        }
        let condition = self.expr(Ty::Bool, depth - 1);
        let value = self.small(ty, depth - 1);
        if ty == Ty::Int && self.rng.percent(20) {
            return format!("Pair.make({condition}, {value})?.at?.i");
        }
        match self.rng.below(2) {
            0 => format!("pick_{field}({condition}, {value})"),
            _ => format!("({condition} ? {value} : nil)"),
        }
    }

    /// A new array of `Int`, or something to call a method on.
    fn items(&mut self, depth: usize) -> String {
        if !self.arrays.is_empty() && self.rng.percent(50) {
            return self.rng.pick(&self.arrays).clone();
        }
        match self.rng.below(4) {
            0 => {
                let start = self.rng.below(9) as i64 - 4;
                let end = start + self.rng.below(5) as i64 - 1;
                format!("({start}..{end})")
            }
            _ => {
                let count = 1 + self.rng.below(4);
                let items: Vec<String> = (0..count).map(|_| self.small(Ty::Int, depth)).collect();
                format!("[{}]", items.join(", "))
            }
        }
    }

    /// `{ |x| value }` where the value of this type is computed at most `times` times.
    fn block_of(&mut self, params: &[(&str, Ty)], times: usize, ty: Ty, depth: usize) -> String {
        let visible = self.vars.len();
        let mut names = Vec::new();
        for (start, ty) in params {
            let name = self.name(start);
            names.push(name.clone());
            self.vars.push(Var {
                name,
                ty: *ty,
                fixed: false,
            });
        }
        self.times *= times;
        let value = self.small(ty, depth);
        let value = match self.rng.below(12) {
            0 => {
                let (condition, other) = (self.expr(Ty::Bool, 1), self.small(ty, 1));
                format!("(if {condition} then next {other} else {value} end)")
            }
            _ => value,
        };
        self.times /= times;
        self.vars.truncate(visible);
        format!("{{ |{}| {value} }}", names.join(", "))
    }

    /// An array of `Int` that nobody has yet.
    fn new_array(&mut self, depth: usize) -> String {
        let items = self.items(depth);
        let one = [("x", Ty::Int)];
        match self.rng.below(9) {
            0 | 1 => format!("{items}.map {}", self.block_of(&one, 20, Ty::Int, depth)),
            2 => format!(
                "{items}.select {}",
                self.block_of(&one, 20, Ty::Bool, depth)
            ),
            3 => format!(
                "{items}.reject {}",
                self.block_of(&one, 20, Ty::Bool, depth)
            ),
            4 => {
                let ty = *self.rng.pick(&[Ty::Int, Ty::Float]);
                format!("{items}.sort_by {}", self.block_of(&one, 20, ty, depth))
            }
            5 => format!("{items}.sort"),
            6 => format!("{items}.first({})", self.rng.below(5)),
            7 => format!("{items}.flat_map {{ |z| [z, z % 3] }}.first(6)"),
            _ => format!("{items}.to_a"),
        }
    }

    /// A value of this type from a method with a block.
    fn with_method(&mut self, ty: Ty, depth: usize) -> String {
        let one = [("x", Ty::Int)];
        if self.rng.percent(20) {
            let n = self.expr(Ty::Int, depth);
            return format!("run({n}) {}", self.block_of(&one, 1, ty, depth));
        }
        let items = if self.rng.percent(30) {
            self.new_array(depth)
        } else {
            self.items(depth)
        };
        match (ty, self.rng.below(5)) {
            (Ty::Int, 0) => {
                let block = self.block_of(&one, 20, Ty::Bool, depth);
                format!("{items}.count {block}")
            }
            (Ty::Int, 1) => {
                let block = self.block_of(&one, 20, Ty::Bool, depth);
                format!("({items}.find {block} ?? -5)")
            }
            (Ty::Int, 2) => {
                let way = *self.rng.pick(&["max_by", "min_by"]);
                let block = self.block_of(&one, 20, Ty::Float, depth);
                format!("({items}.{way} {block} ?? -6)")
            }
            (Ty::Int, 3) => {
                let way = *self.rng.pick(&["max", "min", "first"]);
                // Without elements this is an `EmptyError`.
                if self.wild && self.rng.percent(30) {
                    format!("{items}.{way}!")
                } else {
                    format!("({items}.{way} ?? -8)")
                }
            }
            (Ty::Int, _) if self.rng.percent(50) => {
                let block = self.block_of(&one, 20, Ty::Bool, depth);
                format!("pick_first({items}.to_a) {block}")
            }
            (Ty::Int, _) => format!("{items}.sum"),
            (Ty::Float, 0 | 1) => {
                let block = self.block_of(&one, 20, Ty::Float, depth);
                format!("{items}.map {block}.sum")
            }
            (Ty::Float, _) => {
                let params = [("sum", Ty::Float), ("x", Ty::Int)];
                let start = self.expr(Ty::Float, 0);
                let block = self.block_of(&params, 20, Ty::Float, depth);
                format!("{items}.reduce({start}) {block}")
            }
            (Ty::Bool, 0) => {
                let n = self.expr(Ty::Int, depth);
                format!("{items}.include?({n})")
            }
            (Ty::Bool, way) => {
                let way = ["any?", "all?", "none?", "any?"][way - 1];
                let block = self.block_of(&one, 20, Ty::Bool, depth);
                format!("{items}.{way} {block}")
            }
        }
    }

    /// Statements with arrays and blocks of several lines.
    fn with_block(&mut self, nested: bool) {
        match self.rng.below(if nested { 4 } else { 9 }) {
            0 | 1 => {
                let (name, value) = (self.name("a"), self.new_array(1));
                self.line(&format!("{name} = {value}"));
                self.arrays.push(name);
            }
            2 => {
                let arrays = self.arrays.iter();
                let free = arrays.filter(|name| !self.read.contains(name));
                let free: Vec<String> = free.cloned().collect();
                if free.is_empty() {
                    return self.puts();
                }
                let name = self.rng.pick(&free).clone();
                let value = self.small(Ty::Int, 1);
                self.line(&format!("{name} << {value} if {name}.size < 20"));
            }
            3 => {
                let ty = self.ty();
                let value = self.with_method(ty, 1);
                self.line(&format!("puts({value})"));
            }
            4 => {
                let name = self.name("w");
                self.line(&format!("{name} = 0"));
                self.vars.push(Var {
                    name: name.clone(),
                    ty: Ty::Int,
                    fixed: true,
                });
                self.line("loop do");
                let times = self.rng.below(5);
                let first = format!(
                    "{name} += 1\n{}break if {name} > {times}",
                    "  ".repeat(self.indent + 1)
                );
                self.body(times + 1, None, Some(first));
            }
            5 => {
                let (step, a, b) = (self.name("t"), self.name("x"), self.name("y"));
                let start = self.small(Ty::Int, 1);
                self.line(&format!("{step} = Step.new(at: {start})"));
                self.line(&format!("{step}.go do |{a}, {b}|"));
                self.vars.push(Var {
                    name: b,
                    ty: Ty::Float,
                    fixed: false,
                });
                let var = Var {
                    name: a.clone(),
                    ty: Ty::Int,
                    fixed: false,
                };
                // There `next` would need a value.
                let loops = std::mem::take(&mut self.loops);
                let visible = self.vars.len();
                self.vars.push(var);
                self.inside(2);
                self.vars.truncate(visible - 1);
                self.loops = loops;
                self.line(&format!("  {a}"));
                self.line("end");
                self.line(&format!("puts {step}"));
            }
            way => {
                let items = self.items(1);
                let x = self.name("x");
                let (head, times) = match way {
                    6 => (format!("{items}.each do |{x}|"), 20),
                    7 => {
                        let n = self.small(Ty::Int, 1);
                        (format!("twice({n}) do |{x}|"), 2)
                    }
                    _ if items.starts_with('(') => (format!("{items}.each do |{x}|"), 6),
                    _ => (format!("over({items}) do |{x}|"), 20),
                };
                self.line(&head);
                let read = self.read.len();
                if head.starts_with("over") {
                    self.read.push(items);
                }
                let var = Var {
                    name: x,
                    ty: Ty::Int,
                    fixed: false,
                };
                let visible = self.vars.len();
                self.vars.push(var);
                self.times *= times;
                self.loops += 1;
                self.inside(3);
                self.loops -= 1;
                self.times /= times;
                self.vars.truncate(visible);
                self.read.truncate(read);
                self.line("  nil");
                self.line("end");
            }
        }
    }

    fn new_variable(&mut self) {
        let (name, ty) = (self.name("v"), self.ty());
        let value = self.small(ty, 3);
        let written = if self.rng.percent(30) {
            format!(" : {}", ty.name())
        } else {
            String::new()
        };
        self.line(&format!("{name}{written} = {value}"));
        self.vars.push(Var {
            name,
            ty,
            fixed: false,
        });
    }

    /// `x = if ... end` on several lines.
    fn long_value(&mut self) {
        let (name, ty) = (self.name("v"), self.ty());
        let condition = self.expr(Ty::Bool, 2);
        self.line(&format!("{name} = if {condition}"));
        let mut exits = false;
        for branch in 0..2 {
            if branch == 1 {
                self.line("else");
            }
            self.inside(2);
            // If both branches leave, code below does not run, and types are not known there.
            let value = if self.rng.percent(20)
                && !((self.nils || self.generics || self.blocks) && exits)
            {
                exits = true;
                self.exit()
            } else {
                self.small(ty, 2)
            };
            self.line(&format!("  {value}"));
        }
        self.line("end");
        self.vars.push(Var {
            name,
            ty,
            fixed: false,
        });
    }

    fn change(&mut self) {
        let free: Vec<Var> = self.visible().filter(|var| !var.fixed).cloned().collect();
        if free.is_empty() {
            return self.new_variable();
        }
        let Var { name, ty, .. } = self.rng.pick(&free).clone();
        if ty != Ty::Bool && self.rng.percent(40) {
            let value = self.small(ty, 1);
            let op = self.rng.pick(&["+=", "-="]);
            self.line(&format!("{name} {op} {value}"));
            return;
        }
        let value = self.small(ty, 3);
        self.line(&format!("{name} = {value}"));
    }

    fn text(&mut self) -> String {
        let mut text = String::new();
        for _ in 0..=self.rng.below(3) {
            text += *self.rng.pick(TEXTS);
            if self.rng.percent(60) {
                let ty = self.ty();
                let value = self.expr(ty, 1);
                text += &format!("#{{{value}}}");
            }
        }
        format!("\"{text}\"")
    }

    fn panic(&mut self) -> String {
        let text = self.text();
        format!("panic({text})")
    }

    /// A value of type `String`. It is not long, so that a loop cannot make it huge.
    fn string(&mut self, depth: usize) -> String {
        if depth == 0 || self.rng.percent(20) {
            if !self.texts.is_empty() && self.rng.percent(70) {
                return self.rng.pick(&self.texts).clone();
            }
            return format!("\"{}\"", self.rng.pick(TEXTS));
        }
        let deeper = depth - 1;
        let a = self.string(deeper);
        match self.rng.below(17) {
            0..=2 => {
                let (ty, b) = (self.ty(), self.string(deeper));
                let value = self.expr(ty, deeper);
                format!("cut(\"#{{{a}}} #{{{value}}}#{{{b}}}\", 200)")
            }
            3 => {
                let method = self.rng.pick(&["upcase", "downcase", "strip", "to_s"]);
                format!("({a}).{method}")
            }
            4 => format!("cut(({a}) * {}, 150)", self.rng.below(5)),
            5 => {
                let method = self.rng.pick(&["sub", "gsub"]);
                let (from, to) = (self.string(0), self.string(0));
                format!("cut(({a}).{method}({from}, {to}), 150)")
            }
            6 => {
                let method = self.rng.pick(&["ljust", "rjust"]);
                format!("({a}).{method}({}, \"*é\")", self.rng.below(90))
            }
            7 => {
                let ty = self.ty();
                format!("({}).to_s", self.expr(ty, deeper))
            }
            8 => {
                let (b, condition) = (self.string(deeper), self.expr(Ty::Bool, deeper));
                format!("({condition} ? {a} : {b})")
            }
            9 => {
                let (b, condition) = (self.string(deeper), self.expr(Ty::Bool, deeper));
                format!("(some_text({condition}, {a}) ?? {b})")
            }
            10 => format!("grow({}, {a})", self.rng.below(6)),
            11 => format!("({}).full({a})", self.named(deeper)),
            12 => format!("word_text({})", self.word(deeper)),
            13 => format!("cut({}.join({a}), 150)", self.strings_of(deeper)),
            14 => format!("longest({})", self.strings_of(deeper)),
            15 if self.wild => {
                let index = self.rng.below(4);
                match self.rng.below(2) {
                    0 => format!("({a})[{index}]"),
                    _ => format!("({a})[{index}..]"),
                }
            }
            _ => format!("cut({a}, {})", self.rng.below(70)),
        }
    }

    fn string_or_nil(&mut self, depth: usize) -> String {
        if self.rng.percent(40) {
            return "nil".into();
        }
        self.string(depth)
    }

    fn named(&mut self, depth: usize) -> String {
        let (name, note) = (self.string(depth), self.string_or_nil(depth));
        format!("Named.new(name: {name}, note: {note})")
    }

    fn word(&mut self, depth: usize) -> String {
        match self.rng.below(5) {
            0 => "Word.silent".into(),
            1 => "Word.loud(nil)".into(),
            2 => format!("Word.loud(Loud.new(text: {}))", self.string(depth)),
            _ => format!("Word.said({}, {})", self.string(depth), self.named(depth)),
        }
    }

    /// A value of type `Array(String)`.
    fn strings_of(&mut self, depth: usize) -> String {
        let a = self.string(depth);
        match self.rng.below(5) {
            0 => format!("cut({a}, 12).chars"),
            1 => format!("({a}).split"),
            2 => format!("({a}).split(\" \")"),
            3 => format!("({a}).lines"),
            _ => format!("[{a}, {}]", self.string(depth)),
        }
    }

    /// A statement with values from `STRINGS`.
    fn with_string(&mut self) {
        self.cost += 10 * self.times;
        match self.rng.below(12) {
            0..=2 => {
                let (name, value) = (self.name("t"), self.string(3));
                self.line(&format!("{name} = {value}"));
                self.texts.push(name);
            }
            3 | 4 if !self.texts.is_empty() => {
                let (name, value) = (self.rng.pick(&self.texts).clone(), self.string(3));
                self.line(&format!("{name} = {value}"));
            }
            5 => {
                let (name, value) = (self.name("w"), self.named(2));
                let (b, other) = (self.expr(Ty::Bool, 1), self.string(1));
                self.line(&format!("{name} = {value}"));
                let copy = self.name("w");
                self.line(&format!("{copy} = {name}"));
                self.line(&format!("puts {name}.rename({b}, {other}), {copy}, {name}"));
                self.line(&format!("puts {name} == {copy}, {name}.note?.size"));
            }
            6 => {
                let (name, value) = (self.name("w"), self.word(2));
                self.line(&format!("{name} = {value}"));
                self.line(&format!("puts {name}, \"#{{{name}}}\", word_text({name})"));
                self.line(&format!("puts {name}.to_s.size"));
            }
            7 => {
                let (name, value) = (self.name("ts"), self.strings_of(2));
                let (more, item) = (self.string(2), self.name("t"));
                self.line(&format!("{name} = {value}"));
                self.line(&format!("{name} << {more}"));
                self.line(&format!("for {item} in {name}"));
                self.line(&format!("  puts \"#{{{item}}}|\""));
                self.line("end");
                self.line(&format!(
                    "puts {name}, {name}.sort, {name}.map {{ |x| x.size }}"
                ));
            }
            8 => {
                let (a, b) = (self.string_or_nil(1), self.string(2));
                let name = self.name("m");
                self.line(&format!("{name} : String? = {a}"));
                self.line(&format!(
                    "puts {name}, {name} == {b}, {name}?.upcase, {name} ?? {b}"
                ));
                self.line(&format!("{name} = nil"));
                self.line(&format!("puts {name}"));
            }
            9 => {
                let (a, b, loud) = (self.string(2), self.string(2), self.string(1));
                let op = self.rng.pick(COMPARE);
                self.line(&format!(
                    "puts {a} {op} {b}, same({a}, {b}), same(({a}, 1), ({b}, 1)), [{a}].include?({b})"
                ));
                self.line(&format!(
                    "puts Holds(Loud).new(value: Loud.new(text: {loud}), pair: ({a}, Loud.new(text: {b})))"
                ));
            }
            10 => {
                let (a, b) = (self.string(2), self.string(0));
                self.line(&format!(
                    "puts ({a}).index({b}), ({a}).to_i, ({a}).to_f, ({a}).include?({b})"
                ));
            }
            _ => {
                let (a, b) = (self.string(3), self.string(2));
                self.line(&format!("puts {a}, ({a}, {b}), [{b}], \"#{{{b}}}\""));
            }
        }
    }

    /// An array of `Int` that others can see too.
    fn shared_items(&mut self, depth: usize) -> String {
        if !self.shared.is_empty() && self.rng.percent(60) {
            return self.rng.pick(&self.shared).clone();
        }
        let less = depth.saturating_sub(1);
        match self.rng.below(if depth == 0 { 3 } else { 10 }) {
            0 | 1 => format!("[{}]", self.small(Ty::Int, 0)),
            2 => "SHARED".into(),
            3 => format!("give({})", self.shared_items(less)),
            4 => format!("at({}, {})", self.shared_rows(less), self.small(Ty::Int, 0)),
            5 => {
                let b = self.expr(Ty::Bool, 1);
                let (x, y) = (self.shared_items(less), self.shared_items(less));
                match self.rng.percent(50) {
                    true => format!("({b} ? {x} : {y})"),
                    false => format!("pick_items({b}, {x}, {y})"),
                }
            }
            6 => format!("{}.items", self.nest()),
            7 => format!(
                "[*{}, *{}[..1]]",
                self.shared_items(less),
                self.shared_items(less)
            ),
            8 => format!(
                "in_bunch(Bunch.some(items: {}, more: {}))",
                self.shared_items(less),
                self.shared_rows(less)
            ),
            _ => format!("{}[{}..]", self.shared_items(less), self.rng.below(2)),
        }
    }

    fn shared_rows(&mut self, depth: usize) -> String {
        if !self.rows.is_empty() && self.rng.percent(60) {
            return self.rng.pick(&self.rows).clone();
        }
        let less = depth.saturating_sub(1);
        format!("[{}, {}]", self.shared_items(less), self.shared_items(less))
    }

    fn nest(&mut self) -> String {
        if !self.nests.is_empty() && self.rng.percent(90) {
            return self.rng.pick(&self.nests).clone();
        }
        let (n, items) = (self.small(Ty::Int, 0), self.shared_items(0));
        format!("Nest.new(n: {n}, items: {items}, names: [\"a#{{{n}}}\"], kids: [])")
    }

    /// A statement with arrays that have several owners.
    fn with_owners(&mut self) {
        self.cost += 40 * self.times;
        match self.rng.below(16) {
            0..=2 => {
                let (name, value) = (self.name("s"), self.shared_items(2));
                self.line(&format!("{name} = {value}"));
                self.shared.push(name);
            }
            3 => {
                let (name, value) = (self.name("rows"), self.shared_rows(2));
                self.line(&format!("{name} = {value}"));
                self.rows.push(name);
            }
            4 | 5 if self.nests.len() < 4 => {
                let (name, value) = (self.name("nest"), self.nest());
                self.line(&format!("{name} = {value}"));
                self.nests.push(name);
            }
            6 if !self.shared.is_empty() => {
                let (name, value) = (self.rng.pick(&self.shared).clone(), self.shared_items(2));
                self.line(&format!("{name} = {value}"));
            }
            7 if !self.rows.is_empty() => {
                let (rows, items) = (self.rng.pick(&self.rows).clone(), self.shared_items(2));
                let change = *self.rng.pick(&[" <<", "[0] =", "[1] ="]);
                self.line(&format!("{rows}{change} {items} if {rows}.size < 9"));
            }
            8 if !self.nests.is_empty() => {
                let (nest, kid) = (self.rng.pick(&self.nests).clone(), self.nest());
                self.line(&format!("add_kid({nest}.kids, {kid})"));
                self.line(&format!(
                    "puts {nest}, {nest}.kids, {nest}.names.join(\"|\")"
                ));
            }
            9 if !self.nests.is_empty() => {
                let (a, b) = (self.nest(), self.rng.pick(&self.nests).clone());
                let m = self.small(Ty::Int, 0);
                let all = self.name("all");
                self.line(&format!("add_kid({b}.kids, {a})"));
                self.line(&format!("{all} = {b}.kids"));
                self.line(&format!("{all}_too = {all}"));
                self.line(&format!("puts {b}.kids[0].grow({all}, {m}), {b}"));
                self.line(&format!(
                    "puts {b}.kids[0].look({all}) {{ |x| {all}_too[0].n = x +% 2 }}"
                ));
                self.line(&format!("puts {all}[0].grow({a}.kids, {m}), {b}, {all}"));
            }
            10 => {
                let (a, b) = (self.shared_items(1), self.shared_items(1));
                let item = self.name("i");
                let is_wild = self.rng.percent(if self.wild { 30 } else { 5 });
                self.line(&format!("for {item} in {a}"));
                self.line(&match is_wild {
                    true => format!("  {b} << {item}"),
                    false => format!("  puts {item}, {b}.size"),
                });
                self.line("end");
            }
            11 => {
                let (a, b) = (self.shared_items(2), self.shared_items(1));
                let [first, rest] = [self.name("a"), self.name("s")];
                self.line(&format!("{first}, *{rest} = [0, *{a}]"));
                self.line(&format!(
                    "puts {first}, {rest}, total(*{b}, {first}), total(1, *{rest})"
                ));
                self.line(&format!("puts(*{rest})"));
                self.shared.push(rest);
            }
            12 => {
                let (a, b) = (self.shared_items(2), self.shared_items(2));
                let c = self.shared_rows(1);
                self.line(&format!(
                    "puts {a} == {b}, {c} != [{a}], (1, {a}) == (1, {b}), {a}"
                ));
            }
            13 => {
                let (a, b) = (self.shared_items(1), self.shared_items(1));
                self.line(&format!("puts \"#{{{a}}} #{{give({b})}} #{{{a}}}\", {a}"));
                let from = self.name("s");
                self.line(&format!("{from} = {a}"));
                self.line(&format!("puts lend({from}, {b})"));
            }
            14 => {
                let (name, log) = (self.name("noisy"), self.shared_items(1));
                let n = self.small(Ty::Int, 0);
                self.line(&format!(
                    "{name} = [Noisy.new(n: {n}, log: {log}), Noisy.new(n: 1, log: {log})]"
                ));
                self.line(&format!(
                    "puts {name}, {name} == [*{name}], {name}.join(\" \"), {log}"
                ));
            }
            _ => {
                let items = self.shared_items(2);
                let value = self.small(Ty::Int, 1);
                self.line(&format!("{items} << {value} if {items}.size < 30"));
            }
        }
    }

    fn animal(&mut self) -> String {
        if !self.animals.is_empty() && self.rng.percent(60) {
            return self.rng.pick(&self.animals).clone();
        }
        let n = self.small(Ty::Int, 0);
        match self.rng.below(5) {
            0 => format!("Animal.new(n: {n})"),
            1 => format!("Animal.new(n: {n}, items: [{n}, 2], friend: Safe.new)"),
            2 => format!("Dog.new(n: {n})"),
            3 => format!("Puppy.new({n})"),
            _ => format!("Safe.new(n: {n})"),
        }
    }

    fn tree(&mut self) -> String {
        if !self.trees.is_empty() && self.rng.percent(60) {
            return self.rng.pick(&self.trees).clone();
        }
        match self.rng.below(3) {
            0 => "Tree.leaf".into(),
            1 => format!("Tree.one({})", self.animal()),
            _ => "Tree.two(Tree.leaf, Tree.one(nil), 3)".into(),
        }
    }

    /// A statement with objects.
    fn with_objects(&mut self) {
        self.cost += 40 * self.times;
        let (a, b) = (self.animal(), self.animal());
        let n = self.small(Ty::Int, 0);
        match self.rng.below(12) {
            0..=2 => {
                let name = self.name("animal");
                self.line(&format!("{name} : Animal = {a}"));
                self.animals.push(name);
            }
            3 if !self.animals.is_empty() => {
                let name = self.rng.pick(&self.animals).clone();
                self.line(&format!("{name} = {b}"));
            }
            4 => self.line(&format!("puts {a}.grow({n}), {a}.info")),
            5 if !self.animals.is_empty() => {
                let name = self.rng.pick(&self.animals).clone();
                self.line(&format!("{name}.friend = {b}"));
                self.line(&format!("puts {name}, {name}.friend?.info"));
            }
            6 if !self.animals.is_empty() => {
                let name = self.rng.pick(&self.animals).clone();
                let op = self.rng.pick(&["=", "+="]);
                let value = self.small(Ty::Int, 1);
                self.line(&format!("{name}.n {op} {value}"));
            }
            7 => self.line(&format!(
                "puts {a} == {b}, zoo({a}, {b}) == zoo({b}, {a}), {a} + {b}"
            )),
            8 => self.line(&format!(
                "puts kind({a}), kind({b}.friend), {a}.voice, {b}.voice({n})"
            )),
            9 => {
                let (name, left, right) = (self.name("tree"), self.tree(), self.tree());
                let is_small = self.trees.len() < 6 && self.loops == 0;
                let value = match is_small {
                    true => format!("Tree.two({left}, {right}, {n})"),
                    false => left,
                };
                self.line(&format!("{name} = {value}"));
                self.trees.push(name);
            }
            10 => {
                let (left, right) = (self.tree(), self.tree());
                self.line(&format!("puts {left}, {left} == {right}, weight({right})"));
            }
            _ => {
                let name = self.name("i");
                self.line(&format!("for {name} in zoo({a}, {b}, Puppy.new({n}))"));
                self.line(&format!(
                    "  puts {name}.info, {name}.items.size, ({name}, 1)"
                ));
                self.line("end");
            }
        }
    }

    /// Something that gives no value because the code after it does not run.
    fn exit(&mut self) -> String {
        let mut ways = vec!["panic"];
        if self.loops > 0 {
            ways.extend(["break", "next"]);
        }
        if self.in_func {
            ways.push("return");
        }
        match (*self.rng.pick(&ways), self.result) {
            ("panic", _) => self.panic(),
            ("return", Some(ty)) => format!("return {}", self.expr(ty, 1)),
            (way, _) => way.into(),
        }
    }

    fn puts(&mut self) {
        let mut args = Vec::new();
        for _ in 0..self.rng.below(4) {
            let ty = self.ty();
            args.push(if self.rng.percent(30) {
                self.text()
            } else {
                self.expr(ty, 3)
            });
        }
        self.line(&format!("puts({})", args.join(", ")));
    }

    /// `return`, `break`, `next` and `panic`, almost always under a condition.
    fn leave(&mut self) {
        let mut ways = vec!["panic"];
        if self.loops > 0 {
            ways.extend(["break", "next", "break", "next"]);
        }
        if self.in_func {
            ways.extend(["return", "return"]);
        }
        let mut text = self.rng.pick(&ways).to_string();
        if text == "panic" {
            if !self.rng.percent(25) {
                return self.puts();
            }
            text = self.panic();
        } else if let ("return", Some(ty)) = (&*text, self.result) {
            text = format!("return {}", self.expr(ty, 2));
        }
        let condition = self.expr(Ty::Bool, 2);
        self.line(&format!("{text} if {condition}"));
    }

    fn call_statement(&mut self) {
        let func = self.rng.below(self.funcs.len());
        match self.call(func, 2) {
            Some(call) => self.line(&call),
            None => self.puts(),
        }
    }

    fn condition(&mut self) {
        let condition = self.expr(Ty::Bool, 2);
        self.line(&format!("if {condition}"));
        self.inside(3);
        if self.rng.percent(30) {
            let condition = self.expr(Ty::Bool, 2);
            self.line(&format!("elsif {condition}"));
            self.inside(3);
        }
        if self.rng.percent(50) {
            self.line("else");
            self.inside(3);
        }
        self.line("end");
    }

    /// The body of a loop that runs at most `times` times.
    fn body(&mut self, times: usize, var: Option<Var>, first: Option<String>) {
        let visible = self.vars.len();
        self.vars.extend(var);
        self.times *= times.max(1);
        self.loops += 1;
        if let Some(first) = first {
            self.line(&format!("  {first}"));
        }
        self.inside(3);
        self.loops -= 1;
        self.times /= times.max(1);
        self.vars.truncate(visible);
        self.line("end");
    }

    fn for_loop(&mut self) {
        let times = self.rng.below(5);
        // Sometimes the name is already taken: there is a warning, and it is a new variable.
        let name = match self.vars.last() {
            Some(var) if self.rng.percent(10) => var.name.clone(),
            _ if self.rng.percent(10) => "_".to_string(),
            _ => self.name("i"),
        };
        let (start, end) = match self.rng.below(6) {
            0 => ((i64::MAX - times as i64).to_string(), i64::MAX.to_string()),
            1 => (i64::MIN.to_string(), (i64::MIN + times as i64).to_string()),
            2 => {
                let start = self.small(Ty::Int, 1);
                let start = if start.len() > 60 { "3".into() } else { start };
                (start.clone(), format!("({start} +% {times})"))
            }
            _ => {
                let start = self.rng.below(9) as i64 - 4;
                (start.to_string(), (start + times as i64 - 1).to_string())
            }
        };
        let dots = if self.rng.percent(30) { "..." } else { ".." };
        self.line(&format!("for {name} in {start}{dots}{end}"));
        let var = (name != "_").then_some(Var {
            name,
            ty: Ty::Int,
            fixed: true,
        });
        self.body(times + 1, var, None);
    }

    fn while_loop(&mut self) {
        let times = self.rng.below(5);
        let name = self.name("w");
        self.line(&format!("{name} = 0"));
        let var = Var {
            name: name.clone(),
            ty: Ty::Int,
            fixed: true,
        };
        self.vars.push(var);
        let mut first = format!("{name} += 1");
        if self.rng.percent(30) {
            self.line("while true");
            first += &format!(
                "\n{}break if {name} > {times}",
                "  ".repeat(self.indent + 1)
            );
        } else {
            let more = self.expr(Ty::Bool, 1);
            self.line(&format!("while {name} < {times} && {more}"));
        }
        self.body(times + 1, None, Some(first));
    }

    /// A call with random arguments, `None` if it is too expensive here.
    fn call(&mut self, func: usize, depth: usize) -> Option<String> {
        let found = self.funcs.get(func)?;
        let repeats = if found.recursive { 9 } else { 1 };
        let cost = self.times * found.cost * repeats;
        if self.cost + cost > self.budget {
            return None;
        }
        self.cost += cost;
        let (name, params) = (found.name.clone(), found.params.clone());
        let recursive = found.recursive;
        let mut args = Vec::new();
        let mut named = false;
        for (i, (param, ty, optional)) in params.iter().enumerate() {
            if *optional && self.rng.percent(40) {
                // The next ones can only be given by name.
                named = true;
                continue;
            }
            let value = if recursive && i == 0 {
                self.rng.below(9).to_string()
            } else {
                self.expr(*ty, depth.saturating_sub(1))
            };
            named |= self.rng.percent(15);
            args.push(if named {
                format!("{param}: {value}")
            } else {
                value
            });
        }
        // Arguments with names go in any order, but are computed as they are written.
        let first = args
            .iter()
            .position(|arg| arg.starts_with('p') && arg.contains(": "));
        if let Some(first) = first
            && self.rng.percent(50)
        {
            args[first..].reverse();
        }
        Some(if args.is_empty() {
            name
        } else {
            format!("{name}({})", args.join(", "))
        })
    }

    /// A value that does not grow without limit in a loop.
    fn small(&mut self, ty: Ty, depth: usize) -> String {
        let value = self.expr(ty, depth);
        match ty {
            Ty::Int if !self.wild && depth > 0 => format!("{value} % 10007"),
            Ty::Float if !self.wild && depth > 0 => format!("{value} % 1000.5"),
            _ => value,
        }
    }

    fn literal(&mut self, ty: Ty) -> String {
        let wild = self.wild && self.rng.percent(40);
        match ty {
            Ty::Int if wild => {
                let edge = *self
                    .rng
                    .pick(&[i64::MAX, i64::MIN, 1 << 53, 1 << 62, 1 << 31, 0]);
                let near = self.rng.below(5) as i64 - 2;
                edge.saturating_add(near).to_string()
            }
            Ty::Int => match self.rng.below(12) {
                0 => "0x1F".into(),
                1 => "0b101".into(),
                2 => "1_000".into(),
                _ => (self.rng.below(41) as i64 - 20).to_string(),
            },
            Ty::Float if wild => {
                let numbers = [
                    "1.7976931348623157e308",
                    "-1.7976931348623157e308",
                    "5e-324",
                    "1e300",
                    "1e-300",
                    "9223372036854775807.0",
                    "-9223372036854775808.0",
                    "9007199254740993.0",
                    "-0.0",
                    "0.49999999999999994",
                    "4503599627370497.5",
                    "1e16",
                    "2.2250738585072014e-308",
                ];
                (*self.rng.pick(&numbers)).to_string()
            }
            Ty::Float => {
                let numbers = [
                    "0.0", "0.1", "0.5", "1.5", "-2.5", "3.25", "-0.75", "100.0", "7e-3",
                ];
                (*self.rng.pick(&numbers)).to_string()
            }
            Ty::Bool => (*self.rng.pick(&["true", "false"])).to_string(),
        }
    }

    fn simple(&mut self, ty: Ty) -> String {
        let fitting = self.visible().filter(|var| var.ty == ty);
        let fitting: Vec<String> = fitting.map(|var| var.name.clone()).collect();
        if !fitting.is_empty() && self.rng.percent(75) {
            return self.rng.pick(&fitting).clone();
        }
        self.literal(ty)
    }

    fn number(&mut self, depth: usize) -> (String, Ty) {
        let ty = *self.rng.pick(&[Ty::Int, Ty::Float]);
        (self.expr(ty, depth), ty)
    }

    /// Something to divide by. Zero is left only to wild programs.
    fn divisor(&mut self, ty: Ty, depth: usize) -> String {
        if self.wild && self.rng.percent(50) {
            return self.expr(ty, depth);
        }
        let numbers: &[&str] = match ty {
            Ty::Float => &["0.5", "-2.5", "3.0", "7.25", "-0.1"],
            _ => &["1", "-1", "2", "-3", "7", "10", "-64"],
        };
        (*self.rng.pick(numbers)).to_string()
    }

    fn expr(&mut self, ty: Ty, depth: usize) -> String {
        if depth == 0 || self.rng.percent(15) {
            return self.simple(ty);
        }
        let deeper = depth - 1;
        if self.nils && self.rng.percent(12) {
            let maybe = self.maybe(ty, deeper);
            // The type of a bare `nil` is not known.
            if maybe != "nil" {
                let other = self.expr(ty, deeper);
                return format!("({maybe} ?? {other})");
            }
        }
        if self.branches && self.rng.percent(12) {
            return self.part_of_shape(ty, deeper);
        }
        if self.generics && self.rng.percent(12) {
            return self.generic(ty, deeper);
        }
        if self.blocks && !self.in_contract && self.rng.percent(12) {
            return self.with_method(ty, deeper);
        }
        // What works for every type.
        match self.rng.below(20) {
            0 | 1 if !self.in_contract => {
                let fits: Vec<usize> = (0..self.funcs.len())
                    .filter(|id| self.funcs[*id].result == Some(ty))
                    .collect();
                if !fits.is_empty() {
                    let func = *self.rng.pick(&fits);
                    if let Some(call) = self.call(func, deeper) {
                        return call;
                    }
                }
            }
            2 => {
                let condition = self.expr(Ty::Bool, deeper);
                let (a, b) = (self.expr(ty, deeper), self.expr(ty, deeper));
                return format!("({condition} ? {a} : {b})");
            }
            3 => {
                let condition = self.expr(Ty::Bool, deeper);
                let a = self.expr(ty, deeper);
                let b = if !self.in_contract && self.rng.percent(10) {
                    self.panic()
                } else {
                    self.expr(ty, deeper)
                };
                return format!("(if {condition} then {a} else {b} end)");
            }
            _ => {}
        }
        match ty {
            Ty::Int => self.int(deeper),
            Ty::Float => self.float(deeper),
            Ty::Bool => self.bool(deeper),
        }
    }

    fn int(&mut self, depth: usize) -> String {
        let a = self.expr(Ty::Int, depth);
        match self.rng.below(14) {
            0..=3 => {
                let b = self.expr(Ty::Int, depth);
                let op = self.rng.pick(&["+", "-", "*"]);
                format!("({a} {op} {b})")
            }
            4 | 5 => {
                let b = self.expr(Ty::Int, depth);
                let op = self.rng.pick(&["+%", "-%", "*%", "&", "|", "^"]);
                format!("({a} {op} {b})")
            }
            6 | 7 => {
                let b = self.divisor(Ty::Int, depth);
                let op = self.rng.pick(&["/", "%"]);
                format!("({a} {op} {b})")
            }
            8 => {
                let places = if self.wild {
                    self.expr(Ty::Int, 0)
                } else {
                    self.rng.below(12).to_string()
                };
                let op = self.rng.pick(&["<<", ">>", ">>"]);
                format!("({a} {op} {places})")
            }
            9 => {
                let ((a, _), (b, _)) = (self.number(depth), self.number(depth));
                format!("({a} <=> {b})")
            }
            10 => format!("(-({a}))"),
            11 => format!("(~{a})"),
            12 => format!("({a}).abs"),
            _ => {
                let a = self.expr(Ty::Float, depth);
                let method = self.rng.pick(&["to_i", "floor", "round"]);
                format!("({a}).{method}")
            }
        }
    }

    fn float(&mut self, depth: usize) -> String {
        match self.rng.below(8) {
            0..=3 => {
                // At least one side is `Float`.
                let a = self.expr(Ty::Float, depth);
                let (b, _) = self.number(depth);
                let op = self.rng.pick(&["+", "-", "*"]);
                if self.rng.percent(50) {
                    format!("({a} {op} {b})")
                } else {
                    format!("({b} {op} {a})")
                }
            }
            4 => {
                let (a, ty) = self.number(depth);
                let of = if ty == Ty::Int || self.rng.percent(50) {
                    Ty::Float
                } else {
                    Ty::Int
                };
                let b = self.divisor(of, depth);
                let op = self.rng.pick(&["/", "%"]);
                format!("({a} {op} {b})")
            }
            5 => format!("(-({}))", self.expr(Ty::Float, depth)),
            6 => format!("({}).abs", self.expr(Ty::Float, depth)),
            _ => format!("({}).to_f", self.expr(Ty::Int, depth)),
        }
    }

    fn bool(&mut self, depth: usize) -> String {
        if self.nils && self.rng.percent(15) {
            let ty = self.ty();
            let maybe = self.maybe(ty, depth);
            if maybe != "nil" {
                let other = match self.rng.below(3) {
                    0 => self.maybe(ty, depth),
                    1 => self.expr(ty, depth),
                    _ if ty == Ty::Bool => "nil".into(),
                    _ => return format!("(!{maybe})"),
                };
                let op = self.rng.pick(&["==", "!="]);
                return format!("({maybe} {op} {other})");
            }
        }
        match self.rng.below(8) {
            0..=3 => {
                let ((a, _), (b, _)) = (self.number(depth), self.number(depth));
                let op = self.rng.pick(COMPARE);
                format!("({a} {op} {b})")
            }
            4 => {
                let (a, b) = (self.expr(Ty::Bool, depth), self.expr(Ty::Bool, depth));
                let op = self.rng.pick(&["==", "!="]);
                format!("({a} {op} {b})")
            }
            5 | 6 => {
                let (a, b) = (self.expr(Ty::Bool, depth), self.expr(Ty::Bool, depth));
                let op = self.rng.pick(&["&&", "||"]);
                format!("({a} {op} {b})")
            }
            _ => format!("(!{})", self.expr(Ty::Bool, depth)),
        }
    }
}
