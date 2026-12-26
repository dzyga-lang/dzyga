//! How much stack the functions take, and which of them `clang` must put into their callers.

use std::collections::{BTreeMap, HashSet};

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::{Error, Span};

use crate::check::unsupported;
use crate::structs;

/// The stack has 512 MB for 10 000 calls, about 53 KB for each one. The rest is for what we do not
/// count: saved registers and functions put into this one.
const MAX_FRAME: u64 = 48 << 10;
/// For all functions that do not call themselves: each one is on the stack at most once.
const MAX_REST: u64 = 16 << 20;
/// A function that needs more stays apart, so that its place does not get into a recursive one.
const MAX_INLINE_FRAME: u64 = 4 << 10;
/// How many instructions a function can have to be put into its callers, with everything already
/// put into it. Without a limit the code could grow many times.
const MAX_INLINE: usize = 200;

/// What is known about a function when its code is ready.
#[derive(Clone, Copy)]
pub struct Body {
    pub instrs: usize,
    /// All its places on the stack before optimization, in bytes.
    pub frame: u64,
}

/// What to tell `clang` about a function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Inline {
    Always,
    Never,
    /// As `clang` likes.
    Free,
}

impl Inline {
    pub fn text(self) -> &'static str {
        match self {
            Inline::Always => " alwaysinline",
            Inline::Never => " noinline",
            Inline::Free => "",
        }
    }
}

/// Decides about every function, or tells which one does not fit on the stack.
pub fn plan(
    program: &Program,
    bodies: &BTreeMap<FuncId, Body>,
) -> Result<BTreeMap<FuncId, Inline>, Error> {
    let graph = Graph::new(program, bodies);
    let (order, recursive) = graph.order();
    check_size(program, &with_bridges(program, bodies, &graph), &recursive)?;

    let mut plan = BTreeMap::new();
    // Sizes together with what is put inside.
    let mut full: BTreeMap<FuncId, Body> = BTreeMap::new();
    for id in order {
        let Body { mut instrs, frame } = bodies[&id];
        if recursive.contains(&id) {
            let big = frame > MAX_INLINE_FRAME;
            plan.insert(id, if big { Inline::Never } else { Inline::Free });
            continue;
        }
        let mut inner = 0;
        for func in &graph.calls[&id] {
            match plan.get(func) {
                Some(Inline::Always) => instrs = instrs.saturating_add(full[func].instrs),
                Some(Inline::Free) => {}
                _ => continue,
            }
            // Functions put into the same one share their place.
            inner = inner.max(full.get(func).map_or(0, |body| body.frame));
        }
        let frame = frame.saturating_add(inner);
        let inline = if frame > MAX_INLINE_FRAME {
            Inline::Never
        } else if instrs <= MAX_INLINE {
            Inline::Always
        } else {
            Inline::Free
        };
        plan.insert(id, inline);
        full.insert(id, Body { instrs, frame });
    }
    Ok(plan)
}

/// A bridge is not in the count of calls, so its place belongs to those who call it.
fn with_bridges(
    program: &Program,
    bodies: &BTreeMap<FuncId, Body>,
    graph: &Graph,
) -> BTreeMap<FuncId, Body> {
    let full = bodies.iter().map(|(id, body)| {
        let bridges = graph.calls[id].iter();
        let bridges = bridges.filter(|func| program.functions[**func].is_bridge);
        let more = bridges.map(|func| bodies[func].frame).max();
        let frame = body.frame.saturating_add(more.unwrap_or(0));
        (*id, Body { frame, ..*body })
    });
    full.collect()
}

