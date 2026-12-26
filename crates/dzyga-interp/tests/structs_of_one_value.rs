//! `struct OrderId(Int)`: a type of its own around one value.

mod common;

use common::{check, check_dynamic, check_dynamic_panic, check_panic};
use dzyga_ir::lower;
use dzyga_syntax::parse;

const IDS: &str = "struct OrderId(Int)\nstruct UserId(Int)\nid = OrderId.new(5)\n";

const EMAIL: &str = "struct Email(String)\n  invariant value.include?(\"@\")\n  \
                     def domain : String\n    value.split(\"@\")[1]\n  end\n  \
                     def self.parse(text : String) : Email\n    new(text.strip)\n  end\nend\n";

const BROKEN: &str =
    "InvariantError: contract of `Email` is broken: `invariant value.include?(\"@\")`";

/// There are errors before the run, and the first one is at `place` and has all these `words`.
#[track_caller]
fn wrong(source: &str, place: &str, words: &[&str]) {
    let lowered = lower(&parse(source).unwrap_or_else(|errors| panic!("{source}: {errors:?}")));
    let errors = lowered.program.err().unwrap_or(lowered.type_errors);
    let first = errors
        .first()
        .unwrap_or_else(|| panic!("no errors: {source}"));
    let message = &first.message;
    assert_eq!(
        &source[first.span.start..first.span.end],
        place,
        "{source}: {message}"
    );
    for word in words {
        assert!(message.contains(word), "{source}: {message}");
    }
}

/// The same after `IDS`.
#[track_caller]
fn wrong_id(code: &str, place: &str, words: &[&str]) {
    wrong(&format!("{IDS}{code}"), place, words);
}

#[track_caller]
fn check_id(code: &str, expected: &str) {
    check(&format!("{IDS}{code}"), expected);
}

// Declaring

#[test]
fn without_a_body() {
    check(
        "struct OrderId(Int)\nstruct UserId(Int)\ndef show(id : OrderId) : String\n  \
         \"order #{id}\"\nend\nputs show(OrderId.new(5))",
        "order 5\n",
    );
}

#[test]
fn with_a_body() {
    check(&format!("{EMAIL}puts Email.new(\"a@b\").domain"), "b\n");
}

#[test]
fn a_type_of_the_file_inside() {
    check(
        "struct UserId(Int)\nstruct Owner(UserId)\nstruct Box(T)\n  item : T\nend\n\
         puts Owner.new(UserId.new(5)).value.value, Box(Int).new(item: 6)",
        "5\nBox(item: 6)\n",
    );
}

#[test]
fn a_field_of_a_mixin() {
    let mixin = "mixin Named\n  name : String\nend\n";
    wrong(
        &format!("{mixin}struct OrderId(Int)\n  include Named\nend"),
        "Named",
        &["`OrderId` has only one value, `value`", "`name`"],
    );
}

#[test]
fn unknown_type() {
    wrong("struct Key(Usr)", "Usr", &["there is no type `Usr`"]);
}

// A type of its own

#[test]
fn mixed_up() {
    wrong_id(
        "def block(id : UserId)\nend\nblock(id)",
        "id",
        &["`UserId`", "`OrderId`"],
    );
    wrong_id("other : UserId = id", "id", &["`UserId`", "`OrderId`"]);
}

#[test]
fn the_value_instead_of_the_struct() {
    wrong_id(
        "def block(id : OrderId)\nend\nblock(5)",
        "5",
        &["`OrderId`", "`Int`", "write `OrderId.new(...)`"],
    );
    wrong_id(
        "def block(id : Int)\nend\nblock(OrderId.new(5))",
        "OrderId.new(5)",
        &["`Int`", "`OrderId`", "write `.value`"],
    );
}

#[test]
fn no_arithmetic_and_no_methods_of_the_value() {
    wrong_id("id + 1", "id + 1", &["`OrderId`"]);
    wrong_id("1 + id", "1 + id", &["`OrderId`"]);
    wrong_id("id.abs", "id.abs", &["`OrderId` has no method `abs`"]);
}

