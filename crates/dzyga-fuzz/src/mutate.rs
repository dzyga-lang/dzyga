//! Spoils the text of a program.

use dzyga_syntax::{Keyword, Op, lex};

use crate::numbers;
use crate::programs::{self, Twists};
use crate::rng::Rng;

const EXTRA: &[&str] = &[
    "0",
    "1",
    "-1",
    "9223372036854775807",
    "9223372036854775808",
    "0x",
    "0b1",
    "1_",
    "1.5",
    "1e999",
    "1e",
    "\"",
    "\"#{",
    "#{",
    "}",
    "\\",
    "\"a\"",
    "\"#{x}\"",
    ":ok",
    ":",
    "Int",
    "Float",
    "Int?",
    "Array(Int)",
    "x",
    "_",
    "A",
    "A.new",
    "puts",
    "panic",
    "exit",
    "gets",
    "loop",
    "dbg",
    "marks",
    "debugger",
    "assert",
    "test",
    "describe",
    "it",
    "let",
    "before",
    "context",
    "assert_raises",
    "raises",
    "lazy",
    "private",
    "writable",
    "error",
    "actor",
    "single actor",
    "main actor",
    "supervisor Root",
    "on_error do |e, place, actor|",
    "restart :all",
    "limit 1, within: 5.seconds",
    "child A",
    "pool A, size: 2",
    "shared",
    "type",
    "Table(String, Int)",
    "requires",
    "ensures",
    "invariant",
    "old",
    "result",
    "message",
    "to_s",
    "hash",
    "==",
    "with",
    "super",
    "&block",
    "block.call",
    "ARGS",
    "try",
    "*rest",
    "**",
    "|x|",
    "{ |x| x }",
    "do |x|",
    "->(x) { x }",
    "# c",
    "=begin",
    ";",
    "\n",
    "\n\n",
    " ",
    "\t",
    "\r\n",
    "\r",
    "\0",
    "\u{feff}",
    "\u{a0}",
    "\u{2028}",
    "é",
    "🦀",
    "e\u{301}",
    "ы",
    "'",
    "`",
    "$",
    "@",
    "@x",
    "Set[",
    "[",
    "(",
    "{",
];

/// A program with a few random changes: from the corpus or a random one.
pub fn mutate(corpus: &[String], rng: &mut Rng) -> String {
    let mut text = match rng.below(10) {
        0 => programs::generate(rng.next(), Twists::None).0,
        1 => numbers::generate(Rng::new(rng.next())),
        _ => rng.pick(corpus).clone(),
    };
    for _ in 0..=rng.below(6) {
        text = change(&text, corpus, rng);
        if text.len() > 20_000 {
            text.truncate(border(&text, 20_000));
        }
    }
    text
}

/// The closest place before `at` that is not inside a character.
fn border(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn place(text: &str, rng: &mut Rng) -> usize {
    let at = rng.below(text.len() + 1);
    border(text, at)
}

/// Where the tokens of the text are, or its words if the lexer finds errors.
fn tokens(text: &str) -> Vec<(usize, usize)> {
    let lexed = lex(text);
    lexed
        .tokens
        .iter()
        .map(|token| (token.span.start, token.span.end))
        .filter(|(start, end)| text.get(*start..*end).is_some_and(|text| !text.is_empty()))
        .collect()
}

fn replace(text: &str, start: usize, end: usize, new: &str) -> String {
    format!("{}{new}{}", &text[..start], &text[end..])
}

fn word(rng: &mut Rng) -> &'static str {
    match rng.below(3) {
        0 => rng.pick(Keyword::ALL).text(),
        1 => rng.pick(Op::ALL).text(),
        _ => rng.pick(EXTRA),
    }
}

fn change(text: &str, corpus: &[String], rng: &mut Rng) -> String {
    let tokens = tokens(text);
    let token = |rng: &mut Rng| tokens.get(rng.below(tokens.len())).copied();
    let whole = (0, text.len());
    match rng.below(18) {
        // Tokens: most of the results get through the lexer.
        0 | 1 => {
            let (start, end) = token(rng).unwrap_or(whole);
            replace(text, start, end, "")
        }
        2 | 3 => {
            let (start, end) = token(rng).unwrap_or(whole);
            replace(text, start, end, word(rng))
        }
        4 | 5 => {
            let (start, _) = token(rng).unwrap_or(whole);
            replace(text, start, start, &format!("{} ", word(rng)))
        }
        6 => {
            // One token in place of another.
            let (from, to) = token(rng).unwrap_or(whole);
            let (start, end) = token(rng).unwrap_or(whole);
            replace(text, start, end, &text[from..to])
        }
        7 => {
            // A range of tokens goes somewhere else.
            let (from, _) = token(rng).unwrap_or(whole);
            let (_, to) = token(rng).unwrap_or(whole);
            let (from, to) = (from.min(to), from.max(to));
            let piece = text[from..to].to_string();
            let (at, _) = token(rng).unwrap_or(whole);
            replace(text, at, at, &piece)
        }
        8 => {
            // Many times the same: deep nesting and long chains.
            let (start, end) = token(rng).unwrap_or(whole);
            let count = 1 + rng.below(200);
            let piece = &text[start..end];
            let piece = if rng.percent(50) { word(rng) } else { piece };
            let space = if rng.percent(50) { " " } else { "" };
            replace(text, start, start, &format!("{piece}{space}").repeat(count))
        }
        // Lines.
        9 => {
            let mut lines: Vec<&str> = text.lines().collect();
            let at = rng.below(lines.len());
            if at < lines.len() {
                lines.remove(at);
            }
            lines.join("\n")
        }
        10 => {
            let mut lines: Vec<&str> = text.lines().collect();
            let (a, b) = (rng.below(lines.len()), rng.below(lines.len()));
            if a.max(b) < lines.len() {
                lines.swap(a, b);
            }
            lines.join("\n") + "\n"
        }
        11 | 12 => {
            // Lines of another program.
            let other: Vec<&str> = rng.pick(corpus).lines().collect();
            let from = rng.below(other.len());
            let count = 1 + rng.below(8);
            let piece = other[from.min(other.len())..].iter().take(count);
            let piece: Vec<&str> = piece.copied().collect();
            let mut lines: Vec<&str> = text.lines().collect();
            let at = rng.below(lines.len() + 1);
            lines.splice(at..at, piece);
            lines.join("\n") + "\n"
        }
        // Characters.
        13 => {
            let (a, b) = (place(text, rng), place(text, rng));
            let end = border(text, a.min(b) + rng.below(20)).max(a.min(b));
            replace(text, a.min(b), end, "")
        }
        14 => {
            let at = place(text, rng);
            replace(text, at, at, word(rng))
        }
        15 | 16 => {
            // Something many times inside itself, closed or not.
            let (start, end) = token(rng).unwrap_or(whole);
            let most = if rng.percent(70) { 30 } else { 150 };
            let count = 1 + rng.below(most);
            let (open, close) = rng.pick(PAIRS);
            let close = if rng.percent(90) { close } else { "" };
            let inside = &text[start..end];
            let new = format!("{}{inside}{}", open.repeat(count), close.repeat(count));
            replace(text, start, end, &new)
        }
        _ => text[..place(text, rng)].to_string(),
    }
}

