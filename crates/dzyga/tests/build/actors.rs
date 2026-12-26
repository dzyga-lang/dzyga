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
    // The language starts it even when nobody calls it.
    check_errors(
        "single_actor",
        "single actor Metrics\nend\nputs 1\n",
        &[("1:14", "not supported yet: actor `Metrics`")],
    );
    // The supervisor starts it even when nobody calls it.
    check_errors(
        "keyed_actor",
        "actor Wallet\n  key id : Int\n  idle_stop 5.seconds\n  def on_stop\n    puts 1\n  end\nend\nWallet.at(5)\n",
        &[("8:1", "not supported yet: actor `Wallet`")],
    );
    let pool = "actor Mailer\nend\nsupervisor Root\n  pool Mailer, size: 2\nend\nputs 1\n";
    check_errors(
        "pool",
        pool,
        &[("3:12", "not supported yet: actor `Mailer`")],
    );
}

#[test]
fn on_error_is_not_supported_yet() {
    check_errors(
        "on_error",
        "puts 1\non_error do |e|\n  puts e.message\nend\n",
        &[("2:1", "not supported yet: `on_error`")],
    );
}

#[test]
fn on_error_of_an_actor_is_not_supported_yet() {
    check_errors(
        "on_error_actor",
        "actor Billing\n  n : Int = 0\nend\nsupervisor Root\n  on_error Billing do |e|\n    puts \
         e.message\n  end\nend\nputs 1\n",
        &[("5:3", "not supported yet: `on_error`")],
    );
}