#[test]
fn in_a_dynamic_file() {
    let block = format!("{IDS}def block(id : UserId)\nend\nblock(id)");
    check_dynamic_panic(&format!("{IDS}id + 1"), "id + 1", &["`OrderId`"]);
    check_dynamic_panic(&format!("{IDS}id.abs"), "id.abs", &["`OrderId`"]);
    // In a dynamic file nobody checks types of its own functions, see `boundary.rs`.
    check_dynamic(&block, "");
    check_dynamic(
        &format!("{IDS}puts id, [id], id == OrderId.new(5), id.to_json"),
        "5\n[OrderId(5)]\ntrue\n5\n",
    );
}

// Creating

#[test]
fn the_value_inside() {
    check_id("puts OrderId.new(5).value + 1", "6\n");
}

#[test]
fn wrong_new() {
    wrong_id(
        "OrderId.new",
        "OrderId.new",
        &["`OrderId.new` needs a value"],
    );
    wrong_id("OrderId.new(1, 2)", "2", &["`OrderId.new` takes one value"]);
    wrong_id("OrderId.new(value: 5)", "5", &["`OrderId.new(...)`"]);
    wrong_id("OrderId.new(\"a\")", "\"a\"", &["`OrderId.new`", "`Int`"]);
    wrong_id("OrderId.new(*[1])", "*[1]", &["`OrderId.new`", "`*`"]);
    wrong_id("OrderId.new(5) { 1 }", "{ 1 }", &["`OrderId.new`", "block"]);
}

#[test]
fn a_number_in_the_code() {
    check("struct Price(Float)\nputs Price.new(3)", "3.0\n");
    check(
        "enum Pay\n  cash\n  card(number : Int)\nend\nstruct Way(Pay)\n\
         puts Way.new(:cash), [Way.new(Pay.card(5))]",
        "cash\n[Way(card(number: 5))]\n",
    );
}

// Nobody changes the value

#[test]
fn writes() {
    let words = &["`value` of `OrderId` never changes", "`OrderId.new(...)`"];
    wrong_id("id.value = 6", "id.value", words);
    wrong_id("id.value += 1", "id.value", words);
    for (line, place) in [
        ("value = 6", "value"),
        ("value += 6", "value"),
        ("self.value = 6", "self.value"),
    ] {
        let source = format!("struct OrderId(Int)\n  def set\n    {line}\n  end\nend");
        wrong(&source, place, words);
    }
}

const SPOT: &str = "struct Point\n  x : Int\nend\nstruct Spot(Point)\n\
                    spot = Spot.new(Point.new(x: 1))\n";

#[test]
fn a_struct_inside_does_not_change() {
    let words = &["`value` of `Spot` never changes"];
    wrong(&format!("{SPOT}spot.value.x = 5"), "spot.value.x", words);
    wrong(
        &format!("{SPOT}def move(p : borrow mut Point)\n  p.x = 5\nend\nmove(spot.value)"),
        "move(spot.value)",
        words,
    );
    wrong(
        "struct Point\n  x : Int\nend\nstruct Spot(Point)\n  def move\n    value.x = 5\n  \
         end\nend",
        "value.x",
        words,
    );
    check(
        &format!("{SPOT}point = spot.value\npoint.x = 5\nputs point.x, spot.value.x"),
        "5\n1\n",
    );
}

#[test]
fn setter_and_with() {
    wrong(
        "struct OrderId(Int)\n  def value=(other : Int)\n  end\nend",
        "def value=(other : Int)\n  end",
        &["`value` of `OrderId` never changes"],
    );
    wrong_id(
        "id.with(value: 6)",
        "id.with(value: 6)",
        &["no `with`", "`OrderId.new(...)`"],
    );
}

#[test]
fn writes_in_a_dynamic_file() {
    let words = &["`value`", "`OrderId.new(...)`"];
    check_dynamic_panic(&format!("{IDS}id.value = 6"), "id.value", words);
    check_dynamic_panic(
        &format!("{SPOT}spot.value.x = 5"),
        "spot.value.x",
        &["`value` of `Spot` never changes"],
    );
}

// Output

