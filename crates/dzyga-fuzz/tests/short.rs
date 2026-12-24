//! A short run with the same programs every time. The long one: `dzyga-fuzz`, see `README.md`.

use dzyga_fuzz::known::is_known;
use dzyga_fuzz::{Case, Checker, Corpus, Kind};

#[track_caller]
fn check(kind: Kind, seeds: std::ops::Range<u64>) {
    let corpus = Corpus::examples();
    // These checks start nothing.
    let checker = Checker {
        dzyga: "".into(),
        folder: "".into(),
    };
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

// Two halves run at the same time.

#[test]
fn spoiled_programs_do_not_crash_the_compiler() {
    check(Kind::Text, 0..200);
}

#[test]
fn more_spoiled_programs_do_not_crash_the_compiler() {
    check(Kind::Text, 200..400);
}

#[test]
fn correct_programs_run_the_same_as_their_twins() {
    check(Kind::Program, 0..150);
}

#[test]
fn the_same_seed_gives_the_same_program() {
    let corpus = Corpus::examples();
    for (_, kind) in Kind::ALL {
        let [first, second] = [7, 7].map(|seed| Case::new(kind, seed, &corpus));
        assert_eq!(first.source, second.source);
        assert_eq!(first.twin, second.twin);
        assert_ne!(first.source, Case::new(kind, 8, &corpus).source);
    }
}

#[test]
fn a_difference_between_twins_is_found() {
    let checker = Checker {
        dzyga: "".into(),
        folder: "".into(),
    };
    let case = Case {
        source: "puts 1".into(),
        twin: Some("puts 2".into()),
    };
    let problem = checker.check(Kind::Program, &case).unwrap_err();
    assert!(problem.signature.starts_with("twins differ"));
}

#[test]
fn a_panic_of_rust_is_found() {
    let empty: [u8; 0] = [];
    let at = std::hint::black_box(3);
    let result = dzyga_fuzz::catch("test", || {
        let _ = std::hint::black_box(empty[at]);
        Ok(())
    });
    let signature = result.unwrap_err().signature;
    assert!(signature.contains("tests/short.rs"), "{signature}");
    assert!(signature.contains("index out of bounds"), "{signature}");
}
