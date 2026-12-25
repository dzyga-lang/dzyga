//! Classes.

use super::*;

#[test]
fn own_new_does_not_compile() {
    let class = "class P\n  x : Int\n  def self.new : P\n    super(x: 1)\n  end\nend\n";
    let expected = [("3:18", "type `P`"), ("4:5", "an object of `P`")];
    check_errors("own_new", &format!("{class}p = P.new"), &expected);
}
