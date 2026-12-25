//! The command itself.

use super::*;

#[test]
fn builds_the_example() {
    let folder = save_project("build_example", &[("empty", b"")]);
    let example = repo("examples/numbers.dzg");
    let built = dzyga(&folder, &["build", example.to_str().unwrap()]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/numbers.out")).unwrap();
    assert_eq!(program(&folder, "numbers"), done(&expected));
    let interpreted = dzyga(&folder, &["run", example.to_str().unwrap()]);
    assert_eq!(interpreted, done(&expected));
}

#[test]
fn builds_the_example_with_structs() {
    let folder = save_project("build_structs", &[("empty", b"")]);
    let example = repo("examples/structs.dzg");
    let built = dzyga(&folder, &["build", example.to_str().unwrap()]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/structs.out")).unwrap();
    assert_eq!(program(&folder, "structs"), done(&expected));
}

#[test]
fn builds_the_example_with_arrays() {
    let folder = save_project("build_arrays", &[("empty", b"")]);
    let example = repo("examples/arrays.dzg");
    let built = dzyga(&folder, &["build", example.to_str().unwrap()]);
    assert_eq!(built, done(""));
    let expected = fs::read_to_string(repo("examples/arrays.out")).unwrap();
    assert_eq!(program(&folder, "arrays"), done(&expected));
}

#[test]
fn examples_with_strings() {
    let folder = save("example_strings", "");
    for name in ["variables", "functions", "control_flow", "matching"] {
        let example = repo(&format!("examples/{name}.dzg"));
        let built = dzyga(&folder, &["build", "-o", name, example.to_str().unwrap()]);
        assert_eq!(built, done(""), "{name}");
        let expected = fs::read_to_string(repo(&format!("examples/{name}.out"))).unwrap();
        assert_eq!(program(&folder, name), done(&expected), "{name}");
    }
}

#[test]
fn benchmarks_give_their_answers() {
    let folder = save_project("build_bench", &[("empty", b"")]);
    std::thread::scope(|scope| {
        for name in ["fib", "collatz", "mandelbrot", "nbody", "sieve", "matrix"] {
            let folder = &folder;
            scope.spawn(move || {
                let source = repo(&format!("bench/{name}.dzg"));
                let built = dzyga(folder, &["build", source.to_str().unwrap()]);
                assert_eq!(built, done(""));
                let expected = fs::read_to_string(repo(&format!("bench/{name}.out"))).unwrap();
                assert_eq!(program(folder, name), done(&expected));
            });
        }
    });
}

#[test]
fn own_path() {
    let folder = save("own_path", "puts 1");
    fs::create_dir(folder.join("out")).unwrap();
    let built = dzyga(&folder, &["build", "-o", "out/app", "a.dzg"]);
    assert_eq!(built, done(""));
    assert_eq!(files(&folder), ["a.dzg", "out"]);
    assert_eq!(files(&folder.join("out")), ["app"]);
    assert_eq!(program(&folder, "out/app"), done("1\n"));
}

#[test]
fn failed_build_keeps_the_old_program() {
    let folder = save("old_program", "puts 1");
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    fs::write(folder.join("a.dzg"), "puts 1 + true").unwrap();
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]).0, Some(1));
    assert_eq!(program(&folder, "a"), done("1\n"));
    fs::write(folder.join("a.dzg"), "puts 2").unwrap();
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert_eq!(program(&folder, "a"), done("2\n"));
    assert_eq!(files(&folder), ["a", "a.dzg"]);
}

#[test]
fn program_does_not_need_its_source() {
    let folder = save("no_source", "puts 1 / 0");
    let interpreted = dzyga(&folder, &["run", "a.dzg"]);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    fs::remove_file(folder.join("a.dzg")).unwrap();
    let compiled = program(&folder, "a");
    assert_eq!(compiled, interpreted);
    assert!(compiled.2.contains("puts 1 / 0"), "{}", compiled.2);
}

