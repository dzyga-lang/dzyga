//! Full names of built-in functions.

use super::*;

#[test]
fn full_names() {
    let source = "\
module Log
  def puts(n : Int)
    puts_twice(n)
    Kernel.puts \"log\", n
  end
  def puts_twice(n : Int)
    Kernel.puts n * 2
  end
end
Log.puts(5)
Kernel.exit 3";
    let expected = (Some(3), "10\nlog\n5\n".into(), String::new());
    assert_eq!(same("kernel", source), expected);
}
