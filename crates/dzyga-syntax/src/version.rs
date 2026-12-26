//! Versions of spins and what a `Spinfile` can ask for.

use std::cmp::Ordering;
use std::fmt;

/// `1.2.0` or `1.2.0-beta.2`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    /// Only what fits into `u32`, so one can always be added.
    numbers: [u64; 3],
    /// What is after `-`.
    pre: Vec<Part>,
}

/// Numbers are lower than words.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Part {
    Number(u64),
    Word(String),
}

impl Version {
    /// All three numbers are needed.
    pub fn parse(text: &str) -> Option<Self> {
        let (version, count) = parse_some(text)?;
        (count == 3).then_some(version)
    }

    /// The version that a tag like `v1.2.0` is for.
    pub fn of_tag(tag: &str) -> Option<Self> {
        Self::parse(tag.strip_prefix('v')?)
    }

    pub fn is_pre(&self) -> bool {
        !self.pre.is_empty()
    }

    /// What to ask for to get this version and later ones that should not break anything.
    pub fn and_later(&self) -> String {
        let [major, minor, _] = self.numbers;
        // Before `1.0.0` the second number changes when something breaks.
        if self.is_pre() || major == 0 {
            format!("~> {self}")
        } else {
            format!("~> {major}.{minor}")
        }
    }
}

/// `1.2` too. The second value is how many numbers there are.
fn parse_some(text: &str) -> Option<(Version, usize)> {
    let (numbers, pre) = match text.split_once('-') {
        Some((numbers, pre)) => (numbers, Some(pre)),
        None => (text, None),
    };
    let mut version = Version {
        numbers: [0; 3],
        pre: Vec::new(),
    };
    let mut count = 0;
    for number in numbers.split('.') {
        let number: u32 = plain_number(number)?.parse().ok()?;
        *version.numbers.get_mut(count)? = number.into();
        count += 1;
    }
    if let Some(pre) = pre {
        let parts = pre.split('.').map(|part| {
            let is_word = |c: char| c.is_ascii_alphanumeric() || c == '-';
            if part.is_empty() || !part.chars().all(is_word) {
                None
            } else if part.bytes().all(|b| b.is_ascii_digit()) {
                plain_number(part)?.parse().ok().map(Part::Number)
            } else {
                Some(Part::Word(part.to_string()))
            }
        });
        version.pre = parts.collect::<Option<_>>()?;
        if count < 3 {
            return None;
        }
    }
    Some((version, count))
}

/// Only digits and no extra zeros: two texts are never the same version.
fn plain_number(text: &str) -> Option<&str> {
    let is_plain = text.bytes().all(|b| b.is_ascii_digit()) && !text.is_empty();
    (is_plain && (text == "0" || !text.starts_with('0'))).then_some(text)
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        // `1.0.0-beta` comes before `1.0.0`.
        let end = other.is_pre().cmp(&self.is_pre());
        let numbers = self.numbers.cmp(&other.numbers);
        numbers.then(end).then_with(|| self.pre.cmp(&other.pre))
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let [major, minor, patch] = self.numbers;
        write!(f, "{major}.{minor}.{patch}")?;
        for (i, part) in self.pre.iter().enumerate() {
            f.write_str(if i == 0 { "-" } else { "." })?;
            match part {
                Part::Number(number) => write!(f, "{number}")?,
                Part::Word(word) => f.write_str(word)?,
            }
        }
        Ok(())
    }
}

/// Versions that a `Spinfile` agrees to, like `~> 1.2` or `>= 1.2, < 1.5`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    text: String,
    conditions: Vec<(Sign, Version)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sign {
    Exact,
    /// `~>`, and the version has two numbers or three.
    Near(usize),
    AtLeast,
    More,
    AtMost,
    Less,
}

impl Wanted {
    pub fn parse(text: &str) -> Option<Self> {
        let conditions = text.split(',').map(|condition| {
            let condition = condition.trim_matches(' ');
            let signs = [
                ("~>", Sign::Near(0)),
                (">=", Sign::AtLeast),
                ("<=", Sign::AtMost),
                (">", Sign::More),
                ("<", Sign::Less),
            ];
            let found = signs
                .into_iter()
                .find_map(|(text, sign)| Some((sign, condition.strip_prefix(text)?)));
            let (sign, version) = found.unwrap_or((Sign::Exact, condition));
            let (version, count) = parse_some(version.trim_start_matches(' '))?;
            match sign {
                Sign::Exact if count < 3 => None,
                Sign::Near(_) => Some((Sign::Near(count), version)),
                _ => Some((sign, version)),
            }
        });
        Some(Self {
            text: text.to_string(),
            conditions: conditions.collect::<Option<_>>()?,
        })
    }

    pub fn accepts(&self, version: &Version) -> bool {
        // Nobody gets an unfinished version by accident.
        let is_named = |(_, own): &(Sign, Version)| own.is_pre() && own.numbers == version.numbers;
        if version.is_pre() && !self.conditions.iter().any(is_named) {
            return false;
        }
        self.conditions.iter().all(|(sign, own)| match sign {
            Sign::Exact => version == own,
            Sign::AtLeast => version >= own,
            Sign::More => version > own,
            Sign::AtMost => version <= own,
            Sign::Less => version < own,
            Sign::Near(count) => {
                let [major, minor, _] = own.numbers;
                let end = if *count == 3 {
                    [major, minor + 1, 0]
                } else {
                    [major + 1, 0, 0]
                };
                version >= own && version.numbers < end
            }
        })
    }
}

impl fmt::Display for Wanted {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.text)
    }
}
