//! Text form of the IR for tests and debugging.
//! `x.0` is a variable from the program, `%1` is an intermediate value.
//! `self.0.@count` is the field itself, `self.0.count()` may turn out to be a getter.
//! `place x.0` reads a struct without a copy, so does `place x.0.name`.
//! `super.1` is the second parameter of a method, taken by a lambda for `super` without
//! parentheses.
//! `r0 = rescue %3 to b2` is a region: the blocks `b1 in r0` lie in it, an error from them goes to
//! `%3` and to `b2`. `walks 1` is how many iterations were started before it.
//! `r0 = finally to b2` catches any exit, the `finally` body itself lies in `r1 = finally body`.
//! `r0 = bang` is a call with `!`: an error from it becomes a `panic`.
//! `jump out b3` and `return out %4` are exits through `finally`, `resume` is its end.
//! `call f(a.0, *%2)` is a call with `*items`, its arguments are matched to parameters at run time.
//! `^1 x.0` is a variable one language block above. Built-in functions like `each` are not shown.

use std::fmt::{self, Display, Formatter};

use crate::{
    Block, BlockSource, Checked, ClassId, End, FieldId, Function, InstrKind, ItemPart, Literal,
    OuterVar, Program, RegionId, RegionKind, Spread, SpreadCall, TimerSource, UnaryOp, VarId,
    Written,
};

impl Display for Program {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        for (id, function) in self.functions.iter().enumerate() {
            if Self::is_builtin(id) {
                continue;
            }
            if id != Self::MAIN {
                writeln!(f)?;
            }
            let vars: Vec<VarId> = (0..function.cells + function.params).collect();
            let (cells, params) = vars.split_at(function.cells);
            write!(f, "fn {}", function.name)?;
            if !cells.is_empty() {
                write!(f, "[{}]", list(function, cells))?;
            }
            writeln!(f, "({})", list(function, params))?;
            for (id, region) in function.regions.iter().enumerate() {
                write!(f, "r{id}{} = ", inside(region.outer))?;
                match region.kind {
                    RegionKind::Rescue { error, handler } => {
                        write!(f, "rescue {} to b{handler}", var(function, error))?;
                    }
                    RegionKind::Finally { body } => write!(f, "finally to b{body}")?,
                    RegionKind::FinallyBody => write!(f, "finally body")?,
                    RegionKind::Bang => write!(f, "bang")?,
                }
                if region.walks > 0 {
                    write!(f, " walks {}", region.walks)?;
                }
                writeln!(f)?;
            }
            for (id, block) in function.blocks.iter().enumerate() {
                writeln!(f, "b{id}{}:", inside(block.region))?;
                self.write_block(f, function, block)?;
            }
        }
        Ok(())
    }
}

impl Program {
    /// `, name: %1`
    fn field_values(
        &self,
        f: &mut Formatter,
        function: &Function,
        class: ClassId,
        values: &[(FieldId, VarId)],
    ) -> fmt::Result {
        for (field, value) in values {
            let name = &self.classes[class].fields[*field].name;
            write!(f, ", {name}: {}", var(function, *value))?;
        }
        Ok(())
    }

