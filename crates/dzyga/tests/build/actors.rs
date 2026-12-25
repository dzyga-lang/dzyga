//! Actors.

use super::*;

#[test]
fn an_actor_is_not_supported_yet() {
    let source = "actor Account\n  a : Int = 0\n  b : Int = 0\nend\nAccount.spawn(a: 1, b: 2)\n";
    check_errors(
        "actor",
        source,
        &[("5:1", "not supported yet: actor `Account`")],
    );
}
