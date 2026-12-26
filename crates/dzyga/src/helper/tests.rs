//! What Tab offers in the console without a terminal.

use dzyga_macro::{Around, Env, Expander, Files};
use dzyga_syntax::Sources;

use super::*;

/// The console after these inputs. They are not run, `vars` are the ones that have got a value.
struct Typed {
    ir: Console,
    macros: Expander,
    sources: Sources,
}

fn after(inputs: &[&str]) -> Typed {
    let sources = Sources::default();
    let ir = Console::open(&[], &sources).console;
    let mut typed = Typed {
        ir: ir.unwrap_or_else(|errors| panic!("{errors:?}")),
        macros: Expander::default(),
        sources,
    };
    for text in inputs {
        let vars = typed.ir.vars();
        let around = || Around {
            vars: &vars,
            stop: None,
        };
        let start = typed.sources.next_start();
        let tree = typed.macros.parse_input(text, start, around());
        let tree = tree.unwrap_or_else(|broken| panic!("{text}: {:?}", broken.errors));
        typed.sources.add("(console)", *text);
        let env = &mut Env {
            log: &mut std::io::sink(),
            files: &Files::default(),
        };
        let tree = typed
            .macros
            .add_input(&mut typed.sources, tree, around(), env);
        let tree = tree.unwrap_or_else(|errors| panic!("{text}: {errors:?}"));
        if tree.body.is_empty() {
            continue;
        }
        let added = typed.ir.add(&tree).func;
        added.unwrap_or_else(|errors| panic!("{text}: {errors:?}"));
    }
    typed
}

impl Typed {
    /// What Tab offers instead of the last word.
    fn offers(&mut self, before: &str) -> Vec<String> {
        match self.answer(Question::Complete(before)) {
            Answer::Complete(_, names) => names,
            Answer::IsUnfinished(_) => unreachable!("the question was another one"),
        }
    }

    fn is_unfinished(&mut self, text: &str) -> bool {
        matches!(
            self.answer(Question::IsUnfinished(text)),
            Answer::IsUnfinished(true)
        )
    }

    fn answer(&mut self, question: Question) -> Answer {
        let docs = || Some(vec!["Account".to_string(), "Account.withdraw".to_string()]);
        let mut helper = Helper {
            vars: self.ir.vars(),
            ir: &mut self.ir,
            macros: &self.macros,
            stopped: None,
            start: self.sources.next_start(),
            command: None,
            docs: Some(&docs),
        };
        helper.answer(question)
    }

    #[track_caller]
    fn check(&mut self, before: &str, names: &[&str]) {
        assert_eq!(self.offers(before), names, "{before}");
    }
}

#[test]
fn names() {
    let mut typed = after(&[
        "class Account\nend",
        "module Shop\n  MAX = 1\nend",
        "LIMIT = 5",
        "def load : String\n  \"a\"\nend",
        "macro twice(code)\n  quote\n    $code\n  end\nend",
        "customer = 1",
    ]);
    typed.check("Acc", &["Account"]);
    typed.check("Sho", &["Shop"]);
    typed.check("LIM", &["LIMIT"]);
    typed.check("loa", &["load"]);
    typed.check("twi", &["twice"]);
    typed.check("1 + cust", &["customer"]);
    typed.check("put", &["puts"]);
    typed.check("Kern", &["Kernel"]);
    let all = ["dbg", "exit", "gets", "loop", "marks", "puts"];
    typed.check("Kernel.", &all);
    typed.check("puts Kernel.ge", &["gets"]);
    typed.check("::Kernel.", &all);
    typed.check("whi", &["while"]);
    typed.check("Strin", &["String"]);
    typed.check("Enumer", &["Enumerable"]);
    typed.check("InputE", &["InputError"]);
    typed.check("\"a #{cust", &["customer"]);
    typed.check("puts \"a\"\ncust", &["customer"]);
    for nothing in [
        "\"cust",
        "# cust",
        "\"#{1} cust",
        "\"\"\"\ncust",
        ":cust",
        "5",
        "\"a\"",
        "zzz",
    ] {
        typed.check(nothing, &[]);
    }
    assert!(typed.offers("1 + ").len() > 50);
}

#[test]
fn names_of_an_unfinished_function() {
    let mut typed = after(&["customer = 1"]);
    // A function does not see variables of the console, but sees its parameters.
    typed.check("def f(custom : Int)\n  cust", &["custom"]);
    typed.check("def f\nend\ncust", &["customer"]);
    typed.check("[1].map { |cust_id| cust", &["cust_id", "customer"]);
    typed.check("def f(customer : String)\n  customer.up", &[]);
    typed.check("[\"a\"].map { |customer| customer.ab", &[]);
    typed.check("customer.ab", &["abs"]);
}

#[test]
fn documented_names() {
    let mut typed = after(&[]);
    typed.check("do", &["do", "doc"]);
    typed.check("1 + do", &["do"]);
    typed.check("doc Acc", &["Account", "Account.withdraw"]);
    typed.check("doc Account.w", &["Account.withdraw"]);
    let mut typed = after(&["doc = 1"]);
    typed.check("doc Acc", &[]);
}

