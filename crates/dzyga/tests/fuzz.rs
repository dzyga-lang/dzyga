//! Random programs with numbers in `dzyga run` and after `dzyga build`. The programs are the same
//! every time. The long run: `crates/dzyga-fuzz/README.md`. These tests need `clang`.

use std::path::Path;

use dzyga_fuzz::known::is_known;
use dzyga_fuzz::{Case, Checker, Corpus, Kind};

#[track_caller]
fn check(kind: Kind, seeds: std::ops::Range<u64>) {
    let checker = Checker {
        dzyga: env!("CARGO_BIN_EXE_dzyga").into(),
        folder: Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fuzz_{}", kind.name())),
    };
    let corpus = Corpus::examples();
    for seed in seeds {
        let case = Case::new(kind, seed, &corpus);
        if let Err(problem) = checker.check(kind, &case)
            && !is_known(&problem.signature)
        {
            let (signature, details) = (&problem.signature, &problem.details);
            let source = &case.source;
            panic!("seed {seed}: {signature}\n{details}\n--- the program\n{source}");
        }
    }
}

#[test]
fn compiled_programs_do_the_same() {
    check(Kind::Build, 0..15);
}

#[test]
fn compiled_programs_with_changes_do_the_same() {
    check(Kind::Tweak, 0..15);
}

/// Found by the long run: `dzyga-fuzz tweak --seed 1000081 --count 1`.
#[test]
#[ignore = "`clang` does not take our code: a copy of `x` stays without a type"]
fn variable_that_gets_a_value_after_a_panic() {
    let checker = Checker {
        dzyga: env!("CARGO_BIN_EXE_dzyga").into(),
        folder: Path::new(env!("CARGO_TARGET_TMPDIR")).join("fuzz_no_value"),
    };
    for source in [
        "x = panic(\"a\")\nx = true ? x : 5\n",
        "def f : Int\n  x = if true then return 1 else return 2 end\n  \
         x = (x > 1 ? x : 3)\n  x\nend\nputs f\n",
    ] {
        let case = Case {
            source: source.into(),
            twin: None,
        };
        checker.check(Kind::Build, &case).unwrap();
    }
}
