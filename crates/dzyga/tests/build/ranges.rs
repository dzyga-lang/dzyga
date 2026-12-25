//! A range as a value.

use super::*;

#[test]
fn ranges_everywhere() {
    let source = r##"r = 1..3
puts r, 1...3, r == (1..3), r == (1...4), r != (1..4)
for i in r
  puts i
end
puts r.size, r.sum, r.include?(3), r.include?(4), r.include?(2.5), r.include?(3.0001)
e = 5..
puts e, e.include?(1), e.include?(9)
s = ..5
puts s, s.include?(5), s.include?(6)
for i in e
  break if i > 8
  next if i == 6
  puts i
end
for i in 5..1
  puts "never"
end
q = 5...5
for i in q
  puts "never"
end
puts q.size
rs = [1..2, 3..]
puts rs
o : Range? = nil
puts o
o = 1..9
puts o
def area(x : Float) : Symbol
  in ..0 then :low
  in 1..5 then :mid
  in _ then :other
end
puts area(-1.0), area(0.5), area(5.0), area(5.1)
case 9007199254740993
in 9007199254740992 then puts "a"
in 9007199254740993 then puts "b"
in _ then puts "c"
end
case 1.0
in 1 then puts "one"
in _ then puts "no"
end"##;
    let output = same_done("ranges", source);
    assert!(
        output.starts_with("1..3\n1...3\ntrue\nfalse\ntrue\n1\n2\n3\n3\n6\n"),
        "{output}"
    );
}

#[test]
fn errors_of_ranges() {
    for (i, (source, place, reason)) in [
        (
            "r = 1..\nputs r.size",
            "2:6",
            "`size`: range `1..` has no end",
        ),
        (
            "r = ..5\nputs r.sum",
            "2:6",
            "`sum`: range `..5` has no start",
        ),
        (
            "r = ..5\nfor i in r\n  puts i\nend",
            "2:10",
            "range `..5` has no start, it cannot be iterated",
        ),
        (
            "low = -9223372036854775807\nr = low..9223372036854775807\nputs r.sum\nputs r.size",
            "4:6",
            "`size`: the result for `-9223372036854775807..9223372036854775807` does not fit",
        ),
        (
            "for i in 9223372036854775807..\n  puts i\nend",
            "1:10",
            "`Int` overflow: 9223372036854775807 + 1",
        ),
        (
            "r = 9223372036854775807..\nfor i in r\n  puts i\nend",
            "2:10",
            "`Int` overflow: 9223372036854775807 + 1",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        same_panic(&format!("range_error_{i}"), source, place, reason);
    }
}

#[test]
fn number_in_a_range() {
    let mut source = HIDE.to_string();
    let ranges = [
        "1..5",
        "1...5",
        "1..",
        "..5",
        "...5",
        "5..1",
        "9007199254740993..",
        "..9007199254740993",
    ];
    for range in ranges {
        for number in [
            "0",
            "1",
            "4",
            "5",
            "6",
            "9007199254740992",
            "9007199254740993",
        ] {
            writeln!(source, "puts ({range}).include?(int({number}))").unwrap();
        }
        for number in [
            "0.999",
            "1.0",
            "4.999",
            "5.0",
            "5.001",
            "9007199254740992.0",
            "-1e300",
        ] {
            writeln!(source, "puts ({range}).include?(num({number}))").unwrap();
        }
    }
    same_done("number_in_a_range", &source);
}

#[test]
fn methods_that_are_not_supported() {
    let source = "r = 1..3\nx = r.to_a\nr.each { |n| puts n }\nputs r.to_s";
    let expected = [
        ("2:5", "not supported yet: method `to_a`"),
        ("3:1", "not supported yet: a call with a block"),
        ("4:6", "not supported yet: method `to_s`"),
    ];
    check_errors("range_methods", source, &expected);
}
