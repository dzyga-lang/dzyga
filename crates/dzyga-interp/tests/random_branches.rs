//! Random `in` branches over small types. What the compiler says about them before the run is
//! compared with every value, and the choice of the branch with the interpreter.

mod common;

use std::fmt::Write;

use common::launch;
use dzyga_ir::lower;
use dzyga_syntax::parse;

/// Numbers in patterns are from -3 to 3, the values go further.
const LAST: i64 = 4;

/// Always gives the same numbers for the same start.
struct Random {
    state: u64,
    /// How many names there are already: they must not repeat.
    names: usize,
}

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        (self.state % limit as u64) as usize
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Ty {
    Bool,
    MaybeBool,
    Color,
    MaybeColor,
    Int,
    /// `empty`, `one(ready : Bool?)` and `two(color : Color, n : Int)`
    Boxed,
}

const TYPES: [(Ty, &str); 6] = [
    (Ty::Bool, "Bool"),
    (Ty::MaybeBool, "Bool?"),
    (Ty::Color, "Color"),
    (Ty::MaybeColor, "Color?"),
    (Ty::Int, "Int"),
    (Ty::Boxed, "Boxed"),
];

const ENUMS: &str = "\
enum Color
  red
  green
  blue
end
enum Boxed
  empty
  one(ready : Bool?)
  two(color : Color, n : Int)
end
";

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Nil,
    Bool(bool),
    Int(i64),
    Variant(&'static str, Vec<Value>),
}

