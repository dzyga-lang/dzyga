//! What a program prints.

use super::*;

#[test]
fn own_panic_keeps_the_output() {
    let source = "n = 3\nputs \"a\"\n  panic \"too small: #{n}\"\nputs \"b\"";
    let (code, output, errors) = same("own_panic", source);
    assert_eq!((code, &*output), (Some(1), "a\n"));
    assert!(
        errors.starts_with("a.dzg:3:3: PanicError: too small: 3\n"),
        "{errors}"
    );
}

#[test]
fn panic_when_the_result_is_not_needed() {
    let source = "zero = 0\nx = 1 / zero\nputs 5";
    same_panic("unused", source, "2:5", "division by zero");
}

#[test]
#[cfg(unix)]
fn closed_output() {
    let source = "for n in 1..100000\n  puts n\nend";
    let folder = save("closed", source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    let into_closed = |mut command: Command| {
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stdout.take());
        outcome(child.wait_with_output().unwrap())
    };
    let compiled = into_closed(Command::new(folder.join("a")));
    assert_eq!(compiled, into_closed(command(&folder, &["run", "a.dzg"])));
    assert_eq!(compiled.0, Some(1));
    assert!(compiled.2.starts_with("dzyga: "), "{}", compiled.2);
}

#[test]
fn names_of_errors() {
    let start = "def deep(n : Int) : Int\n  deep(n + 1) + 1\nend\ndef half(n : Int) : Int\n  \
                 requires n > 0\n  ensures result > 1\n  n / 2\nend\nitems = [1, 2]\n\
                 none = items.size - 2\n";
    for (i, (code, name)) in [
        ("puts 1 / none", "ZeroDivisionError"),
        ("puts 1.5 % none", "ZeroDivisionError"),
        ("puts 9223372036854775807 + items[0]", "OverflowError"),
        ("puts 1e300 * (1e300 + none)", "OverflowError"),
        ("puts 1 << (none - 1)", "MathError"),
        ("puts items[none + 5]", "IndexError"),
        ("puts deep(none)", "RecursionError"),
        ("puts half(none)", "RequiresError"),
        ("puts half(2)", "EnsuresError"),
        ("for n in items\n  items << n\nend", "ChangedWhileReadError"),
        ("panic \"stop #{none}\"", "PanicError"),
    ]
    .iter()
    .enumerate()
    {
        let (code_, _, errors) = same(&format!("names_{i}"), &format!("{start}{code}"));
        assert_eq!(code_, Some(1), "{code}");
        assert!(errors.contains(&format!(": {name}: ")), "{errors}");
        assert!(!errors.contains("panic: "), "{errors}");
    }
}
