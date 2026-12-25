//! `on` of an actor and `Events.publish`.

mod common;
#[path = "common/time.rs"]
mod time;

use time::{check, check_problem, run_dynamic, run_timed};

const RATES: &str = "class Changed
end
class RateChanged < Changed
  rate : Int = 1
  all : Array(Int) = []
end
actor Wallet
  name : String = \"wallet\"
  on RateChanged do |event|
    puts \"#{name} #{event.rate}\"
    1 / 0 if event.rate == 0
  end
end
";

fn with(code: &str) -> String {
    format!("{RATES}{code}")
}

// Syntax

#[test]
fn without_a_parameter() {
    let source = "module Shop\n  struct Closed\n  end\nend\nactor A\n  on Shop::Closed do\n    \
                  puts \"closed\"\n  end\nend\na = A.spawn\nEvents.publish(Shop::Closed.new)";
    check(source, "", "0 closed");
}

#[test]
fn wrong_form() {
    let wrong = [
        ("on do\nend", "on"),
        ("on rate do\nend", "on"),
        ("on Changed, RateChanged do\nend", ","),
        ("on RateChanged", "on"),
        ("on RateChanged do |a, b|\nend", ","),
        ("private on RateChanged do\nend", "private"),
    ];
    for (body, span) in wrong {
        let source = with(&format!("actor A\n{body}\nend\n"));
        check_problem(&source, span, &["on"]);
    }
}

#[test]
fn wrong_type() {
    let source = "mixin Named\nend\nenum Color\n  red\nend\nerror Bad\nend\nactor Other\nend\n\
                  class Box(T)\n  value : T\nend\n";
    for name in [
        "Int", "Named", "Color", "Bad", "Other", "Nothing", "Box", "Duration",
    ] {
        let source = format!("{source}actor A\n  on {name} do |event|\n  end\nend\n");
        let (at, text) = time::problem(&source);
        assert_eq!(at, name, "{text}");
    }
}

#[test]
fn twice() {
    let source = with("actor A\n  on RateChanged do\n  end\n  on RateChanged do\n  end\nend\n");
    check_problem(&source, "RateChanged", &["already has `on RateChanged`"]);
}

#[test]
fn wrong_place() {
    let on = "on RateChanged do\nend\n";
    for code in [
        format!("class A\n{on}end\n"),
        format!("actor A\ndef go\n{on}end\nend\n"),
        on.to_string(),
    ] {
        check_problem(&with(&code), "on", &["`on` is only allowed", "actor"]);
    }
}

#[test]
fn field_on() {
    check(
        "actor A\n  on : Bool = true\n  def go : Bool\n    on\n  end\nend\nputs A.spawn.go",
        "",
        "0 true",
    );
}

// Publish

#[test]
fn some_actors() {
    let code = "one = Wallet.spawn(name: \"one\")\ntwo = Wallet.spawn(name: \"two\")\n\
                Events.publish(RateChanged.new(rate: 42))\nputs \"sent\"";
    check(&with(code), "", "0 sent, 0 one 42, 0 two 42");
}

#[test]
fn copies() {
    let code = "actor A\n  on RateChanged do |event|\n    event.all << 1\n    puts event.all\n  end\nend\n\
                one = A.spawn\ntwo = A.spawn\nevent = RateChanged.new\nEvents.publish(event)\n\
                event.all << 7\nevent.all << 8\nputs event.all";
    check(&with(code), "", "0 [7, 8], 0 [1], 0 [1]");
}

#[test]
fn nobody() {
    check(
        &with("w = Wallet.spawn\nEvents.publish(Changed.new)\nputs \"end\""),
        "",
        "0 end",
    );
}

#[test]
fn to_itself() {
    let code = "actor A\n  def go\n    Events.publish(RateChanged.new)\n    puts \"go\"\n  end\n  \
                on RateChanged do\n    puts \"on\"\n  end\nend\nA.spawn.go";
    check(&with(code), "", "0 go, 0 on");
}

#[test]
fn not_an_event() {
    for (call, span, word) in [
        ("Events.publish(5)", "5", "Int"),
        ("Events.publish", "Events.publish", "one event"),
        ("Events.publish(e, e)", "Events.publish(e, e)", "one event"),
        (
            "Events.publish(e) { 1 }",
            "Events.publish(e) { 1 }",
            "block",
        ),
        ("Events.publish(Wallet.spawn)", "Wallet.spawn", "Wallet"),
    ] {
        check_problem(
            &with(&format!("e = Changed.new\n{call}")),
            span,
            &["Events.publish", word],
        );
    }
    for value in ["5", "Wallet.spawn", "[1]", "nil"] {
        let source = with(&format!("Events.publish({value})"));
        let ran = run_dynamic(&source);
        let (at, text) = ran.panic(&source);
        assert_eq!(at, format!("Events.publish({value})"));
        assert!(text.contains("`Events.publish` takes"), "{text}");
    }
}

