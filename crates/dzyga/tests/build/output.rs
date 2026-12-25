//! What a program prints.

use super::*;

#[test]
fn own_panic_keeps_the_output() {
    let source = "n = 3\nputs \"a\"\n  panic \"too small: #{n}\"\nputs \"b\"";
    let (code, output, errors) = same("own_panic", source);
    assert_eq!((code, &*output), (Some(1), "a\n"));
    assert!(
        errors.starts_with("a.dzg:3:3: panic: too small: 3\n"),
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
