//! Консоль: ввод дописывает программу, а всё прежнее остаётся как было.

use dzyga_ir::{Console, InstrKind};
use dzyga_syntax::{Sources, parse_part};

struct Inputs {
    sources: Sources,
    console: Console,
}

impl Inputs {
    fn new() -> Self {
        let sources = Sources::default();
        let console = Console::open(&[], &sources).console.unwrap();
        Self { sources, console }
    }

    /// Номер функции ввода или тексты ошибок.
    fn add(&mut self, text: &str) -> Result<usize, Vec<String>> {
        let start = self.sources.next_start();
        let tree = parse_part(text, start, &self.console.vars()).unwrap();
        self.sources.add("(console)", text);
        let added = self.console.add(&tree);
        let messages = |errors: Vec<_>| errors.into_iter().map(|e: dzyga_syntax::Error| e.message);
        added.func.map_err(|errors| messages(errors).collect())
    }

    #[track_caller]
    fn check_error(&mut self, text: &str, message: &str) {
        assert_eq!(self.add(text), Err(vec![message.to_string()]));
    }

    fn ir(&self) -> String {
        self.console.program().to_string()
    }

    /// Текст IR одной функции.
    fn function(&self, name: &str) -> String {
        let ir = self.ir();
        let start = format!("fn {name}");
        let from = ir.rfind(&start).unwrap_or_else(|| panic!("{ir}"));
        let text = &ir[from..];
        text.split("\n\n").next().unwrap().trim().to_string()
    }
}

const ALL: &str = "def f(x : Int = 1) : Int
  [1].each { |n| puts n }
  x
end
class A
  a : Int = 2
  def name : Int
    f
  end
end
enum Color
  red
end
module Shop
  MAX = 3
end
g = ->(n) { n + f }
";

#[test]
fn old_functions_do_not_change() {
    let mut inputs = Inputs::new();
    inputs.add(ALL).unwrap();
    let before = inputs.console.program().clone();
    // Те же имена и новые: функция, класс, блок и лямбда.
    inputs.add(ALL).unwrap();
    inputs
        .add("class B < A\n  def name : Int\n    5\n  end\nend\nh = ->() { g }\n")
        .unwrap();
    let after = inputs.console.program();
    assert_eq!(
        after.functions[..before.functions.len()],
        before.functions[..]
    );
    assert_eq!(after.classes[..before.classes.len()], before.classes[..]);
    assert_eq!(after.enums[..before.enums.len()], before.enums[..]);
    assert_eq!(
        after.constants[..before.constants.len()],
        before.constants[..]
    );
    assert_eq!(after.classes.len(), 3);
}

#[test]
fn variables_live_in_cells() {
    let mut inputs = Inputs::new();
    inputs.add("x = 1\n").unwrap();
    assert_eq!(inputs.console.vars(), ["x"]);
    let first = inputs.console.program().functions.last().unwrap();
    assert_eq!((first.cells, first.params), (1, 0));

    inputs.add("y = x\nx += 1\n").unwrap();
    assert_eq!(inputs.console.vars(), ["x", "y"]);
    let second = inputs.console.program().functions.last().unwrap();
    assert_eq!(second.cells, 2);
    let ir = inputs.function("<console>");
    assert!(ir.starts_with("fn <console>[x.0, y.1]()"), "{ir}");
    assert!(ir.contains("*y.1 = ") && ir.contains("*x.0 = "), "{ir}");

    // Лямбда получает ту же ячейку, а не новую.
    let id = inputs.add("f = ->() { x }\n").unwrap();
    let instrs = &inputs.console.program().functions[id].blocks[0].instrs;
    let is_new = |kind: &InstrKind| matches!(kind, InstrKind::NewCell(_));
    assert!(!instrs.iter().any(|instr| is_new(&instr.kind)));
    let mut kinds = instrs.iter().map(|instr| &instr.kind);
    assert!(kinds.any(|kind| matches!(kind, InstrKind::Lambda { cells, .. } if *cells == [0])));
}

