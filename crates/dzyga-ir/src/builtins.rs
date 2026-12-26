//! Built-in functions with a block. They are written in IR, not in Rust: a block call does not take
//! the Rust stack, and `break` and `return` unwind them just like functions from a file.

use std::rc::Rc;

use dzyga_syntax::Span;

use crate::methods::methods;
use crate::{
    BinaryOp, Block, End, Function, Instr, InstrKind, ItemPart, Kept, Misses, Package, Ty, Var,
    VarId, Written,
};

/// Everything before `Program::FIRST_OWN`, except `MAIN`.
pub fn builtins() -> Vec<Function> {
    let mut functions = own();
    functions.extend(methods());
    for function in &mut functions {
        function.package = Package::Language;
    }
    functions
}

/// In the order of their numbers: `LOOP`, `EACH`, `MAP`, `SELECT`, `EACH_PAIR`.
pub fn own() -> Vec<Function> {
    vec![loop_forever(), each(), map(), select(), each_pair()]
}

fn loop_forever() -> Function {
    let mut code = Code::new("loop", 0);
    let pass = code.block();
    code.call_block(pass, Vec::new());
    code.end(pass, End::Jump(pass));
    code.function
}

fn each() -> Function {
    let mut code = Code::new("each", 1);
    let walk = code.walk();
    code.call_block(walk.pass, vec![walk.item]);
    code.end(walk.pass, End::Jump(walk.step));
    code.end(walk.after, End::Return(walk.array));
    code.function
}

fn each_pair() -> Function {
    let mut code = Code::new("each", 1);
    code.function.block_params = Some(2);
    let walk = code.walk_as(Some("key, value".into()));
    let value = code.item(&walk, ItemPart::Value);
    code.call_block(walk.pass, vec![walk.item, value]);
    code.end(walk.pass, End::Jump(walk.step));
    code.end(walk.after, End::Return(walk.array));
    code.function
}

fn map() -> Function {
    let mut code = Code::new("map", 1);
    let walk = code.walk();
    let result = code.emit(START, InstrKind::Array(Vec::new()));
    let value = code.call_block(walk.pass, vec![walk.item]);
    let push = InstrKind::binary(BinaryOp::Push, result, value);
    code.emit(walk.pass, push);
    code.end(walk.pass, End::Jump(walk.step));
    code.end(walk.after, End::Return(result));
    code.function
}

fn select() -> Function {
    let mut code = Code::new("select", 1);
    let walk = code.walk();
    let result = code.emit(START, InstrKind::Array(Vec::new()));
    let keep = code.block();
    // The block gets its own copy: the element itself goes to the result, whatever the block did
    // with the copy.
    let copy = code.emit(walk.pass, InstrKind::Copy(walk.item));
    let condition = code.call_block(walk.pass, vec![copy]);
    let choice = End::Branch {
        condition,
        yes: keep,
        no: walk.step,
    };
    code.end(walk.pass, choice);
    let push = InstrKind::binary(BinaryOp::Push, result, walk.item);
    code.emit(keep, push);
    code.end(keep, End::Jump(walk.step));
    code.end(walk.after, End::Return(result));
    code.function
}

/// These functions are not in the file.
const NOWHERE: Span = Span { start: 0, end: 0 };
/// Execution starts from this block.
const START: usize = 0;

/// Iteration over the collection from the first parameter. The method adds the ends of the `pass`
/// and `after` blocks.
struct Walk {
    array: VarId,
    index: VarId,
    item: VarId,
    pass: usize,
    step: usize,
    after: usize,
}

struct Code {
    function: Function,
}

impl Code {
    fn new(name: &str, params: usize) -> Self {
        let mut code = Self {
            function: Function {
                name: name.into(),
                place: None,
                class: None,
                wraps: None,
                file: usize::MAX,
                package: Package::Language,
                cells: 0,
                params,
                is_default: false,
                refuses: false,
                passes: Misses::default(),
                wanted_params: Vec::new(),
                borrows: Vec::new(),
                kept: Kept::Always,
                // Array methods pass an element to the block, `loop` passes nothing.
                block_params: Some(params),
                block: None,
                rest: None,
                lambda: None,
                is_dynamic: false,
                raises: Vec::new(),
                leaves: Vec::new(),
                forall: Rc::default(),
                given: Vec::new(),
                made: Vec::new(),
                outer: None,
                result: Ty::Unknown,
                vars: Vec::new(),
                regions: Vec::new(),
                blocks: Vec::new(),
                inlined: Vec::new(),
                is_bridge: false,
            },
        };
        for _ in 0..params {
            code.var();
        }
        code
    }

    fn walk(&mut self) -> Walk {
        self.walk_as(None)
    }

    /// `pair` is set when iterating over a `Hash`.
    fn walk_as(&mut self, pair: Option<Rc<str>>) -> Walk {
        let array = 0;
        self.block();
        let check = self.block();
        let pass = self.block();
        let step = self.block();
        let after = self.block();

        let size = self.emit(START, InstrKind::Walk { items: array, pair });
        let index = self.emit(START, InstrKind::Int(0));
        let one = self.emit(START, InstrKind::Int(1));
        self.end(START, End::Jump(check));

        let condition = self.emit(check, InstrKind::binary(BinaryOp::Less, index, size));
        let more = End::Branch {
            condition,
            yes: pass,
            no: after,
        };
        self.end(check, more);

        let part = ItemPart::Key;
        let item = InstrKind::Item {
            items: array,
            index,
            part,
        };
        let item = self.emit(pass, item);
        let next = InstrKind::binary(BinaryOp::Add, index, one);
        self.emit_to(step, index, next);
        self.end(step, End::Jump(check));
        self.emit(after, InstrKind::EndWalk);
        Walk {
            array,
            index,
            item,
            pass,
            step,
            after,
        }
    }

    /// The other part of the pair the iteration is at now.
    fn item(&mut self, walk: &Walk, part: ItemPart) -> VarId {
        let (items, index) = (walk.array, walk.index);
        self.emit(walk.pass, InstrKind::Item { items, index, part })
    }

    fn call_block(&mut self, block: usize, args: Vec<VarId>) -> VarId {
        let call = InstrKind::CallBlock {
            level: 0,
            args,
            written: Written::default(),
        };
        self.emit(block, call)
    }

    fn var(&mut self) -> VarId {
        let ty = Ty::Unknown;
        self.function.vars.push(Var { name: None, ty });
        self.function.vars.len() - 1
    }

    fn block(&mut self) -> usize {
        // `end` writes the real end.
        let end = End::Jump(0);
        let instrs = Vec::new();
        self.function.blocks.push(Block {
            region: None,
            instrs,
            end,
        });
        self.function.blocks.len() - 1
    }

    fn emit(&mut self, block: usize, kind: InstrKind) -> VarId {
        let target = self.var();
        self.emit_to(block, target, kind);
        target
    }

    fn emit_to(&mut self, block: usize, target: VarId, kind: InstrKind) {
        // There is no place in the file: a `panic` here is reported at the place of the call.
        let span = NOWHERE;
        let instr = Instr { target, kind, span };
        self.function.blocks[block].instrs.push(instr);
    }

    fn end(&mut self, block: usize, end: End) {
        self.function.blocks[block].end = end;
    }
}
