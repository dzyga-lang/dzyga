//! Makes a program smaller while it still has the same problem.

use dzyga_syntax::lex;

use crate::Case;
use crate::check::watch_panics;

/// How many programs are tried at most.
const TRIES: usize = 3000;

/// `wrong` says whether the problem is still there.
pub fn reduce(case: &Case, mut wrong: impl FnMut(&Case) -> bool) -> Case {
    let mut best = case.clone();
    let mut tries = 0;
    let mut try_case = |best: &mut Case, new: Case| {
        tries += 1;
        let smaller = new.source.len() < best.source.len();
        let fits = smaller && tries <= TRIES && wrong(&new);
        if fits {
            *best = new;
        }
        fits
    };
    loop {
        let before = best.source.len();
        lines(&mut best, &mut try_case);
        if best.twin.is_none() {
            pieces(&mut best, &mut try_case);
        }
        if best.source.len() == before {
            return best;
        }
    }
}

type TryCase<'a> = dyn FnMut(&mut Case, Case) -> bool + 'a;

/// Removes lines, the same ones in both twins.
fn lines(best: &mut Case, try_case: &mut TryCase) {
    let without = |text: &str, gone: &dyn Fn(usize) -> bool| {
        let lines = text.lines().enumerate();
        let left = lines.filter(|(i, _)| !gone(*i)).map(|(_, line)| line);
        left.collect::<Vec<_>>().join("\n")
    };
    let smaller = |case: &Case, gone: &dyn Fn(usize) -> bool| Case {
        source: without(&case.source, gone),
        twin: case.twin.as_ref().map(|twin| without(twin, gone)),
    };
    let mut size = best.source.lines().count().div_ceil(2);
    while size > 0 {
        let mut from = 0;
        while from < best.source.lines().count() {
            let new = smaller(best, &|i| (from..from + size).contains(&i));
            if !try_case(best, new) {
                from += size;
            }
        }
        size /= 2;
    }
    // `if ... end` without its first and last line.
    let mut from = 0;
    while from < best.source.lines().count() {
        let texts: Vec<&str> = best.source.lines().collect();
        let indent = |line: &str| line.len() - line.trim_start().len();
        let own = indent(texts[from]);
        let mut after = texts[from + 1..].iter();
        let end = after.position(|line| line.trim() == "end" && indent(line) == own);
        if let Some(end) = end.map(|end| from + 1 + end) {
            let new = smaller(best, &|i| i == from || i == end);
            if try_case(best, new) {
                continue;
            }
            let new = smaller(best, &|i| (from..=end).contains(&i));
            if try_case(best, new) {
                continue;
            }
        }
        from += 1;
    }
}

/// Removes tokens, or characters if the text has no tokens.
fn pieces(best: &mut Case, try_case: &mut TryCase) {
    let mut size = 64;
    while size > 0 {
        let mut from = 0;
        loop {
            let places = places(&best.source);
            if from >= places.len() {
                break;
            }
            let to = (from + size).min(places.len());
            let (start, end) = (places[from].0, places[to - 1].1);
            let source = format!("{}{}", &best.source[..start], &best.source[end..]);
            if !try_case(best, Case { source, twin: None }) {
                from += 1;
            }
        }
        size /= 2;
    }
}

fn places(source: &str) -> Vec<(usize, usize)> {
    watch_panics();
    let tokens = std::panic::catch_unwind(|| lex(source));
    if let Ok(lexed) = tokens
        && lexed.errors.is_empty()
    {
        let spans = lexed
            .tokens
            .iter()
            .map(|token| (token.span.start, token.span.end));
        return spans.filter(|(start, end)| start < end).collect();
    }
    let chars = source.char_indices();
    chars.map(|(at, c)| (at, at + c.len_utf8())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_matters_is_left() {
        let source = "a = 1\nif a > 0\n  puts a, 1 / 0\nend\nputs a\n".to_string();
        let case = Case { source, twin: None };
        let small = reduce(&case, |case| case.source.contains("1 / 0"));
        assert_eq!(small.source.trim(), "1 / 0");
    }
}