#[test]
fn lambda_inside() {
    let source = "class Done\n  code : () -> Int\nend\nEvents.publish(Done.new(code: ->() { 1 }))";
    let ran = run_timed(source, "");
    let (at, text) = ran.panic(source);
    assert!(at.starts_with("Events.publish"), "{at}");
    assert!(text.contains("lambda"), "{text}");
}

#[test]
fn in_a_contract() {
    let code = "def tell(n : Int) : Bool\n  Events.publish(Changed.new)\n  true\nend\n\
                def go(n : Int)\n  requires tell(n)\n  puts n\nend\ngo(1)";
    check_problem(&with(code), "tell(n)", &["publishes an event"]);
}

// Who gets it

#[test]
fn parents() {
    let code = "actor A\n  on Changed do\n    puts \"changed\"\n  end\n  on RateChanged do\n    \
                puts \"rate\"\n  end\nend\na = A.spawn\nEvents.publish(RateChanged.new)\nputs \"-\"\n\
                Events.publish(Changed.new)";
    check(&with(code), "", "0 -, 0 changed, 0 rate, 0 changed");
}

#[test]
fn started_later() {
    let code = "Events.publish(RateChanged.new(rate: 1))\nw = Wallet.spawn\n\
                Events.publish(RateChanged.new(rate: 2))";
    check(&with(code), "", "0 wallet 2");
}

#[test]
fn stopped() {
    let code = "actor Owner\n  child : Wallet? = nil\n  def go\n    self.child = Wallet.spawn\n  end\n  \
                def fall\n    1 / 0\n  end\nend\no = Owner.spawn\no.go\no.fall rescue nil\n\
                Events.publish(RateChanged.new)\nputs \"end\"";
    let log = check(&with(code), "", "0 end");
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn fall_on_an_event() {
    let code = "w = Wallet.spawn\nEvents.publish(RateChanged.new(rate: 0))\n\
                Events.publish(RateChanged.new(rate: 2))\nputs \"-\"";
    let log = check(&with(code), "", "0 -, 0 wallet 0, 0 wallet 2");
    assert_eq!(log.lines().count(), 1, "{log}");
}

#[test]
fn uncaught_error() {
    let source = "error Bad\nend\nclass Changed\nend\nactor A\n  on Changed do\n    raise Bad\n  end\n\
                  end\nA.spawn\nEvents.publish(Changed.new)\nputs \"-\"";
    let log = check(source, "", "0 -");
    assert!(
        log.contains("`on Changed` of `A` has stopped because of error `Bad`"),
        "{log}"
    );
}

#[test]
fn nobody_has_the_actor() {
    check(
        &with("Wallet.spawn\nEvents.publish(RateChanged.new)"),
        "",
        "0 wallet 1",
    );
}

/// The publisher makes room like `async` does.
#[test]
fn full_queue() {
    let code = "w = Wallet.spawn\n(1..1100).each { |n| Events.publish(RateChanged.new(rate: n)) }\n\
                puts \"end\"";
    let ran = run_timed(&with(code), "");
    let lines: Vec<&str> = ran.out.lines().collect();
    assert_eq!(lines.len(), 1101);
    let end = lines.iter().position(|line| *line == "0 end");
    assert_eq!((lines[0], end), ("0 wallet 1", Some(1100 - queue_limit())));
}

fn queue_limit() -> usize {
    1000
}

/// It never makes room, so it does not get this event, but the others do.
#[test]
fn late_queue() {
    let code = "actor Slow\n  on RateChanged do\n    loop do\n    end\n  end\nend\nslow = Slow.spawn\n\
                w = Wallet.spawn\nEvents.publish(RateChanged.new(rate: 1))\n\
                Events.publish(RateChanged.new(rate: 2))\nputs \"end\"\nputs \"pass 1\"\nexit";
    check(&with(code), "", "0 end");
}

// The name

#[test]
fn only_publish() {
    for (code, span) in [
        ("x = Events", "Events"),
        ("Events.send(1)", "Events.send(1)"),
    ] {
        check_problem(code, span, &["Events.publish"]);
    }
}

#[test]
fn own_events() {
    let source =
        "module Events\n  def publish(n : Int)\n    puts n + 1\n  end\nend\nEvents.publish(1)";
    check(source, "", "0 2");
}