    fn write_block(&self, f: &mut Formatter, function: &Function, block: &Block) -> fmt::Result {
        let var = |id: &VarId| var(function, *id);
        for instr in &block.instrs {
            write!(f, "  {} = ", var(&instr.target))?;
            let kind = match &instr.kind {
                InstrKind::Place(read) => {
                    write!(f, "place ")?;
                    read
                }
                kind => kind,
            };
            match kind {
                InstrKind::Place(_) => unreachable!("inside `Place` there is an ordinary read"),
                InstrKind::Member { object, name, .. } => {
                    write!(f, "place {}.{name}", var(object))
                }
                InstrKind::Cast { value, ty, copy } => write!(
                    f,
                    "{} {} {}",
                    var(value),
                    if *copy { "to" } else { "as" },
                    crate::types::type_name(&self.classes, &self.enums, &self.types, *ty)
                ),
                InstrKind::Snapshot(value) => write!(f, "snapshot {}", var(value)),
                InstrKind::Message(value) => write!(f, "message {}", var(value)),
                InstrKind::Nil => write!(f, "nil"),
                InstrKind::Bool(value) => write!(f, "{value}"),
                InstrKind::Int(value) => write!(f, "{value}"),
                InstrKind::Float(value) => write!(f, "{value:?}"),
                InstrKind::Symbol(name) => write!(f, ":{name}"),
                InstrKind::Str(text) => write!(f, "{text:?}"),
                InstrKind::Copy(from) | InstrKind::Move(from) => write!(f, "{}", var(from)),
                InstrKind::Outer(from) => write!(f, "{}", self.outer_var(function, *from)),
                InstrKind::SetOuter(to, value) => {
                    write!(f, "{} = {}", self.outer_var(function, *to), var(value))
                }
                InstrKind::NewCell(value) => write!(f, "cell {}", var(value)),
                InstrKind::HasSlot { object, slot } => {
                    write!(f, "has {}.@{}.{}", var(object), slot.func, slot.index)
                }
                InstrKind::Slot { object, slot } => {
                    write!(f, "{}.@{}.{}", var(object), slot.func, slot.index)
                }
                InstrKind::SetSlot { object, slot, cell } => {
                    let (object, cell) = (var(object), var(cell));
                    write!(f, "{object}.@{}.{} = {cell}", slot.func, slot.index)
                }
                InstrKind::Recall(recall) => {
                    let (object, args) = (var(&recall.object), list(function, &recall.args));
                    write!(f, "{object}.@{}[({args})]", recall.slot.func)
                }
                InstrKind::Marks { object, ty } => {
                    write!(f, "marks {}, {}", var(object), var(ty))
                }
                InstrKind::OnlyMarks { marks, ty } => {
                    write!(f, "only marks {}, {}", var(marks), var(ty))
                }
                InstrKind::Remember {
                    object,
                    slot,
                    args,
                    value,
                } => {
                    let (object, args) = (var(object), list(function, args));
                    write!(f, "{object}.@{}[({args})] = {}", slot.func, var(value))
                }
                InstrKind::Load(cell) => write!(f, "*{}", var(cell)),
                InstrKind::Store { cell, value } => write!(f, "*{} = {}", var(cell), var(value)),
                InstrKind::Lambda { func, cells } => {
                    let name = &self.functions[*func].name;
                    write!(f, "{name}[{}]", list(function, cells))
                }
                InstrKind::Const(id) => write!(f, "{}", self.constants[*id].name),
                InstrKind::SetConst(id, value) => {
                    write!(f, "{} = {}", self.constants[*id].name, var(value))
                }
                InstrKind::Unary(op, value) => {
                    let op = match op {
                        UnaryOp::Neg => "-",
                        UnaryOp::Not => "!",
                        UnaryOp::BitNot => "~",
                        UnaryOp::Truth => "bool ",
                    };
                    write!(f, "{op}{}", var(value))
                }
                InstrKind::Binary {
                    op,
                    left,
                    right,
                    literal,
                } => {
                    let literal = literal_note(*literal);
                    write!(f, "{} {} {}{literal}", var(left), op.text(), var(right))
                }
                InstrKind::WithInt { op, left, right } => {
                    write!(f, "{} {} {right}", var(left), op.text())
                }
                InstrKind::Text(value) => write!(f, "text {}", var(value)),
                InstrKind::Shown(value) => write!(f, "shown {}", var(value)),
                InstrKind::Plain(value) => write!(f, "plain text {}", var(value)),
                InstrKind::Hash(value) => write!(f, "hash {}", var(value)),
                InstrKind::PlainHash(value) => write!(f, "plain hash {}", var(value)),
                InstrKind::Same(left, right) => write!(f, "{} same {}", var(left), var(right)),
                InstrKind::Concat(parts) => write!(f, "concat {}", list(function, parts)),
                InstrKind::Bound(value) => write!(f, "bound {}", var(value)),
                InstrKind::Range {
                    start,
                    end,
                    exclusive,
                } => {
                    let dots = if *exclusive { "..." } else { ".." };
                    let bound = |id: &Option<_>| id.as_ref().map_or(String::new(), var);
                    write!(f, "range {}{dots}{}", bound(start), bound(end))
                }
                InstrKind::Array(items) => write!(f, "[{}]", list(function, items)),
                InstrKind::NewHash(pairs) => {
                    let pair = |(key, value)| format!("{} => {}", var(key), var(value));
                    let pairs: Vec<String> = pairs.iter().map(|(k, v)| pair((k, v))).collect();
                    write!(f, "{{{}}}", pairs.join(", "))
                }
                InstrKind::NewSet(items) => write!(f, "Set[{}]", list(function, items)),
                InstrKind::Join(arrays) => write!(f, "join {}", list(function, arrays)),
                InstrKind::Sum(items) => write!(f, "sum of {}", var(items)),
                InstrKind::SetFrom(array) => write!(f, "set from {}", var(array)),
                InstrKind::Quote { id, values } => {
                    write!(f, "quote {id}({})", list(function, values))
                }
                InstrKind::Tuple(parts) => write!(f, "({})", list(function, parts)),
                InstrKind::CheckTuple { value, count, .. } => {
                    write!(f, "check tuple {} {count}", var(value))
                }
                InstrKind::CheckParts { value, count } => {
                    write!(f, "check parts {} {count}", var(value))
                }
                InstrKind::Part {
                    value,
                    index,
                    from_end,
                } => {
                    let end = if *from_end { " from end" } else { "" };
                    write!(f, "part {} {index}{end}", var(value))
                }
                InstrKind::Rest {
                    value,
                    before,
                    after,
                } => write!(f, "rest {} {before} {after}", var(value)),
                InstrKind::Index {
                    target,
                    args,
                    written,
                } => {
                    let args = list(function, args);
                    write!(f, "{}[{args}]{}", var(target), note(written))
                }
                InstrKind::SetIndex {
                    target,
                    args,
                    written,
                } => {
                    let (value, args) = args.split_last().expect("there is always a value");
                    let args = list(function, args);
                    let written = note(written);
                    write!(f, "{}[{args}] = {}{written}", var(target), var(value))
                }
                InstrKind::Walk { items, pair: None } => write!(f, "walk {}", var(items)),
                InstrKind::Walk { items, .. } => write!(f, "walk pairs {}", var(items)),
                InstrKind::Item { items, index, part } => {
                    let part = match part {
                        ItemPart::Key => "item",
                        ItemPart::Value => "value",
                    };
                    write!(f, "{part} {} {}", var(items), var(index))
                }
                InstrKind::EndWalk => write!(f, "end walk"),
                InstrKind::Call { func, args, block } => {
                    let name = &self.functions[*func].name;
                    let block = self.passed(function, block.as_ref());
                    write!(f, "call {name}({}){block}", list(function, args))
                }
                InstrKind::CallBlock {
                    level,
                    args,
                    written,
                } => {
                    let args = list(function, args);
                    write!(f, "call ^{level} block({args}){}", note(written))
                }
                InstrKind::Splat(value) => write!(f, "splat {}", var(value)),
                InstrKind::Elements(value) => write!(f, "elements {}", var(value)),
                InstrKind::Spread(spread) => write!(f, "{}", self.spread(function, spread)),
                InstrKind::CheckWith(value) => write!(f, "check with {}", var(value)),
                InstrKind::Variant { of, variant, data } => {
                    let of = &self.enums[*of];
                    let name = &of.variants[*variant].name;
                    write!(f, "{}.{name}({})", of.name, list(function, data))
                }
                InstrKind::IsLiteral { value, literal } => {
                    write!(f, "{} is {}", var(value), var(literal))
                }
                InstrKind::InRange { value, range } => {
                    write!(f, "{} in {}", var(value), var(range))
                }
                InstrKind::IsVariant { value, name, count } => {
                    write!(f, "{} is :{name}({count})", var(value))
                }
                InstrKind::IsClass { value, class } => {
                    write!(f, "{} is {}", var(value), self.classes[*class].name)
                }
                InstrKind::IsError { value, class } => {
                    write!(f, "{} is error {}", var(value), self.classes[*class].name)
                }
                InstrKind::Data { value, index, .. } => write!(f, "data {} {index}", var(value)),
                InstrKind::NoBranch { values, .. } => {
                    write!(f, "no branch for {}", list(function, values))
                }
                InstrKind::New(class) => write!(f, "new {}", self.classes[*class].name),
                InstrKind::Ready(object) => write!(f, "ready {}", var(object)),
                InstrKind::Spawn {
                    class,
                    values,
                    under_root,
                } => {
                    let root = if *under_root { "root " } else { "" };
                    write!(f, "{root}spawn {}", self.classes[*class].name)?;
                    self.field_values(f, function, *class, values)
                }
                InstrKind::Single(class) => write!(f, "single {}", self.classes[*class].name),
                InstrKind::Pool(class) => write!(f, "pool {}", self.classes[*class].name),
                InstrKind::StartPool(class) => {
                    write!(f, "start pool {}", self.classes[*class].name)
                }
                InstrKind::Build {
                    class,
                    seed,
                    values,
                } => {
                    write!(f, "build {} {}", self.classes[*class].name, var(seed))?;
                    self.field_values(f, function, *class, values)
                }
                InstrKind::Seed {
                    class,
                    from,
                    values,
                } => {
                    write!(f, "seed {}", self.classes[*class].name)?;
                    if let Some(from) = from {
                        write!(f, " {}", var(from))?;
                    }
                    self.field_values(f, function, *class, values)
                }
                InstrKind::Field {
                    object,
                    class,
                    field,
                } => {
                    let field = &self.classes[*class].fields[*field].name;
                    write!(f, "{}.@{field}", var(object))
                }
                InstrKind::ParentPlace {
                    object,
                    class,
                    field,
                } => {
                    let field = &self.classes[*class].fields[*field].name;
                    write!(f, "parent place {}.@{field}", var(object))
                }
                InstrKind::SetField {
                    object,
                    class,
                    field,
                    value,
                } => {
                    let field = &self.classes[*class].fields[*field].name;
                    write!(f, "{}.@{field} = {}", var(object), var(value))
                }
                InstrKind::SetName {
                    object,
                    name,
                    value,
                    literal,
                } => {
                    let literal = literal_note(*literal);
                    write!(f, "{}.{name} = {}{literal}", var(object), var(value))
                }
                InstrKind::NotNil { value, .. } => write!(f, "not nil {}", var(value)),
                InstrKind::Puts(text) => {
                    write!(f, "puts({})", text.as_ref().map_or(String::new(), var))
                }
                InstrKind::Raised(value) => write!(f, "raised {}", var(value)),
                InstrKind::Assert {
                    value,
                    compared: Checked::Sides(_, left, right),
                } => write!(f, "assert {}: {}, {}", var(value), var(left), var(right)),
                InstrKind::Assert {
                    value,
                    compared: Checked::Subject(subject),
                } => write!(f, "should {}: {}", var(value), var(subject)),
                InstrKind::Assert {
                    value,
                    compared: Checked::Match,
                } => write!(f, "match {}", var(value)),
                InstrKind::Assert { value, .. } => write!(f, "assert {}", var(value)),
                InstrKind::Unexpected { expected, got, .. } => {
                    let got = got.as_ref().map_or("nothing".into(), var);
                    write!(f, "unexpected {expected}: {got}")
                }
                InstrKind::Broken(kind) => write!(f, "broken {}", kind.word()),
                InstrKind::Accept => write!(f, "accept"),
                InstrKind::Inline(inline) => write!(f, "{inline:?}"),
                InstrKind::Object(object) => write!(f, "{object:?}"),
                InstrKind::Old(value) => write!(f, "old {}", var(value)),
                InstrKind::Panic(text) => write!(f, "panic({})", var(text)),
                InstrKind::Wrong(text, _) => write!(f, "wrong({})", var(text)),
                InstrKind::Exit(code) => write!(f, "exit({})", var(code)),
                InstrKind::Dbg { text, .. } => write!(f, "dbg({})", var(text)),
                InstrKind::Log {
                    level,
                    text,
                    values,
                } => {
                    write!(f, "log {} {}", level.name(), var(text))?;
                    values
                        .iter()
                        .try_for_each(|one| write!(f, ", {}: {}", one.name, var(&one.shown)))
                }
                InstrKind::Debugger { cells, .. } => {
                    write!(f, "debugger[{}]", list(function, cells))
                }
                InstrKind::Timer {
                    actor,
                    word,
                    time,
                    code,
                } => {
                    write!(f, "{} {} of {}: ", word.text(), var(time), var(actor))?;
                    match code {
                        TimerSource::Method(name) => write!(f, "{name}"),
                        TimerSource::Lambda(code) => write!(f, "{}", var(code)),
                    }
                }
                InstrKind::Publish(event) => write!(f, "publish {}", var(event)),
                InstrKind::Gets { .. } => write!(f, "gets()"),
                InstrKind::EnvVar(name) => write!(f, "env {}", var(name)),
                InstrKind::Environment => write!(f, "environment"),
                InstrKind::Sequence(func) => write!(f, "sequence {func}"),
                InstrKind::Type(ty) => write!(
                    f,
                    "type {}",
                    crate::types::type_name(&self.classes, &self.enums, &self.types, *ty)
                ),
                InstrKind::ToJson(value) => write!(f, "json of {}", var(value)),
                InstrKind::ParseJson { text, ty, .. } => write!(
                    f,
                    "parse json {} as {}",
                    var(text),
                    crate::types::type_name(&self.classes, &self.enums, &self.types, *ty)
                ),
                InstrKind::Rust {
                    function: rust,
                    args,
                    ..
                } => {
                    write!(f, "rust {}({})", rust.name, list(function, args))
                }
                InstrKind::Stub { func, code, .. } => {
                    write!(f, "stub {func} with {}", var(code))
                }
                InstrKind::RunExample(around) => write!(f, "run example of {around}"),
                InstrKind::ReadFile(path) => write!(f, "read {}", var(path)),
                InstrKind::Method {
                    receiver,
                    name,
                    bang,
                    args,
                    written,
                    block,
                } => {
                    let block = self.passed(function, block.as_ref());
                    let args = list(function, args);
                    let written = note(written);
                    let bang = if *bang { "!" } else { "" };
                    write!(f, "{}.{name}{bang}({args}){written}{block}", var(receiver))
                }
            }?;
            writeln!(f)?;
        }
        match &block.end {
            End::Jump(to) => writeln!(f, "  jump b{to}"),
            End::Branch { condition, yes, no } => {
                writeln!(f, "  if {} then b{yes} else b{no}", var(condition))
            }
            End::Return(value) => writeln!(f, "  return {}", var(value)),
            End::JumpOut(to) => writeln!(f, "  jump out b{to}"),
            End::ReturnOut(value) => writeln!(f, "  return out {}", var(value)),
            End::Resume => writeln!(f, "  resume"),
            End::Break(value) => writeln!(f, "  break {}", var(value)),
            End::ReturnOuter(value) => writeln!(f, "  return outer {}", var(value)),
            End::Raise(value) => writeln!(f, "  raise {}", var(value)),
        }
    }

