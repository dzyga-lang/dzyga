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
    /// Variables with `Box(T)` from `GENERICS`.
    boxes: Vec<(String, Ty)>,
    /// Whether the program has `GENERICS`.
    generics: bool,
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
        boxes: Vec::new(),
        generics: false,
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
        self.generics = self.rng.percent(50);
        if self.generics {
            self.line(GENERICS);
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
        for (name, _) in self.boxes.clone() {
            self.line(&format!("puts {name}, {name}.get"));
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
        let boxes = std::mem::take(&mut self.boxes);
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
        self.boxes = boxes;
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
        let boxes = self.boxes.len();
        self.indent += 1;
        self.block(count);
        self.indent -= 1;
        self.vars.truncate(visible);
        self.pairs.truncate(pairs);
        self.boxes.truncate(boxes);
    }

    fn statement(&mut self) {
        self.cost += self.times;
        let nested = self.indent > 4;
        if self.nils && self.rng.percent(20) {
            return self.with_nil();
        }
        if self.generics && self.rng.percent(15) {
            return self.with_box();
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
                self.line(&format!("puts pick_{}!({pick}, {value})", ty.field()));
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
            // If both branches leave, code below does not run, and `T` is not known there.
            let value = if self.rng.percent(20) && !(self.generics && exits) {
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
        if self.generics && self.rng.percent(12) {
            return self.generic(ty, deeper);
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