#[test]
fn variable_without_a_value_is_forgotten() {
    let mut inputs = Inputs::new();
    inputs.add("x = 1\ny = 2\nz = 3\n").unwrap();
    inputs.console.keep(&[true, false, true], |_| true);
    assert_eq!(inputs.console.vars(), ["x", "z"]);
}

#[test]
fn type_of_a_variable_is_remembered() {
    let mut inputs = Inputs::new();
    inputs.add("x : Float = 1\n").unwrap();
    inputs.add("x = 2\n").unwrap();
    let ir = inputs.function("<console>");
    assert!(ir.contains("2.0"), "{ir}");
}

#[test]
fn error_leaves_nothing() {
    let mut clean = Inputs::new();
    let mut broken = Inputs::new();
    for inputs in [&mut clean, &mut broken] {
        inputs.add(ALL).unwrap();
    }
    for text in [
        "def f : Int\n  2\nend\ny = nothing\n",
        "class A\n  def other : Int\n    nothing\n  end\nend\n",
        "module Shop\n  MIN = 1\n  def b : Int\n    nothing\n  end\nend\n",
        "z = 1\n[1].each { |n| nothing }\n",
        "enum Color\n  blue\nend\nk = ->() { nothing }\n",
    ] {
        broken.check_error(
            text,
            "`nothing` не знаю: нет ни переменной, ни функции с таким именем",
        );
    }
    let next = "q = A.new.name + f + Shop::MAX\nColor.red\n";
    assert_eq!(clean.add(next), broken.add(next));
    assert_eq!(clean.ir(), broken.ir());
    assert_eq!(clean.console.vars(), broken.console.vars());
}

#[test]
fn names_can_be_declared_again() {
    let mut inputs = Inputs::new();
    for text in [
        "def a : Int\n  1\nend\n",
        "class A\nend\n",
        "struct S\n  x : Int\nend\n",
        "enum E\n  one\nend\n",
        "error Lost\nend\n",
        "X = 1\n",
        "module M\n  X = 1\n  def a : Int\n    1\n  end\nend\n",
        // Тем же именем можно назвать и другое.
        "X = 2\n",
        "enum A\n  one\nend\n",
        "module S\nend\n",
        "class M\nend\n",
    ] {
        assert!(inputs.add(text).is_ok(), "{text}");
        assert!(inputs.add(text).is_ok(), "{text}");
    }
}

#[test]
fn names_do_not_repeat_in_one_input() {
    let mut inputs = Inputs::new();
    for _ in 0..2 {
        inputs.check_error("def a\nend\ndef a\nend\n", "функция `a` уже есть");
        inputs.check_error("class A\nend\nclass A\nend\n", "класс `A` уже есть");
        inputs.check_error("X = 1\nX = 2\n", "константа `X` уже есть, менять её нельзя");
        inputs.check_error("module M\nend\nmodule M\nend\n", "модуль `M` уже есть");
        inputs
            .add("def a\nend\nclass A\nend\nX = 1\nmodule M\nend\n")
            .unwrap();
    }
}

#[test]
fn child_of_an_old_class_is_checked() {
    let mut inputs = Inputs::new();
    inputs
        .add("class A\n  private id : Int = 1\n  def name : Int\n    1\n  end\nend\n")
        .unwrap();
    inputs.check_error(
        "class B < A\n  id : Int = 2\nend\n",
        "`id` это `private` поле класса `A`, назови поле иначе",
    );
    inputs.check_error(
        "class B < A\n  def name : String\n    \"\"\n  end\nend\n",
        "тип результата `name` должен быть как у класса `A`: `def name : Int`",
    );
    // Новое имя закрывает прежнее и здесь, поэтому это круг, как в файле.
    inputs.check_error("class A < A\nend\n", "класс `A` наследует сам себя");
}

#[test]
fn tests_and_return_are_errors() {
    let mut inputs = Inputs::new();
    let message = "тесты консоль не выполняет. Напиши их в файл и запусти: \
                   `dzyga test файл.dzg`";
    inputs.check_error("test \"a\" do\nend\n", message);
    inputs.check_error("describe \"a\" do\n  it \"b\" do\n  end\nend\n", message);
    inputs.check_error("return 1\n", "`return` вне функции и лямбды");
    inputs.add("1\n").unwrap();
}