#[test]
fn text() {
    check_id(
        "puts id, \"/orders/#{id}\", [id], id.to_s, [id, id].join(\"-\")",
        "5\n/orders/5\n[OrderId(5)]\n5\n5-5\n",
    );
    check_id("puts({id => (id, 1)})", "{OrderId(5) => (OrderId(5), 1)}\n");
    check(
        "struct Email(String)\nputs Email.new(\"a@b\"), [Email.new(\"a@b\")]",
        "a@b\n[Email(\"a@b\")]\n",
    );
}

#[test]
fn text_of_a_struct_in_a_struct() {
    check(
        "struct UserId(Int)\nstruct Owner(UserId)\nstruct Line\n  owner : Owner\nend\n\
         owner = Owner.new(UserId.new(5))\nputs owner, [owner], Line.new(owner: owner)",
        "5\n[Owner(UserId(5))]\nLine(owner: Owner(UserId(5)))\n",
    );
}

#[test]
fn own_to_s() {
    check(
        "struct OrderId(Int)\n  def to_s : String\n    \"##{value}\"\n  end\nend\n\
         struct Last(OrderId)\nid = OrderId.new(5)\n\
         puts id, [id], Last.new(id), [Last.new(id)]",
        "#5\n[#5]\n#5\n[Last(#5)]\n",
    );
}

#[test]
fn text_of_nil() {
    check_id(
        "maybe : OrderId? = nil\nputs maybe\nmaybe = id\nputs maybe",
        "\n5\n",
    );
    check(
        "struct Nick(String?)\nputs Nick.new(nil), [Nick.new(nil)]",
        "\n[Nick(nil)]\n",
    );
}

#[test]
fn dbg_shows_the_name() {
    let source = format!("{IDS}dbg id");
    let (input, out, errors) = (&mut std::io::empty(), &mut Vec::new(), &mut Vec::new());
    let stop = common::launch_in(&source, &[], input, out, errors);
    assert!(stop.is_none(), "{stop:?}");
    let errors = String::from_utf8_lossy(errors);
    assert!(errors.contains("OrderId(5)"), "{errors}");
}

// Comparing

#[test]
fn equality() {
    check_id(
        "puts id == OrderId.new(5), id == OrderId.new(6), id.hash == OrderId.new(5).hash",
        "true\nfalse\ntrue\n",
    );
    wrong_id(
        "puts id == UserId.new(5)",
        "id == UserId.new(5)",
        &["`OrderId`", "`UserId`"],
    );
    wrong_id("puts id == 5", "id == 5", &["`OrderId`", "`Int`"]);
}

#[test]
fn key() {
    check_id(
        "names : Hash(OrderId, String) = {}\nnames[id] = \"tea\"\n\
         puts names[OrderId.new(5)] ?? \"?\", names[OrderId.new(6)] ?? \"?\"\n\
         seen = Set[id, OrderId.new(5)]\nputs seen.size",
        "tea\n?\n1\n",
    );
}

#[test]
fn order() {
    check(
        "struct OrderId(Int)\n  include Comparable\n  def <=>(other : OrderId) : Int\n    \
         value <=> other.value\n  end\nend\nids = [OrderId.new(3), OrderId.new(1)]\n\
         puts ids.sort, ids.max, ids[1] < ids[0]",
        "[OrderId(1), OrderId(3)]\n3\ntrue\n",
    );
    wrong_id("puts [id].sort", "[id].sort", &["`<=>`", "`OrderId`"]);
    wrong_id("puts id < id", "id < id", &["`OrderId`"]);
}

// Patterns

#[test]
fn patterns() {
    check(
        "struct OrderId(Int)\ndef name(id : OrderId) : String\n  case id\n  \
         in OrderId(0) then \"none\"\n  in OrderId(n) then \"order #{n}\"\n  end\nend\n\
         puts name(OrderId.new(0)), name(OrderId.new(5))",
        "none\norder 5\n",
    );
    check(
        "struct UserId(Int)\nstruct Owner(UserId)\nstruct Line\n  owner : Owner\nend\n\
         owner = Owner.new(UserId.new(5))\ncase owner\nin Owner(UserId(n)) then puts n\nend\n\
         case Line.new(owner: owner)\nin Line(owner: Owner(_)) then puts \"line\"\nend",
        "5\nline\n",
    );
    check_id(
        "maybe : OrderId? = id\ncase maybe\nin nil then puts 0\nin OrderId(1..5) then puts 1\n\
         in OrderId(_) then puts 2\nend",
        "1\n",
    );
}

