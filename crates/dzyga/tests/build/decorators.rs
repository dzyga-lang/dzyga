//! Decorators.

use super::*;

#[test]
fn decorators() {
    let shown = "decorator shown(n : Int = 3)\n  around do |call|\n    n += 1\n    puts n, call.name\n    \
                 try call.run\n  end\nend\n";
    let end = same(
        "decorators",
        &format!(
            "{shown}@shown\ndef add(a : Int, b : Int = 2) : Int\n  a + b\nend\nputs add(1)\nstruct \
             P\n  x : Int\n  @shown(7)\n  @shown\n  def move(by : Int)\n    x += by\n  end\nend\np = \
             P.new(x: 1)\np.move(2)\nputs p.x\n"
        ),
    );
    assert_eq!(end, done("4\nadd\n3\n8\nmove\n4\nmove\n3\n"));

    let args =
        "decorator shown\n  around do |call|\n    puts call.args\n    try call.run\n  end\nend\n";
    check_errors(
        "decorator_args",
        &format!("{args}@shown\ndef f(x : Int) : Int\n  x\nend\nputs f(1)"),
        &[("3:10", "not supported yet: `call.args`")],
    );
    check_errors(
        "memoized",
        "class A\n  @memoized\n  def f : Int\n    1\n  end\nend\nputs A.new.f",
        &[("7:6", "not supported yet: an object of `A`")],
    );
}
