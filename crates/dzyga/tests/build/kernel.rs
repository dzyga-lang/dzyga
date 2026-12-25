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
puts 6";
    assert_eq!(same("kernel", source), done("10\nlog\n5\n6\n"));
}

/// What cannot be compiled yet is the same with `Kernel.` and without it.
#[test]
fn not_supported_yet() {
    let errors = ["exit 3", "x = gets rescue nil"].map(|code| {
        let first = |name: &str, code: &str| {
            let (_, _, errors) = dzyga(&save(name, code), &["build", "a.dzg"]);
            let line = errors.lines().next().unwrap_or_default().to_string();
            line.split_once(": ")
                .map(|(_, message)| message.to_string())
        };
        let full = code
            .replace("exit", "Kernel.exit")
            .replace("gets", "Kernel.gets");
        (first("kernel_short", code), first("kernel_full", &full))
    });
    for (short, full) in errors {
        assert_eq!(full, short);
    }
}