#[test]
fn warning_does_not_stop_the_build() {
    let folder = save("warning", "n = 5\nfor n in 1..2\n  puts n\nend");
    let (code, output, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(0), ""));
    assert!(errors.starts_with("a.dzg:2:1: "), "{errors}");
    assert_eq!(program(&folder, "a"), done("1\n2\n"));
}

#[test]
fn wrong_options() {
    let folder = save("wrong_options", "puts 1");
    fs::write(folder.join("prog"), "puts 1").unwrap();
    for (args, problem) in [
        (&["build"][..], "no file to build"),
        (&["build", "-o"], "no path after `-o`"),
        (&["build", "--fast", "a.dzg"], "unknown option `--fast`"),
        (&["build", "a.dzg", "b.dzg"], "`b.dzg` is extra"),
        (
            &["build", "a.dzg", "--only-requires"],
            "`--only-requires` goes before the file name",
        ),
        (&["build", "prog"], "`-o PATH`"),
    ] {
        let (code, output, errors) = dzyga(&folder, args);
        assert_eq!((code, &*output), (Some(2), ""), "{args:?}");
        let first = errors.lines().next().unwrap();
        assert!(
            first.starts_with("dzyga: ") && first.contains(problem),
            "{errors}"
        );
        assert!(
            errors.contains("dzyga build [--only-requires] [-o PATH] FILE.dzg"),
            "{errors}"
        );
        assert_eq!(files(&folder), ["a.dzg", "prog"], "{args:?}");
    }
    assert_eq!(fs::read_to_string(folder.join("prog")).unwrap(), "puts 1");
}

#[test]
fn place_for_the_result_is_taken() {
    let folder = save("taken", "puts 1");
    fs::create_dir(folder.join("out")).unwrap();
    for path in ["out", "a.dzg", "./a.dzg"] {
        let (code, output, errors) = dzyga(&folder, &["build", "-o", path, "a.dzg"]);
        assert_eq!((code, &*output), (Some(1), ""), "{path}");
        assert!(errors.contains(&format!("`{path}`")), "{errors}");
    }
    assert_eq!(files(&folder), ["a.dzg", "out"]);
    assert_eq!(files(&folder.join("out")), [""; 0]);
    assert_eq!(fs::read_to_string(folder.join("a.dzg")).unwrap(), "puts 1");
}

#[test]
fn result_folder_does_not_exist() {
    let folder = save("no_folder", "puts 1");
    let (code, _, errors) = dzyga(&folder, &["build", "-o", "no/app", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("no/app"), "{errors}");
}

#[test]
fn no_such_file() {
    let folder = save("no_file", "puts 1");
    let (code, output, errors) = dzyga(&folder, &["build", "missing.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.contains("missing.dzg"), "{errors}");
}

#[test]
fn clang_does_not_start() {
    let folder = save("no_clang", "puts 1");
    let (code, output, errors) = with_clang(&folder, "/missing/clang", &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.contains("`/missing/clang`"), "{errors}");
    assert!(
        errors.contains("nstall") && errors.contains("DZYGA_CLANG"),
        "{errors}"
    );
    assert_eq!(files(&folder), ["a.dzg"]);
    // The rest of the commands do not need it.
    assert_eq!(
        with_clang(&folder, "/missing/clang", &["run", "a.dzg"]),
        done("1\n")
    );
}

#[test]
#[cfg(unix)]
fn clang_fails() {
    use std::os::unix::fs::PermissionsExt;

    let folder = save("broken_clang", "puts 1");
    let clang = folder.join("clang");
    fs::write(&clang, "#!/bin/sh\necho broken >&2\nexit 1\n").unwrap();
    fs::set_permissions(&clang, fs::Permissions::from_mode(0o755)).unwrap();
    let (code, output, errors) = with_clang(&folder, &clang, &["build", "a.dzg"]);
    assert_eq!((code, &*output), (Some(1), ""));
    assert!(errors.ends_with("broken\n"), "{errors}");
    assert_eq!(files(&folder), ["a.dzg", "clang"]);
}