    fn outer_var(&self, function: &Function, outer: OuterVar) -> String {
        let mut owner = function;
        for _ in 0..outer.level {
            let id = owner
                .outer
                .expect("there is a function above a language block");
            owner = &self.functions[id];
        }
        format!("^{} {}", outer.level, var(owner, outer.var))
    }

    /// `call f(a, *%3) int 0`
    fn spread(&self, function: &Function, spread: &Spread) -> String {
        let args = spread.args.iter().enumerate().map(|(i, id)| {
            let star = if spread.splats.contains(&i) { "*" } else { "" };
            format!("{star}{}", var(function, *id))
        });
        let args = args.collect::<Vec<_>>().join(", ");
        let rest = note(&spread.written) + &self.passed(function, spread.block.as_ref());
        match &spread.call {
            SpreadCall::Function { func, object, .. } => {
                let object = object.map_or(String::new(), |id| var(function, id) + "; ");
                format!("call {}({object}{args}){rest}", self.functions[*func].name)
            }
            SpreadCall::Method {
                receiver,
                name,
                bang,
            } => {
                let bang = if *bang { "!" } else { "" };
                format!("{}.{name}{bang}({args}){rest}", var(function, *receiver))
            }
            SpreadCall::Block { level } => format!("call ^{level} block({args}){rest}"),
            SpreadCall::Array => format!("[{args}]"),
        }
    }

