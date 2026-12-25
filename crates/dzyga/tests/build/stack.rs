//! Recursion and big structs: how much stack there is.

use super::*;

#[test]
fn endless_recursion() {
    let source = "def f(n : Int) : Int\n  f(n + 1) + 1\nend\nputs f(0)";
    same_panic("endless", source, "2:3", "recursion is too deep");
    // `clang` turns this call into a loop, the limit stays.
    let source = "def f(n : Int) : Int\n  f(n + 1)\nend\nputs f(0)";
    same_panic("endless_tail", source, "2:3", "recursion is too deep");
}

#[test]
fn deepest_recursion() {
    let source = "def down(n : Int) : Int\n  n == 0 ? 0 : 1 + down(n - 1)\nend\n\
                  puts down(9999)\nputs down(10000)";
    let (code, output, errors) = same("deepest", source);
    assert_eq!((code, &*output), (Some(1), "9999\n"));
    assert!(
        errors.starts_with("a.dzg:2:20: RecursionError: "),
        "{errors}"
    );
}

#[test]
fn deep_recursion_with_many_variables() {
    let mut source = "def f(n : Int) : Int\n  return 0 if n == 0\n".to_string();
    for i in 0..200 {
        source += &format!("  v{i} = n * {i}\n");
    }
    source += "  result = f(n - 1)\n";
    for i in 0..200 {
        source += &format!("  result = result ^ v{i}\n");
    }
    source += "  result\nend\nputs f(9998)";
    assert_eq!(same("many_variables", &source).0, Some(0));
}

/// A struct of `count` numbers and a function that calls itself with four such structs: before
/// optimization the copies count too.
fn recursive(count: usize) -> String {
    wide(count)
        + "def f(n : Int) : Int\n  w = Wide.new(a0: n)\n  return w.bump if n == 0\n  f(n - 1) + w.first\nend\n"
}

#[test]
fn big_struct_in_recursion() {
    let source = recursive(7000) + "puts f(2)";
    let folder = save("big_frame", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    let place = "a.dzg:7014:3: not supported yet: function `f` calls itself and needs ";
    assert!(errors.starts_with(place), "{errors}");
    assert!(errors.contains("the limit is 48 KB\n"), "{errors}");
    assert!(!folder.join("a").exists());

    let through = wide(7000)
        + "def a(n : Int) : Int\n  w = Wide.new(a0: n)\n  n == 0 ? w.first : b(n - 1)\nend\n\
           def b(n : Int) : Int\n  a(n)\nend\nputs a(2)";
    let folder = save("big_frame_through", &through);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(errors.contains("function `a` calls itself"), "{errors}");
}

#[test]
fn big_struct_without_recursion() {
    let source = wide(7000)
        + "def f(n : Int) : Int\n  w = Wide.new(a0: n)\n  w.bump\nend\n\
           def g(n : Int) : Int\n  n == 0 ? f(1) : g(n - 1)\nend\nputs f(1), g(9900)";
    same_done("big_apart", &source);
}

/// Sixty levels of pairs: 2^60 numbers.
#[test]
fn struct_of_pairs() {
    let pairs = |count: usize| {
        let mut source = "struct P0\n  n : Int = 1\nend\n".to_string();
        for i in 1..=count {
            let inner = format!("P{0} = P{0}.new", i - 1);
            writeln!(source, "struct P{i}\n  a : {inner}\n  b : {inner}\nend").unwrap();
        }
        source
    };
    let source = pairs(60) + "p = P60.new\nputs 1";
    let folder = save("pairs", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("struct `P60` is bigger than 16 MB"),
        "{errors}"
    );
    // One such struct is 8 MB, but there are several of them.
    let source = pairs(20) + "C = P20.new\ndef f : P20\n  p = C\n  p\nend\nputs f().a == C.b";
    let folder = save("pairs_sum", &source);
    let (code, _, errors) = dzyga(&folder, &["build", "a.dzg"]);
    assert_eq!(code, Some(1));
    assert!(
        errors.contains("variables of all functions need"),
        "{errors}"
    );
    assert!(errors.contains("the limit is 16 MB"), "{errors}");
}

/// The biggest frames that we still take, at the full depth.
#[test]
fn almost_the_limit() {
    // The interpreter creates so many fields for half a minute, so the answer is counted by hand.
    let compiled = |name: &str, source: &str, answer: i64| {
        let folder = save(name, source);
        assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
        assert_eq!(program(&folder, "a"), done(&format!("{answer}\n")));
    };
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let source = recursive(1500) + "puts f(9990)";
            compiled("almost_limit", &source, 49_905_046);
        });
        // Functions that `clang` can put into the recursive one.
        scope.spawn(|| {
            let mut source = recursive(1500).replace("w.first\nend", "w.first + g0(w.a1)\nend");
            for i in 0..12 {
                let next = if i == 11 { "n".into() } else { format!("g{}(n)", i + 1) };
                writeln!(
                    source,
                    "struct S{i}\n{}  def sum : Int\n    a0 + a200\n  end\nend\n\
                     def g{i}(n : Int) : Int\n  s = S{i}.new(a0: n)\n  s.a200 = {next}\n  s.sum\nend",
                    (0..220).fold(String::new(), |text, i| text + &format!("  a{i} : Int = {i}\n"))
                )
                .unwrap();
            }
            compiled("almost_limit_inside", &(source + "puts f(9980)"), 49_934_931);
        });
    });
}

/// Each function calls the next one twice: a billion calls if all of them are put together.
#[test]
fn chain_of_small_functions() {
    let mut source = String::new();
    for i in 0..30 {
        writeln!(
            source,
            "def f{i}(n : Int) : Int\n  n > 5 ? f{0}(n - 1) : f{0}(n + 1)\nend",
            i + 1
        )
        .unwrap();
    }
    source += "def f30(n : Int) : Int\n  n\nend\nputs f0(1)";
    let start = std::time::Instant::now();
    let folder = save("chain", &source);
    assert_eq!(dzyga(&folder, &["build", "a.dzg"]), done(""));
    assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    assert_eq!(program(&folder, "a"), dzyga(&folder, &["run", "a.dzg"]));
}
