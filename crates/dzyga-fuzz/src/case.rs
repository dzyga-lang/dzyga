//! What is checked: the kind of the check and the program made from a seed.

use std::collections::BTreeSet;

use crate::check::{can_build, in_thread};
use crate::programs::{self, Twists};
use crate::rng::Rng;
use crate::{corpus, mutate, numbers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A spoiled program goes through the lexer, the parser and lowering, but does not run.
    Text,
    /// A spoiled program runs if it still can.
    Mutant,
    /// A correct program and its twin run and print the same.
    Program,
    /// A correct program with numbers does the same in `dzyga run` and after `dzyga build`.
    Build,
    /// The same, but numbers and operators of the program are changed, so it can have errors.
    Tweak,
}

impl Kind {
    pub const ALL: [(&'static str, Self); 5] = [
        ("text", Self::Text),
        ("mutant", Self::Mutant),
        ("program", Self::Program),
        ("build", Self::Build),
        ("tweak", Self::Tweak),
    ];

    pub fn parse(name: &str) -> Option<Self> {
        let mut all = Self::ALL.iter();
        all.find(|(found, _)| *found == name).map(|(_, kind)| *kind)
    }

    pub fn name(self) -> &'static str {
        let mut all = Self::ALL.iter();
        all.find(|(_, kind)| *kind == self)
            .map_or("", |(name, _)| name)
    }

    /// The program itself can run forever or take all the memory, and that is not a problem.
    pub fn can_hang(self) -> bool {
        matches!(self, Self::Mutant | Self::Tweak)
    }
}

/// Programs to spoil.
pub struct Corpus(Vec<String>);

impl Corpus {
    /// Only `examples`: they change rarely, so the same seeds keep giving the same programs.
    pub fn examples() -> Self {
        Self(corpus::examples())
    }

    /// The examples and all programs from the tests of the compiler.
    pub fn all() -> Self {
        Self(corpus::all())
    }
}

#[derive(Clone, Debug)]
pub struct Case {
    pub source: String,
    /// The program that must print the same.
    pub twin: Option<String>,
}

impl Case {
    pub fn new(kind: Kind, seed: u64, corpus: &Corpus) -> Self {
        let mut rng = Rng::new(seed);
        let source = match kind {
            Kind::Text | Kind::Mutant => mutate::mutate(&corpus.0, &mut rng),
            Kind::Build => numbers::generate(rng),
            Kind::Tweak => tweaked(&mut rng, corpus),
            Kind::Program => return Self::twins(seed, Twists::All),
        };
        Self { source, twin: None }
    }

    fn twins(seed: u64, twists: Twists) -> Self {
        let twin = Some(programs::generate(seed, twists).0);
        let source = programs::generate(seed, Twists::None).0;
        Self { source, twin }
    }

    /// The same program with the smallest number of changed values in the twin that is still
    /// `wrong`.
    pub fn fewer_twists(seed: u64, mut wrong: impl FnMut(&Self) -> bool) -> Option<Self> {
        let (_, count) = programs::generate(seed, Twists::None);
        for id in 0..count {
            let case = Self::twins(seed, Twists::Only(&BTreeSet::from([id])));
            if case.twin.as_ref() != Some(&case.source) && wrong(&case) {
                return Some(case);
            }
        }
        None
    }
}

/// Mutants that still can be built are rare, so there are several attempts.
fn tweaked(rng: &mut Rng, corpus: &Corpus) -> String {
    let mut source = String::new();
    for _ in 0..100 {
        source = if rng.percent(60) {
            mutate::mutate(&corpus.0, rng)
        } else {
            mutate::tweak(&numbers::generate(Rng::new(rng.next())), rng)
        };
        if in_thread(|| can_build(&source)) != Ok(false) {
            break;
        }
    }
    source
}
