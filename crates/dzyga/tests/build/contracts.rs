//! `requires`, `ensures` and `invariant`.

use super::*;

#[test]
fn contracts_are_not_supported_yet() {
    let source = "def f(n : Int) : Int\n  requires n > 0\n  n\nend\nputs f(1)\n";
    check_errors(
        "contracts",
        source,
        &[("2:3", "not supported yet: `requires`")],
    );
}