enum Pattern {
    Any,
    Name(usize),
    Is(Value),
    Range(Option<i64>, Option<i64>, bool),
    Variant(&'static str, Vec<Pattern>),
    Either(Vec<Pattern>),
}

const COLORS: [&str; 3] = ["red", "green", "blue"];

fn values(ty: Ty) -> Vec<Value> {
    let colors = || COLORS.map(|name| Value::Variant(name, Vec::new()));
    match ty {
        Ty::Bool => vec![Value::Bool(false), Value::Bool(true)],
        Ty::MaybeBool => [vec![Value::Nil], values(Ty::Bool)].concat(),
        Ty::Color => colors().into(),
        Ty::MaybeColor => [vec![Value::Nil], values(Ty::Color)].concat(),
        Ty::Int => (-LAST..=LAST).map(Value::Int).collect(),
        Ty::Boxed => {
            let mut all = vec![Value::Variant("empty", Vec::new())];
            let ones = values(Ty::MaybeBool).into_iter();
            all.extend(ones.map(|ready| Value::Variant("one", vec![ready])));
            for color in colors() {
                let numbers = values(Ty::Int).into_iter();
                all.extend(numbers.map(|n| Value::Variant("two", vec![color.clone(), n])));
            }
            all
        }
    }
}

fn code(value: &Value) -> String {
    match value {
        Value::Nil => "nil".into(),
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Variant(name, _) if COLORS.contains(name) => format!("Color.{name}"),
        Value::Variant(name, data) if data.is_empty() => format!("Boxed.{name}"),
        Value::Variant(name, data) => {
            let data: Vec<_> = data.iter().map(code).collect();
            format!("Boxed.{name}({})", data.join(", "))
        }
    }
}

/// There can be no names inside `|`.
fn pattern(random: &mut Random, ty: Ty, names: bool) -> Pattern {
    match random.below(10) {
        0 | 1 => Pattern::Any,
        2 if names => {
            random.names += 1;
            Pattern::Name(random.names)
        }
        3 | 4 if names => {
            let count = 2 + random.below(2);
            Pattern::Either((0..count).map(|_| simple(random, ty, false)).collect())
        }
        _ => simple(random, ty, names),
    }
}

/// A pattern that does not take everything.
fn simple(random: &mut Random, ty: Ty, names: bool) -> Pattern {
    let number = |random: &mut Random| random.below(7) as i64 - 3;
    match ty {
        Ty::MaybeBool | Ty::MaybeColor if random.below(3) == 0 => Pattern::Is(Value::Nil),
        Ty::Bool | Ty::MaybeBool => Pattern::Is(Value::Bool(random.below(2) == 0)),
        Ty::Color | Ty::MaybeColor => Pattern::Variant(COLORS[random.below(3)], Vec::new()),
        Ty::Int => match random.below(4) {
            0 => Pattern::Is(Value::Int(number(random))),
            1 => Pattern::Range(None, Some(number(random)), random.below(2) == 0),
            2 => Pattern::Range(Some(number(random)), None, false),
            _ => {
                let (first, last) = (number(random), number(random));
                Pattern::Range(Some(first), Some(last), random.below(2) == 0)
            }
        },
        Ty::Boxed => {
            let (name, types) = [
                ("empty", &[][..]),
                ("one", &[Ty::MaybeBool]),
                ("two", &[Ty::Color, Ty::Int]),
            ][random.below(3)];
            let data = types.iter().map(|ty| pattern(random, *ty, names));
            Pattern::Variant(name, data.collect())
        }
    }
}

fn text(pattern: &Pattern) -> String {
    match pattern {
        Pattern::Any => "_".into(),
        Pattern::Name(number) => format!("x{number}"),
        Pattern::Is(value) => code(value),
        Pattern::Range(first, last, exclusive) => {
            let bound = |bound: &Option<i64>| bound.map_or(String::new(), |n| n.to_string());
            let dots = if *exclusive { "..." } else { ".." };
            format!("{}{dots}{}", bound(first), bound(last))
        }
        Pattern::Variant(name, data) if data.is_empty() => format!(":{name}"),
        Pattern::Variant(name, data) => {
            let data: Vec<_> = data.iter().map(text).collect();
            format!(":{name}({})", data.join(", "))
        }
        Pattern::Either(parts) => parts.iter().map(text).collect::<Vec<_>>().join(" | "),
    }
}

fn fits(pattern: &Pattern, value: &Value) -> bool {
    match (pattern, value) {
        (Pattern::Any | Pattern::Name(_), _) => true,
        (Pattern::Is(known), _) => known == value,
        (Pattern::Range(first, last, exclusive), Value::Int(value)) => {
            first.is_none_or(|first| first <= *value)
                && last.is_none_or(|last| *value < last || !exclusive && *value == last)
        }
        (Pattern::Variant(name, data), Value::Variant(known, values)) => {
            name == known
                && data
                    .iter()
                    .zip(values)
                    .all(|(part, value)| fits(part, value))
        }
        (Pattern::Either(parts), _) => parts.iter().any(|part| fits(part, value)),
        _ => false,
    }
}

struct Branch {
    patterns: Vec<Pattern>,
    /// The condition is always false.
    condition: bool,
}

impl Branch {
    fn fits(&self, values: &[&Value]) -> bool {
        let mut parts = self.patterns.iter().zip(values);
        parts.all(|(pattern, value)| fits(pattern, value))
    }
}

/// `f` with these branches and one more line at the end.
fn function(types: &[(Ty, &str)], branches: &[Branch], last: &str) -> String {
    let params = types.iter().enumerate();
    let params: Vec<_> = params.map(|(i, (_, ty))| format!("p{i} : {ty}")).collect();
    let mut code = format!("{ENUMS}def f({}) : Int\n", params.join(", "));
    for (i, branch) in branches.iter().enumerate() {
        let patterns: Vec<_> = branch.patterns.iter().map(text).collect();
        let condition = if branch.condition { " if 1 > 2" } else { "" };
        writeln!(code, "  in {}{condition} then {i}", patterns.join(", ")).unwrap();
    }
    code + last + "end\n"
}

/// The values the text of the error shows: between `add `in ` and the next `` ` ``.
fn example(message: &str) -> &str {
    let (_, rest) = message
        .split_once("add `in ")
        .expect("the error has an example");
    rest.split_once('`').expect("the example ends").0
}

fn run(start: u64) {
    let mut random = Random {
        state: start,
        names: 0,
    };
    let (mut covered, mut extra) = (0, 0);
    for _ in 0..1000 {
        random.names = 0;
        let types: Vec<_> = (0..1 + random.below(2))
            // `Boxed` has many values, once is enough.
            .map(|i| TYPES[random.below(TYPES.len() - i)])
            .collect();
        let count = 1 + random.below(6);
        let branches: Vec<Branch> = (0..count)
            .map(|_| Branch {
                patterns: types
                    .iter()
                    .map(|(ty, _)| pattern(&mut random, *ty, true))
                    .collect(),
                condition: random.below(6) == 0,
            })
            .collect();
        let all: Vec<Vec<Value>> = types.iter().map(|(ty, _)| values(*ty)).collect();
        let rows: Vec<Vec<&Value>> = match &all[..] {
            [one] => one.iter().map(|value| vec![value]).collect(),
            [one, two] => one
                .iter()
                .flat_map(|a| two.iter().map(move |b| vec![a, b]))
                .collect(),
            _ => unreachable!("there are one or two values"),
        };

        // The branch each value goes to.
        let goes = |row: &Vec<&Value>, before: usize| {
            let mut branches = branches[..before].iter();
            branches.position(|branch| !branch.condition && branch.fits(row))
        };
        let source = function(&types, &branches, "");
        let lowered = lower(&parse(&source).unwrap());
        assert!(lowered.program.is_ok(), "{source}");
        let mut place = source.find("def f").unwrap();
        for (i, branch) in branches.iter().enumerate() {
            place += source[place..].find("  in ").unwrap() + "  in ".len();
            let is_extra = rows
                .iter()
                .all(|row| !branch.fits(row) || goes(row, i).is_some());
            let mut warnings = lowered.warnings.iter();
            let is_warned = warnings.any(|warning| warning.span.start == place);
            assert_eq!(is_extra, is_warned, "branch {i}:\n{source}");
            extra += usize::from(is_extra);
        }

        let missing: Vec<_> = rows
            .iter()
            .filter(|row| goes(row, branches.len()).is_none())
            .collect();
        let errors: Vec<_> = lowered.type_errors.iter().map(|e| &*e.message).collect();
        match errors[..] {
            [] => {
                assert!(missing.is_empty(), "{missing:?}:\n{source}");
                covered += 1;
            }
            [message] => {
                // The example has a value without a branch.
                let any = vec!["_"; types.len()].join(", ");
                let mut last = format!("  in {} then -2\n", example(message));
                if example(message) != any {
                    writeln!(last, "  in {any} then -1").unwrap();
                }
                let shown = function(&types, &branches, &last);
                let (taken, _) = launch(&shown_calls(&shown, missing.iter().copied()));
                let taken: Vec<i64> = taken.lines().map(|line| line.parse().unwrap()).collect();
                assert!(taken.contains(&-2), "{message}:\n{source}");
            }
            _ => panic!("{errors:?}:\n{source}"),
        }

        let any = vec!["_"; types.len()].join(", ");
        let last = format!("  in {any} then -1\n");
        // The interpreter gets only a part of the values, it is slow.
        let part = || rows.iter().step_by(1 + rows.len() / 40);
        let source = shown_calls(&function(&types, &branches, &last), part());
        let expected = part().map(|row| match goes(row, branches.len()) {
            Some(i) => format!("{i}\n"),
            None => "-1\n".to_string(),
        });
        assert_eq!(launch(&source).0, expected.collect::<String>(), "{source}");
    }
    assert!(covered > 100 && extra > 100, "{covered} {extra}");
}

/// The program with a call of `f` for each row.
fn shown_calls<'v>(function: &str, rows: impl Iterator<Item = &'v Vec<&'v Value>>) -> String {
    let mut code = function.to_string();
    for row in rows {
        let values: Vec<_> = row.iter().map(|value| self::code(value)).collect();
        writeln!(code, "puts f({})", values.join(", ")).unwrap();
    }
    code
}

#[test]
fn random_one() {
    run(11400714819323192058);
}

#[test]
fn random_two() {
    run(11400714819323183563);
}

#[test]
fn random_three() {
    run(11400714819323175128);
}

#[test]
fn random_four() {
    run(11400714819323168681);
}

#[test]
fn random_five() {
    run(11400714819323225790);
}
