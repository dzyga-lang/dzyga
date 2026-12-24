//! Problems that are already written down and not fixed yet. Runs count them, but do not stop.
//! Remove a line together with the fix and with `#[ignore]` in `tests/found.rs`.

/// Two parts of `Problem::signature`. For a panic of Rust it is the file and the text.
const KNOWN: &[(&str, &str)] = &[
    // `variable_that_gets_a_value_after_a_panic`
    ("clang", "void type only allowed for function results"),
];

pub fn is_known(signature: &str) -> bool {
    let mut known = KNOWN.iter();
    known.any(|(file, text)| signature.contains(file) && signature.contains(text))
}
