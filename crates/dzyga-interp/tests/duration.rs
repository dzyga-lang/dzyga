//! `Duration` and `5.seconds`.

use dzyga_ir::lower;
use dzyga_syntax::parse;

mod common;

use common::{dynamic, execute, launch_program};

#[track_caller]
fn check(code: &str, expected: &str) {
    let lowered = lower(&parse(code).unwrap());
    assert_eq!(lowered.type_errors, [], "{code}");
    assert_eq!(execute(code), (expected.into(), None), "{code}");
}

#[test]
fn value() {
    let code = "d = Duration.new(seconds: 90)\nputs d.seconds\nputs d == 90.seconds\nputs d";
    check(code, "90\ntrue\nDuration(seconds: 90)\n");
}

#[test]
fn minutes() {
    check(
        "puts 1.minutes, 10.minutes == 600.seconds",
        "Duration(seconds: 60)\ntrue\n",
    );
    let own = "extend Int as TimeUnits\n  def minutes : Int\n    self * 1000\n  end\nend\n";
    check(&format!("{own}puts 5.minutes"), "5000\n");
}

#[test]
fn comparison() {
    let code = "puts 5.seconds < 30.seconds, 5.seconds > 30.seconds\n\
                puts [3.seconds, 1.seconds].max!.seconds";
    check(code, "true\nfalse\n3\n");
}

#[test]
fn own_type() {
    let own = "struct Duration\n  hours : Int\nend\n";
    check(&format!("{own}puts Duration.new(hours: 2).hours"), "2\n");
    // The method gives the type of the language.
    check(
        &format!("{own}puts Duration.new(hours: 2).hours, 5.seconds.seconds"),
        "2\n5\n",
    );
}

#[test]
fn dynamic_file() {
    let code = "def id(x) : Dynamic\n  x\nend\nputs 5.seconds.seconds, id(7).seconds, 5.send(:seconds) == 5.seconds";
    let mut out = Vec::new();
    let program = dynamic(code);
    let stop = launch_program(
        &program,
        code,
        &[],
        &mut std::io::empty(),
        &mut out,
        &mut std::io::sink(),
    );
    assert!(stop.is_none(), "{stop:?}");
    let expected = "5\nDuration(seconds: 7)\ntrue\n";
    assert_eq!(String::from_utf8(out).unwrap(), expected);
}

/// The library is taken for any single use of `seconds`.
#[test]
fn only_use_in_a_dynamic_file() {
    for (code, expected) in [
        ("puts 5.seconds", "Duration(seconds: 5)\n"),
        ("puts 5.seconds.seconds", "5\n"),
        ("puts 5.minutes", "Duration(seconds: 300)\n"),
        ("puts [5].map(&:minutes)", "[Duration(seconds: 300)]\n"),
        ("puts 5.seconds.to_s", "Duration(seconds: 5)\n"),
        ("puts 5.seconds.hash == 1", "false\n"),
        ("puts 5.send(:seconds)", "Duration(seconds: 5)\n"),
        ("puts 5.respond_to?(:seconds)", "true\n"),
        ("puts [5].map(&:seconds)", "[Duration(seconds: 5)]\n"),
    ] {
        let mut out = Vec::new();
        let stop = launch_program(
            &dynamic(code),
            code,
            &[],
            &mut std::io::empty(),
            &mut out,
            &mut std::io::sink(),
        );
        assert!(stop.is_none(), "{code}\n{stop:?}");
        assert_eq!(String::from_utf8(out).unwrap(), expected, "{code}");
    }
}

#[test]
fn own_method() {
    let own = "extend Int\n  def seconds : Int\n    self * 1000\n  end\nend\n";
    check(&format!("{own}puts 5.seconds"), "5000\n");
    // The type of the language is in the program too.
    let code = format!("{own}puts 5.seconds, Duration.new(seconds: 5)");
    check(&code, "5000\nDuration(seconds: 5)\n");
}

#[test]
fn another_type() {
    let code = "\"5\".seconds";
    let lowered = lower(&parse(code).unwrap());
    let [error] = &lowered.type_errors[..] else {
        panic!("{:?}", lowered.type_errors);
    };
    assert!(error.message.contains("`seconds`"), "{error:?}");
    assert!(error.message.contains("`String`"), "{error:?}");
}