    fn passed(&self, function: &Function, block: Option<&BlockSource>) -> String {
        let (source, discard) = match block {
            None => return String::new(),
            Some(BlockSource::Code(id)) => return format!(" {{ {} }}", self.functions[*id].name),
            Some(BlockSource::Value { value, discard }) => (var(function, *value), discard),
            Some(BlockSource::Own { level, discard }) => (format!("^{level} block"), discard),
        };
        let discard = if *discard { " -> nil" } else { "" };
        format!(" &{source}{discard}")
    }
}

fn inside(region: Option<RegionId>) -> String {
    region.map_or(String::new(), |id| format!(" in r{id}"))
}

fn literal_note(literal: Literal) -> &'static str {
    match literal {
        Literal::Int => " int",
        Literal::Symbol => " symbol",
        Literal::Other => "",
    }
}

/// Which arguments are written as an integer or a symbol and what names they have.
fn note(written: &Written) -> String {
    let mut text = String::new();
    if !written.ints.is_empty() {
        let ints: Vec<String> = written.ints.iter().map(usize::to_string).collect();
        text += &format!(" int {}", ints.join(", "));
    }
    if !written.symbols.is_empty() {
        let symbols: Vec<String> = written.symbols.iter().map(usize::to_string).collect();
        text += &format!(" symbol {}", symbols.join(", "));
    }
    if !written.labels.is_empty() {
        text += &format!(" label {}", written.labels.join(", "));
    }
    text
}

fn var(function: &Function, id: VarId) -> String {
    match &function.vars[id].name {
        Some(name) => format!("{name}.{id}"),
        None => format!("%{id}"),
    }
}

fn list(function: &Function, ids: &[VarId]) -> String {
    let ids: Vec<String> = ids.iter().map(|id| var(function, *id)).collect();
    ids.join(", ")
}