#[test]
fn wrong_patterns() {
    wrong_id(
        "case id\nin OrderId(value: n) then 1\nend",
        "value",
        &["`OrderId(value)`"],
    );
    wrong(
        "struct Point\n  x : Int\nend\ncase Point.new(x: 1)\nin Point(n) then 1\nend",
        "n",
        &["`Point(x: ...)`"],
    );
    wrong_id(
        "case id\nin OrderId then 1\nend",
        "OrderId",
        &["`in OrderId(_)`"],
    );
    wrong_id(
        "case id\nin OrderId(\"a\") then 1\nend",
        "\"a\"",
        &["`Int`"],
    );
}

#[test]
fn a_forgotten_value() {
    wrong_id("case id\nin OrderId(0) then 1\nend", "case", &["`OrderId("]);
}

// JSON

const ORDER: &str = "struct OrderId(Int)\nstruct Email(String)\nstruct Order\n  include Json\n  \
                     id : OrderId\n  email : Email?\nend\n";

#[test]
fn json() {
    check(
        &format!(
            "{ORDER}order = Order.new(id: OrderId.new(5), email: Email.new(\"a@b\"))\n\
             text = order.to_json\nputs text, [order.id].to_json, order.id.to_json\n\
             puts JSON.parse(text, Order) == order\n\
             puts JSON.parse(\"[1,2]\", Array(OrderId))"
        ),
        "{\"id\":5,\"email\":\"a@b\"}\n[5]\n5\ntrue\n[OrderId(1), OrderId(2)]\n",
    );
    check(
        "struct Nick(String?)\nputs JSON.parse(\"[null,\\\"a\\\"]\", Array(Nick)), \
         Nick.new(nil).to_json",
        "[Nick(nil), Nick(\"a\")]\nnull\n",
    );
}

#[test]
fn wrong_json() {
    check(
        &format!(
            "{ORDER}begin\n  JSON.parse(\"{{\\\"id\\\":\\\"x\\\",\\\"email\\\":null}}\", Order)\n\
             rescue e : JsonError\n  puts e.message\nend"
        ),
        "id: expected Int, got a string\n",
    );
}

#[test]
fn no_json_inside() {
    let span = "struct Span(Range)\n";
    wrong(
        &format!("{span}struct Row\n  include Json\n  span : Span\nend"),
        "span : Span",
        &["no JSON for `Range`"],
    );
    let write = "Span.new(1..2).to_json";
    wrong(&format!("{span}{write}"), write, &["no JSON for `Range`"]);
    let read = "JSON.parse(\"1\", Span)";
    wrong(&format!("{span}{read}"), "Span", &["no JSON for `Range`"]);
    wrong_id(
        "puts({id => 1}.to_json)",
        "{id => 1}.to_json",
        &["keys in JSON are strings"],
    );
}

// Methods

#[test]
fn methods() {
    check(&format!("{EMAIL}puts Email.parse(\" a@b \").domain"), "b\n");
    check(
        "struct Money(Int)\n  def +(other : Money) : Money\n    Money.new(value + other.value)\n  \
         end\nend\nputs Money.new(2) + Money.new(3)",
        "5\n",
    );
    check(
        "struct Even(Int)\n  LAST = 8\n  def half : Int\n    requires value % 2 == 0\n    \
         ensures result * 2 == value\n    value / 2\n  end\nend\nputs Even.new(Even::LAST).half",
        "4\n",
    );
}

#[test]
fn extension_and_mixin() {
    check(
        "struct OrderId(Int)\n  include Linked\nend\nmixin Linked\n  \
         abstract def value : Int\n  def link : String\n    \"/#{value}\"\n  end\nend\n\
         extend OrderId\n  def next : OrderId\n    OrderId.new(value + 1)\n  end\nend\n\
         puts OrderId.new(5).link, OrderId.new(5).next",
        "/5\n6\n",
    );
}

#[test]
fn own_new() {
    wrong(
        "struct OrderId(Int)\n  def self.new(n : Int) : OrderId\n    OrderId.new(n)\n  end\nend",
        "def self.new(n : Int) : OrderId\n    OrderId.new(n)\n  end",
        &["already has `new`"],
    );
}