#[test]
fn methods() {
    let mut typed = after(&[
        "class Account\n  owner : String = \"a\"\n  private secret_id : Int = 1\n  def withdraw : Int\n    1\n  end\n  \
         private def wipe : Int\n    2\n  end\n  def self.warm : Int\n    3\n  end\nend",
        "acc = Account.new",
        "n = 5",
        "name = [\"a\"].first",
        "def load : String\n  \"a\"\nend",
        "extend Int\n  def twice : Int\n    self * 2\n  end\nend",
        "f = ->(x : Int) { x }",
    ]);
    typed.check("\"abc\".upc", &["upcase"]);
    typed.check("n.upc", &[]);
    typed.check("n.twi", &["twice"]);
    typed.check("acc.w", &["withdraw"]);
    typed.check("acc.own", &["owner"]);
    typed.check("acc.secret", &[]);
    typed.check("name?.upc", &["upcase"]);
    typed.check("name.upc", &[]);
    typed.check("load().upc", &["upcase"]);
    typed.check("load.upc", &["upcase"]);
    typed.check("f.ca", &["call"]);
    typed.check("nothing.up", &[]);
    typed.check("[1, 2].map { |x| x.to_s }.fir", &["first"]);
    typed.check("[\"a\"][0].upc", &["upcase"]);
    typed.check("puts \"a\".strip.upc", &["upcase"]);
    typed.check("puts [1].fir", &["first"]);
    typed.check("(1 + 2).ab", &["abs"]);
    typed.check("\"#{\"a\".upc", &["upcase"]);
    typed.check("1..2.ab", &["abs"]);
    // Nothing has changed.
    assert_eq!(typed.ir.vars(), ["acc", "n", "name", "f"]);
}

#[test]
fn names_of_types() {
    let mut typed = after(&[
        "enum Color\n  red\n  green\nend",
        "module Shop\n  MAX = 1\n  class Cart\n    LIMIT = 2\n  end\n  def total : Int\n    1\n  end\nend",
        "class Account\n  def self.warm : Int\n    3\n  end\n  private def self.cold : Int\n    3\n  end\nend",
    ]);
    typed.check("Color.r", &["red"]);
    typed.check("Color.", &["green", "red"]);
    typed.check("Shop::M", &["MAX"]);
    typed.check("Shop::", &["Cart", "MAX"]);
    typed.check("Shop.t", &["total"]);
    typed.check("Shop::Cart.n", &["new"]);
    typed.check("Shop::Cart::", &["LIMIT"]);
    typed.check("Shop::MAX.ab", &["abs"]);
    typed.check("Account.", &["new", "warm"]);
    typed.check("Log.", &["debug", "error", "info", "warn"]);
    typed.check("JSON.", &["parse"]);
    typed.check("Nothing.", &[]);
    typed.check("Nothing::", &[]);
}

/// Tab and Enter can be pressed anywhere, and nothing changes in the console.
#[test]
fn any_place_of_examples() {
    let mut typed = after(&[
        "x = 1",
        "class Own\n  def one : Int\n    1\n  end\nend",
        "own = Own.new",
    ]);
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut count = 0;
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|end| end != "dzg") {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap();
        // After each dot there is an expression to look at.
        let dots = text.match_indices(['.', ':']).map(|(at, _)| at + 1);
        let lines = text.match_indices('\n').map(|(at, _)| at);
        let middles = text.match_indices(' ').map(|(at, _)| at).step_by(7);
        for end in dots.chain(lines).chain(middles) {
            let line = text[..end].rfind('\n').map_or(0, |at| at + 1);
            typed.offers(&text[line..end]);
            // The whole text is long, and it is slow to read it so many times.
            if count % 10 == 0 {
                typed.offers(&text[..end]);
                typed.is_unfinished(&text[..end]);
            }
            typed.is_unfinished(&text[line..end]);
            count += 1;
        }
    }
    assert!(count > 3000, "{count}");
    assert_eq!(typed.ir.vars(), ["x", "own"]);
    typed.check("own.on", &["one"]);
    let start = typed.sources.next_start();
    let around = Around {
        vars: &["x".to_string(), "own".to_string()],
        stop: None,
    };
    let tree = typed.macros.parse_input("y = own.one + x", start, around);
    let added = typed
        .ir
        .add(&tree.unwrap_or_else(|_| panic!("it is correct")))
        .func;
    assert!(added.is_ok());
    assert_eq!(typed.ir.vars(), ["x", "own", "y"]);
}

/// Expanding a macro runs its code.
#[test]
fn macros_on_the_left_are_not_run() {
    let mut typed = after(&["macro text\n  quote\n    \"a\"\n  end\nend"]);
    typed.check("text.upc", &[]);
    typed.check("text().upc", &[]);
}

#[test]
fn names_from_the_top() {
    let mut typed = after(&[
        "module Httpd\n  MAX = 1\n  def get : Int\n    1\n  end\nend",
        "module Shop\n  module Httpd\n    MIN = 1\n  end\nend",
    ]);
    typed.check("puts ::Ht", &["Httpd"]);
    typed.check("puts ::Httpd::M", &["MAX"]);
    typed.check("puts ::Httpd.g", &["get"]);
    typed.check("::Log.inf", &["info"]);
    typed.check("puts Shop::Httpd::M", &["MIN"]);
}