fn check_size(
    program: &Program,
    bodies: &BTreeMap<FuncId, Body>,
    recursive: &HashSet<FuncId>,
) -> Result<(), Error> {
    let kind = |calls_itself: bool| {
        let bodies = bodies.iter();
        bodies.filter(move |(id, _)| recursive.contains(id) == calls_itself)
    };
    let biggest = |calls_itself| {
        // The first one of the same size.
        kind(calls_itself).rev().max_by_key(|(_, body)| body.frame)
    };
    let size = |bytes: u64| match bytes {
        0..0x10_0000 => format!("{} KB", bytes.div_ceil(1 << 10)),
        _ => format!("{} MB", bytes.div_ceil(1 << 20)),
    };
    let error = |id: FuncId, message: String| {
        let function = &program.functions[id];
        let blocks = function.blocks.iter().enumerate();
        let spans = blocks.flat_map(|(id, block)| {
            let start = function.inlined.get(id).and_then(|from| from.start);
            let instrs = block.instrs.iter();
            instrs.map(move |instr| start.unwrap_or(instr.span))
        });
        let span = spans.min_by_key(|span| span.start);
        unsupported(span.unwrap_or(Span { start: 0, end: 0 }), &message)
    };
    let name = |id: FuncId| match id {
        Program::MAIN => "the code outside functions".to_string(),
        id => format!("function `{}`", program.functions[id].name),
    };

    if let Some((id, body)) = biggest(true)
        && body.frame > MAX_FRAME
    {
        let message = format!(
            "{} calls itself and needs {} for its variables, the limit is {}",
            name(*id),
            size(body.frame),
            size(MAX_FRAME)
        );
        return Err(error(*id, message));
    }
    let sum = kind(false).fold(0, |sum: u64, (_, body)| sum.saturating_add(body.frame));
    if let Some((id, body)) = biggest(false)
        && sum > MAX_REST
    {
        let message = format!(
            "variables of all functions need {}, the limit is {}, {} alone needs {}",
            size(sum),
            size(MAX_REST),
            name(*id),
            size(body.frame)
        );
        return Err(error(*id, message));
    }
    Ok(())
}

struct Graph {
    /// A function is here as many times as it is called.
    calls: BTreeMap<FuncId, Vec<FuncId>>,
}

impl Graph {
    fn new(program: &Program, bodies: &BTreeMap<FuncId, Body>) -> Self {
        let calls = bodies.keys().map(|id| {
            let function = &program.functions[*id];
            let instrs = function.blocks.iter().flat_map(|block| &block.instrs);
            let calls = instrs.flat_map(|instr| structs::calls(program, function, &instr.kind));
            (*id, calls.collect())
        });
        Self {
            calls: calls.collect(),
        }
    }

    /// Functions in such an order that the called one goes first, and those that can call
    /// themselves, also through others. The chain of calls can be long, so there is no recursion.
    fn order(&self) -> (Vec<FuncId>, HashSet<FuncId>) {
        let mut order = Vec::new();
        let mut seen = HashSet::new();
        for start in self.calls.keys() {
            if !seen.insert(*start) {
                continue;
            }
            let mut path = vec![(*start, 0)];
            while let Some((id, next)) = path.last_mut() {
                let id = *id;
                if let Some(func) = self.calls[&id].get(*next) {
                    *next += 1;
                    if seen.insert(*func) {
                        path.push((*func, 0));
                    }
                } else {
                    order.push(id);
                    path.pop();
                }
            }
        }

        let mut callers: BTreeMap<FuncId, Vec<FuncId>> = BTreeMap::new();
        for (id, calls) in &self.calls {
            for func in calls {
                callers.entry(*func).or_default().push(*id);
            }
        }
        // Going back from the last one, everything we reach also leads to it: it is one circle.
        let mut recursive = HashSet::new();
        let mut seen = HashSet::new();
        for start in order.iter().rev() {
            let mut circle = Vec::new();
            let mut queue = vec![*start];
            while let Some(id) = queue.pop() {
                if seen.insert(id) {
                    circle.push(id);
                    queue.extend(callers.get(&id).into_iter().flatten());
                }
            }
            if circle.len() > 1 || self.calls[start].contains(start) {
                recursive.extend(circle);
            }
        }
        (order, recursive)
    }
}