/// What can be written inside itself.
const PAIRS: &[(&str, &str)] = &[
    ("(", ")"),
    ("[", "]"),
    ("[*", "]"),
    ("({", " => 1})"),
    ("({1 => ", "})"),
    ("(1, ", ")"),
    ("Set[", "]"),
    ("\"#{", "}\""),
    ("f(", ")"),
    ("f ", ""),
    ("a.b(", ")"),
    ("a[", "]"),
    ("->() { ", " }"),
    ("->(x) { ", " }.call(1)"),
    ("[1].map { |x| ", " }"),
    ("[1].sort_by { |x| ", " }"),
    ("Set[1].reduce(1) { |x, y| ", " }"),
    ("(1..3).each_slice(2) { |x| ", " }"),
    ("(1..3).parallel_map(limit: 2) { |x| ", " }"),
    ("a ? ", " : 1"),
    ("(if a then ", " else 1 end)"),
    ("if a\n", "\nend\n"),
    ("begin\n", "\nrescue\n1\nend\n"),
    ("begin\n", "\nfinally\n1\nend\n"),
    ("case 1\nin _ then ", "\nend\n"),
    ("while a\n", "\nend\n"),
    ("for x in 1..2\n", "\nend\n"),
    ("a do |x|\n", "\nend\n"),
    ("module A\n", "\nend\n"),
    ("class A\n", "\nend\n"),
    ("def f\n", "\nend\n"),
    ("describe \"a\" do\n", "\nend\n"),
    ("-", ""),
    ("!", ""),
    ("a = ", ""),
    ("1 + ", ""),
    ("a.", ""),
    ("a?.", ""),
    ("a ?? ", ""),
    ("a && ", ""),
    ("", " rescue 1"),
    ("", " if a"),
    ("", " unless a"),
    ("", ".b { |x| x }"),
    ("", "[0]"),
    ("Array(", ")"),
    ("(Int -> ", ")"),
];

const NUMBERS: &[&str] = &[
    "0",
    "1",
    "-1",
    "2",
    "63",
    "64",
    "-64",
    "9223372036854775807",
    "-9223372036854775808",
    "4611686018427387904",
    "9007199254740993",
    "0.0",
    "-0.0",
    "0.5",
    "2.5",
    "1e16",
    "1e300",
    "5e-324",
    "1.7976931348623157e308",
    "9223372036854775807.0",
    "true",
    "false",
    "10000",
    "9999",
];

const OPERATORS: &[&str] = &[
    "+", "-", "*", "/", "%", "+%", "-%", "*%", "<<", ">>", "&", "|", "^", "<=>", "==", "!=", "<",
    "<=", ">", ">=", "&&", "||", "..", "...", "=", "+=", "-=", "*=", "/=", "%=",
];

/// Small changes that often leave the program correct: other numbers, operators and lines.
pub fn tweak(text: &str, rng: &mut Rng) -> String {
    let mut text = text.to_string();
    for _ in 0..=rng.below(4) {
        let tokens = tokens(&text);
        let fits = |(start, end): &(usize, usize)| {
            let token = &text[*start..*end];
            token.starts_with(|c: char| c.is_ascii_digit()) || OPERATORS.contains(&token)
        };
        let places: Vec<_> = tokens.into_iter().filter(fits).collect();
        if places.is_empty() {
            return text;
        }
        let (start, end) = *rng.pick(&places);
        let is_number = text[start..].starts_with(|c: char| c.is_ascii_digit());
        text = match rng.below(10) {
            0 => {
                let mut lines: Vec<&str> = text.lines().collect();
                let (from, to) = (rng.below(lines.len()), rng.below(lines.len()));
                let line = lines[from];
                lines.insert(to, line);
                lines.join("\n") + "\n"
            }
            1 => {
                let mut lines: Vec<&str> = text.lines().collect();
                lines.remove(rng.below(lines.len()));
                lines.join("\n") + "\n"
            }
            _ if is_number => replace(&text, start, end, rng.pick(NUMBERS)),
            _ => replace(&text, start, end, rng.pick(OPERATORS)),
        };
    }
    text
}