// `invariant`

#[test]
fn broken_invariant() {
    check_panic(
        &format!("{EMAIL}puts Email.new(\"a@b\")\nEmail.new(\"ab\")"),
        "Email.new(\"ab\")",
        BROKEN,
    );
    check_panic(
        &format!("{EMAIL}Email.parse(\"ab\")"),
        "new(text.strip)",
        BROKEN,
    );
}

#[test]
fn broken_invariant_in_a_dynamic_file() {
    let source = format!("{EMAIL}Email.new(\"ab\")");
    let program = common::dynamic(&source);
    let (input, out) = (&mut std::io::empty(), &mut Vec::new());
    let stop = common::launch_program(&program, &source, &[], input, out, &mut std::io::sink());
    assert!(
        format!("{stop:?}").contains("contract of `Email` is broken"),
        "{stop:?}"
    );
}

#[test]
fn broken_invariant_in_json() {
    let parse = "JSON.parse(\"\\\"ab\\\"\", Email)";
    check_panic(&format!("{EMAIL}{parse}"), parse, BROKEN);
    let parse = "JSON.parse(\"[\\\"a@b\\\",\\\"ab\\\"]\", Array(Email))";
    check_panic(&format!("{EMAIL}{parse}"), parse, BROKEN);
}

#[test]
fn caught_invariant() {
    check(
        &format!(
            "{EMAIL}begin\n  Email.new(\"ab\")\nrescue e : InvariantError\n  puts \"bad\"\nend\n\
             puts \"on\""
        ),
        "bad\non\n",
    );
}

// What is inside

#[test]
fn types_inside() {
    check(
        "struct Tags(Array(String))\nstruct Nick(String?)\nstruct Spot((Int, Int))\n\
         struct UserId(Int)\nstruct Owner(UserId)\nstruct Run(Int -> Int)\n\
         puts [Tags.new([\"a\"])], [Nick.new(nil)], [Spot.new((1, 2))]\n\
         puts [Owner.new(UserId.new(5))]\nrun = Run.new(->(x : Int) { x + 1 })\n\
         puts run.value.call(2)",
        "[Tags([\"a\"])]\n[Nick(nil)]\n[Spot((1, 2))]\n[Owner(UserId(5))]\n3\n",
    );
}

#[test]
fn an_array_inside_is_shared() {
    check(
        "struct Tags(Array(String))\na = Tags.new([\"a\"])\nb = a\nb.value << \"b\"\nputs a, a == b",
        "[\"a\", \"b\"]\ntrue\n",
    );
}

#[test]
fn inside_itself() {
    wrong(
        "struct Loop(Loop)",
        "Loop",
        &["`Loop` ends up inside itself"],
    );
    check(
        "struct Tree(Array(Tree))\ntree = Tree.new([Tree.new([])])\n\
         puts tree, tree.to_json, JSON.parse(\"[[],[]]\", Tree).value.size",
        "[Tree([])]\n[[]]\n2\n",
    );
}

// Together with the rest

#[test]
fn any_type() {
    check(
        "struct OrderId(Int)\ndef first(items : Array(T)) : T? forall T\n  items.first\nend\n\
         def load(text : String, type : Type(T)) : T raises JsonError forall T\n  \
         JSON.parse(text, type)\nend\nputs [first([OrderId.new(5)])], [load(\"5\", OrderId)]",
        "[OrderId(5)]\n[OrderId(5)]\n",
    );
}

#[test]
fn messages_of_an_actor() {
    check(
        "struct OrderId(Int)\nactor Shop\n  last : OrderId = OrderId.new(0)\n  \
         def put(id : OrderId) : OrderId\n    old = last\n    last = id\n    old\n  end\nend\n\
         shop = Shop.spawn\nputs [shop.put(OrderId.new(7))], [shop.put(OrderId.new(8))]",
        "[OrderId(0)]\n[OrderId(7)]\n",
    );
}

/// It has nothing to print instead of itself.
#[test]
fn struct_without_fields() {
    check(
        "struct Empty\nend\nputs Empty.new, \"#{Empty.new}\", [Empty.new]",
        "Empty()\nEmpty()\n[Empty()]\n",
    );
}
