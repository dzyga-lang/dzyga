//! Parsing text that is entered in parts.

use std::fs;
use std::path::Path;

use dzyga_syntax::ast::{BlockArg, Expr, ExprKind};
use dzyga_syntax::{Broken, Macros, Part, Tree, check_last, macro_names, parse_part};

fn parse(source: &str) -> Result<Tree, Broken> {
    let names = macro_names(source);
    let mut part = Part::new(source, 0);
    part.macros = Macros::Any(&names);
    part.read().map(|read| read.tree)
}

#[track_caller]
fn check_unfinished(source: &str) {
    match parse(source) {
        Ok(_) => panic!("parsed: {source:?}"),
        Err(broken) => assert!(broken.unfinished, "{source:?}: {:?}", broken.errors),
    }
}

#[track_caller]
fn check_wrong(source: &str) {
    match parse(source) {
        Ok(_) => panic!("parsed: {source:?}"),
        Err(broken) => assert!(!broken.unfinished, "{source:?}: {:?}", broken.errors),
    }
}

fn examples() -> Vec<(String, String)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let files = fs::read_dir(folder).unwrap().map(|file| file.unwrap());
    let files = files.filter(|file| {
        let path = file.path();
        path.extension().is_some_and(|end| end == "dzg")
    });
    let files = files.map(|file| {
        let name = file.file_name().into_string().unwrap();
        (name, fs::read_to_string(file.path()).unwrap())
    });
    files.collect()
}

#[test]
fn example_cut_after_any_line_is_unfinished() {
    let examples = examples();
    assert!(examples.len() > 15);
    for (name, source) in examples {
        let ends = source.match_indices('\n').map(|(at, _)| at + 1);
        for end in ends {
            if let Err(broken) = parse(&source[..end]) {
                let line = source[..end].lines().count();
                assert!(broken.unfinished, "{name}:{line}: {:?}", broken.errors);
            }
        }
    }
}

#[test]
fn unfinished_code() {
    for source in [
        "(\n",
        "(1 +\n",
        "f(1,\n",
        "f(\n",
        "[\n",
        "[1,\n",
        "[1\n",
        "x = {\n",
        "x = {\"a\" => 1,\n",
        "x = {\"a\" =>\n",
        "[1].map { |x|\n",
        "[1].map do |x|\n  x\n",
        "f = ->(x) {\n",
        "x = \"\"\"\n",
        "x = \"\"\"\n  a\n",
        "x = \"\"\"\n  a #{\n",
        "x = \"\"\"\n  a #{1 +\n",
        "1 +\n",
        "1 &\n",
        "foo &\n",
        "x = 1 |\n",
        "1 ^\n",
        "1 <<\n",
        "1 >>\n",
        "~\n",
        "ok ||\n",
        "a ?\n",
        "a ? raise e :\n",
        "[*a,\n",
        "[1, *a\n",
        "Set[*a,\n",
        "x = ..\n",
        "x = ...\n",
        "items[..\n",
        "a, *rest =\n",
        "x &=\n",
        "x |=\n",
        "x ^=\n",
        "x <<=\n",
        "x >>=\n",
        "x =\n",
        "true &&\n",
        "x = true ? 1 :\n",
        "[1].\n",
        "x, y =\n",
        "def f\n",
        "def f(a : Int,\n",
        "class A\n",
        "struct A\n",
        "struct Pair(A, B)\n",
        "struct Email(String)\n  def f : Int\n    1\n  end\n",
        "class A\n  def f\n  end\n",
        "module A\n",
        "enum A\n",
        "if true\n",
        "if true\n  1\nelse\n",
        "unless true\n",
        "unless true\n  1\nelse\n",
        "def f\n  unless 1\n",
        "while true\n",
        "case 1\n",
        "case 1\nin 1\n",
        "begin\n  1\nrescue Error\n",
        "test \"a\" do\n",
    ] {
        check_unfinished(source);
    }
}

#[test]
fn wrong_code_is_not_unfinished() {
    for source in [
        "x = \"abc\n",
        "x = \"abc #{1\n",
        "x = \"#{f(1}\"\n",
        "x = \"#{1 +}\"\n",
        "x = 'a' + \"\"\"\n",
        "end\n",
        "struct Pair(Int, String)\n",
        "1 + * 2\n",
        "def f\n  1 + * 2\n",
        "f(1]\n",
        "if\n",
        "def f(a, a)\nend\n",
        "break\n",
        "until x\n",
        "x = until y\n",
        "unless\n",
        "def f\n  until 1\n",
        "unless a\n  1\nelsif b\n",
        "case 5\nwhen 1\n",
        "case 5\nin 0 then 1\nwhen 1\n",
        // `raise` without a value is an error at once, as after `??`.
        "ok ?? raise\n",
        "ok || raise\n",
        "ok ? 1 : raise\n",
    ] {
        check_wrong(source);
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn one(source: &str, locals: &[&str]) -> Expr {
    let mut tree = parse_part(source, 0, &names(locals)).unwrap();
    assert_eq!(tree.body.len(), 1);
    tree.body.remove(0)
}

fn is_local(expr: &Expr) -> bool {
    matches!(&expr.kind, ExprKind::Local(name) if name == "x")
}

#[test]
fn known_variables() {
    assert!(is_local(&one("x\n", &["x"])));
    assert!(!is_local(&one("x\n", &[])));

    let ExprKind::Call { block, .. } = one("[1].map { |n| x }\n", &["x"]).kind else {
        panic!("it is a call");
    };
    let Some(BlockArg::Code(block)) = block else {
        panic!("it has a block");
    };
    assert!(is_local(&block.body[0]));

    let ExprKind::Lambda(lambda) = one("->() { x }\n", &["x"]).kind else {
        panic!("it is a lambda");
    };
    assert!(is_local(&lambda.body[0]));

    // A function does not see outer variables.
    let ExprKind::Def(def) = one("def f\n  x\nend\n", &["x"]).kind else {
        panic!("it is a function");
    };
    assert!(!is_local(&def.body[0]));
}

#[test]
fn variables_after_the_part() {
    let source = "y = 1\nif true\n  z = 2\nend\na, b = f(x)\nx = 3\n";
    let tree = parse_part(source, 0, &names(&["x"])).unwrap();
    assert_eq!(tree.locals, ["x", "y", "a", "b"]);
}

#[test]
fn closed_variable_is_a_function_from_another_part() {
    let read = "if true\n  total = 1\nend\ntotal\n";
    let alone = [parse(read).unwrap()];
    assert_eq!(check_last(&alone).unwrap_err().len(), 1);

    let function = parse("def total : Int\n  1\nend\n").unwrap();
    let start = "def total : Int\n  1\nend\n".len() + 1;
    let trees = [function, parse_part(read, start, &[]).unwrap()];
    assert_eq!(check_last(&trees), Ok(()));
}
