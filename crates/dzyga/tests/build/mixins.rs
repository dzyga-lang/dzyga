//! Mixins and `extend`.

use super::*;

#[test]
fn mixins_are_not_supported() {
    let shape =
        "mixin Shape\n  abstract def area : Int\n  def twice : Int\n    area * 2\n  end\nend\n";
    let source = format!(
        "{shape}struct Square\n  include Shape\n  area : Int\nend\nputs Square.new(area: 2).twice"
    );
    check_errors(
        "mixins",
        &source,
        &[("8:11", "not supported yet: `include`")],
    );
    check_errors(
        "comparable",
        "def f(x : Comparable) : Bool\n  x > x\nend\nputs f(2)",
        &[("1:11", "not supported yet: type `Comparable`")],
    );
    check_errors(
        "enumerable",
        "puts [1, 2].reject { |n| n > 1 }\nputs [1, 2].first(1)",
        &[
            ("1:6", "not supported yet: a call with a block"),
            ("2:6", "not supported yet: method `first` of an array"),
        ],
    );
    // A mixin that nobody uses is not in the way.
    same("mixin_alone", &format!("{shape}puts 1"));
}

/// A method of an extension is an ordinary function. Mixins do not work yet.
#[test]
fn extensions() {
    let int = "extend Int\n  def open(x : Int = self + 1) : Int\n    helper + x\n  end\n  private\n  \
               def helper : Int\n    self * 10\n  end\nend\nputs 5.open, 5.open(1), (-7).open\n";
    let point = "struct P\n  x : Int\n  y : Int = 2\nend\nextend P\n  def sum : Int\n    \
                 x + self.y + diff\n  end\n  def diff : Int\n    x - y\n  end\n  \
                 def moved(by : Int) : P\n    P.new(x: x + by, y: y)\n  end\nend\n\
                 p = P.new(x: 5)\nputs p.sum, p.moved(3).sum, p\n";
    let end = same("extensions", &format!("{int}{point}"));
    assert_eq!(end, done("56\n51\n-76\n10\n16\nP(x: 5, y: 2)\n"));

    let mixin =
        "mixin Sized\n  abstract def width : Int\n  def twice : Int\n    width * 2\n  end\nend\n";
    let sized = |ty: &str| {
        format!("{mixin}extend {ty}\n  include Sized\n  def width : Int\n    1\n  end\nend\n")
    };
    let soon = "not supported yet";
    check_errors(
        "extension_mixin",
        &format!("{}puts true.twice", sized("Bool")),
        &[("13:6", &format!("{soon}: a method of a mixin"))],
    );
    check_errors(
        "extension_mixin_type",
        &format!(
            "{}def show(s : Sized) : Int\n  s.width\nend\nputs show(true)",
            sized("Bool")
        ),
        &[("13:14", &format!("{soon}: type `Sized`"))],
    );
    check_errors(
        "extension_mixin_struct",
        &format!(
            "struct P\n  x : Int\nend\n{}puts P.new(x: 1).twice",
            sized("P")
        ),
        &[("11:11", &format!("{soon}: `include`"))],
    );
    check_errors(
        "extension_array",
        "extend Array\n  def second : T\n    self[1]\n  end\nend\nputs [1, 2].second",
        &[(
            "6:6",
            &format!("{soon}: a call of a function with `forall`"),
        )],
    );
    assert_eq!(
        same(
            "extension_alone",
            &format!("{}puts true.width", sized("Bool"))
        ),
        done("1\n")
    );
}
