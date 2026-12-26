use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use dzyga_syntax::ast::{
    Arg, BlockArg, Borrow, Branch, Class, ClassKind, Config, Contract, Decorated, Decorator, Def,
    Enum, Expr, ExprKind, Extend, Factory, FactoryValue, Group, GroupItemKind, GroupName, Hook,
    Include, Let, Macro, Mark, Matcher, Param, Patch, Pattern, PatternKind, Slot, SlotKind,
    StrPiece, Supervisor, Test, TestOptions, TestSetup, TimerCode, Type, TypeKind, TypeParam,
};
use dzyga_syntax::names::{BodyNames, Names};
use dzyga_syntax::{Known, Macros, Part, Sources, lex, parse};

/// The tree with all parentheses. `$x` is a variable, `x` is a name that the parser did not find,
/// `{a?.b()}` is a chain with `?.` up to its end.
fn show(body: &[Expr]) -> String {
    let lines: Vec<String> = body.iter().map(expr).collect();
    lines.join("; ")
}

fn expr(e: &Expr) -> String {
    match &e.kind {
        ExprKind::Nil => "nil".into(),
        ExprKind::SelfRef => "self".into(),
        ExprKind::Bool(value) => value.to_string(),
        ExprKind::Int(value) => value.to_string(),
        ExprKind::Float(value) => format!("{value:?}"),
        ExprKind::Symbol(name) => format!(":{name}"),
        ExprKind::Str(pieces) => {
            let pieces: Vec<String> = pieces
                .iter()
                .map(|piece| match piece {
                    StrPiece::Text(text) => format!("{text:?}"),
                    StrPiece::Value(value) => format!("#{{{}}}", expr(value)),
                })
                .collect();
            format!("<{}>", pieces.join(" "))
        }
        ExprKind::Array(items) => format!("[{}]", list(items, expr)),
        ExprKind::Hash(pairs) => {
            let pair = |(key, value): &(Expr, Expr)| format!("{} => {}", expr(key), expr(value));
            format!("hash{{{}}}", list(pairs, pair))
        }
        ExprKind::Set(items) => format!("set[{}]", list(items, expr)),
        ExprKind::Tuple(items) => format!("tuple({})", list(items, expr)),
        ExprKind::Local(name) => format!("${name}"),
        ExprKind::Name(name) | ExprKind::Const(name) => name.clone(),
        ExprKind::Applied(applied) => ty(applied),
        ExprKind::Type(written) => format!("type({})", ty(written)),
        ExprKind::Config(config) => show_config(config),
        ExprKind::Path { scope, name } => format!("{}::{name}", expr(scope)),
        ExprKind::Call {
            receiver,
            safe,
            name,
            args,
            block,
        } => {
            let dot = if *safe { "?." } else { "." };
            let receiver = receiver
                .as_ref()
                .map_or(String::new(), |r| format!("{}{dot}", expr(r)));
            let block = block.as_ref().map_or(String::new(), block_arg);
            format!("{receiver}{name}({}){block}", list(args, arg))
        }
        ExprKind::Chain(chain) => format!("{{{}}}", expr(chain)),
        ExprKind::Super {
            args,
            block,
            is_original,
        } => {
            let args = args.as_ref();
            let args = args.map_or(String::new(), |args| format!("({})", list(args, arg)));
            let block = block.as_ref().map_or(String::new(), block_arg);
            let word = if *is_original { "original" } else { "super" };
            format!("{word}{args}{block}")
        }
        ExprKind::Index { target, args } => format!("{}[{}]", expr(target), list(args, expr)),
        ExprKind::Unary { op, value } => format!("({}{})", op.text(), expr(value)),
        ExprKind::Binary { op, left, right } => {
            format!("({} {} {})", expr(left), op.text(), expr(right))
        }
        ExprKind::Range {
            start,
            end,
            exclusive,
        } => {
            let dots = if *exclusive { "..." } else { ".." };
            let bound = |e: &Option<Box<Expr>>| e.as_ref().map_or(String::new(), |e| expr(e));
            format!("({}{dots}{})", bound(start), bound(end))
        }
        ExprKind::Splat(value) => format!("*{}", expr(value)),
        ExprKind::Ternary { condition, yes, no } => {
            format!("({} ? {} : {})", expr(condition), expr(yes), expr(no))
        }
        ExprKind::Old(value) => format!("old({})", expr(value)),
        ExprKind::Rescue { value, fallback } => {
            format!("({} rescue {})", expr(value), expr(fallback))
        }
        ExprKind::Assign {
            target,
            ty: declared,
            op,
            value,
        } => {
            let declared = declared
                .as_ref()
                .map_or(String::new(), |t| format!(" : {}", ty(t)));
            format!("{}{declared} {} {}", expr(target), op.text(), expr(value))
        }
        ExprKind::If {
            branches,
            otherwise,
        } => {
            let mut parts: Vec<String> = branches
                .iter()
                .map(|(condition, body)| format!("{} {{ {} }}", expr(condition), show(body)))
                .collect();
            if let Some(body) = otherwise {
                parts.push(format!("else {{ {} }}", show(body)));
            }
            format!("if {}", parts.join(" "))
        }
        ExprKind::Case { value, branches } => {
            let value = value.as_ref().map_or("params".into(), |value| expr(value));
            let branches: Vec<String> = branches.iter().map(branch).collect();
            format!("case {value} {}", branches.join(" "))
        }
        ExprKind::While { condition, body } => {
            format!("while {} {{ {} }}", expr(condition), show(body))
        }
        ExprKind::Unpack { slots, value } => {
            format!("unpack {} = {}", list(slots, slot), expr(value))
        }
        ExprKind::For { slots, items, body } => {
            let slots = list(slots, slot);
            format!("for {slots} in {} {{ {} }}", expr(items), show(body))
        }
        ExprKind::Return(None) => "return".into(),
        ExprKind::Return(Some(value)) => format!("return {}", expr(value)),
        ExprKind::Break(None) => "break".into(),
        ExprKind::Break(Some(value)) => format!("break {}", expr(value)),
        ExprKind::Next(None) => "next".into(),
        ExprKind::Next(Some(value)) => format!("next {}", expr(value)),
        ExprKind::Raise(value) => format!("raise {}", expr(value)),
        ExprKind::Begin(begin) => {
            let mut text = format!("begin {{ {} }}", show(&begin.body));
            for part in &begin.rescues {
                let name = part.name.as_ref();
                let name = name.map_or(String::new(), |(name, _)| format!("${name} : "));
                let types = list(&part.types, |ty| ty.path.join("::"));
                text += &format!(" rescue {name}{types} {{ {} }}", show(&part.body));
            }
            if let Some(body) = &begin.finally {
                text += &format!(" finally {{ {} }}", show(body));
            }
            text
        }
        ExprKind::Def(def) => show_def(def),
        ExprKind::Table(table) => {
            let (key, value) = (ty(&table.key), ty(&table.value));
            format!("shared({} {key} {value})", table.name)
        }
        ExprKind::Supervisor(supervisor) => show_supervisor(supervisor),
        ExprKind::OnError(def) => {
            let params = list(&def.params, param);
            format!("on_error({params}) {{ {} }}", show(&def.body))
        }
        ExprKind::Class(class) => show_class(class),
        ExprKind::Enum(declared) => show_enum(declared),
        ExprKind::Module(module) => {
            format!("module {}\n{}end", module.name, items(&module.body))
        }
        ExprKind::Extend(extend) => show_extend(extend),
        ExprKind::Patch(patch) => show_patch(patch),
        ExprKind::TypeName(named) => {
            let params: Vec<&str> = named.params.iter().map(|one| one.name.as_str()).collect();
            let params = match params.is_empty() {
                true => String::new(),
                false => format!("({})", params.join(", ")),
            };
            format!("type {}{params} = {}", named.name, ty(&named.ty))
        }
        ExprKind::Use(name) => format!("use {}", name.path.join("::")),
        ExprKind::Decorator(decorator) => show_decorator(decorator),
        ExprKind::Stub(stub) => {
            let def = show_def(&stub.def);
            let def = def.strip_prefix("def ").unwrap();
            format!("stub {}.{def}", stub.path.join("::"))
        }
        ExprKind::Timer(timer) => {
            let code = match &timer.code {
                TimerCode::Method(name) => name.clone(),
                TimerCode::Lambda(code) => expr(code),
            };
            format!("{} {} {code}", timer.word.text(), expr(&timer.time))
        }
        ExprKind::Lambda(lambda) => {
            let params = list(&lambda.params, param);
            format!("->({params}) {{ {} }}", show(&lambda.body))
        }
        ExprKind::Assert(condition) => format!("assert {}", expr(condition)),
        // `parse` does not read examples from comments.
        ExprKind::Expect(expect) => unreachable!("{expect:?}"),
        ExprKind::RustCode => "rust".into(),
        ExprKind::Debugger(_) => "debugger".into(),
        ExprKind::Test(test) => show_test("test", test),
        ExprKind::TestSetup(setup) => show_setup(setup),
        ExprKind::Group(group) => show_group(group),
        ExprKind::Shared(group) => show_group(group).replacen("group", "shared_examples", 1),
        ExprKind::Matcher(matcher) => show_matcher(matcher),
        ExprKind::Factory(factory) => show_factory(factory),
        ExprKind::Macro(declared) => show_macro(declared),
        ExprKind::Quote(quote) => {
            let lines: Vec<&str> = quote.code.lines().map(str::trim).collect();
            format!("quote {{ {} }}", lines.join("; "))
        }
    }
}

fn show_factory(factory: &Factory) -> String {
    let values = |values: &[FactoryValue]| {
        let shown = values.iter();
        let shown = shown.map(|one| format!("{} = {}", one.name, expr(&one.value)));
        shown.collect::<Vec<_>>()
    };
    let traits = factory.traits.iter();
    let traits = traits.map(|one| {
        format!(
            "trait :{} {{ {} }}",
            one.name,
            values(&one.values).join("; ")
        )
    });
    let items: Vec<String> = values(&factory.values).into_iter().chain(traits).collect();
    format!(
        "factory {} {{ {} }}",
        factory.path.join("::"),
        items.join("; ")
    )
}

fn show_matcher(matcher: &Matcher) -> String {
    let (def, value) = (&matcher.def, &matcher.value.0);
    let params = list(&def.params, param);
    let body = show(&def.body);
    format!("matcher {}({params}) |{value}| {{ {body} }}", def.name)
}

fn show_macro(declared: &Macro) -> String {
    let block = declared
        .block
        .iter()
        .map(|block| format!("&{}", block.name));
    let params = declared.params.iter().map(|param| param.name.clone());
    let params: Vec<String> = params.chain(block).collect();
    let (name, params) = (&declared.name, params.join(", "));
    format!("macro {name}({params}) {{ {} }}", show(&declared.body))
}

fn show_group(group: &Group) -> String {
    let name = match &group.name {
        GroupName::Text(name) => format!("{name:?}"),
        GroupName::Path(path) => path.join("::"),
    };
    let items = group.items.iter();
    let items = items.map(|item| {
        let text = match &item.kind {
            GroupItemKind::Test(test) => show_test("it", test),
            GroupItemKind::Group(group) => show_group(group),
            GroupItemKind::Should(should) => {
                let args = list(&should.args, |arg| expr(&arg.value));
                format!("should {}({args}) {:?}", should.name, should.text)
            }
            GroupItemKind::Behaves(behaves) => {
                let lets: Vec<String> = behaves.lets.iter().map(show_let).collect();
                format!("behaves {:?} {{ {} }}", behaves.name, lets.join("; "))
            }
            hook => show_hook(hook),
        };
        (item.span.start, text)
    });
    let mixins = group.class.includes.iter();
    let mixins = mixins.map(|include| (0, format!("include {}", include.mixin.path.join("::"))));
    let lets = group.class.lets.iter();
    let lets = lets.map(|value| (value.name_span.start, show_let(value)));
    let mut items: Vec<(usize, String)> = mixins.chain(lets).chain(items).collect();
    items.sort_by_key(|(place, _)| *place);
    let items: Vec<String> = items.into_iter().map(|(_, text)| text).collect();
    let options = show_options(&group.options);
    format!("group {name}{options} {{ {} }}", items.join("; "))
}

fn show_test(word: &str, test: &Test) -> String {
    let options = show_options(&test.options);
    format!("{word} {:?}{options} {{ {} }}", test.name, show(&test.body))
}

fn show_options(options: &TestOptions) -> String {
    let mut text = String::new();
    if !options.tags.is_empty() {
        text += &format!(" tags:{}", options.tags.join(","));
    }
    if let Some(timeout) = options.timeout {
        text += &format!(" timeout:{timeout}");
    }
    if let Some(serial) = options.serial {
        text += &format!(" serial:{serial}");
    }
    text
}

fn show_hook(hook: &GroupItemKind) -> String {
    let (word, hook) = match hook {
        GroupItemKind::Before(hook) => ("before", hook),
        GroupItemKind::After(hook) => ("after", hook),
        GroupItemKind::Around(hook) => ("around", hook),
        other => panic!("not a hook: {other:?}"),
    };
    show_hook_code(word, hook)
}

fn show_hook_code(word: &str, hook: &Hook) -> String {
    let tag = hook.tag.as_ref();
    let tag = tag.map_or(String::new(), |tag| format!(" tag:{tag}"));
    let param = hook.param.as_ref();
    let param = param.map_or(String::new(), |(name, _)| format!(" |{name}|"));
    format!("{word}{tag}{param} {{ {} }}", show(&hook.body))
}

fn show_setup(setup: &TestSetup) -> String {
    let timeout = setup.timeout.map(|timeout| format!("timeout {timeout}"));
    let mixins = setup.mixins.iter().map(|one| {
        let names = one.class.includes.iter();
        let names: Vec<String> = names.map(|one| one.mixin.path.join("::")).collect();
        let tag = one.tag.as_deref().unwrap_or("-");
        format!("mixins {tag}: {}", names.join(" "))
    });
    let workers = setup.workers.iter();
    let workers = workers.map(|hook| show_hook_code("before_worker", hook));
    let parts = timeout.into_iter().chain(mixins).chain(workers);
    let parts: Vec<String> = parts.chain(setup.hooks.iter().map(show_hook)).collect();
    format!("test_setup {{ {} }}", parts.join("; "))
}

fn show_let(value: &Let) -> String {
    let written = value
        .ty
        .as_ref()
        .map_or(String::new(), |t| format!(" : {}", ty(t)));
    format!("let {}{written} = {}", value.name, expr(&value.value))
}

/// `in patterns if condition { body }`
fn branch(branch: &Branch) -> String {
    let condition = branch.condition.as_ref();
    let condition = condition.map_or(String::new(), |c| format!(" if {}", expr(c)));
    let patterns = list(&branch.patterns, pattern);
    format!("in {patterns}{condition} {{ {} }}", show(&branch.body))
}

fn pattern(p: &Pattern) -> String {
    match &p.kind {
        PatternKind::Any => "_".into(),
        PatternKind::Name(name) => format!("${name}"),
        PatternKind::Literal(value) => expr(value),
        PatternKind::Variant { name, data } if data.is_empty() => format!(":{name}"),
        PatternKind::Variant { name, data } => format!(":{name}({})", list(data, pattern)),
        PatternKind::Struct { path, fields } => {
            let fields = list(fields, |f| format!("{}: {}", f.name, pattern(&f.pattern)));
            format!("{}({fields})", path.path.join("::"))
        }
        PatternKind::Const(path) => path.path.join("::"),
        PatternKind::Class { name, path } => {
            let name = name.as_ref().map_or("_".into(), |name| format!("${name}"));
            format!("{name} : {}", path.path.join("::"))
        }
        PatternKind::Either(patterns) => {
            let patterns: Vec<String> = patterns.iter().map(pattern).collect();
            format!("({})", patterns.join(" | "))
        }
        PatternKind::Range {
            start,
            end,
            exclusive,
        } => {
            let dots = if *exclusive { "..." } else { ".." };
            let bound = |e: &Option<Box<Expr>>| e.as_ref().map_or(String::new(), |e| expr(e));
            format!("({}{dots}{})", bound(start), bound(end))
        }
    }
}

fn type_params(params: &[TypeParam]) -> String {
    list(params, |param| param.name.clone())
}

fn in_parens(params: &[TypeParam]) -> String {
    match params {
        [] => String::new(),
        params => format!("({})", type_params(params)),
    }
}

fn show_enum(declared: &Enum) -> String {
    let mut text = format!("enum {}{}\n", declared.name, in_parens(&declared.params));
    for variant in &declared.variants {
        text += &format!("  {}", variant.name);
        if !variant.data.is_empty() {
            let data = list(&variant.data, |d| format!("{} : {}", d.name, ty(&d.ty)));
            text += &format!("({data})");
        }
        text += "\n";
    }
    text + "end"
}

/// Both forms of a block look the same: ` {|a, b| ... }`. A lambda in place of a block: ` &$f`.
fn block_arg(block: &BlockArg) -> String {
    match block {
        BlockArg::Code(block) => {
            let params = list(&block.params, slot);
            format!(" {{|{params}| {} }}", show(&block.body))
        }
        BlockArg::Value { value, .. } => format!(" &{}", expr(value)),
        BlockArg::Method(method) => format!(" &:{}", method.name),
    }
}

fn slot(s: &Slot) -> String {
    match &s.kind {
        SlotKind::Skip => "_".into(),
        SlotKind::Name(name) => name.clone(),
        SlotKind::Group(slots) => format!("({})", list(slots, slot)),
        SlotKind::Rest(name) => format!("*{}", name.as_deref().unwrap_or("_")),
    }
}

fn param(p: &Param) -> String {
    let mark = match p {
        Param { block: true, .. } => "&",
        Param { rest: true, .. } => "*",
        _ => "",
    };
    let mut text = mark.to_string() + &p.name;
    if let Some(t) = &p.ty {
        let borrow = match p.borrow {
            None => "",
            Some(Borrow::Read) => "borrow ",
            Some(Borrow::Mut) => "borrow mut ",
        };
        text += &format!(" : {borrow}{}", ty(t));
    }
    if let Some(value) = &p.default {
        text += &format!(" = {}", expr(value));
    }
    text
}

fn show_def(def: &Def) -> String {
    let params = list(&def.params, param);
    let decorators: String = def.decorators.iter().map(show_decorated).collect();
    let mut head = format!("{decorators}def {}({params})", def.name);
    if let Some(result) = &def.result {
        head += &format!(" : {}", ty(result));
    }
    if !def.raises.is_empty() {
        head += &format!(" raises {}", list(&def.raises, ty));
    }
    if !def.forall.is_empty() {
        head += &format!(" forall {}", type_params(&def.forall));
    }
    let contracts: String = def.contracts.iter().map(show_contract).collect();
    format!("{head} {{ {contracts}{} }}", show(&def.body))
}

fn show_contract(contract: &Contract) -> String {
    format!("{} {}; ", contract.kind.word(), expr(&contract.condition))
}

fn show_decorator(decorator: &Decorator) -> String {
    let mut text = format!(
        "decorator {}({})\n",
        decorator.name,
        list(&decorator.params, param)
    );
    for field in &decorator.fields {
        let value = expr(field.default.as_ref().unwrap());
        text += &format!("  {} : {} = {value}\n", field.name, ty(&field.ty));
    }
    let body = show(&decorator.body);
    text + &format!("  around |{}| {{ {body} }}\nend", decorator.call)
}

/// `@name` before a `def`.
fn show_decorated(decorated: &Decorated) -> String {
    let args = list(&decorated.args, arg);
    let args = if args.is_empty() {
        args
    } else {
        format!("({args})")
    };
    let path = decorated.path.join("::");
    let dot = if path.is_empty() { "" } else { "." };
    format!("@{path}{dot}{}{args} ", decorated.name)
}

fn show_extend(extend: &Extend) -> String {
    let name = extend.name.as_ref();
    let name = name.map_or(String::new(), |name| format!(" as {}", name.name));
    let text = show_class(&extend.class);
    let body = text.split_once('\n').expect("the first line is the header");
    format!("extend {}{name}\n{}", extend.ty.path.join("::"), body.1)
}

fn show_patch(patch: &Patch) -> String {
    let until = patch.until.as_ref();
    let until = until.map_or(String::new(), |until| {
        format!(", until: {:?}", until.version)
    });
    let text = show_class(&patch.class);
    let body = text.split_once('\n').expect("the first line is the header");
    format!("patch {}{until}\n{}", patch.class.name, body.1)
}

/// Fields and methods on separate lines: first all fields, then all methods, then the rest.
/// If the body has a `private` line, then everything in the order of the file.
fn show_config(config: &Config) -> String {
    let class = show_class(&config.class);
    let mut text = class.replacen("class", "config", 1);
    if !config.prefix.is_empty() {
        let prefix = format!(", prefix: {:?}\n", config.prefix);
        text = text.replacen('\n', &prefix, 1);
    }
    text.truncate(text.len() - "end".len());
    for field in &config.class.fields {
        if field.secret.is_some() {
            let line = format!("  {} :", field.name);
            text = text.replace(&line, &format!("  secret {} :", field.name));
        }
    }
    for on in &config.on {
        let names = list(&on.names, |(name, _)| format!(":{name}"));
        text += &format!("  on {names}\n");
        for value in &on.values {
            text += &format!("    {} = {}\n", value.name, expr(&value.value));
        }
        text += "  end\n";
    }
    text + "end"
}

fn show_supervisor(supervisor: &Supervisor) -> String {
    let mut lines = Vec::new();
    if let Some(restart) = supervisor.restart {
        lines.push(format!("restart({restart:?})"));
    }
    if let Some(limit) = supervisor.limit {
        lines.push(format!("limit({} {}s)", limit.restarts, limit.seconds));
    }
    for line in &supervisor.lines {
        let name = line.name.path.join("::");
        lines.push(match line.size {
            Some(size) => format!("pool({name} {size})"),
            None => format!("child({name})"),
        });
    }
    for own in &supervisor.handlers {
        let params = list(&own.def.params, param);
        let (name, body) = (own.actor.path.join("::"), show(&own.def.body));
        lines.push(format!("on_error({name})({params}) {{ {body} }}"));
    }
    format!("supervisor(Root {})", lines.join(" "))
}

fn show_class(class: &Class) -> String {
    let word = match class.kind {
        ClassKind::Class => "class",
        ClassKind::Struct => "struct",
        ClassKind::Error => "error",
        ClassKind::Mixin => "mixin",
        ClassKind::Actor => "actor",
    };
    let single = class.single.map(|single| single.word().to_string() + " ");
    let word = single.unwrap_or_default() + word;
    let parent = class.parent.as_ref();
    let parent = parent.map_or(String::new(), |parent| {
        let args = match class.parent_args.as_slice() {
            [] => String::new(),
            args => format!("({})", list(args, ty)),
        };
        format!(" < {}{args}", parent.path.join("::"))
    });
    let params = if class.is_wrapper {
        let field = &class.fields[0];
        format!("({} : {})", field.name, ty(&field.ty))
    } else {
        in_parens(&class.params)
    };
    let mut text = format!("{word} {}{params}{parent}\n", class.name);
    let above = |span: dzyga_syntax::Span| class.privates.contains(&span);
    let line = |span: &dzyga_syntax::Span| (span.start, "  private\n".to_string());
    let mut lines: Vec<(usize, String)> = class.privates.iter().map(line).collect();
    for field in class.fields.iter().skip(usize::from(class.is_wrapper)) {
        let mark = match field.mark {
            Some((_, span)) if above(span) => "",
            Some((Mark::Private, _)) => "private ",
            Some((Mark::Writable, _)) => "writable ",
            None => "",
        };
        let is_key = class.key.as_ref().is_some_and(|key| key.name == field.name);
        let lazy = match field.lazy {
            true => "lazy ",
            false if is_key => "key ",
            false => "",
        };
        let mut line = format!("  {mark}{lazy}{} : {}", field.name, ty(&field.ty));
        if let Some(value) = &field.default {
            line += &format!(" = {}", expr(value));
        }
        if let Some(env) = &field.env {
            let default = env.default.as_ref();
            let default = default.map_or(String::new(), |value| format!(", {}", expr(value)));
            line += &format!(" = env({:?}{default})", env.name);
        }
        lines.push((field.span.start, line + "\n"));
    }
    if let Some(idle) = class.idle_stop {
        let line = format!("  idle_stop {}.seconds\n", idle.seconds);
        lines.push((idle.span.start, line));
    }
    for contract in &class.invariants {
        let line = format!("  invariant {}\n", expr(&contract.condition));
        lines.push((contract.span.start, line));
    }
    let include = |Include { mixin, args }: &Include| {
        let args = if args.is_empty() {
            String::new()
        } else {
            format!("({})", args.iter().map(ty).collect::<Vec<_>>().join(", "))
        };
        let line = format!("  include {}{args}\n", mixin.path.join("::"));
        (mixin.span.start, line)
    };
    lines.extend(class.includes.iter().map(include));
    let lets = class.lets.iter();
    lines.extend(lets.map(|one| (one.name_span.start, format!("  {}\n", show_let(one)))));
    for method in &class.methods {
        let private = match method.private {
            Some(span) if !above(span) => "private ",
            _ => "",
        };
        let def = show_def(&method.def);
        let def = if method.on_class {
            def.replacen("def ", "def self.", 1)
        } else if method.is_abstract {
            format!("abstract {}", def.strip_suffix(" {  }").unwrap())
        } else {
            def
        };
        lines.push((method.span.start, format!("  {private}{def}\n")));
    }
    for item in &class.items {
        lines.push((item.span.start, items(std::slice::from_ref(item))));
    }
    if !class.privates.is_empty() {
        lines.sort_by_key(|(start, _)| *start);
    }
    text.extend(lines.into_iter().map(|(_, line)| line));
    text + "end"
}

/// The body of a module or the constants and types of a class, with an indent.
fn items(body: &[Expr]) -> String {
    let lines: Vec<String> = body.iter().map(expr).collect();
    let lines = lines.iter().flat_map(|text| text.lines());
    lines.map(|line| format!("  {line}\n")).collect()
}

fn arg(arg: &Arg) -> String {
    let name = arg
        .name
        .as_ref()
        .map_or(String::new(), |n| format!("{}: ", n.name));
    name + &expr(&arg.value)
}

fn ty(t: &Type) -> String {
    match &t.kind {
        TypeKind::Nil => "nil".into(),
        TypeKind::Named { path, args } if args.is_empty() => path.join("::"),
        TypeKind::Named { path, args } => format!("{}({})", path.join("::"), list(args, ty)),
        TypeKind::Optional(inner) => format!("{}?", ty(inner)),
        TypeKind::Tuple(items) => format!("tuple({})", list(items, ty)),
        TypeKind::Function {
            params,
            result,
            raises,
        } => {
            let raises = if raises.is_empty() {
                String::new()
            } else {
                format!(" raises {}", list(raises, ty))
            };
            format!("fn({}) -> [{}{raises}]", list(params, ty), ty(result))
        }
    }
}

fn list<T>(items: &[T], show: impl Fn(&T) -> String) -> String {
    let items: Vec<String> = items.iter().map(show).collect();
    items.join(", ")
}

#[track_caller]
fn check(source: &str, expected: &str) {
    match parse(source) {
        Ok(body) => assert_eq!(show(&body), expected, "{source}"),
        Err(errors) => panic!("{}", errors[0].render(&Sources::one("test", source))),
    }
}

/// Like `check`, but `x`, `y` and `items` are already variables.
#[track_caller]
fn check_locals(source: &str, expected: &str) {
    check(
        &format!("x = 1\ny = 2\nitems = 3\n{source}"),
        &format!("x = 1; y = 2; items = 3; {expected}"),
    );
}

/// The first error: `line:column message`.
#[track_caller]
fn error(source: &str) -> String {
    let errors = parse(source).expect_err(source);
    let (line, col) = Sources::one("test", source).line_col(errors[0].span.start);
    format!("{line}:{col} {}", errors[0].message)
}

#[test]
fn neighbour_levels_of_precedence() {
    check("-a.b", "(-a.b())");
    check("!a.b(1)", "(!a.b(1))");
    check("-a * -b", "((-a) * (-b))");
    check("a + b * c", "(a + (b * c))");
    check("a * b + c", "((a * b) + c)");
    check("a -% b *% c", "(a -% (b *% c))");
    check("a << b + c", "(a << (b + c))");
    check("a ?? b << c", "(a ?? (b << c))");
    check("a < b ?? c", "(a < (b ?? c))");
    check("a ?? b < c", "((a ?? b) < c)");
    check("a == b < c", "(a == (b < c))");
    check("a < b == c", "((a < b) == c)");
    check("a && b == c", "(a && (b == c))");
    check("a || b && c", "(a || (b && c))");
    check("a && b || c", "((a && b) || c)");
    check("a..b || c", "(a..(b || c))");
    check("a..b", "(a..b)");
    check("a rescue b", "(a rescue b)");
    check("v = a rescue b", "v = (a rescue b)");
    check("a.v = b if c", "if c { a.v() = b }");
}

#[test]
fn place_of_bit_operators() {
    check("a & b == 0", "((a & b) == 0)");
    check("a | b & c", "(a | (b & c))");
    check("a | b ^ c", "((a | b) ^ c)");
    check("a ^ b | c", "((a ^ b) | c)");
    check("1 + 2 << 3", "((1 + 2) << 3)");
    check("a + b >> c", "((a + b) >> c)");
    check("a << b >> c", "((a << b) >> c)");
    check("a << b & c", "((a << b) & c)");
    check("a ?? b | c", "(a ?? (b | c))");
    check("~a.b", "(~a.b())");
    check("~5.abs", "(~5.abs())");
    check("~a & b", "((~a) & b)");
    check("~-5", "(~(-5))");
}

#[test]
fn bit_operators_next_to_other_marks() {
    check_locals("x | 1", "($x | 1)");
    check("a = b |\n  c", "a = (b | c)");
    check("a >> b", "(a >> b)");
    check("foo ~5", "foo((~5))");
    check("a = ~\n  b", "a = (~b)");
    check("a ? ~b : c", "(a ? (~b) : c)");
    check(
        "n = 1\na.map { |x| x | 1 }\na.map do |x| x | n end\nloop { n | 1 }",
        "n = 1; a.map() {|x| ($x | 1) }; a.map() {|x| ($x | $n) }; loop() {|| ($n | 1) }",
    );
    check(
        "case 3\nin 1 | 2 if n | 1 == 3 then n | 4\nend",
        "case 3 in (1 | 2) if ((n | 1) == 3) { (n | 4) }",
    );
    check_error("a > b > c", "1:7", &["two comparisons in a row"]);
}

#[test]
fn compound_bit_assignments() {
    check_locals("x |= 1", "$x |= 1");
    check_locals("x ^= 1", "$x ^= 1");
    check_locals("x >>= 1", "$x >>= 1");
    check("user.flags &= 3", "user.flags() &= 3");
    check_locals("items[0] <<= 2", "$items[0] <<= 2");
    check_error("MAX |= 1", "1:1", &["constant `MAX` cannot be changed"]);
    check_error("a, b |= t", "1:6", &["`|=` works with one variable"]);
    check_error("a = b |= 1", "1:7", &["unexpected `|=`"]);
}

#[test]
fn ampersand_after_a_value() {
    for source in ["x & y", "x&y", "x &y"] {
        check_locals(source, "($x & $y)");
    }
    check_locals("x &:name", "($x & :name)");
    check("foo & x", "(foo & x)");
    check("foo&x", "(foo & x)");
    check("foo &\n  x", "(foo & x)");
    check("a.b & x", "(a.b() & x)");
    check("items[0] &y", "(items[0] & y)");
    check("f(1) &y", "(f(1) & y)");
    check("5 &y", "(5 & y)");
    check("puts a & b, 1", "puts((a & b), 1)");

    check("foo &x", "foo() &x");
    check("foo &:x", "foo() &:x");
    check("items.map &x", "items.map() &x");
    check("foo 1, &x", "foo(1) &x");
    check("foo(&x)", "foo() &x");
    check_locals("x.map &y", "$x.map() &$y");
}

#[test]
fn same_level_goes_left_to_right() {
    check("a - b - c", "((a - b) - c)");
    check("a / b * c % d", "(((a / b) * c) % d)");
    check("a ?? b ?? c", "((a ?? b) ?? c)");
    check("(a - b) * c", "((a - b) * c)");
    check("a - (b - c)", "(a - (b - c))");
}

#[test]
fn comparisons_and_ranges_do_not_chain() {
    let message = "two comparisons in a row are not allowed, join them with `&&`";
    assert_eq!(error("a < b < c"), format!("1:7 {message}"));
    assert_eq!(error("a == b != c"), format!("1:8 {message}"));
    assert_eq!(error("a..b..c"), "1:5 two ranges in a row are not allowed");
}

#[test]
fn sign_after_name_and_space() {
    check_locals("x -1", "($x - 1)");
    check_locals("x - 1", "($x - 1)");
    check_locals("x-1", "($x - 1)");
    check("foo - 1", "(foo - 1)");
    check("foo-1", "(foo - 1)");
    check_locals("items [1]", "$items[1]");
    check("foo [1]", "foo([1])");
    check("foo[1]", "foo[1]");
    check("foo (1) * 2", "foo((1 * 2))");
    check("foo(1) * 2", "(foo(1) * 2)");
    check("foo *x", "(foo * x)");
    check("foo :x", "foo(:x)");
    check("foo : Int = 1", "foo : Int = 1");
    check("foo !x", "foo((!x))");
    check("x?.y", "{x?.y()}");
    check("x.blank?().to_s", "x.blank?().to_s()");
    check("a.b [1]", "a.b([1])");
    check("a.b[1]", "a.b()[1]");
    check("(foo) -1", "(foo - 1)");
}

#[test]
fn unclear_minus() {
    assert_eq!(
        error("foo -1"),
        "1:5 unclear minus, write `foo - 1` or `foo(-1)`"
    );
    assert_eq!(
        error("a.b -x"),
        "1:5 unclear minus, write `a.b - x` or `a.b(-x)`"
    );
    // A word from Ruby is more important than the minus.
    assert!(error("yield -1").starts_with("1:1 there is no `yield` keyword"));
    assert!(error("x = not -1").starts_with("1:5 there is no `not` keyword"));
}

#[test]
fn variable_is_known_only_after_assignment() {
    check("x = x\nx = x", "x = x; $x = $x");
    // `+=` does not create a variable: it can be a field.
    check("n += 1\nn", "n += 1; n");
    // A variable from the body is not visible outside.
    assert!(error("if a\n  v = 1\n  v\nend\nv").starts_with("5:1"));
    assert!(error("for n in 1..2\n  n\nend\nn").starts_with("4:1"));
    // `def` does not see the variables of the top level, and they do not see its parameters.
    check(
        "x = 1\ndef f(a : Int)\n  x\n  a\nend\nx\na",
        "x = 1; def f(a : Int) { x; $a }; $x; a",
    );
}

#[test]
fn unless() {
    check("unless a\n  1\nend", "if (!a) { 1 }");
    check(
        "unless a || b\n  1\nelse\n  2\nend",
        "if (!(a || b)) { 1 } else { 2 }",
    );
    check("unless (a)\n  1\nend", "if (!a) { 1 }");
    check("unless -x > 1\n  1\nend", "if (!((-x) > 1)) { 1 }");
    check(
        "size = unless a then 1 else 2 end",
        "size = if (!a) { 1 } else { 2 }",
    );
    check("f(unless a then 1 end)", "f(if (!a) { 1 })");
    check("unless a\nelse\nend", "if (!a) {  } else {  }");
    // Fields are found in advance: `end` of `unless` does not close the class.
    check(
        "class A\n  a : Int = unless b\n    1\n  else\n    2\n  end\n  c : Int\nend",
        "class A\n  a : Int = if (!b) { 1 } else { 2 }\n  c : Int\nend",
    );
    let elsif = "`unless` has no `elsif`, write `if !(...)`";
    check_error("unless a\n  1\nelsif b\n  2\nend", "3:1", &[elsif]);
    check_error("unless a then 1 elsif b then 2 end", "1:17", &[elsif]);
    assert_eq!(
        error("x = 1\nunless a\n  b\nputs 1"),
        "2:1 missing `end` for `unless`"
    );
    assert_eq!(
        error("unless a\n  v = 1\nend\nputs v"),
        "4:6 `v` is created inside `unless` and is not visible here. Write `v = unless ...` or \
         create it before `unless`"
    );
}

/// The place of `!` is the place of the condition.
#[test]
fn place_of_the_condition_of_unless() {
    for source in ["unless a || b\n  1\nend", "puts 1 unless a || b"] {
        let tree = parse(source).unwrap();
        let ExprKind::If { branches, .. } = &tree[0].kind else {
            panic!("not an if: {tree:?}");
        };
        let span = branches[0].0.span;
        assert_eq!(&source[span.start..span.end], "a || b");
    }
}

#[test]
fn unless_at_the_end_of_a_line() {
    check("puts 1 unless ready", "if (!ready) { puts(1) }");
    check("save unless ready", "if (!ready) { save }");
    check("puts go unless ready", "if (!ready) { puts(go) }");
    check("puts a.b unless a || b", "if (!(a || b)) { puts(a.b()) }");
    check("raise Lost unless ready", "if (!ready) { raise Lost }");
    check(
        "def f\n  return unless ready\n  return 1 unless ready\nend",
        "def f() { if (!ready) { return }; if (!ready) { return 1 } }",
    );
    check(
        "while true\n  next unless a\n  break unless b\nend",
        "while true { if (!a) { next }; if (!b) { break } }",
    );
    check(
        "assert 1 == 2 unless ready",
        "if (!ready) { assert (1 == 2) }",
    );
    check(
        "x = 1\nx += 1 unless ready",
        "x = 1; if (!ready) { $x += 1 }",
    );
    check(
        "a = 1\nb = 2\na, b = t unless ready",
        "a = 1; b = 2; if (!ready) { unpack a, b = t }",
    );
    check("begin\n  1\nend unless a", "if (!a) { begin { 1 } }");
    assert_eq!(
        error("x = 1 unless ready"),
        "1:1 `x` is not visible anywhere else, write `x = unless ... then ... end`"
    );
    // The same as with `if`.
    for source in [
        "puts (1 unless a)",
        "a = [1, 2 unless a]",
        "def f\nend unless a",
        "puts 1 unless",
    ] {
        parse(source).unwrap_err();
        parse(&source.replace("unless", "if")).unwrap_err();
    }
}

#[test]
fn unless_in_a_branch() {
    check(
        "case n\n  in x unless x > 9 || a then 1\n  in 5... unless a\n    2\n  in _ then 3\nend",
        "case n in $x if (!(($x > 9) || a)) { 1 } in (5...) if (!a) { 2 } in _ { 3 }",
    );
}

#[test]
fn unless_is_always_reserved() {
    check_error("unless = 5", "1:8", &["unexpected `=`"]);
    check_error("def f(unless : Int)\nend", "1:7", &["parameter name"]);
    let field = "`unless` is a keyword, choose another name for the field";
    check_error("class A\n  unless : Int\nend", "2:3", &[field]);
    // After a dot, `def` and as a label it is an ordinary name, like `if`.
    for source in [
        "class A\n  def unless(x : Int) : Int\n    x\n  end\nend\nA.new.unless(5)\nA.new.unless 5",
        "a?.unless(5)",
        "f(unless: 5)",
        ":unless",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
    }
}

#[test]
fn variable_lives_until_end() {
    assert_eq!(
        error("if a\n  v = 1\nend\nputs v"),
        "4:6 `v` is created inside `if` and is not visible here. Write `v = if ...` or create it before `if`"
    );
    assert_eq!(
        error("while a\n  v = 1\nend\nputs \"#{v}\""),
        "4:9 `v` is created inside `while` and is not visible here. Create it before `while`"
    );
    assert!(error("if a\n  v = 1\nelse\n  v\nend").starts_with("4:3"));
    assert!(error("if a\n  v = 1\nend\nv += 1").starts_with("4:1"));
    // A new variable with the same name, a call with an argument and an own function.
    check("if a\n  v = 1\nend\nv = 2\nv", "if a { v = 1 }; v = 2; $v");
    check("if a\n  v = 1\nend\nv 2", "if a { v = 1 }; v(2)");
    check(
        "if a\n  v = 1\nend\nv\ndef v\nend",
        "if a { v = 1 }; v; def v() {  }",
    );
    // A variable created before `if` changes inside it.
    check("v = 1\nif a\n  v = 2\nend\nv", "v = 1; if a { $v = 2 }; $v");
}

#[test]
fn new_variable_with_trailing_if() {
    assert_eq!(
        error("v = 1 if a"),
        "1:1 `v` is not visible anywhere else, write `v = if ... then ... end`"
    );
    check(
        "v = 1\nv = a rescue b if c",
        "v = 1; if c { $v = (a rescue b) }",
    );
    check("v = 1\nv = 2 if a", "v = 1; if a { $v = 2 }");
    check("v += 1 if a", "if a { v += 1 }");
}

#[test]
fn minus_next_to_number_is_part_of_it() {
    check("-2.abs", "(-2).abs()");
    check("-1.5.round", "(-1.5).round()");
    check("a * -2.abs", "(a * (-2).abs())");
    check("-a.abs", "(-a.abs())");
    check("a - 2.abs", "(a - 2.abs())");
    check("-1..5", "((-1)..5)");
}

#[test]
fn comma_before_closing_bracket() {
    check("f(\n  1,\n  2,\n)", "f(1, 2)");
    check("[\n  1,\n]", "[1]");
    check(
        "def f(\n  a : Hash(\n    Int,\n    Int,\n  ),\n)\nend",
        "def f(a : Hash(Int, Int)) {  }",
    );
    for bad in ["f(1,)", "[1,]", "f(,)", "f(\n,\n)"] {
        assert!(error(bad).contains("unexpected"), "{bad}");
    }
}

#[test]
fn calls() {
    check("puts 1, 2", "puts(1, 2)");
    check("f(1, b: 2, if: 3)", "f(1, b: 2, if: 3)");
    check("f name: 1", "f(name: 1)");
    check("x = 1\nf(x:, y:)", "x = 1; f(x: $x, y: y)");
    check("a.b(1).c 2", "a.b(1).c(2)");
    check("v = add 1, 2", "v = add(1, 2)");
    check("Http::Url.new(1)", "Http::Url.new(1)");
    check("f(\n  1,\n  2\n)", "f(1, 2)");
    check("puts a if b", "if b { puts(a) }");
    check("puts f(1) rescue 2", "(puts(f(1)) rescue 2)");
    assert_eq!(
        error("puts add 2, 3"),
        "1:6 parentheses are needed here: `add(...)`"
    );
    assert!(error("f(a: 1, 2)").contains("after a named one is not allowed"));
    assert!(error("f(a: 1, a: 2)").contains("is given twice"));
    assert!(error("f(1,)").contains("unexpected `)`"));
}

#[test]
fn types_in_as_and_to() {
    for (source, expected) in [
        ("x.as(Int?)", "type(Int?)"),
        ("x.as(Array(Int))", "type(Array(Int))"),
        ("x.to(Hash(String, Int))", "type(Hash(String, Int))"),
        ("x.as((Int, String))", "type(tuple(Int, String))"),
        ("x.as(Int -> Int)", "type(fn(Int) -> [Int])"),
        (
            "x.as(Int -> Int raises Shop::Lost)",
            "type(fn(Int) -> [Int raises Shop::Lost])",
        ),
        ("x.as(\n  Int?\n)", "type(Int?)"),
        // A name alone can be a constant too.
        ("x.as(Int)", "Int"),
        ("x.as(Shop::Item)", "Shop::Item"),
        ("x.as(nil)", "nil"),
    ] {
        let call = if source.contains(".to") { "to" } else { "as" };
        check(
            &format!("x = 1\n{source}"),
            &format!("x = 1; $x.{call}({expected})"),
        );
    }
}

#[test]
fn ordinary_arguments_of_as_and_to() {
    check("m().to(\"a\")", "m().to(<\"a\">)");
    for args in [
        "LIMIT",
        "User.new()",
        "a(), b()",
        "[1]",
        "f(1), 2",
        "Stack(Int).new()",
    ] {
        check(&format!("m().to({args})"), &format!("m().to({args})"));
    }
    check("m().to(LIMIT ? 1 : 2)", "m().to((LIMIT ? 1 : 2))");
    check("m().to(size: 1)", "m().to(size: 1)");
    check("m().size(LIMIT)", "m().size(LIMIT)");
    check("m().to(Int?, 1)", "m().to(type(Int?), 1)");
}

#[test]
fn types_as_arguments() {
    for (source, expected) in [
        ("f(a, Array(Order))", "f(a, type(Array(Order)))"),
        (
            "f(a, Hash(String, Array(Int?)))",
            "f(a, type(Hash(String, Array(Int?))))",
        ),
        ("f(Http::Url?)", "f(type(Http::Url?))"),
        ("f(a: Int?, b: 1)", "f(a: type(Int?), b: 1)"),
        ("f a, Array(Int)", "f(a, type(Array(Int)))"),
        ("f a: Array(Int?)", "f(a: type(Array(Int?)))"),
        (
            "f(\n  Array(Int),\n  Int?\n)",
            "f(type(Array(Int)), type(Int?))",
        ),
        ("x.f(Int?)", "x.f(type(Int?))"),
        // A name alone can be a constant too.
        ("f(Int, Http::Url)", "f(Int, Http::Url)"),
        ("f(READY ? 1 : 2)", "f((READY ? 1 : 2))"),
        ("f(Stack(Int).new)", "f(Stack(Int).new())"),
        ("f(Option(Int?).none, 1)", "f(Option(Int?).none(), 1)"),
    ] {
        check(source, expected);
    }
    for (source, place) in [
        ("x = Array(Int)", "1:5"),
        ("[Array(Int)]", "1:2"),
        ("f(Array(Int) + 1)", "1:3"),
        ("f(*Array(Int))", "1:4"),
        ("f(Array(1))", "1:8"),
    ] {
        assert!(error(source).starts_with(place), "{}", error(source));
    }
}

#[test]
fn lines() {
    check("a +\n  b", "(a + b)");
    check("v =\n  1", "v = 1");
    check("a\n  # note\n  .b\n  ?.c", "{a.b()?.c()}");
    check("a # one\n- b", "a; (-b)");
    check("[1,\n 2]", "[1, 2]");
    check("v = 1..\nb", "v = (1..); b");
    check("", "");
    check("\n\n# empty\n", "");
    assert!(error("a b c d e)").contains("parentheses"));
    assert_eq!(error("1 2"), "1:3 unexpected `2`");
}

#[test]
fn open_ranges() {
    check_locals("items[2..]", "$items[(2..)]");
    check("for n in 1..\n  n\nend", "for n in (1..) { $n }");
    check("1...5", "(1...5)");
}

#[test]
fn assignments() {
    check("a.b = 1", "a.b() = 1");
    check("a[1] += 2", "a[1] += 2");
    check("self.name ??= 1", "self.name() ??= 1");
    check("MAX = 5", "MAX = 5");
    check("a : Array(Int) = []", "a : Array(Int) = []");
    assert_eq!(error("a = b = 0"), "1:7 unexpected `=`");
    assert!(error("f(x = 1)").starts_with("1:5"));
    assert!(error("MAX += 5").contains("cannot be changed"));
    assert!(error("MAX ??= 5").contains("cannot be changed"));
    for bad in [
        "1 = 2",
        "a() = 1",
        "a.b() = 1",
        "a?.b = 1",
        "a?.b.c = 1",
        "a?.b[0] = 1",
        "a?.b += 1",
        "a?.b ??= 1",
        "a + b = 1",
        "a? = 1",
        "(a) = 1",
    ] {
        assert!(
            error(bad).contains("a value cannot be assigned here"),
            "{bad}"
        );
    }
    assert!(error("x: Int = 1").contains("a space is needed"));
    assert!(error("x : Int").contains("variable value"));
}

#[test]
fn safe_call_inside_an_index_can_be_assigned() {
    check(
        "items = []\na = nil\nitems[a?.b] = 1",
        "items = []; a = nil; $items[{$a?.b()}] = 1",
    );
}

#[test]
fn end_of_a_safe_chain() {
    // Dots and an index.
    check("a?.b.c[0].d", "{a?.b().c()[0].d()}");
    check("a?.b?.c.d", "{a?.b()?.c().d()}");
    // Parentheses.
    check("(a?.b).c", "{a?.b()}.c()");
    // An operator.
    check("a?.b.c ?? d.e", "({a?.b().c()} ?? d.e())");
    check("-a?.b + 1", "((-{a?.b()}) + 1)");
    // A new line.
    check("a?.b\n  .c", "{a?.b().c()}");
    // Arguments and a block do not end the chain, they have their own chains inside.
    check("a?.f(b?.c, d.e).g", "{a?.f({b?.c()}, d.e()).g()}");
    check("a?.each { |n| n?.x }.y", "{a?.each() {|n| {$n?.x()} }.y()}");
    check("a?.f 1, 2", "{a?.f(1, 2)}");
    check("a.b.c", "a.b().c()");
}

#[test]
fn bang_in_a_name() {
    let def = "def save! : Int\n  1\nend";
    for source in [
        def.to_string(),
        format!("module M\n{def}\nend"),
        format!("class A\n{def}\nend"),
        format!("struct A\n{def}\nend"),
        format!("actor A\n{def}\nend"),
        format!("extend Int\n{def}\nend"),
        "class A\n  def self.save! : Int\n    1\n  end\nend".into(),
        "mixin A\n  abstract def save! : Int\nend".into(),
        "test \"a\" do\n  stub A.save!\n  end\nend".into(),
    ] {
        parse(&source).unwrap_or_else(|errors| panic!("{errors:?}\n{source}"));
    }
    let param = "a parameter name cannot have `!`";
    assert_eq!(error("def f(x! : Int)\nend"), format!("1:7 {param}"));
    assert_eq!(error("def f(&x!)\nend"), format!("1:8 {param}"));
    assert_eq!(error("items.each { |x!| puts 1 }"), format!("1:15 {param}"));
    assert_eq!(error("->(x! : Int) { 1 }"), format!("1:4 {param}"));
    assert_eq!(
        error("for x! in items\nend"),
        "1:5 a variable name cannot have `!`"
    );
    assert_eq!(
        error("class A\n  def city!=(value : String)\n  end\nend"),
        "2:11 expected new line, found `!=`"
    );
}

#[test]
fn conditions_and_loops() {
    check(
        "if a then 1 elsif b then 2 else 3 end",
        "if a { 1 } b { 2 } else { 3 }",
    );
    check("if a\nelse\nend", "if a {  } else {  }");
    check(
        "v = if a then 1 else 2 end + 3",
        "v = (if a { 1 } else { 2 } + 3)",
    );
    check(
        "while true\n  next if a\n  break\nend",
        "while true { if a { next }; break }",
    );
    assert_eq!(error("break"), "1:1 `break` outside a loop or a block");
    assert_eq!(error("x = 1\nif a\n  b"), "2:1 missing `end` for `if`");
    assert!(error("while a do\nend").contains("new line"));
    assert!(error("end").contains("unexpected `end`"));
}

// Blocks

#[test]
fn both_forms_of_a_block() {
    let expected = "a.map() {|n| f($n) }";
    for source in [
        "a.map { |n| f(n) }",
        "a.map { |n|\n  f(n)\n}",
        "a.map do |n| f(n) end",
        "a.map do |n|\n  f(n)\nend",
        "a.map() { |n| f n }",
    ] {
        check(source, expected);
    }
    check("loop { break }", "loop() {|| break }");
    check("loop do\nend", "loop() {||  }");
    check("f(1) { |a, b| a }", "f(1) {|a, b| $a }");
    check("a.map { |_, _| 1 }", "a.map() {|_, _| 1 }");
}

#[test]
fn chain_after_a_block() {
    check(
        "a.map { |n|\n  b = n * 2\n  b\n}.sort",
        "a.map() {|n| b = ($n * 2); $b }.sort()",
    );
    check("a.map do |n|\n  n\nend.sort", "a.map() {|n| $n }.sort()");
    check("a.map { |n| n }\n  .sort", "a.map() {|n| $n }.sort()");
}

#[test]
fn pipe_opens_parameters_only_at_the_start() {
    check("a.map { b |n| n }", "a.map() {|| ((b | n) | n) }");
    assert!(error("a.map { |n n }").contains("`,` or `|`"));
    assert!(error("a.map { | | 1 }").contains("a parameter name is needed"));
}

#[test]
fn unclosed_block() {
    let brace = "missing `}` for `{`";
    let word = "missing `end` for `do`";
    assert_eq!(error("x = 1\na.map { |n|\n  n\n"), format!("2:7 {brace}"));
    assert_eq!(error("x = 1\na.map do |n|\n  n\n"), format!("2:7 {word}"));
    assert_eq!(error("def f\n  a { 1\nend"), format!("2:5 {brace}"));
    assert_eq!(error("puts(a do\n  1\n)"), format!("1:8 {word}"));
}

#[test]
fn block_inside_interpolation() {
    check(
        r##""#{a.map { |n| n * 2 }}""##,
        "<#{a.map() {|n| ($n * 2) }}>",
    );
    check(
        "\"\"\"\n#{\n  a.map do |n|\n    b = n\n    b\n  end\n}\"\"\"",
        "<#{a.map() {|n| b = $n; $b }}>",
    );
}

#[test]
fn who_gets_the_block() {
    check("a.sort.each do |n|\nend", "a.sort().each() {|n|  }");
    check("repeat 3, 1 do |x|\nend", "repeat(3, 1) {|x|  }");
    check("puts a.map do |n|\nend", "puts(a.map()) {|n|  }");
    check("a.on b do\nend", "a.on(b) {||  }");
    check("big = a.map do |n|\nend", "big = a.map() {|n|  }");
    check("big = add 1, 2 do |n|\nend", "big = add(1, 2) {|n|  }");
    check("puts(a.map do |n|\n  n\nend)", "puts(a.map() {|n| $n })");
    check("puts [a.map do |n| n end]", "puts([a.map() {|n| $n }])");
    check("puts a.map { |n| n }", "puts(a.map() {|n| $n })");
    check(
        "puts a.map { |n| n } do\nend",
        "puts(a.map() {|n| $n }) {||  }",
    );
    // Statements inside a block are counted separately.
    check(
        "f 1 do\n  a.each do |n|\n  end\nend",
        "f(1) {|| a.each() {|n|  } }",
    );
    check(
        "while (a.any do |n| n end)\nend",
        "while a.any() {|n| $n } {  }",
    );
}

#[test]
fn do_after_a_loop_header() {
    let message = "expected new line, found `do`";
    assert_eq!(error("while ready do\nend"), format!("1:13 {message}"));
    assert_eq!(error("for n in items do\nend"), format!("1:16 {message}"));
}

#[test]
fn block_goes_only_to_a_call() {
    assert_eq!(
        error("x = 1\nx { 2 }"),
        "2:3 `x` is a variable, a block cannot be passed to it"
    );
    assert_eq!(
        error("a.map { 1 } { 2 }"),
        "1:13 this call already has a block"
    );
    assert!(error("1 do\nend").contains("unexpected `do`"));
    assert!(error("a.b { 1 } = 2").contains("a value cannot be assigned here"));
}

#[test]
fn names_of_block_parameters() {
    let taken = "`n` already exists, choose another name for the block parameter";
    assert_eq!(error("n = 1\na.each { |n| n }"), format!("2:11 {taken}"));
    assert_eq!(
        error("def f(n : Int)\n  a.each { |n| n }\nend"),
        format!("2:13 {taken}")
    );
    assert_eq!(
        error("a.each { |n| b.each { |n| n } }"),
        format!("1:24 {taken}")
    );
    assert_eq!(error("a.each { |n, n| n }"), format!("1:14 {taken}"));
    // After the block the name is free again.
    check(
        "a.b { |n| n }\na.b { |n| n }",
        "a.b() {|n| $n }; a.b() {|n| $n }",
    );
}

#[test]
fn variable_from_a_block() {
    assert_eq!(
        error("a.each { |n| v = n }\nputs v"),
        "2:6 `v` is created inside the block and is not visible here. Create it before the block"
    );
    assert!(error("a.each { |n| n }\nputs n").starts_with("2:6"));
    check("v = 1\na { v = 2 }\nv", "v = 1; a() {|| $v = 2 }; $v");
    check(
        "a { v = 1 }\nv { 2 }\ndef v\nend",
        "a() {|| v = 1 }; v() {|| 2 }; def v() {  }",
    );
}

#[test]
fn value_of_next_and_break() {
    check(
        "a.map { |n|\n  next 0 if n < 0\n  break n\n}",
        "a.map() {|n| if ($n < 0) { next 0 }; break $n }",
    );
    check("a { next if b }", "a() {|| if b { next } }");
    check(
        "while a\n  b { break 5 }\nend",
        "while a { b() {|| break 5 } }",
    );
    for (word, source) in [
        ("break", "while a\n  break 5\nend"),
        ("next", "for n in 1..2\n  next 5\nend"),
        ("break", "a {\n  while b\n    break 5\n  end\n}"),
    ] {
        let expected = format!("`{word}` can only have a value in a block");
        assert!(error(source).ends_with(&expected), "{source}");
    }
}

// Lambdas

#[test]
fn both_forms_of_a_lambda() {
    check("f = ->(a : Int, b) { a }", "f = ->(a : Int, b) { $a }");
    check("->() { 5 }", "->() { 5 }");
    check("->() { }", "->() {  }");
    let body = "\n  return 100 if x > 100\n  x\n";
    let expected = "->(x : Int) { if ($x > 100) { return 100 }; $x }";
    check(&format!("->(x : Int) do{body}end"), expected);
    check(&format!("->(x : Int) {{{body}}}"), expected);
    check(
        "->(\n  a : Int,\n  b : Int -> Int,\n) { a }",
        "->(a : Int, b : fn(Int) -> [Int]) { $a }",
    );
    check(
        "->(x : Int) { x + 1 }.call(2)",
        "->(x : Int) { ($x + 1) }.call(2)",
    );
}

#[test]
fn lambda_takes_its_own_body() {
    check(
        "each_item 5, ->(x) do\n  x\nend",
        "each_item(5, ->(x) { $x })",
    );
    check(
        "a.each_item ->(x) { x } do |n|\n  n\nend",
        "a.each_item(->(x) { $x }) {|n| $n }",
    );
    check(
        "while ->() do 5 end.call\n  a\nend",
        "while ->() { 5 }.call() { a }",
    );
}

#[test]
fn wrong_lambda() {
    let body = "expected lambda body, `{ ... }` or `do ... end`, found";
    let cases = [
        (
            "f = -> { 5 }",
            "1:5 a lambda needs parentheses: `->() { ... }`".to_string(),
        ),
        ("->(x : Int)\n{ x }", format!("1:12 {body} end of line")),
        ("->(x : Int)", format!("1:12 {body} end of code")),
        (
            "f = ->(x : Int) do\n  x\n",
            "1:17 missing `end` for `do`".to_string(),
        ),
        (
            "f = ->(x : Int) {\n  x\n",
            "1:17 missing `}` for `{`".to_string(),
        ),
        (
            "->(x : Int = 1) { x }",
            "1:12 a lambda parameter cannot have a default value".to_string(),
        ),
    ];
    for (source, expected) in cases {
        assert_eq!(error(source), expected, "{source}");
    }
}

#[test]
fn lambda_inside_interpolation() {
    check(r##""#{->() { 5 }.call}""##, "<#{->() { 5 }.call()}>");
}

#[test]
fn names_of_lambda_parameters() {
    let taken = "`x` already exists, choose another name for the lambda parameter";
    assert_eq!(error("x = 1\n->(x : Int) { x }"), format!("2:4 {taken}"));
    assert_eq!(
        error("def f(x : Int)\n  ->(x) { x }\nend"),
        format!("2:6 {taken}")
    );
    assert_eq!(
        error("->(a, a) { a }"),
        "1:7 `a` already exists, choose another name for the lambda parameter"
    );
    check("->(_, _) { 1 }", "->(_, _) { 1 }");
    // After the lambda the name is free again.
    check("->(n) { n }\n->(n) { n }", "->(n) { $n }; ->(n) { $n }");
}

#[test]
fn variable_from_a_lambda() {
    assert_eq!(
        error("f = ->() { v = 1 }\nputs v"),
        "2:6 `v` is created inside the lambda and is not visible here. Create it before the lambda"
    );
    assert!(error("f = ->(n) { n }\nputs n").starts_with("2:6"));
    // A lambda does not see its own variable yet.
    check(
        "f = ->(x : Int) { f.call(x) }",
        "f = ->(x : Int) { f.call($x) }",
    );
}

#[test]
fn break_and_next_in_a_lambda() {
    for (source, place, word) in [
        ("->(x : Int) { break }", "1:15", "break"),
        ("->(x : Int) { next x }", "1:15", "next"),
        ("while a\n  f = ->() { break }\nend", "2:14", "break"),
        ("a.each { ->() { next } }", "1:17", "next"),
    ] {
        let expected =
            format!("{place} there is no `{word}` in a lambda, use `return` to leave it");
        assert_eq!(error(source), expected);
    }
    check(
        "->() {\n  while a\n    break\n  end\n  b { next 5 }\n}",
        "->() { while a { break }; b() {|| next 5 } }",
    );
}

#[test]
fn lambda_instead_of_a_block() {
    check("a.map(&double)", "a.map() &double");
    check("a.map &double", "a.map() &double");
    check("repeat 3, n: 1, &double", "repeat(3, n: 1) &double");
    check("a(\n  1,\n  &b.c(2),\n)", "a(1) &b.c(2)");
    check("a.map(&->(x) { x }).sum", "a.map() &->(x) { $x }.sum()");
    let last = "the argument with `&` must be last";
    assert_eq!(error("repeat(&double, 3, 1)"), format!("1:8 {last}"));
    assert_eq!(error("repeat(&a, &b)"), format!("1:8 {last}"));
    assert_eq!(
        error("items.map(&double) { |n| n }"),
        "1:20 this call already has a block"
    );
    assert_eq!(
        error("items.map &double do |n|\n  n\nend"),
        "1:19 this call already has a block"
    );
}

#[test]
fn defs() {
    check("def f\nend", "def f() {  }");
    check("def end(a : Int)\nend", "def end(a : Int) {  }");
    check(
        "def f(a : T, b : Int = 1 + 2) : T? raises NotFound, Timeout forall T\n  return if a\nend",
        "def f(a : T, b : Int = (1 + 2)) : T? raises NotFound, Timeout forall T { if $a { return } }",
    );
    check(
        "def f(\n  a : Int,\n  b : Int\n)\nend",
        "def f(a : Int, b : Int) {  }",
    );
    assert!(error("def f\n  def g\n  end\nend").contains("inside other code"));
    assert!(error("if a\n  def g\n  end\nend").contains("inside other code"));
    assert!(error("def f(a : Int, a : Int)\nend").contains("already exists"));
    assert!(error("def f(&a : Int -> Int, b : Int)\nend").contains("must be last"));
}

#[test]
fn types() {
    let cases = [
        ("Array(Int)?", "Array(Int)?"),
        ("Hash(String, Http::Url)", "Hash(String, Http::Url)"),
        ("(Int, String)", "tuple(Int, String)"),
        ("Int -> nil", "fn(Int) -> [nil]"),
        ("() -> Int", "fn() -> [Int]"),
        ("(Int, String) -> Bool", "fn(Int, String) -> [Bool]"),
        (
            "((Int, String)) -> Bool",
            "fn(tuple(Int, String)) -> [Bool]",
        ),
        ("(Int -> Int)?", "fn(Int) -> [Int]?"),
        ("Int -> User raises A, B", "fn(Int) -> [User raises A, B]"),
    ];
    for (source, expected) in cases {
        check(
            &format!("def f(a : {source}, b : Int)\nend"),
            &format!("def f(a : {expected}, b : Int) {{  }}"),
        );
    }
    check(
        "def f : (Int -> User raises A) raises B\nend",
        "def f() : fn(Int) -> [User raises A] raises B {  }",
    );
    check(
        "def f(\n  a : Int -> User raises A,\n  b : Int\n)\nend",
        "def f(a : fn(Int) -> [User raises A], b : Int) {  }",
    );
    check("def f raises A,\n  B\nend", "def f() raises A, B {  }");
    check(
        "h : Int -> User raises A = g",
        "h : fn(Int) -> [User raises A] = g",
    );
    assert_eq!(
        error("def f : Int -> User raises A\nend"),
        "1:9 put the lambda type in parentheses: `(Int -> User)`"
    );
}

#[test]
fn strings_see_the_same_variables() {
    check(
        r##"x = 1; "#{x}""##.replace("; ", "\n").as_str(),
        "x = 1; <#{$x}>",
    );
    check(r##""a#{f 1}b""##, r##"<"a" #{f(1)} "b">"##);
    check("\"\"\"\n#{a +\n b}\"\"\"", "<#{(a + b)}>");
    assert!(error(r##""#{}""##).contains("needs an expression"));
    assert_eq!(error(r##""a #{1 2}""##), "1:8 unexpected `2`");
}

#[test]
fn minus_inside_interpolation() {
    check(
        r##"x = 1
"#{x -1}""##,
        "x = 1; <#{($x - 1)}>",
    );
    assert!(error(r##""#{x -1}""##).starts_with("1:6 unclear minus"));
}

#[test]
fn errors_point_to_the_right_place() {
    let cases = [
        (
            "greet(name: \"Anya\", \"Hello\")",
            "1:21 a positional argument",
        ),
        (
            "x: Int = 1",
            "1:2 a space is needed before the type: `x : Int`",
        ),
        ("f(1, 2,)", "1:8 unexpected `)`"),
        ("def f\n  def g\n  end\nend", "2:3 `def` inside"),
        ("if a\n  def g\n  end\nend", "2:3 `def` inside"),
        (
            "def f(a : Int, a : Int)\nend",
            "1:16 parameter `a` already exists",
        ),
        ("next", "1:1 `next` outside a loop"),
        ("for n in 1..2 do\nend", "1:15 expected new line"),
        ("1 = 2", "1:1 a value cannot be assigned"),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn reports_all_text_errors_but_first_parse_error() {
    assert_eq!(parse("a ; b ` c").unwrap_err().len(), 2);
    assert_eq!(parse("1 2\n3 4").unwrap_err().len(), 1);
}

#[test]
fn types_with_parameters() {
    check("enum Option(T)\n  none\nend", "enum Option(T)\n  none\nend");
    check("class Stack(T)\nend", "class Stack(T)\nend");
    check(
        "class IntStack < Shop::Stack(Array(Int))\nend",
        "class IntStack < Shop::Stack(Array(Int))\nend",
    );
    check(
        "class Named(T) < Stack(T)\nend",
        "class Named(T) < Stack(T)\nend",
    );
    check("Stack(Int).new", "Stack(Int).new()");
    check(
        "Shop::Pair(Int, String?).new.left",
        "Shop::Pair(Int, String?).new().left()",
    );
    for (source, place, words) in [
        ("class Box(t)\nend", "1:11", "capital letter: `Box(T)`"),
        (
            "struct Box(value : Int)\nend",
            "1:12",
            "Fields are written inside",
        ),
        ("enum Box()\n  a\nend", "1:10", "expected type name"),
        ("x = User(name: 1)", "1:9", "`User.new(...)`"),
        ("x = User(5)", "1:9", "`User.new(...)`"),
        ("x = Stack(Int)", "1:5", "`Stack(Int).new(...)`"),
        (
            "error Box(T)\nend",
            "1:10",
            "`error` cannot have parameters",
        ),
        ("class A < B(Int), C\nend", "1:17", "only have one parent"),
    ] {
        let message = error(source);
        assert!(message.starts_with(&format!("{place} ")), "{message}");
        assert!(message.contains(words), "{message}");
    }
}

/// In the tree the type inside is shown together with the name of the field.
#[test]
fn structs_of_one_value() {
    check("struct OrderId(Int)", "struct OrderId(value : Int)\nend");
    check(
        "struct OrderId(Int)\nstruct UserId(Int)\n\n# Text.\ndef show(id : OrderId) : String\n  \
         id.to_s\nend",
        "struct OrderId(value : Int)\nend; struct UserId(value : Int)\nend; \
         def show(id : OrderId) : String { $id.to_s() }",
    );
    check(
        "struct Email(String)\n  # Text.\n  def domain : String\n    value\n  end\nend",
        "struct Email(value : String)\n  def domain() : String { value }\nend",
    );
    check(
        "struct Email(String)\n  invariant value.size > 0\nend",
        "struct Email(value : String)\n  invariant (value.size() > 0)\nend",
    );
    for (inside, shown) in [
        ("Array(String)", "Array(String)"),
        ("String?", "String?"),
        ("(Int, Int)", "tuple(Int, Int)"),
        ("Int -> String", "fn(Int) -> [String]"),
        ("Shop::Id", "Shop::Id"),
        ("UserId", "UserId"),
        ("\n  Int,\n", "Int"),
    ] {
        let expected = format!("struct Box(value : {shown})\nend; 5");
        check(&format!("struct Box({inside})\n5"), &expected);
    }
    // Inside a module the indent of the line with `struct` counts.
    check(
        "module Shop\n  struct Id(Int)\n  struct Name(String)\nend",
        "module Shop\n  struct Id(value : Int)\n  end\n  struct Name(value : String)\n  end\nend",
    );
}

#[test]
fn one_name_after_a_struct() {
    check(
        "struct Box(T)\n  item : T\nend",
        "struct Box(T)\n  item : T\nend",
    );
    // An old body without an indent.
    check(
        "struct Box(T)\nitem : T\nend",
        "struct Box(T)\n  item : T\nend",
    );
    check(
        "struct Row(T)\n  include Items(T)\nend",
        "struct Row(T)\n  include Items(T)\nend",
    );
    check(
        "struct Owner(UserId)\n  include Named\n  def id : UserId\n    value\n  end\nend",
        "struct Owner(value : UserId)\n  include Named\n  def id() : UserId { value }\nend",
    );
    check(
        "struct Owner(UserId)\n  invariant value.value > 0\nend",
        "struct Owner(value : UserId)\n  invariant (value.value() > 0)\nend",
    );
}

#[test]
fn errors_in_structs_of_one_value() {
    check_errors(&[
        (
            "struct Pair(Int, String)",
            "1:18 `struct Pair(Int)` has one value. For several values write fields inside",
        ),
        ("struct Pair(A, B)\n5", "1:16 `struct Pair(A)` has one"),
        ("struct Pair(A, B)\nend", "1:16 `struct Pair(A)` has one"),
        (
            "struct OrderId(Int)\n  note : String\nend",
            "2:3 `struct OrderId(...)` has only one value, `value`. For more fields",
        ),
        (
            "struct Email(String)\ndef domain : String\n  value\nend\nend",
            "5:1 unexpected `end`. If it closes `struct Email(String)`, the body must have a deeper indent",
        ),
        ("struct Email(String)\n  puts 1\nend", "2:3 "),
        (
            "struct Email(String)\n  def f\n  end\n",
            "1:1 missing `end`",
        ),
        ("struct Email()", "1:14 expected type"),
        ("struct Email(String", "1:20 expected"),
        ("struct Email(String) 5", "1:22 expected new line"),
        (
            "struct Email(String) < Base\nend",
            "1:22 `struct` has no inheritance",
        ),
        (
            "struct Box(T)\n  item : T\n  invariant item > 0\nend",
            "3:3 `invariant` is only allowed in `class`, `actor` and a struct of one value",
        ),
    ]);
}

#[test]
fn mixins() {
    check(
        "mixin Timestamps\n  created_at : Int = 0\n\n  def age(now : Int) : Int\n    \
         now - created_at\n  end\nend",
        "mixin Timestamps\n  created_at : Int = 0\n  \
         def age(now : Int) : Int { ($now - created_at) }\nend",
    );
    check(
        "module Shop\n  mixin Named\n    lazy size : Int = 5\n  end\nend",
        "module Shop\n  mixin Named\n    lazy size : Int = 5\n  end\nend",
    );
    // Fields, then `include`, then methods.
    check(
        "class User\n  name : String\n  include Shop::Named\n  def hi\n  end\nend",
        "class User\n  name : String\n  include Shop::Named\n  def hi() {  }\nend",
    );
    check(
        "mixin A\n  include B\n  include C\nend",
        "mixin A\n  include B\n  include C\nend",
    );
}

#[test]
fn abstract_methods() {
    check(
        "mixin Shape\n  abstract def area : Int\n  def twice : Int\n    area * 2\n  end\nend",
        "mixin Shape\n  abstract def area() : Int\n  def twice() : Int { (area * 2) }\nend",
    );
    check(
        "mixin A\n  abstract def <=>(other : Version) : Int\n  \
         abstract def each(n : Int = 1, &block : Int -> nil) raises NotFound\nend",
        "mixin A\n  abstract def <=>(other : Version) : Int\n  \
         abstract def each(n : Int = 1, &block : fn(Int) -> [nil]) raises NotFound\nend",
    );
    // A field below is known above, although `abstract def` has no `end`.
    check(
        "mixin A\n  def f : Int\n    count\n  end\n  abstract def g : Int\n  count : Int = 0\nend",
        "mixin A\n  count : Int = 0\n  def f() : Int { count }\n  abstract def g() : Int\nend",
    );
    check(
        "abstract = 1\nputs abstract",
        "abstract = 1; puts($abstract)",
    );
    let only = "`abstract def` is only allowed in a `mixin`";
    for (source, place) in [
        ("class A\n  abstract def area : Int\nend", "2:3"),
        ("struct A\n  abstract def area : Int\nend", "2:3"),
        ("module A\n  abstract def area : Int\nend", "2:3"),
        ("abstract def area : Int", "1:1"),
    ] {
        check_error(source, place, &[only]);
    }
    check_error(
        "mixin A\n  private abstract def area : Int\nend",
        "2:3",
        &["cannot be `private`"],
    );
    check_error(
        "mixin A\n  private\n  abstract def area : Int\nend",
        "3:3",
        &["Move it above that line"],
    );
    check_error(
        "mixin A\n  abstract def area : Int 5\nend",
        "2:27",
        &["expected new line"],
    );
}

#[test]
fn wrong_mixins() {
    let list = "directly in a mixin there can only be fields, `lazy`, `let`, `def`, \
                `abstract def`, `include`, `macro` and a `private` line";
    for (line, place) in [
        ("MAX = 5", "2:3"),
        ("class Item\n  end", "2:3"),
        ("def self.build : Int\n  end", "2:3"),
        ("abstract def self.build : Int", "2:12"),
        ("puts 1", "2:3"),
    ] {
        check_error(&format!("mixin A\n  {line}\nend"), place, &[list]);
    }
    let place = "a mixin is only allowed directly in a file and in a module";
    check_error("class A\n  mixin Shape\n  end\nend", "2:3", &[place]);
    check_error("mixin A\n  mixin Shape\n  end\nend", "2:3", &[place]);
    let inside = "`mixin` inside other code is not allowed";
    check_error("def f\n  mixin Shape\n  end\nend", "2:3", &[inside]);
    check_error("if true\n  mixin Shape\n  end\nend", "2:3", &[inside]);
    check_error("mixin shape\nend", "1:7", &["`mixin Named`"]);
    check_error("mixin Shop::Shape\nend", "1:11", &["inside `module Shop`"]);
    check_error("mixin A < B\nend", "1:9", &["write `include` inside"]);
    check_error("mixin A\n  a : Int", "1:1", &["missing `end` for `mixin`"]);
}

#[test]
fn wrong_include() {
    let only = "`include` is only allowed in `class`, `struct`, `mixin`, `extend`, a group of tests \
                and `test_setup`";
    for (source, place) in [
        ("include Named", "1:1"),
        ("module A\n  include Named\nend", "2:3"),
        ("enum A\n  include Named\nend", "2:3"),
        ("error A\n  include Named\nend", "2:3"),
        ("def f\n  include Named\nend", "2:3"),
        ("class A\n  def f\n    include Named\n  end\nend", "3:5"),
    ] {
        check_error(source, place, &[only]);
    }
    check_error("class A\n  include\nend", "2:10", &["expected mixin name"]);
    check_error(
        "class A\n  include named\nend",
        "2:11",
        &["`include Named`"],
    );
    check_error(
        "class A\n  include Named, Tagged\nend",
        "2:16",
        &["one `include` takes one mixin"],
    );
    check_error(
        "class A\n  private include Named\nend",
        "2:3",
        &["`private` is not written before `include`"],
    );
}

#[test]
fn names_what_it_cannot_do_yet() {
    let cases = [
        (
            "enum A\n  def text : String\n  end\nend",
            "methods in `enum`",
        ),
        (
            "case a\n  in [a, b] then 1\nend",
            "unpacking arrays in an `in` branch",
        ),
        (
            "case a\n  in (a, b) then 1\nend",
            "unpacking tuples in an `in` branch",
        ),
        (
            "mixin Cache(T)\nend",
            "types in parentheses after the name of a mixin",
        ),
        (
            "actor Cache(T)\nend",
            "types in parentheses after the name of an actor",
        ),
        ("actor Cache\n  include Named\nend", "`include` in an actor"),
        ("private def f\nend", "`private`"),
        (
            "->((a, b)) { a }",
            "unpacking tuples in the parameters of `def` and a lambda",
        ),
        (
            "def f((a, b) : (Int, Int))\nend",
            "unpacking tuples in the parameters of `def` and a lambda",
        ),
        (
            "def f(a : borrow Int)\nend",
            "`borrow` with type `Int`, for now only with `Array(T)`, `Hash(K, V)`, `Set(T)` and a `struct`",
        ),
        ("f(move a)", "`move`"),
        ("a = 1\nf(mut a)", "`mut`"),
        ("f(move [1])", "`move`"),
        ("f(1, x: mut a)", "`mut`"),
        ("puts mut a", "`mut`"),
    ];
    for (source, what) in cases {
        let message = error(source);
        assert!(
            message.ends_with(&format!("not supported yet: {what}")),
            "{message}"
        );
    }
    // The same words as ordinary names.
    check("f(move, mut(1), mut: 2)", "f(move, mut(1), mut: 2)");
    check("mut = [1]\nf(mut [0])", "mut = [1]; f($mut[0])");
    check(
        "class A\n  invariant : Int\nend",
        "class A\n  invariant : Int\nend",
    );
    check("test = 1\ntest + 1", "test = 1; ($test + 1)");
    check(
        "test = 1\ntest - 1\ntest [0]",
        "test = 1; ($test - 1); $test[0]",
    );
    check("error(1)", "error(1)");
}

#[test]
fn too_deep_or_long_is_an_error_not_a_crash() {
    let deep = 100_000;
    for source in [
        "(".repeat(deep),
        "-".repeat(deep),
        "~".repeat(deep),
        "[".repeat(deep),
        "[*".repeat(deep),
        "Set[*".repeat(deep),
        format!("x = {}", "(..".repeat(deep)),
        "if a\n".repeat(deep),
        "a { ".repeat(deep),
        "a do\n".repeat(deep),
        "->() { ".repeat(deep),
        "case a\nin _\n".repeat(deep),
        "case ".repeat(deep),
        "begin\n".repeat(deep),
        "puts begin\n".repeat(deep),
        "a ?? raise ".repeat(deep),
        "a || raise ".repeat(deep),
        "a ? raise ".repeat(deep),
        "a ? ".repeat(deep),
        "a ? b : ".repeat(deep),
        "f(*".repeat(deep),
        "f(".repeat(deep),
        "a.b(*".repeat(deep),
        "super(*".repeat(deep),
        "begin\nrescue A\n".repeat(deep),
        "begin\nfinally\n".repeat(deep),
        "a do\nrescue A\n".repeat(deep),
        "{".repeat(deep),
        "{1 => ".repeat(deep),
        "Set[".repeat(deep),
        "(1, ".repeat(deep),
        format!("a.b {{ |{}", "(_, ".repeat(deep)),
        format!("for {}", "(".repeat(deep)),
        format!("a, {}b{}, c = t", "(".repeat(deep), ")".repeat(deep)),
        "module A\n".repeat(1000),
        "class A\n".repeat(1000),
        "a(&->() do\n".repeat(deep),
        format!("def f(a : {}", "(".repeat(deep)),
    ] {
        assert!(error(&source).contains("code nested too deep"));
    }
    assert!(error(&format!("1{}", " + 1".repeat(deep))).contains("expression is too long"));
    assert!(error(&format!("1{}", " | 1".repeat(deep))).contains("expression is too long"));
    assert!(error(&format!("a{}", ".b".repeat(deep))).contains("expression is too long"));
}

// `&:name`

#[test]
fn method_name_instead_of_a_block() {
    check("users.map(&:name)", "users.map() &:name");
    check("names = users.map &:name", "names = users.map() &:name");
    check("rows.select(&:empty?)", "rows.select() &:empty?");
    check("texts.map(&:to_i!)", "texts.map() &:to_i!");
    check("items.map(&:next)", "items.map() &:next");
    check("items.map(&:_name)", "items.map() &:_name");
    check("repeat(1, -5, &:abs)", "repeat(1, (-5)) &:abs");
    check("repeat 1, &:abs", "repeat(1) &:abs");
    check("f(\n  &:abs\n)", "f() &:abs");
    check(
        "a.map(&:strip).map(&:downcase)",
        "a.map() &:strip.map() &:downcase",
    );
    check("puts a.map(&:b) if c", "if c { puts(a.map() &:b) }");
}

#[test]
fn place_of_a_method_name() {
    let source = "users.map(&:to_i!)";
    let body = parse(source).unwrap();
    let ExprKind::Call {
        block: Some(block), ..
    } = &body[0].kind
    else {
        panic!("a call with a block is needed");
    };
    let span = block.span();
    assert_eq!(&source[span.start..span.end], "&:to_i!");
}

#[test]
fn wrong_method_name_instead_of_a_block() {
    let last = "the argument with `&` must be last";
    check_error("repeat(&:abs, 3, 1)", "1:8", &[last]);
    let taken = "this call already has a block";
    check_error("items.map(&:name) { |n| n }", "1:19", &[taken]);
    check_error("items.map &:name do |n| n end", "1:18", &[taken]);

    let name = "a method name with a small letter is needed after `&:`";
    check_error("items.map(&:+)", "1:12", &[name]);
    check_error("items.map(&:[])", "1:12", &[name]);
    check_error("items.map(&:Name)", "1:12", &[name]);
    check_error("items.map(&:name=)", "1:17", &["`=`"]);

    check_error("items.map(&:round(2))", "1:18", &["`(`"]);
    check_error("items.map(&:name.size)", "1:17", &["`.`"]);
    check_error("items.map &:round(2)", "1:18", &["`(`"]);
    check_error("items.map &:name.size", "1:17", &["`.`"]);
    check_error("f = &:name", "1:5", &["`&`"]);
    check_error("[&:name]", "1:2", &["`&`"]);
}

// Collections and tuples

/// The whole error, without the text of the program.
#[track_caller]
fn check_error(source: &str, place: &str, parts: &[&str]) {
    let message = error(source);
    assert!(
        message.starts_with(&format!("{place} ")),
        "{source}: {message}"
    );
    for part in parts {
        assert!(message.contains(part), "{source}: {message}");
    }
}

#[test]
fn types_after_a_path_that_is_not_a_name() {
    for start in ["x", "foo()", "5", "Shop.cart"] {
        check_error(
            &format!("puts {start}::Node(Int).new"),
            "1:6",
            &["only the name of a module or a class can stand before `::`"],
        );
    }
}

#[test]
fn hash_is_not_created_like_a_set() {
    for source in ["x = Hash[\"a\" => 1]", "x = Hash[]"] {
        check_error(source, "1:5", &["`{\"a\" => 1}`", "`{}`"]);
    }
}

#[test]
fn hashes() {
    check("puts({\"a\" => 1})", "puts(hash{<\"a\"> => 1})");
    check("v = {}", "v = hash{}");
    check("f 1, {}", "f(1, hash{})");
    check("[{}, {1 => {}}]", "[hash{}, hash{1 => hash{}}]");
    check("{a => b, f(1) => c ?? d}", "hash{a => b, f(1) => (c ?? d)}");
    check(
        "{(1, 2) => \"x\"}.size",
        "hash{tuple(1, 2) => <\"x\">}.size()",
    );
    check("def f\n  return {}\nend", "def f() { return hash{} }");
    check("a.map { |n| {n => 1} }", "a.map() {|n| hash{$n => 1} }");
    check("->() { {} }", "->() { hash{} }");
    check("v = {\n  1 =>\n    2\n}", "v = hash{1 => 2}");
    // A lambda and a block inside a value close their brackets themselves.
    check(
        "v = {1 => ->(n) { n }, 2 => a.map { |n| n }}",
        "v = hash{1 => ->(n) { $n }, 2 => a.map() {|n| $n }}",
    );
}

#[test]
fn hash_without_parens_opens_a_block() {
    let advice = "`puts({...})`";
    check_error("puts {\"a\" => 1}", "1:6", &[advice]);
    check_error("puts {\n  f(1) => 1\n}", "1:6", &[advice]);
    check_error("puts {[1, 2] => 1}", "1:6", &[advice]);
    check_error("a.b {1 => 2}", "1:5", &["`b({...})`"]);
    // After the first statement and after parameters it is not a `Hash`.
    check_error("puts {\n  a\n  1 => 2\n}", "3:5", &["unexpected"]);
    check_error("puts { |a| a => 1 }", "1:14", &["unexpected"]);
    check("puts {}", "puts() {||  }");
}

#[test]
fn wrong_hashes() {
    check_error("x = {a: 1}", "1:6", &["`struct`", "`\"a\" => ...`"]);
    check_error("x = {if: 1}", "1:6", &["`struct`"]);
    check_error("x = {\"a\": 1}", "1:9", &["`\"a\" => ...`"]);
    check_error("x = {1, 2}", "1:6", &["`Set[1, 2]`"]);
    check_error("x = {1}", "1:6", &["`Set[1, 2]`"]);
    check_error("x = {1 => 2, 3}", "1:14", &["`=>`"]);
    check_error("x = {1 2}", "1:8", &["`=>`"]);
}

#[test]
fn unclosed_hash() {
    let lost = "missing `}` for `{`";
    for source in [
        "x = {\"a\" => 1",
        "x = {\"a\" => 1\n",
        "x = {\"a\" => 1\nputs x\n",
        "x = {\"a\" => 1,\n",
        "x = {\"a\" =>",
        "x = {\"a\"",
        "x = {",
        "x = {\nputs(1)\n",
    ] {
        assert_eq!(error(source), format!("1:5 {lost}"), "{source}");
    }
    assert_eq!(error("f({1 => 2)"), format!("1:3 {lost}"));
    // The bracket is there, the comma is forgotten.
    check_error("x = {\n  1 => 2\n  3 => 4\n}", "3:3", &["`,` or `}`"]);
}

#[test]
fn hash_inside_interpolation() {
    check("\"#{{\"a\" => 1}.size}\"", "<#{hash{<\"a\"> => 1}.size()}>");
}

#[test]
fn sets() {
    check("seen : Set(Int) = Set[]", "seen : Set(Int) = set[]");
    check("v = Set[1, 2].size", "v = set[1, 2].size()");
    check("Set[1][0]", "set[1][0]");
    check("ITEMS[0]", "ITEMS[0]");
    check("Http::Set[0]", "Http::Set[0]");
    assert!(error("ITEMS[]").contains("needs an index"));
    check_error("x = Set [1]", "1:9", &["no space is needed"]);
    assert!(error("Set[0] = 1").contains("a value cannot be assigned here"));
}

#[test]
fn tuples() {
    check("foo (1, 2)", "foo(tuple(1, 2))");
    check("foo(1, 2)", "foo(1, 2)");
    check("puts((3, 4))", "puts(tuple(3, 4))");
    check("puts (1, 2), 3", "puts(tuple(1, 2), 3)");
    check("puts (5)", "puts(5)");
    check("((1, 2), 3)", "tuple(tuple(1, 2), 3)");
    check("(1, 2) == t", "(tuple(1, 2) == t)");
    check("(a, b).hash", "tuple(a, b).hash()");
    check(r##""#{(1, "a")}""##, "<#{tuple(1, <\"a\">)}>");
    let short = "a tuple has at least two values";
    for (source, place) in [
        ("x = ()", "1:5"),
        ("x = (1,)", "1:5"),
        ("x = (\n1,\n)", "1:5"),
    ] {
        check_error(source, place, &[short]);
    }
}

#[test]
fn comma_before_closing_bracket_of_collections() {
    check("v = {\n  1 => 2,\n  3 => 4,\n}", "v = hash{1 => 2, 3 => 4}");
    check("Set[\n  1,\n]", "set[1]");
    check("(\n  1,\n  2,\n)", "tuple(1, 2)");
    check_error("x = {\"a\" => 1,}", "1:15", &["unexpected `}`"]);
    check_error("Set[1,]", "1:7", &["unexpected `]`"]);
    check_error("(1, 2,)", "1:7", &["unexpected `)`"]);
}

#[test]
fn groups_in_block_parameters() {
    check(
        "points.each { |(x, y), title| puts title }",
        "points.each() {|(x, y), title| puts($title) }",
    );
    check(
        "a.b do |((x, _), _), y| x + y end",
        "a.b() {|((x, _), _), y| ($x + $y) }",
    );
    for (source, place) in [
        ("items.each { |(a)| puts a }", "1:15"),
        ("items.each { |()| 1 }", "1:15"),
        ("items.each { |(a,)| 1 }", "1:15"),
        ("items.each { |b, ((a), c)| 1 }", "1:19"),
    ] {
        check_error(
            source,
            place,
            &["at least two names are needed in parentheses"],
        );
    }
}

#[test]
fn names_in_groups_of_a_block() {
    check_error(
        "a = 1\npairs.each { |(a, b)| puts b }",
        "2:16",
        &["`a` already exists"],
    );
    check_error("f { |(x, y), x| y }", "1:14", &["`x` already exists"]);
    check_error("f { |(x, x)| x }", "1:10", &["`x` already exists"]);
    check("f { |(_, _), _| 1 }", "f() {|(_, _), _| 1 }");
    check_error("f { |(x, y)| x }\nputs y", "2:6", &["inside the block"]);
    check_error(
        "class A\n  x : Int\n  def f\n    a { |(x, y)| y }\n  end\nend",
        "4:11",
        &["`x` is a field"],
    );
}

#[test]
fn places_in_for() {
    check(
        "for name, age in ages\n  name\n  age\nend",
        "for name, age in ages { $name; $age }",
    );
    check("for _, age in ages\nend", "for _, age in ages {  }");
    check(
        "for (x, y), title in points\n  x\nend",
        "for (x, y), title in points { $x }",
    );
    check("for (a, _) in t\n  a\nend", "for (a, _) in t { $a }");
    check("for _ in 1..2\n  _\nend", "for _ in (1..2) { $_ }");
    // A name from outside can be taken.
    check("a = 1\nfor (a, b) in t\nend", "a = 1; for (a, b) in t {  }");
    check_error(
        "for a, b, c in items\nend",
        "1:11",
        &["`for (a, b, c) in ...`"],
    );
    check_error("for a, a in t\nend", "1:8", &["`a` already exists here"]);
    check_error("for (a) in t\nend", "1:5", &["at least two"]);
    check_error("for a, b in t\nend\nb", "3:1", &["inside `for`"]);
}

#[test]
fn several_variables() {
    check(
        "count, sum = stats(items)\n(a, b), _ = t\n[count, sum, a, b]",
        "unpack count, sum = stats(items); unpack (a, b), _ = t; [$count, $sum, $a, $b]",
    );
    check("a, b = (b, a)", "unpack a, b = tuple(b, a)");
    check(
        "a = 1\na, b = (b, a)\nb",
        "a = 1; unpack a, b = tuple(b, $a); $b",
    );
    check("_, (a, (b, _)) = t", "unpack _, (a, (b, _)) = t");
    check("a,\nb =\n  t", "unpack a, b = t");
    check("a, b = f 1, 2", "unpack a, b = f(1, 2)");
    check("if c then a, b = t end", "if c { unpack a, b = t }");
    check("x.each do |a, b| c = 1 end", "x.each() {|a, b| c = 1 }");
    check("x.each { a, b = t }", "x.each() {|| unpack a, b = t }");
    check("puts a, b", "puts(a, b)");
    check("puts (a), b", "puts(a, b)");
    assert!(error("puts a, b = 1").contains("a value cannot be assigned here"));
    // A variable from a closed body is created anew here.
    check(
        "if c\n  a = 1\nend\na, b = t\na",
        "if c { a = 1 }; unpack a, b = t; $a",
    );
}

#[test]
fn star_among_several_variables() {
    for (source, expected) in [
        (
            "a, *rest = items\n[a, rest]",
            "unpack a, *rest = items; [$a, $rest]",
        ),
        (
            "*init, last = items\n[init, last]",
            "unpack *init, last = items; [$init, $last]",
        ),
        (
            "a, *_, b = items\n[a, b]",
            "unpack a, *_, b = items; [$a, $b]",
        ),
        ("(a, b), *rest = t", "unpack (a, b), *rest = t"),
        ("a,\n*rest =\n  t", "unpack a, *rest = t"),
        ("x.each { a, *b = t }", "x.each() {|| unpack a, *b = t }"),
        ("x.each { *a, b = t }", "x.each() {|| unpack *a, b = t }"),
    ] {
        check(source, expected);
    }
    for (source, place, part) in [
        ("*a, *b = items", "1:5", "only be one slot with `*`"),
        ("*a = items", "1:1", "`a = [*items]`"),
        ("*_ = items", "1:1", "one more slot"),
        ("a, * = items", "1:4", "`*_`"),
        ("*, a = items", "1:1", "`*_`"),
        ("a, *user.names = items", "1:4", "only be variables"),
        ("a, *MAX = items", "1:4", "only be a variable"),
        ("a, *items[0] = items", "1:4", "only be variables"),
        ("a, *(b, c) = items", "1:4", "only be a variable"),
        ("(a, *b), c = t", "1:5", "`*` is not allowed in parentheses"),
        (
            "pairs.each { |(a, *b)| puts a }",
            "1:19",
            "`*` is not allowed in parentheses",
        ),
        ("pairs.each { |*b| puts b }", "1:15", "`*`"),
        (
            "for (a, *b) in pairs\nend",
            "1:9",
            "`*` is not allowed in parentheses",
        ),
        ("for *a in pairs\nend", "1:5", "variable name"),
        ("a, *a = items", "1:5", "`a` already exists here"),
        ("*a, a = items", "1:5", "`a` already exists here"),
        ("a, *b += items", "1:7", "`+=`"),
        ("a, *b = 1, 2, 3", "1:9", "`a, *b = (1, 2, 3)`"),
        ("a, *b = *items", "1:9", "`[*items]`"),
        ("a = 1\na, *b = t if a", "2:5", "`b`"),
    ] {
        check_error(source, place, &[part]);
    }
}

#[test]
fn range_without_a_start() {
    for (source, expected) in [
        ("x = ..5", "x = (..5)"),
        ("items[..2]", "items[(..2)]"),
        ("n = 1\nf(1, ...n)", "n = 1; f(1, (...$n))"),
        ("{..3 => \"a\"}", "hash{(..3) => <\"a\">}"),
        ("f(a: ..5)", "f(a: (..5))"),
        ("f 1, ..5", "f(1, (..5))"),
        ("n = 1\nx = ..n + 1", "n = 1; x = (..($n + 1))"),
        ("(..5).size", "(..5).size()"),
        ("puts ..5", "(puts..5)"),
        ("def f\n  return ..5\nend", "def f() { return (..5) }"),
        ("a ? ..1 : ..2", "(a ? (..1) : (..2))"),
        ("if a then ..1 end", "if a { (..1) }"),
        ("\"#{..5}\"", "<#{(..5)}>"),
        ("x = [\n  ..1,\n  ..2\n]", "x = [(..1), (..2)]"),
        // Without a start `..` is never a whole range, so the end is expected on the new line.
        ("x = ..\n  5", "x = (..5)"),
        ("x = 1..\n5", "x = (1..); 5"),
    ] {
        check(source, expected);
    }
    for (source, place, part) in [
        ("..5", "1:1", "`(..5)`"),
        ("x = 1\n  ..5", "2:3", "previous line"),
        ("x == ..5", "1:6", "`(..5)`"),
        ("1 + ..5", "1:5", "`(..5)`"),
        ("a ?? ..5", "1:6", "`(..5)`"),
        ("!..5", "1:2", "`(..5)`"),
        ("x = ..", "1:5", "the end of the range is needed"),
        ("items[..]", "1:7", "the end of the range is needed"),
        ("x = (...)", "1:6", "the end of the range is needed"),
        ("x = ..5..6", "1:8", "two ranges in a row"),
    ] {
        check_error(source, place, &[part]);
    }
}

#[test]
fn only_variables_among_several() {
    for (source, place) in [
        ("user.name, x = t", "1:1"),
        ("items[0], x = t", "1:1"),
        ("MAX, x = t", "1:1"),
        ("self.a, x = t", "1:1"),
        ("x, user.name = t", "1:4"),
        ("x, items[0] = t", "1:4"),
        ("x, MAX = t", "1:4"),
        ("(x, a.b), y = t", "1:5"),
        ("a, = t", "1:4"),
    ] {
        check_error(source, place, &["only be variables"]);
    }
    check_error("a, a = t", "1:4", &["`a` already exists here"]);
    check_error("a, (b, a) = t", "1:8", &["`a` already exists here"]);
    check_error("a : Int, b = t", "1:3", &["their type is not written"]);
    check_error("a, b : Int = t", "1:6", &["their type is not written"]);
    check_error("a, b += t", "1:6", &["`+=`"]);
    check_error("a, b ??= t", "1:6", &["`??=`"]);
    check_error("(a, b) = t", "1:1", &["`a, b = ...`"]);
    check_error("((a, b), c) = t", "1:1", &["`(a, b), c = ...`"]);
    check_error("(a), b = t", "1:1", &["at least two"]);
    check_error("a, b = t = 1", "1:10", &["unexpected `=`"]);
    let field = "class A\n  writable count : Int\n  def f\n    count, sum = t\n  end\nend";
    check_error(field, "4:5", &["`count` is a field"]);
    let param = "class A\n  a : Int\n  def f(a : Int)\n    a, b = t\n  end\nend";
    check_error(param, "4:5", &["`a` is a parameter here", "`self.a`"]);
}

#[test]
fn several_variables_with_trailing_if() {
    check_error(
        "a = 1\na, b = t if ready",
        "2:4",
        &["`b` is not visible anywhere else"],
    );
    check_error(
        "(a, b), _ = t if ready",
        "1:2",
        &["`a` is not visible anywhere else"],
    );
    check(
        "a = 1\nb = 2\na, b = t if ready",
        "a = 1; b = 2; if ready { unpack a, b = t }",
    );
}

#[test]
fn tuple_without_parens() {
    for (source, place, advice) in [
        ("a, b = b, a", "1:8", "`a, b = (b, a)`"),
        ("x = 1, 2", "1:5", "`x = (1, 2)`"),
        ("x : A = 1, f(2, 3)", "1:9", "`x : A = (1, f(2, 3))`"),
        ("x = 1, 2 if a", "1:5", "`x = (1, 2)`"),
        ("a.b = 1, 2", "1:7", "`a.b = (1, 2)`"),
        ("def f\n  return 1, 2\nend", "2:10", "`return (1, 2)`"),
        ("a { break 1, 2 }", "1:11", "`break (1, 2)`"),
        ("a { next 1, 2 if b }", "1:10", "`next (1, 2)`"),
        ("1, 2", "1:1", "`(1, 2)`"),
        ("a, b", "1:1", "`(a, b)`"),
        ("x = 1,\n  2", "1:5", "`(a, b)`"),
        (
            "class A\n  pair : (Int, Int) = 1, 2\nend",
            "2:23",
            "`pair : (Int, Int) = (1, 2)`",
        ),
    ] {
        check_error(
            source,
            place,
            &["put several values in parentheses", advice],
        );
    }
    check_error("x = 1,", "1:6", &["unexpected `,`"]);
    check(
        "def f\n  return (1, 2)\nend",
        "def f() { return tuple(1, 2) }",
    );
}

// Classes

#[test]
fn class_with_fields_and_methods() {
    let body = parse(&example("fields")).unwrap();
    let ExprKind::Class(class) = &body[0].kind else {
        panic!("{:?}", body[0]);
    };
    assert_eq!(class.name, "User");
    assert_eq!((class.fields.len(), class.methods.len()), (4, 5));
    check("class Empty\nend", "class Empty\nend");
}

#[test]
fn errors_in_classes() {
    let cases = [
        (
            "class user\nend",
            "1:7 the name of a class starts with a capital letter",
        ),
        (
            "class A\n  puts 1\nend",
            "2:3 directly in a class there can only be fields, `def`, `include`, constants",
        ),
        (
            "class A\n  5\nend",
            "2:3 directly in a class there can only be fields, `def`, `include`, constants",
        ),
        ("class A end", "1:9 expected new line"),
        ("if a\n  class User\n  end\nend", "2:3 `class` inside"),
        ("def f\n  class User\n  end\nend", "2:3 `class` inside"),
        ("f { class User\n  end }", "1:5 `class` inside"),
        ("while a\n  class User\n  end\nend", "2:3 `class` inside"),
        (
            "f = ->() do\n  class User\n  end\nend",
            "2:3 `class` inside",
        ),
        ("x = class User\nend", "1:5 `class` inside"),
        (
            "class A\n  def f\n    class B\n    end\n  end\nend",
            "3:5 `class` inside",
        ),
        ("puts 1\nclass A\n  x : Int\n", "2:1 missing `end`"),
        (
            "class A\n  def f\n    def g\n    end\n  end\nend",
            "3:5 `def` inside",
        ),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn fields() {
    check(
        "class A\n  a : Int\n  private b : Int? = nil\n  writable c : Array(Int) = [\n    1\n  ]\n  private def f\n  end\nend",
        "class A\n  a : Int\n  private b : Int? = nil\n  writable c : Array(Int) = [1]\n  private def f() {  }\nend",
    );
    // The modifier words stay ordinary names.
    check(
        "class A\n  private : Int\n  private writable : Int\nend",
        "class A\n  private : Int\n  private writable : Int\nend",
    );
    let cases = [
        (
            "count = 0",
            "2:3 a field needs a type, for example `count : Int = 0`",
        ),
        (
            "name",
            "2:3 a field needs a type, for example `name : Int = 0`",
        ),
        (
            "name: String",
            "2:7 a space is needed before the type: `name : String`",
        ),
        (
            "private writable name : String",
            "2:11 there is already a modifier",
        ),
        (
            "writable private name : String",
            "2:12 there is already a modifier",
        ),
        (
            "writable def name : String\n  end",
            "2:3 `writable` is only allowed on a field",
        ),
        ("writable", "2:3 a field is needed after `writable`"),
        (
            "name : String\n  name : Int",
            "3:3 field `name` already exists",
        ),
        ("next : Int", "2:3 `next` is a keyword"),
        ("ready? : Bool", "2:3 a field name cannot have `?` or `!`"),
        ("ready! : Bool", "2:3 a field name cannot have `?` or `!`"),
    ];
    for (line, expected) in cases {
        let message = error(&format!("class A\n  {line}\nend"));
        assert!(message.starts_with(expected), "{message}");
    }
}

// `?:`

#[test]
fn ternary() {
    for (source, tree) in [
        // The place among operators.
        (
            "x = a || b ? 1 : 2 rescue 3",
            "x = (((a || b) ? 1 : 2) rescue 3)",
        ),
        ("a ? 1..2 : 3", "(a ? (1..2) : 3)"),
        ("a ? 1 : 2..3", "(a ? 1 : (2..3))"),
        ("1..2 ? 3 : 4", "((1..2) ? 3 : 4)"),
        ("puts 1 if a ? b : c", "if (a ? b : c) { puts(1) }"),
        ("a ? b : c if d", "if d { (a ? b : c) }"),
        // In a row.
        ("a ? 1 : b ? 2 : 3", "(a ? 1 : (b ? 2 : 3))"),
        ("a ? b ? 1 : 2 : 3", "(a ? (b ? 1 : 2) : 3)"),
        // A name with `?` and symbols.
        ("list.empty? ? 1 : 2", "(list.empty?() ? 1 : 2)"),
        ("ready? ? 1 : 2", "(ready? ? 1 : 2)"),
        ("ok ? :yes : :no", "(ok ? :yes : :no)"),
        // Other forms with `?` and `:`.
        ("a ?? b ? c : d", "((a ?? b) ? c : d)"),
        ("a?.b ? c : d", "({a?.b()} ? c : d)"),
        ("x : Int? = a ? 1 : 2", "x : Int? = (a ? 1 : 2)"),
        ("f(size: a ? 1 : 2)", "f(size: (a ? 1 : 2))"),
        (
            "puts size: a ? 1 : 2, b: 3",
            "puts(size: (a ? 1 : 2), b: 3)",
        ),
        (
            "puts n > 3 ? \"yes\" : \"no\"",
            "puts(((n > 3) ? <\"yes\"> : <\"no\">))",
        ),
        (
            "puts n > 3 ? \"yes\" : \"no\", 5",
            "puts(((n > 3) ? <\"yes\"> : <\"no\">), 5)",
        ),
        ("x = {a ? 1 : 2 => 3}", "x = hash{(a ? 1 : 2) => 3}"),
        ("a ? {\"x\" => 1} : {}", "(a ? hash{<\"x\"> => 1} : hash{})"),
        ("a ? f(x ?.b) : c", "(a ? f({x?.b()}) : c)"),
        ("a ? x ?.b : c", "(a ? {x?.b()} : c)"),
        ("a ? -1 : b - 1", "(a ? (-1) : (b - 1))"),
        ("a ? [1] : b[0]", "(a ? [1] : b[0])"),
        // A new line after `?` and `:`.
        ("x = a ?\n  b :\n  c\ny", "x = (a ? b : c); y"),
        ("x = a ? # one\n\n  b : # two\n  c", "x = (a ? b : c)"),
        ("f(\n  a ?\n    b :\n    c,\n)", "f((a ? b : c))"),
        (
            "puts a ? b : c, d ?\n  1 :\n  2",
            "puts((a ? b : c), (d ? 1 : 2))",
        ),
    ] {
        check(source, tree);
    }
}

/// A line after `?`, `:` and an operator looks like a field, but it continues the value.
#[test]
fn ternary_in_a_field() {
    let field = |value: &str| format!("class A\n  limit : Int = {value}\n  last : Int?\nend");
    for (value, tree) in [
        ("DEBUG ?\n    low :\n    high", "(DEBUG ? low : high)"),
        (
            "DEBUG ? 1 :\n    # note\n    low ? 2 : 3",
            "(DEBUG ? 1 : (low ? 2 : 3))",
        ),
        ("DEBUG ? 1 +\n    low : 3", "(DEBUG ? (1 + low) : 3)"),
        ("a ? b ?\n    c :\n    d :\n    e", "(a ? (b ? c : d) : e)"),
    ] {
        check(&field(value), &field(tree));
        // There is no `low` field, so a variable with this name can be created.
        let source = field(value).replace(
            "\nend",
            "\n  def f\n    low = 1\n    c = 2\n    d = low + c\n  end\nend",
        );
        let tree = show(&parse(&source).unwrap());
        assert!(tree.contains("d = ($low + $c)"), "{tree}");
    }
    // `?` of a type does not continue the line.
    let source = "class A\n  a : Int ?\n  b : Int?\n  def f\n    b = 1\n    b\n  end\nend";
    let tree = show(&parse(source).unwrap());
    assert!(tree.contains("b = 1; b }"), "{tree}");
}

#[test]
fn names_with_a_question_sign_in_parts() {
    check_locals("x ? ok?[1] : ok?(1)", "($x ? ok?[1] : ok?(1))");
    check_locals("x ? ok?-1 : 2", "($x ? (ok? - 1) : 2)");
    check("f(ok?: 1)", "f(ok?: 1)");
}

/// Tokens in `#{}` are others, so nothing that counts tokens outside works there.
#[test]
fn interpolation_does_not_see_places_outside() {
    check_error("f { \"#{|}\" }", "1:8", &["unexpected `|`"]);
    check_error("f { \"#{1 2}\" }", "1:10", &["unexpected `2`"]);
    check_error("f { \"#{\"#{)}\"}\" }", "1:11", &["unexpected `)`"]);
    let needed = &["parentheses are needed here: `f(...)`"];
    check_error("puts(true ? \"#{[f 1]}\" : 2)", "1:17", needed);
    check_error("puts(true ? 1 : \"#{[f 1]}\")", "1:21", needed);
    // Everything goes on after the string.
    check(
        "puts [1].map { |x| \"#{x}\" }, 2",
        "puts([1].map() {|x| <#{$x}> }, 2)",
    );
}

#[test]
fn errors_in_ternary() {
    let vars = "x = 1\nb = 2\nf = 3\n";
    let cases = [
        // There is no space.
        ("y = x ?1 : 2", "4:7 spaces are needed around `?` and `:`"),
        ("y = x? 1 : 2", "4:5 `x?` is a name together with `?`"),
        (
            "y = ready? 1 : 2",
            "4:5 `ready?` is a name together with `?`",
        ),
        ("ready? 1 : 2", "4:1 `ready?` is a name together with `?`"),
        (
            "puts ready? 1 : 2",
            "4:6 `ready?` is a name together with `?`",
        ),
        (
            "puts(b, ready? 1 : 2)",
            "4:9 `ready?` is a name together with `?`",
        ),
        (
            "puts [1].empty? 1 : 2",
            "4:10 `empty?` is a name together with `?`",
        ),
        ("y = x?1:2", "4:5 `x?` is a name together with `?`"),
        ("y = x?[1] : [2]", "4:5 `x?` is a name together with `?`"),
        ("y = x?-1 : 2", "4:5 `x?` is a name together with `?`"),
        ("y = x? -1 : 2", "4:5 `x?` is a name together with `?`"),
        ("y = x?:a : :b", "4:5 `x?` is a name together with `?`"),
        ("x?:a : :b", "4:1 `x?` is a name together with `?`"),
        ("puts x?:a : :b", "4:6 `x?` is a name together with `?`"),
        (
            "puts(b.ok?:a : :b)",
            "4:8 `ok?` is a name together with `?`",
        ),
        (
            "y = f(x)? 1 : 2",
            "4:9 spaces are needed around `?` and `:`",
        ),
        (
            "y = x[0]? 1 : 2",
            "4:9 spaces are needed around `?` and `:`",
        ),
        ("y = x ? 1:2", "4:10 spaces are needed around `?` and `:`"),
        ("y = x ? 1 :2", "4:11 spaces are needed around `?` and `:`"),
        ("y = x ? 1: 2", "4:10 spaces are needed around `?` and `:`"),
        ("y = x ? 1:b", "4:10 spaces are needed around `?` and `:`"),
        ("y = x ? b: 3", "4:10 spaces are needed around `?` and `:`"),
        ("y = x ? c: 3", "4:10 spaces are needed around `?` and `:`"),
        ("y = x ? b :c", "4:11 spaces are needed around `?` and `:`"),
        ("y = x ? c :d", "4:11 spaces are needed around `?` and `:`"),
        (
            "y = x ?.abs : 1",
            "4:7 `?.` is a call with a check for `nil`",
        ),
        (
            "puts(x ?.abs : 1)",
            "4:8 `?.` is a call with a check for `nil`",
        ),
        // The sign is on a new line.
        (
            "y = x ? b\n  : c",
            "5:3 the line has already ended, put `:` at the end of the previous",
        ),
        (
            "y = x ? b\n  :c",
            "5:3 the line has already ended, put `:` at the end of the previous",
        ),
        ("y = x\n  ? b : c", "5:3 put `?` on the same line"),
        // There is no second part.
        (
            "y = x ? b",
            "4:7 `:` and a second value are needed after `?`",
        ),
        (
            "y = x ? b\nputs 1",
            "4:7 `:` and a second value are needed after `?`",
        ),
        (
            "y = (x ? b)",
            "4:8 `:` and a second value are needed after `?`",
        ),
    ];
    for (code, expected) in cases {
        let message = error(&format!("{vars}{code}"));
        assert!(message.starts_with(expected), "{code}\n{message}");
        assert!(message.contains("`a ? b :"), "{code}\n{message}");
    }
    for (code, expected) in [
        (
            "x ? add 1, 2 : 3",
            "4:5 parentheses are needed here: `add(...)`",
        ),
        (
            "x ? add :ok : 3",
            "4:5 parentheses are needed here: `add(...)`",
        ),
        (
            "x ? 1 : add 2",
            "4:9 parentheses are needed here: `add(...)`",
        ),
        (
            "x ? b.include? 1 : 2",
            "4:5 parentheses are needed here: `b.include?(...)`",
        ),
        ("x ? 1 : 2 : 3", "4:11 unexpected `:`"),
        ("x ? 1 : 2 = 3", "4:1 a value cannot be assigned"),
        ("x ? 1 + raise b : 2", "4:9 `raise` is a separate statement"),
        ("x ? : 2", "4:5 unexpected `:`"),
    ] {
        let message = error(&format!("{vars}{code}"));
        assert!(message.starts_with(expected), "{code}\n{message}");
    }
}

#[test]
fn private_on_its_own_line() {
    for word in ["class", "struct"] {
        let source = format!(
            "{word} A\n  a : Int\n  def f\n  end\n  private\n  b : Int = 1\n  def g\n  end\n  X = 1\n  private\n  private def h\n  end\n  def self.k\n  end\n  private\nend"
        );
        let tree = source.replace("\n  end\n", " {  }\n");
        let tree = ["f", "g", "h", "k"].iter().fold(tree, |tree, name| {
            tree.replace(&format!("{name} {{"), &format!("{name}() {{"))
        });
        check(&source, &tree);
    }
    // Everything below the line has the modifier, except `def self.`.
    let source =
        "class A\n  a : Int\n  private\n  b : Int\n  def g\n  end\n  def self.k\n  end\nend";
    let body = parse(source).unwrap();
    let ExprKind::Class(class) = &body[0].kind else {
        panic!("{:?}", body[0]);
    };
    let line = Some(class.privates[0]);
    let fields: Vec<_> = class.fields.iter().map(|f| f.mark).collect();
    assert_eq!(fields, [None, line.map(|span| (Mark::Private, span))]);
    let methods: Vec<_> = class.methods.iter().map(|m| m.private).collect();
    assert_eq!(methods, [line, None]);
    // Fields with such names stay fields, and the one-line form does not get in the way of the new
    // one.
    check(
        "class A\n  public : Int\n  protected : Int\n  private\n  private : Int\nend",
        "class A\n  public : Int\n  protected : Int\n  private\n  private : Int\nend",
    );
}

#[test]
fn errors_near_a_private_line() {
    let open = "keyword. Everything above the `private` line is open";
    let only = "`private` is only allowed in a class or a struct";
    let cases = [
        (
            "class A\n  private\n  writable name : String\nend",
            "3:3 the field is already `private`".to_string(),
        ),
        (
            "class A\n  public\nend",
            format!("2:3 there is no `public` {open}"),
        ),
        (
            "class A\n  private\n  protected\n  a : Int\nend",
            format!("3:3 there is no `protected` {open}"),
        ),
        (
            "class A\n  public def f\n  end\nend",
            format!("2:3 there is no `public` {open}"),
        ),
        (
            "class A\n  private :name\nend",
            "2:11 a name is not written after `private`".into(),
        ),
        ("module A\n  private\nend", format!("2:3 {only}")),
        ("enum A\n  ok\n  private\nend", format!("3:3 {only}")),
        (
            "error A\n  private\nend",
            "2:3 `error` fields cannot have `private`".into(),
        ),
        (
            "class A\n  private\n  writable\nend",
            "3:3 a field is needed after `writable`".into(),
        ),
        (
            "class A\n  private\n  a : Int\n  a : Int\nend",
            "4:3 field `a` already exists".into(),
        ),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(&expected), "{message}");
    }
}

#[test]
fn setters() {
    check(
        "class A\n  def email=(value : String)\n  end\nend",
        "class A\n  def email=(value : String) {  }\nend",
    );
    assert_eq!(
        error("def email=(value : String)\nend"),
        "1:5 setter `email=` is only allowed in a class"
    );
    assert!(error("class A\n  def ok?=(v : Int)\n  end\nend").starts_with("2:7 a setter name"));
}

/// A program with a method, the fields are below it.
fn method(body: &str) -> String {
    format!(
        "class A\n  def f(name : Int)\n    {body}\n  end\n  private count : Int = 0\n  name : Int\nend"
    )
}

/// The tree of the body of this method.
fn method_tree(body: &str) -> String {
    let tree = show(&parse(&method(body)).unwrap());
    let tree = tree.split_once("def f(name : Int) { ").unwrap().1;
    tree.strip_suffix(" }\nend").unwrap().to_string()
}

#[test]
fn field_is_not_a_variable() {
    assert_eq!(method_tree("count = 1\ncount"), "count = 1; count");
    assert_eq!(
        method_tree("count = 1 if name > 10"),
        "if ($name > 10) { count = 1 }"
    );
    assert_eq!(
        method_tree("[1].each { |n| count = n }\ncount"),
        "[1].each() {|n| count = $n }; count"
    );
    assert!(
        error(&method("other = 1 if name > 10")).starts_with("3:5 `other` is not visible anywhere")
    );
    assert_eq!(
        error(&method("count -1")),
        "3:11 unclear minus, write `count - 1` or `count(-1)`"
    );
    // After the class it is an ordinary name again.
    let source = method("count") + "\ncount = 1\ncount";
    assert!(show(&parse(&source).unwrap()).ends_with("count = 1; $count"));
}

#[test]
fn finds_fields_after_any_code() {
    let bodies = [
        "return if name > 1",
        "x = if name > 1 then 1 else 2 end",
        "x = [1, 2].size if name > 1\n",
        "loop do\n  break if name > 1\nend",
        "f(if: 1, end: 2)",
        "g(\n  other: 1\n)",
        "while true\n  for n in 1..2\n    n if true\n  end\nend",
        "h = ->() { if true then 1 end }",
        "\"#{if true then 1 end}\"",
        "[1].each { |n| if n > 1 then n end }",
        "total : Int = 0",
    ];
    for body in bodies {
        let code = format!("x = 1\n{body}\ncount = 5\ncount");
        assert!(method_tree(&code).ends_with("count = 5; count"), "{body}");
    }
}

#[test]
fn taken_field_names() {
    let cases = [
        ("count : Int = 0", "3:5 `count` is a field"),
        ("for count in 1..2\nend", "3:9 `count` is a field"),
        ("[1].each { |count| 1 }", "3:17 `count` is a field"),
        ("g = ->(count : Int) { 1 }", "3:12 `count` is a field"),
        ("name = 1", "3:5 `name` is a parameter here"),
        ("name += 1", "3:5 `name` is a parameter here"),
        ("self = 1", "3:5 a value cannot be assigned"),
    ];
    for (body, expected) in cases {
        let message = error(&method(body));
        assert!(message.starts_with(expected), "{message}");
    }
    assert!(error(&method("name = 1")).ends_with("as `self.name`"));
}

#[test]
fn method_with_the_name_of_a_closed_variable() {
    let body = "if true\n      v = 1\n    end\n    v";
    assert!(error(&method(body)).contains("is created inside `if`"));
    let class = method(body).replace(
        "  name : Int\n",
        "  name : Int\n  def v : Int\n    1\n  end\n",
    );
    parse(&class).unwrap();
}

#[test]
fn method_of_an_ancestor_with_the_name_of_a_closed_variable() {
    let dog = "class Dog < Animal
  def f
    if true
      voice = 1
    end
    puts voice
  end
end
";
    let method = "  def voice : String\n    \"\"\n  end\n";
    let gone = "6:10 `voice` is created inside `if`";
    parse(&format!("{dog}class Animal\n{method}end")).unwrap();
    parse(&format!(
        "{dog}class Animal < Base\nend\nclass Base\n{method}end"
    ))
    .unwrap();
    for others in [
        String::new(),
        "class Animal\nend".into(),
        format!("class Animal\n  private{method}end"),
        format!("class Cat\n{method}end"),
        // In a circle: this does not hang here, the translation to IR will report the error.
        "class Animal < Dog\nend".into(),
        "class Animal < Animal\nend".into(),
    ] {
        assert!(error(&format!("{dog}{others}")).starts_with(gone));
    }
    // A read directly in the file has nothing to do with classes.
    let source = format!("class Animal\n{method}end\nif true\n  voice = 1\nend\nputs voice");
    assert!(error(&source).contains("is created inside `if`"));
}

// Inheritance

#[test]
fn parent_of_a_class() {
    let body = parse(&example("inheritance")).unwrap();
    let parents = body.iter().filter_map(|e| match &e.kind {
        ExprKind::Class(class) => {
            let parent = class.parent.as_ref().map(|parent| parent.path.join("::"));
            Some((class.name.as_str(), parent))
        }
        _ => None,
    });
    let expected = [
        ("Animal", None),
        ("Dog", Some("Animal".to_string())),
        ("Puppy", Some("Dog".to_string())),
    ];
    assert_eq!(parents.collect::<Vec<_>>(), expected);
}

#[test]
fn wrong_parent() {
    let cases = [
        (
            "class Dog <\nend",
            "1:12 expected parent name, found end of line",
        ),
        (
            "class Dog < animal\nend",
            "1:13 the name of a parent starts with a capital letter: `class Dog < Animal`",
        ),
        (
            "class Dog < Animal, Walker\nend",
            "1:19 a class can only have one parent",
        ),
        ("class Dog < Animal puts 1\nend", "1:20 expected new line"),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn super_is_a_call() {
    let cases = [
        ("super", "super"),
        ("super()", "super()"),
        ("super(x.strip)", "super($x.strip())"),
        ("super x.strip", "super($x.strip())"),
        ("super x, by: 2", "super($x, by: 2)"),
        ("super [1]", "super([1])"),
        ("super[1]", "super[1]"),
        ("super.strip", "super.strip()"),
        ("super\n  .strip", "super.strip()"),
        ("super - 1", "(super - 1)"),
        ("super(-1)", "super((-1))"),
        ("\"#{super}!\"", "<#{super} \"!\">"),
        ("return super if x", "if $x { return super }"),
        ("super if x", "if $x { super }"),
        ("puts super", "puts(super)"),
        ("super || x", "(super || $x)"),
    ];
    for (source, expected) in cases {
        check_locals(source, expected);
    }
}

#[test]
fn super_with_a_block() {
    let block = error("super { |n| puts n }");
    let message = "`super` with a block needs parentheses: `super(...) { ... }`";
    assert_eq!(block, format!("1:7 {message}"));
    assert_eq!(error("super do |n|\nend"), format!("1:7 {message}"));
    let (plain, with_block) = (show(&parse("f() { |n| 1 }").unwrap()), "f()");
    let tail = plain.strip_prefix(with_block).unwrap();
    check("super() { |n| 1 }", &format!("super(){tail}"));
    check("super(2) do |n|\n  1\nend", &format!("super(2){tail}"));
    check("super 2 do |n|\n  1\nend", &format!("super(2){tail}"));
    check(
        "super(&f)",
        &show(&parse("f(&f)").unwrap()).replacen('f', "super", 1),
    );
}

#[test]
fn wrong_super() {
    assert_eq!(
        error("super -1"),
        "1:7 unclear minus, write `super - 1` or `super(-1)`"
    );
    for source in ["super = 5", "super += 5", "super() = 5"] {
        assert_eq!(error(source), "1:1 a value cannot be assigned here");
    }
    assert_eq!(
        error("puts super 1"),
        "1:6 parentheses are needed here: `super(...)`"
    );
}

#[test]
fn field_below_super_with_trailing_if() {
    check(
        "class A < B\n  def f\n    x = 1\n    super if x\n  end\n  x : Int\nend",
        "class A < B\n  x : Int\n  def f() { x = 1; if x { super } }\nend",
    );
}

#[test]
fn parent_from_a_module() {
    check(
        "class Client < Http::Client\nend",
        "class Client < Http::Client\nend",
    );
    assert!(error("class A < Http::\nend").starts_with("1:17 expected parent name"));
    assert!(error("class A < Http::client\nend").starts_with("1:17 the name of a parent starts"));
}

// Modules

#[test]
fn module_of_the_example() {
    let body = parse(&example("modules")).unwrap();
    let ExprKind::Module(shop) = &body[0].kind else {
        panic!("{:?}", body[0]);
    };
    assert_eq!(shop.name, "Shop");
    let [currency, format, item] = shop.body.as_slice() else {
        panic!("{:?}", shop.body);
    };
    assert_eq!(expr(currency), "CURRENCY = <\"UAH\">");
    assert!(matches!(&format.kind, ExprKind::Def(def) if def.name == "format"));
    let ExprKind::Class(item) = &item.kind else {
        panic!("{item:?}");
    };
    assert_eq!(item.name, "Item");
    assert_eq!((item.fields.len(), item.methods.len()), (2, 2));
}

#[test]
fn module_inside_a_module() {
    check(
        "module A\n  module B\n    X : Int = 1\n  end\n  struct C\n  end\nend\nmodule D\nend",
        "module A\n  module B\n    X : Int = 1\n  end\n  struct C\n  end\nend; module D\nend",
    );
}

#[test]
fn errors_in_modules() {
    let only = "directly in a module there can only be `def`, constants, classes, structs, actors, mixins, `enum`, `error`, `type`, `config`, `shared`, `macro`, `decorator` and modules";
    let cases = [
        (
            "module shop\nend",
            "1:8 the name of a module starts with a capital letter",
        ),
        ("module\nend", "1:7 expected module name"),
        (
            "module Shop::Cart\nend",
            "1:12 the name here cannot have `::`, write `module Cart` inside `module Shop`",
        ),
        ("module A\n  puts 1\nend", &format!("2:3 {only}")),
        ("module A\n  x = 5\nend", &format!("2:3 {only}")),
        ("module A\n  name : String\nend", &format!("2:3 {only}")),
        ("module A\n  if a\n  end\nend", &format!("2:3 {only}")),
        ("if a\n  module Shop\n  end\nend", "2:3 `module` inside"),
        ("def f\n  module Shop\n  end\nend", "2:3 `module` inside"),
        ("while a\n  module Shop\n  end\nend", "2:3 `module` inside"),
        ("f { module Shop\n  end }", "1:5 `module` inside"),
        ("f = ->() { module Shop\n  end }", "1:12 `module` inside"),
        ("x = module Shop\nend", "1:5 `module` inside"),
        ("puts 1\nmodule A\n  X = 1\n", "2:1 missing `end`"),
        ("module A\n  def f\n  end\n", "1:1 missing `end`"),
        (
            "module A\n  def f\n    def g\n    end\n  end\nend",
            "3:5 `def` inside",
        ),
        (
            "module A\n  X = f { def g\n  end }\nend",
            "2:11 `def` inside",
        ),
        (
            "module A\n  private def f\n  end\nend",
            "2:3 `private` is only allowed in a class",
        ),
        (
            "module A\n  MAX += 5\nend",
            "2:3 constant `MAX` cannot be changed",
        ),
        ("module A\n  def email=(v : Int)\n  end\nend", "2:7 setter"),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn names_through_colons() {
    check("puts Shop::Cart::MAX", "puts(Shop::Cart::MAX)");
    assert_eq!(
        error("Shop::format(50)"),
        "1:7 a call is written with a dot: `Shop.format`"
    );
    assert_eq!(
        error("Shop.CURRENCY"),
        "1:6 a name with a capital letter is taken with `::`: `Shop::CURRENCY`"
    );
    assert_eq!(
        error("puts Shop::Cart.MAX"),
        "1:17 a name with a capital letter is taken with `::`: `Shop::Cart::MAX`"
    );
    assert_eq!(
        error("Shop::MAX = 6"),
        "1:1 constant `Shop::MAX` cannot be created or changed from outside"
    );
}

#[test]
fn def_self() {
    check(
        "class User\n  private def self.create(name : String, age : Int = 1) : User raises Invalid\n  end\n  def self.b\n  end\nend",
        "class User\n  private def self.create(name : String, age : Int = 1) : User raises Invalid {  }\n  def self.b() {  }\nend",
    );
    let cases = [
        (
            "class A\n  def self\n  end\nend",
            "2:11 expected dot and method name",
        ),
        (
            "class A\n  def self.\n  end\nend",
            "2:12 expected method name",
        ),
        (
            "module A\n  def self.format\n  end\nend",
            "2:7 `self.` is not needed in a module, write `def format`",
        ),
        (
            "def self.format\nend",
            "1:5 `def self.` is only allowed in a class or a struct",
        ),
        // A parameter with the name of a field: `self` in the advice would not help here.
        (
            "class A\n  name : Int\n  def self.f(name : Int)\n    name = 1\n  end\nend",
            "4:5 `name` is a parameter here, it cannot be changed. Create a variable",
        ),
        // After `def self.` an ordinary method is read as before.
        (
            "class A\n  x : Int\n  def self.f\n  end\n  def g(x : Int)\n    x = 1\n  end\nend",
            "6:5 `x` is a parameter here, it cannot be changed. Write the field as `self.x`",
        ),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
}

#[test]
fn block_parameter_with_the_name_of_a_field_in_def_self() {
    for (body, expected) in [
        (
            "[1].each { |name| puts name }",
            "4:17 `name` is a field, choose another name for the block parameter",
        ),
        (
            "->(name : Int) { name }",
            "4:8 `name` is a field, choose another name for the lambda parameter",
        ),
    ] {
        let source = format!("class A\n  name : String\n  def self.f\n    {body}\n  end\nend");
        assert_eq!(error(&source), expected);
    }
}

#[test]
fn constants_and_types_in_a_class() {
    check(
        "class A\n  MAX = 5\n  class Item\n    price : Int\n    def f\n      price = 1\n      x = 2\n    end\n  end\n  RATE : Float = 2\n  struct Size\n    w : Int\n  end\n  def g\n    x = 1\n    x\n    price = 3\n    price\n  end\n  x : Int\nend",
        "class A\n  x : Int\n  def g() { x = 1; x; price = 3; $price }\n  MAX = 5\n  class Item\n    price : Int\n    def f() { price = 1; x = 2 }\n  end\n  RATE : Float = 2\n  struct Size\n    w : Int\n  end\nend",
    );
    let module = "a module is only allowed directly in a file and in another module";
    let private = "`private` is only allowed on a field and `def`";
    let cases = [
        ("module Shop\n  end", format!("2:3 {module}")),
        ("private MAX = 5", format!("2:3 {private}")),
        ("private class Item\n  end", format!("2:3 {private}")),
        (
            "writable MAX = 5",
            "2:3 `writable` is only allowed on a field".into(),
        ),
        ("MAX += 5", "2:3 constant `MAX` cannot be changed".into()),
    ];
    for (line, expected) in cases {
        for word in ["class", "struct"] {
            assert_eq!(error(&format!("{word} A\n  {line}\nend")), expected);
        }
    }
    let path = "::`, write `class Item` inside `module Shop`";
    let message = error("class Shop::Item\nend");
    assert!(message.starts_with("1:11 ") && message.ends_with(path));
}

#[test]
fn function_of_a_module_with_the_name_of_a_closed_variable() {
    let read = "if true\n      v = 1\n    end\n    puts v";
    let function = format!("  def f\n    {read}\n  end\n");
    let v = "  def v : Int\n    1\n  end\n";
    let class = format!("  class A\n  {function}  end\n");
    for good in [
        format!("module Shop\n{function}{v}end"),
        format!("module Shop\n  module Cart\n{function}  end\n{v}end"),
        format!("module Shop\n{class}{v}end"),
        format!("module Shop\n{function}end\ndef v\nend"),
        format!(
            "class A\n{}{}end",
            function.replace("def ", "def self."),
            v.replace("def ", "def self.")
        ),
        format!("class A < Shop::B\n{function}end\nmodule Shop\n  class B\n{v}  end\nend"),
    ] {
        if let Err(errors) = parse(&good) {
            panic!("{}", errors[0].render(&Sources::one("test", &good)));
        }
    }
    for bad in [
        format!("module Shop\n{function}end"),
        format!("module Shop\n{function}end\nmodule Bank\n{v}end"),
        // The methods of the outer class are not visible to the nested one.
        format!("class Order\n{class}{v}end"),
    ] {
        assert!(error(&bad).contains("is created inside `if`"), "{bad}");
    }
}

// Structs

#[test]
fn struct_with_fields_and_an_operator() {
    let body = parse(&example("classes")).unwrap();
    let ExprKind::Class(point) = &body[1].kind else {
        panic!("{:?}", body[1]);
    };
    assert_eq!((point.kind, &*point.name), (ClassKind::Struct, "Point"));
    let fields: Vec<&str> = point.fields.iter().map(|f| f.name.as_str()).collect();
    let methods: Vec<&str> = point.methods.iter().map(|m| m.def.name.as_str()).collect();
    assert_eq!((fields, methods), (vec!["x", "y"], vec!["+"]));
    check(
        "struct A\n  private a : Int = 0\n  def a=(v : Int)\n    a = v\n  end\nend",
        "struct A\n  private a : Int = 0\n  def a=(v : Int) { a = $v }\nend",
    );
}

#[test]
fn errors_in_structs() {
    let cases = [
        (
            "struct point\nend",
            "1:8 the name of a struct starts with a capital letter",
        ),
        (
            "struct Point < Base\nend",
            "1:14 `struct` has no inheritance",
        ),
        (
            "struct A\n  lazy total : Int = 5\nend",
            "2:3 `struct` cannot have `lazy`",
        ),
        (
            "struct A\n  private lazy total : Int = 5\nend",
            "2:11 `struct` cannot have `lazy`",
        ),
        ("if a\n  struct Point\n  end\nend", "2:3 `struct` inside"),
        ("def f\n  struct Point\n  end\nend", "2:3 `struct` inside"),
        ("x = struct Point\nend", "1:5 `struct` inside"),
        ("puts 1\nstruct A\n  x : Int\n", "2:1 missing `end`"),
        (
            "struct A\n  5\nend",
            "2:3 directly in a struct there can only be fields, `def`, `include`, constants",
        ),
        (
            "struct A\n  def f\n    def g\n    end\n  end\nend",
            "3:5 `def` inside",
        ),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
    // `lazy` stays an ordinary name.
    check("struct A\n  lazy : Int\nend", "struct A\n  lazy : Int\nend");
}

// `lazy` fields

#[test]
fn lazy_fields() {
    // Ordinary and `private`; inside a class
    check(
        "class A
  lazy total : Int = items.map { |i| i.price }.sum
  private lazy size : Int = 5
end",
        "class A
  lazy total : Int = items.map() {|i| $i.price() }.sum()
  private lazy size : Int = 5
end",
    );
    // A field with the name `lazy`
    for source in [
        "class A\n  lazy : Bool = true\nend",
        "class A\n  private lazy : Bool = true\nend",
        "class A\n  lazy lazy : Bool = true\nend",
        "class A\n  lazy private : Bool = true\nend",
        "error A\n  lazy : Bool\nend",
    ] {
        check(source, source);
    }
}

#[test]
fn lazy_below_private_line() {
    let body = parse("class A\n  private\n  lazy total : Int = 5\nend").unwrap();
    let ExprKind::Class(class) = &body[0].kind else {
        panic!("it is not a class");
    };
    let field = &class.fields[0];
    assert!(field.lazy);
    assert_eq!(field.mark, Some((Mark::Private, class.privates[0])));
}

#[test]
fn lazy_value_on_several_lines() {
    let source = "class A
  lazy user : String = begin
    find(7)
  rescue NotFound
    \"guest\"
  end
  lazy total : Int =
    a +
    b
  size : Int = 1
end";
    let body = parse(source).unwrap();
    let ExprKind::Class(class) = &body[0].kind else {
        panic!("it is not a class");
    };
    let fields: Vec<_> = class.fields.iter().map(|f| (&*f.name, f.lazy)).collect();
    assert_eq!(fields, [("user", true), ("total", true), ("size", false)]);
    let value = class.fields[0].default.as_ref().unwrap();
    assert!(matches!(value.kind, ExprKind::Begin(_)));
    assert!(source[..value.span.end].ends_with("  end"));
}

/// The name of a `lazy` field is known to a method above it too.
#[test]
fn lazy_name_above_its_line() {
    let source = "class A\n  def f\n    total = 5\n  end\n  lazy total : Int = 1\nend";
    check(
        source,
        "class A\n  lazy total : Int = 1\n  def f() { total = 5 }\nend",
    );
}

#[test]
fn errors_in_lazy_fields() {
    let only_read = "`lazy` cannot be `writable`: such a field is only read from outside";
    let private_first = "`private` comes first: `private lazy total : Int = 5`";
    let only_field = "`lazy` is only allowed on a field";
    let in_error = "`error` fields cannot have `lazy`: values are given in `new`";
    let cases = [
        // No value or no type
        (
            "class A\n  lazy total : Int\nend",
            "2:8",
            "a `lazy` field needs a value: `lazy total : Int = ...`",
        ),
        (
            "class A\n  lazy total = 5\nend",
            "2:8",
            "a field needs a type, for example `lazy total : Int = 0`",
        ),
        (
            "class A\n  lazy\nend",
            "2:3",
            "a field with a value is needed after `lazy`: `lazy total : Int = 5`",
        ),
        // Other modifiers
        (
            "class A\n  writable lazy total : Int = 5\nend",
            "2:12",
            only_read,
        ),
        (
            "class A\n  lazy writable total : Int = 5\nend",
            "2:8",
            only_read,
        ),
        (
            "class A\n  lazy private total : Int = 5\nend",
            "2:8",
            private_first,
        ),
        (
            "class A\n  lazy lazy total : Int = 5\nend",
            "2:8",
            "there is already a modifier: `lazy`",
        ),
        // Not a field
        (
            "class A\n  lazy def total : Int\n  end\nend",
            "2:3",
            only_field,
        ),
        ("class A\n  lazy MAX = 5\nend", "2:3", only_field),
        ("class A\n  lazy class Item\n  end\nend", "2:3", only_field),
        ("class A\n  lazy error Gone\nend", "2:3", only_field),
        (
            "class A\n  private lazy def f\n  end\nend",
            "2:11",
            only_field,
        ),
        // `error` and a module
        ("error A\n  lazy total : Int = 5\nend", "2:3", in_error),
        (
            "module A\n  lazy total : Int = 5\nend",
            "2:3",
            "`lazy` is only allowed on a class field",
        ),
        (
            "lazy total : Int = 5",
            "1:1",
            "`lazy` is only allowed on a class field",
        ),
    ];
    for (source, place, message) in cases {
        assert_eq!(error(source), format!("{place} {message}"), "{source}");
    }
}

#[test]
fn operators_in_def() {
    for op in ["+", "-", "*", "/", "%", "==", "<=>", "[]", "[]=", "<<"] {
        for word in ["class", "struct"] {
            let source =
                format!("{word} A\n  def {op}(a : Int) : Int\n    a\n  end\n  x : Int\nend");
            let tree = format!("{word} A\n  x : Int\n  def {op}(a : Int) : Int {{ $a }}\nend");
            check(&source, &tree);
        }
    }
    check(
        "struct A\n  def - : A\n  end\nend",
        "struct A\n  def -() : A {  }\nend",
    );
}

#[test]
fn wrong_operators_in_def() {
    let cases = [
        (
            "[ ](i : Int) : Int",
            "2:7 write this operator without spaces: `[]`",
        ),
        (
            "[] =(i : Int)",
            "2:10 write this operator without spaces: `[]=`",
        ),
        ("+ (a : A) : A", "2:9 expected new line"),
        ("&&(a : A) : Bool", "2:7 operator `&&` cannot be defined"),
        ("+%(a : A) : A", "2:7 operator `+%` cannot be defined"),
        ("|(a : A) : A", "2:7 operator `|` cannot be defined"),
        ("&(a : A) : A", "2:7 operator `&` cannot be defined"),
        (">>(n : Int) : A", "2:7 operator `>>` cannot be defined"),
        ("~ : A", "2:7 operator `~` cannot be defined"),
        ("!(a : A) : A", "2:7 operator `!` cannot be defined"),
        (
            "!=(a : A) : Bool",
            "2:7 `!=` is not defined, it comes from `==`",
        ),
        (
            "<(a : A) : Bool",
            "2:7 `<` is not defined, it comes from `<=>`",
        ),
        (
            ">=(a : A) : Bool",
            "2:7 `>=` is not defined, it comes from `<=>`",
        ),
        ("(a : A)", "2:7 expected function name"),
    ];
    for (def, expected) in cases {
        let message = error(&format!("struct A\n  def {def}\n  end\nend"));
        assert!(message.starts_with(expected), "{message}");
    }
    assert_eq!(
        error("def +(other : Int) : Int\nend"),
        "1:5 operators are only allowed in `class` and `struct`"
    );
}

#[track_caller]
fn check_errors(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{source}\n{message}");
    }
}

/// Like `check_errors`, but this is a pattern in `case`: it starts at `2:6`.
#[track_caller]
fn pattern_errors(cases: &[(&str, &str)]) {
    for (pattern, expected) in cases {
        let message = error(&format!("case v\n  in {pattern} then 1\nend"));
        assert!(message.starts_with(expected), "{pattern}\n{message}");
    }
}

// `enum`

#[test]
fn enum_of_the_example() {
    let body = parse(&example("enums")).unwrap();
    assert_eq!(
        expr(&body[0]),
        "enum Payment\n  pending\n  paid(sum : Int)\n  failed(reason : String)\nend"
    );
}

#[test]
fn enum_in_other_bodies() {
    check(
        "module A\n  enum B\n    error\n    test\n    key\n  end\nend",
        "module A\n  enum B\n    error\n    test\n    key\n  end\nend",
    );
    check(
        "class A\n  enum B\n    ok\n  end\nend",
        "class A\n  enum B\n    ok\n  end\nend",
    );
    check(
        "struct A\n  enum B\n    ok(\n      a : Int,\n      b : Array(B)?,\n    )\n  end\nend",
        "struct A\n  enum B\n    ok(a : Int, b : Array(B)?)\n  end\nend",
    );
}

#[test]
fn errors_in_enums() {
    check_errors(&[
        (
            "enum status\n  ok\nend",
            "1:6 the name of an `enum` starts with a capital",
        ),
        ("enum\n  ok\nend", "1:5 expected `enum` name"),
        (
            "enum Status\n  Ok\nend",
            "2:3 the name of a variant starts with a small",
        ),
        (
            "enum Status\n  Ok(a : Int)\nend",
            "2:3 the name of a variant starts",
        ),
        ("enum Status\n  ok?\nend", "2:3 a variant name cannot have"),
        (
            "enum Shop::Status\n  ok\nend",
            "1:10 the name here cannot have `::`, write `enum Status` inside `module Shop`",
        ),
        ("enum Status\nend", "1:1 `enum Status` needs at least one"),
        (
            "enum Status\n  ok\n  ok\nend",
            "3:3 variant `ok` already exists",
        ),
        (
            "x = Payment::pending",
            "1:14 a call is written with a dot: `Payment.pending`",
        ),
        ("enum A\n  MAX = 5\nend", "2:3 a variant is needed here"),
        ("enum A\n  private ok\nend", "2:3 a variant is needed here"),
        ("enum A\n  ok error\nend", "2:3 a variant is needed here"),
        ("if a\n  enum B\n    ok\n  end\nend", "2:3 `enum` inside"),
        ("def f\n  enum B\n    ok\n  end\nend", "2:3 `enum` inside"),
        ("x = enum B\n  ok\nend", "1:5 `enum` inside"),
        (
            "case a\n  in 0\n    enum B\n      ok\n    end\nend",
            "3:5 `enum` inside",
        ),
        (
            "case a\n  in 0\n    class B\n    end\nend",
            "3:5 `class` inside",
        ),
        (
            "case a\n  in 0\n    module B\n    end\nend",
            "3:5 `module` inside",
        ),
        ("puts 1\nenum A\n  ok\n", "2:1 missing `end`"),
        ("class A\n  private enum B\n  ok\nend\nend", "2:3 `private`"),
        (
            "enum A\n  paid(sum)\nend",
            "2:8 a type is needed, for example `sum : Int`",
        ),
        (
            "enum A\n  ok()\nend",
            "2:3 write a variant without data without parentheses: `ok`",
        ),
        ("enum A\n  paid(sum : Int = 0)\nend", "2:18 variant data"),
        (
            "enum A\n  run(&block)\nend",
            "2:7 a variant cannot store a block",
        ),
        (
            "enum A\n  pair(a : Int, a : Int)\nend",
            "2:17 `a` already exists in this variant",
        ),
        (
            "p = :paid(100)",
            "1:5 write a variant with data with the name of its `enum`, for example `Payment.paid(100)`",
        ),
        ("p = :paid(1", "1:5 write a variant with data"),
    ]);
}

// Branches

#[test]
fn branches_of_the_example() {
    let body = parse(&example("matching")).unwrap();
    let ExprKind::Def(size) = &body[7].kind else {
        panic!("{:?}", body[7]);
    };
    assert_eq!(size.name, "size");
    assert_eq!(
        show(&size.body),
        "case params in 0 { <\"empty\"> } \
         in $x if ($x < 10) { left = (10 - $x); <\"few, \" #{$left} \" more to ten\"> } \
         in _ { <\"many\"> }"
    );
}

#[test]
fn patterns() {
    check(
        "case v\n  in :dot(Shop::Point(x: -1, y:)) then y\nend",
        "case v in :dot(Shop::Point(x: (-1), y: $y)) { $y }",
    );
    check(
        "case v\n  in 1.5 then 1\n  in \"a\"\n  in true then 2\n  in nil then 3\n  in _ : A::B then 4\n  \
         in d : Dog then d\nend",
        "case v in 1.5 { 1 } in <\"a\"> {  } in true { 2 } in nil { 3 } in _ : A::B { 4 } \
         in $d : Dog { $d }",
    );
    check(
        "def f(a : Int, b : Int, &c : Int -> Int)\n  in _,\n    _ then 1\nend",
        "def f(a : Int, b : Int, &c : fn(Int) -> [Int]) { case params in _, _ { 1 } }",
    );
    check(
        "case v\n  in P(\n    x: 0,\n    y:\n  ) then y\nend",
        "case v in P(x: 0, y: $y) { $y }",
    );
}

#[test]
fn several_patterns_and_ranges() {
    check(
        "def f(a : Int, b : Symbol) : Int\n  in 1 | 3..5, :ok | :error then 1\nend",
        "def f(a : Int, b : Symbol) : Int { case params in (1 | (3..5)), (:ok | :error) { 1 } }",
    );
    check(
        "case v\n  in :pair(:empty | :dot(_), Point(x: 0 | 1)) then 1\nend",
        "case v in :pair((:empty | :dot(_)), Point(x: (0 | 1))) { 1 }",
    );
    check(
        "case v\n  in :ok |\n    :done then 1\n  in _ : A | nil | -1...-0 then 2\nend",
        "case v in (:ok | :done) { 1 } in (_ : A | nil | ((-1)...(-0))) { 2 }",
    );
    check(
        "case v\n  in 10.. then 1\n  in 5... if ready then 2\n  in 3..\n    3\n  in :a(1.., 2.. | nil) then 4\nend",
        "case v in (10..) { 1 } in (5...) if ready { 2 } in (3..) { 3 } in :a((1..), ((2..) | nil)) { 4 }",
    );
}

#[test]
fn names_next_to_a_pipe() {
    for (pattern, column) in [
        ("0 | n", 10),
        ("n | 0", 6),
        (":paid(sum) | :pending", 12),
        (":pending | :paid(sum)", 23),
        ("Point(x:) | nil", 12),
        ("d : Dog | nil", 6),
        (":a(0 | n, 1)", 13),
    ] {
        let message = error(&format!("case v\n  in {pattern} then 1\nend"));
        let expected = format!("2:{column} a pattern with `|` cannot have new names");
        assert!(message.starts_with(&expected), "{pattern}\n{message}");
        assert!(
            message.contains("`_` or separate `in` branches"),
            "{message}"
        );
    }
}

#[test]
fn branch_without_a_start() {
    check(
        "case v\n  in ..5 then 1\n  in ...0 | 10.. then 2\n  in :paid(..-1) then 3\nend",
        "case v in (..5) { 1 } in ((...0) | (10..)) { 2 } in :paid((..(-1))) { 3 }",
    );
}

#[test]
fn wrong_bounds_in_a_branch() {
    pattern_errors(&[
        ("1.5..3", "2:6 range bounds in a branch are integers"),
        ("1..2.5", "2:9 range bounds"),
        ("1..-2.5", "2:9 range bounds"),
        ("\"a\"..\"z\"", "2:6 range bounds"),
        ("0..MAX", "2:9 range bounds"),
        ("1..n", "2:9 range bounds"),
        ("n..1", "2:6 range bounds"),
        ("..MAX", "2:8 range bounds"),
        ("..2.5", "2:8 range bounds"),
        ("..", "2:6 the end of the range is needed after `..`"),
        ("...", "2:6 the end of the range is needed after `..`"),
        ("..5..6", "2:9 expected `then` or new line"),
        ("1..2..3", "2:10 expected `then` or new line"),
    ]);
}

/// Nodes do not grow: their size decides how much stack nested code takes.
#[test]
fn size_of_nodes() {
    assert_eq!(size_of::<Expr>(), 112);
    assert_eq!(size_of::<Pattern>(), 128);
    assert_eq!(size_of::<Arg>(), 136);
    assert_eq!(size_of::<Param>(), 264);
    assert_eq!(size_of::<BlockArg>(), 32);
}

#[test]
fn case_is_a_value() {
    check(
        "text = case status\n  in :ok then 1\n  in :error then 2\nend\nputs text",
        "text = case status in :ok { 1 } in :error { 2 }; puts($text)",
    );
    check(
        "case v\n  in x then puts x if x > 0\nend",
        "case v in $x { if ($x > 0) { puts($x) } }",
    );
    check(
        "case v\n  in 0\n    case 1\n      in 1 then 2\n    end\n  in 3 then 4\nend",
        "case v in 0 { case 1 in 1 { 2 } } in 3 { 4 }",
    );
}

#[test]
fn errors_in_patterns() {
    pattern_errors(&[
        ("then 5", "2:6 expected pattern"),
        ("\"a#{x}\"", "2:6 a string after `in` cannot have `#{}`"),
        (
            "Payment.paid(sum)",
            "2:6 the name of the `enum` is not written in a branch: `:paid(sum)`",
        ),
        (
            "Payment.pending",
            "2:6 the name of the `enum` is not written in a branch: `:pending`",
        ),
        (
            ":pending()",
            "2:14 write a variant without data without parentheses: `:pending`",
        ),
        ("Point()", "2:11 name at least one field"),
        ("Point(n, x: 5)", "2:15 "),
        ("Point(0, 5)", "2:15 fields need names"),
        (
            "Point(x: 0, x: 1)",
            "2:18 field `x` is already used in this branch",
        ),
        (":paid(sum: 5)", "2:12 variant data goes in order"),
        (":pair(a, a)", "2:15 `a` is already used in this branch"),
        ("P(a:, b: a)", "2:15 `a` is already used in this branch"),
        ("d: Dog", "2:7 a space is needed before the type: `d : Dog`"),
        ("d : 5", "2:10 expected class name"),
        ("0, 1", "2:7 `case` has one value"),
        ("ok?", "2:6 a variable name"),
        ("n + 1", "2:8 expected `then` or new line"),
        ("f(1)", "2:7 expected `then` or new line"),
        ("0 \"zero\"", "2:8 expected `then` or new line"),
    ]);
    for part in [":a(", ":a(0 | ", "P(x: "] {
        let deep = format!("case v\n  in {} then 1\nend", part.repeat(100_000));
        assert!(error(&deep).contains("code nested too deep"));
    }
}

#[test]
fn errors_in_case() {
    check_errors(&[
        (
            "case\n  in 0 then 1\nend",
            "1:5 expected value after `case`",
        ),
        (
            "case a, b\n  in 0 then 1\nend",
            "1:7 `case` can only have one",
        ),
        ("case a\nend", "2:1 expected `in` branch"),
        ("case a\n  puts 1\nend", "2:3 expected `in` branch"),
        (
            "case a\n  in 0 then 1\n  else 2\nend",
            "3:3 there is no `else` here, write `in _` for all other values",
        ),
        ("x = 1\ncase x\n  in 0 then 1\n", "2:1 missing `end`"),
        ("x = 1\ncase x\n", "2:1 missing `end`"),
    ]);
}

#[test]
fn errors_in_branches_of_def() {
    check_errors(&[
        (
            "def report(a : Int, b : Int)\n  in :ok then 1\nend",
            "2:6 a branch needs one pattern for each parameter: parameters: 2, patterns: 1",
        ),
        (
            "def f(a : Int, b : Int)\n  in a, a then 1\nend",
            "2:9 `a` is already used in this",
        ),
        (
            "def f : Int\n  in _ then 1\nend",
            "2:3 there are no parameters",
        ),
        (
            "def f(&b : Int -> Int)\n  in _ then 1\nend",
            "2:3 there are no parameters",
        ),
        (
            "def f(n : Int)\n  in 0 then 1\n  else 2\nend",
            "3:3 there is no `else` here",
        ),
    ]);
    for (source, place) in [
        ("def f(n : Int)\n  puts n\n  in 0 then 1\nend", "3:3"),
        ("f = ->(n : Int) do\n  in 0 then 1\nend", "2:3"),
        ("f = ->(n : Int) { in 0 then 1 }", "1:19"),
        ("f(1) { |n| in 0 then 1 }", "1:12"),
        ("if a\n  in 0 then 1\nend", "2:3"),
        ("while a\n  in 0 then 1\nend", "2:3"),
        ("in 0 then 1", "1:1"),
    ] {
        let message = error(source);
        let expected = format!("{place} `in` branches are only allowed in `case`");
        assert!(message.starts_with(&expected), "{source}\n{message}");
    }
}

#[test]
fn names_of_a_branch_are_seen_only_inside() {
    let message = "`sum` is created inside the `in` branch and is not visible here";
    let source = "case p\n  in :paid(sum) then puts sum\nend\nputs sum";
    assert!(error(source).starts_with(&format!("4:6 {message}")));
    let source = "case p\n  in 0\n    sum = 1\n  in _ then sum\nend";
    assert!(error(source).starts_with(&format!("4:13 {message}")));
    check(
        "def sum : Int\n  1\nend\ncase p\n  in sum then sum\nend\nsum",
        "def sum() : Int { 1 }; case p in $sum { $sum }; sum",
    );
}

#[test]
fn name_of_a_field_in_a_branch() {
    for pattern in ["name", "Point(name:)", ":failed(name)", "name : Dog"] {
        for def in ["def f", "def self.f"] {
            let source = format!(
                "class A\n  name : Int\n  {def}(x : Int)\n    case x\n      in {pattern} then 1\n    end\n  end\nend"
            );
            let column = 10 + pattern.find("name").unwrap();
            let expected =
                format!("5:{column} `name` is a field, choose another name for the variable");
            assert_eq!(error(&source), expected);
        }
    }
}

const EXAMPLES: [&str; 61] = [
    "actors",
    "hello",
    "variables",
    "functions",
    "control_flow",
    "unless",
    "blocks",
    "borrow",
    "lambdas",
    "fields",
    "classes",
    "inheritance",
    "modules",
    "kernel",
    "matching",
    "enums",
    "nil",
    "collections",
    "errors",
    "error_groups",
    "short_forms",
    "ruby_syntax",
    "ruby_operators",
    "strings",
    "numbers",
    "structs",
    "struct_of_one",
    "type_names",
    "arrays",
    "script",
    "tests",
    "test_setup",
    "stub",
    "test_helpers",
    "factories",
    "doc_examples",
    "generics",
    "type_arguments",
    "mixins",
    "comparable",
    "enumerable",
    "extensions",
    "decorators",
    "contracts",
    "constructors",
    "actor_restarts",
    "single_actors",
    "memoized",
    "macros",
    "auditable",
    "json",
    "config",
    "parallel_map",
    "shared_table",
    "supervisor",
    "on_error",
    "futures",
    "actor_timeouts",
    "actor_stop",
    "keyed_actors",
    "timers",
];

fn example(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    fs::read_to_string(dir.join(format!("{name}.dzg"))).unwrap()
}

/// The tree is next to it in `trees`. To update: `UPDATE_TREES=1 cargo test`.
#[test]
fn trees_of_examples() {
    for name in EXAMPLES {
        let source = example(name);
        let body = parse(&source)
            .unwrap_or_else(|e| panic!("{}", e[0].render(&Sources::one(name, &source))));
        let tree: String = body.iter().map(|e| expr(e) + "\n").collect();
        let path: PathBuf = [
            env!("CARGO_MANIFEST_DIR"),
            "tests/trees",
            &format!("{name}.txt"),
        ]
        .iter()
        .collect();
        if std::env::var_os("UPDATE_TREES").is_some() {
            fs::write(&path, &tree).unwrap();
        }
        assert_eq!(tree, fs::read_to_string(&path).unwrap(), "{name}");
    }
}

/// A program cut at any place gives a tree or an error, not a crash.
#[test]
fn cut_examples_do_not_crash() {
    for name in EXAMPLES {
        let source = example(name);
        for token in lex(&source).tokens {
            for cut in [&source[..token.span.start], &source[token.span.start..]] {
                if let Err(errors) = parse(cut) {
                    errors[0].render(&Sources::one(name, cut));
                }
            }
        }
    }
}

/// The same in the middle of a word, a string or a number.
#[test]
fn examples_cut_inside_a_token_do_not_crash() {
    for name in EXAMPLES {
        let source = example(name);
        for token in lex(&source).tokens {
            let middle = token.span.start + (token.span.end - token.span.start) / 2;
            if middle == token.span.start || !source.is_char_boundary(middle) {
                continue;
            }
            for cut in [&source[..middle], &source[middle..]] {
                if let Err(errors) = parse(cut) {
                    errors[0].render(&Sources::one(name, cut));
                }
            }
        }
    }
}

#[test]
fn error_declarations() {
    check("error Timeout\nend", "error Timeout\nend");
    check(
        "module Shop\n  error Timeout\n  end\nend\nclass A\n  error Timeout\n    id : Int\n  end\nend\nstruct B\n  error Timeout\n  end\nend",
        "module Shop\n  error Timeout\n  end\nend; class A\n  error Timeout\n    id : Int\n  end\nend; struct B\n  error Timeout\n  end\nend",
    );
    check_errors(&[
        ("error A\n  private code : Int\nend", "2:3 `error` fields"),
        ("error A\n  writable code : Int\nend", "2:3 `error` fields"),
        (
            "error A\n  def text : String\n  end\nend",
            "2:3 `error` can only have fields",
        ),
        (
            "error A\n  LIMIT = 5\nend",
            "2:3 `error` can only have fields",
        ),
        ("error A\n  puts 1\nend", "2:3 `error` can only have fields"),
        (
            "error A\n  error B\n  end\nend",
            "2:3 `error` can only have fields",
        ),
        ("error Failed(T)\nend", "1:13 "),
        ("error Shop::Failed\nend", "1:11 "),
        ("def f\n  error Timeout\n  end\nend", "2:3 `error` inside"),
        ("if a\n  error Timeout\n  end\nend", "2:3 `error` inside"),
        ("while a\n  error Timeout\n  end\nend", "2:3 `error` inside"),
        ("a do\n  error Timeout\n  end\nend", "2:3 `error` inside"),
        ("puts 1\nerror A\n  id : Int\n", "2:1 missing `end`"),
    ]);
}

#[test]
fn parent_of_an_error() {
    check(
        "error Timeout < Http::Failed\n  seconds : Int\nend",
        "error Timeout < Http::Failed\n  seconds : Int\nend",
    );
    // The first `end` is of the error, the second one is of the module.
    check(
        "module Http\n  error Timeout < Failed\n  end\nend\nputs 1",
        "module Http\n  error Timeout < Failed\n  end\nend; puts(1)",
    );
    check_errors(&[
        ("error Timeout <\nend", "1:16 "),
        ("error Timeout <", "1:16 "),
        (
            "error Timeout < A, B\nend",
            "1:18 an error can only have one parent",
        ),
        (
            "error Timeout < A(Int)\nend",
            "1:18 an error has no types in parentheses",
        ),
        ("error Timeout < failed\nend", "1:17 the name of a parent"),
        ("error timeout < Failed\nend", "1:7 the name of an error"),
        ("error Timeout < Failed\nputs 1", "2:1 `error` can only"),
        ("error Timeout < Failed\n", "1:1 missing `end`"),
    ]);
}

#[test]
fn error_is_an_ordinary_name() {
    for source in [
        "error = 5",
        "error(1)",
        ":error",
        "log.error \"no\"",
        "error NotFound.new",
        "error X, 1",
        "limit = 1\nerror limit < 2",
        "def error(text : String)\nend\nerror \"no\"",
        "class A\n  error : String\nend",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
    }
}

#[test]
fn raise_is_a_command() {
    check(
        "id = 1\nraise NotFound.new(id: id) if id > 2",
        "id = 1; if ($id > 2) { raise NotFound.new(id: $id) }",
    );
    parse("case 0\nin 0 then raise Invalid.new(field: \"n\")\nin _ then 1\nend").unwrap();
    check_errors(&[
        ("begin\n  f()\nrescue e : Error\n  raise\nend", "4:3 "),
        ("e = 1\nx = raise e", "2:5 `raise` is a separate statement"),
        ("e = 1\nf(raise e)", "2:3 `raise` is a separate statement"),
        ("e = 1\n1 + raise e", "2:5 `raise` is a separate statement"),
        (
            "e = 1\nx ??= raise e",
            "2:7 `raise` is a separate statement",
        ),
        (
            "e = 1\nx = a ?? raise e rescue 5",
            "2:18 what is raised in a line cannot be caught",
        ),
        ("x = a ?? raise", "1:10 an error is needed after `raise`"),
        ("x = a ?? raise \"no\"", "1:16 only an error can be raised"),
        ("raise NotFound, \"no\"", "1:15 "),
        ("e = 1\nraise e rescue 5", "2:9 "),
    ]);
    assert!(error("begin\n  f()\nrescue e : Error\n  raise\nend").contains("`raise e`"));
    assert!(error("raise NotFound, \"no\"").contains("NotFound.new(message: ...)"));
}

#[test]
fn raise_after_coalesce() {
    check(
        "user = find(1) ?? raise NotFound.new(id: 1)",
        "user = (find(1) ?? raise NotFound.new(id: 1))",
    );
    check("f(a ?? raise NotFound, 2)", "f((a ?? raise NotFound), 2)");
    check(
        "e = 1\na || b ?? raise e || c\na ?? b ??\n  raise e if c",
        "e = 1; (a || (b ?? raise ($e || c))); if c { ((a ?? b) ?? raise $e) }",
    );
    // A call without parentheses is allowed in the same places as without `raise`.
    check("x = a ?? raise make 1, 2", "x = (a ?? raise make(1, 2))");
    assert!(error("f(a ?? raise make 1, 2)").contains("parentheses are needed here: `make(...)`"));
}

#[test]
fn raise_after_logic() {
    check(
        "e = 1\nok || raise e\nx = a && raise NotFound.new(id: 1)\nok || raise e if ready",
        "e = 1; (ok || raise $e); x = (a && raise NotFound.new(id: 1)); if ready { (ok || raise $e) }",
    );
    check("f(a || raise A, 2)", "f((a || raise A), 2)");
    check("a ||\n  raise make 1, 2", "(a || raise make(1, 2))");
    check("(a && raise A) || b", "((a && raise A) || b)");
    // `??` takes everything, as before.
    check("a ?? raise b || c", "(a ?? raise (b || c))");
}

#[test]
fn raise_in_a_ternary() {
    check("a ? 1 : raise A", "(a ? 1 : raise A)");
    check("a ? raise A : 1", "(a ? raise A : 1)");
    check(
        "a ?\n  raise A.new(id: 1) :\n  b || c",
        "(a ? raise A.new(id: 1) : (b || c))",
    );
    check("a ? 1 : raise A if b", "if b { (a ? 1 : raise A) }");
}

#[test]
fn operator_after_raise_needs_parentheses() {
    for (source, place) in [
        ("a && raise(e) || b", "1:15"),
        ("a || raise e ? 1 : 2", "1:14"),
        ("a ? b : raise e && c", "1:17"),
        ("a ? raise e || c : b", "1:13"),
        ("f(a && raise(e) || b)", "1:17"),
        // Operators in parentheses and a block do not count, nor do the names `if:` and `.end`.
        ("a || raise f(b || c) && d", "1:22"),
        ("a || raise b.map { |x| x || 1 } && c", "1:33"),
        ("a || raise f(if: 1) || c", "1:21"),
        ("a || raise b.end || c", "1:18"),
    ] {
        check_error(source, place, &["parentheses", "`(a && raise e) || b`"]);
    }
    for source in [
        "a || raise f(b || c)",
        "a || raise (b ? c : d)",
        "a || raise \"#{b || c}\".x",
        "a || raise b.map { |x| x || 1 }",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
    }
}

#[test]
fn wrong_raise_after_logic() {
    check_errors(&[
        ("a || raise", "1:6 an error is needed after `raise`"),
        ("a ? raise : 1", "1:5 an error is needed after `raise`"),
        ("a && raise \"no\"", "1:12 only an error can be raised"),
        (
            "a || raise e rescue 5",
            "1:14 what is raised in a line cannot be caught",
        ),
        (
            "a ? 1 : raise e rescue 5",
            "1:17 what is raised in a line cannot be caught",
        ),
        (
            "a ? raise e",
            "1:3 `:` and a second value are needed after `?`",
        ),
        (
            "a ? raise make 1 : 2",
            "1:11 parentheses are needed here: `make(...)`",
        ),
    ]);
}

#[test]
fn raise_of_a_string() {
    let text = error("raise \"no connection\"");
    assert!(text.contains("1:7"), "{text}");
    assert!(text.contains("panic") && text.contains("`error`"), "{text}");
}

#[test]
fn begin_with_all_parts() {
    check(
        "x = begin\n  f()\nrescue NotFound\n  1\nrescue e : Http::Timeout\n  e\nfinally\n  g()\nend",
        "x = begin { f() } rescue NotFound { 1 } rescue $e : Http::Timeout { $e } finally { g() }",
    );
    check(
        "begin\n  1\nrescue NotFound, Http::Timeout\n  2\nrescue e : NotFound,\n    Timeout\n  e\nend",
        "begin { 1 } rescue NotFound, Http::Timeout { 2 } rescue $e : NotFound, Timeout { $e }",
    );
    check("x = begin f() end", "x = begin { f() }");
    check("puts begin\n  5\nend", "puts(begin { 5 })");
}

#[test]
fn errors_in_begin() {
    let begin = |rest: &str| format!("begin\n  f()\n{rest}\nend");
    for (rest, place, part) in [
        ("finally\n  1\nrescue NotFound", "5:1", "`rescue`"),
        ("finally\n  1\nfinally\n  2", "5:1", "`finally`"),
        ("rescue\n  1", "3:", "`rescue Error`"),
        ("rescue e\n  1", "3:", "`rescue e : Error`"),
        ("rescue NotFound => e\n  1", "3:", "`rescue e : NotFound`"),
        (
            "rescue NotFound, Timeout => e\n  1",
            "3:26 ",
            "`rescue e : NotFound, Timeout`",
        ),
        (
            "rescue a : NotFound, b : Timeout\n  1",
            "3:22 ",
            "`rescue a : NotFound, Timeout`",
        ),
        (
            "rescue NotFound, e : Timeout\n  1",
            "3:18 ",
            "`rescue e : NotFound, Timeout`",
        ),
        ("rescue NotFound,\n  1", "4:3 ", "error name"),
        ("rescue _ : NotFound\n  1", "3:", "`rescue NotFound`"),
        ("rescue _ : A, B\n  1", "3:", "`rescue A, B`"),
        ("rescue NotFound\n  1\nelse\n  2", "5:1", "`else`"),
    ] {
        let text = error(&begin(rest));
        assert!(text.starts_with(place), "{rest}\n{text}");
        assert!(text.contains(part), "{rest}\n{text}");
    }
    check_errors(&[
        ("x = begin\n  f()\n", "1:5 missing `end`"),
        ("x = begin\n  f()\nrescue A\n  1\n", "1:5 missing `end`"),
    ]);
    let deep = "begin\n".repeat(100_000);
    assert!(parse(&deep).is_err());
}

#[test]
fn handlers_without_begin() {
    let whole = |source: &str| {
        let body = parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
        body.iter().map(expr).collect::<Vec<_>>().join("; ")
    };
    assert_eq!(
        whole("users.map do |id|\n  find(id)\nrescue NotFound\n  1\nend"),
        "users.map() {|id| begin { find($id) } rescue NotFound { 1 } }",
    );
    let lambda = whole("f = ->(id : Int) do\n  find(id)\nrescue NotFound\n  1\nend");
    assert!(
        lambda.contains("begin { find($id) } rescue NotFound { 1 }"),
        "{lambda}"
    );
    let branches = whole("def f(n : Int)\nin 0 then 1\nin m then m\nrescue NotFound\n  2\nend");
    assert!(
        branches.contains("begin {") && branches.contains("} rescue NotFound { 2 }"),
        "{branches}"
    );
    let braces = error("f { |id|\n  g(id)\nrescue NotFound\n  1\n}");
    assert!(braces.starts_with("3:1 "), "{braces}");
    assert!(
        braces.contains("do ... end") && braces.contains("`begin`"),
        "{braces}"
    );
    for word in ["rescue NotFound", "finally"] {
        for (start, end) in [
            ("if a", "end"),
            ("while a", "end"),
            ("for x in a", "end"),
            ("x = 1", ""),
            ("case 1\nin 1", "end"),
        ] {
            let line = start.lines().count() + 2;
            let text = error(&format!("{start}\n  g()\n{word}\n  1\n{end}"));
            assert!(text.starts_with(&format!("{line}:1 ")), "{start}\n{text}");
            assert!(text.contains("`begin`"), "{start}\n{text}");
        }
    }
}

/// Variables are only visible in their own part.
#[test]
fn variables_of_begin_parts() {
    check(
        "e = 0\nbegin\n  1\nrescue e : A\n  e\nend\ne",
        "e = 0; begin { 1 } rescue $e : A { $e }; $e",
    );
    check_errors(&[
        ("begin\n  name = 1\nrescue A\n  name\nend", "4:3 `name` "),
        ("begin\n  name = 1\nfinally\n  name\nend", "4:3 `name` "),
        ("begin\n  name = 1\nend\nname", "4:1 `name` "),
        (
            "begin\n  1\nrescue e : A\n  e\nfinally\n  e\nend",
            "6:3 `e` ",
        ),
        ("begin\n  1\nrescue e : A\n  e\nend\ne", "6:1 `e` "),
        (
            "def load(id : Int)\n  name = id\nrescue A\n  id\nfinally\n  puts id\n  puts name\nend",
            "7:8 `name` ",
        ),
    ]);
}

// `*`

#[test]
fn rest_parameter() {
    check(
        "def log(level : Symbol, *parts : String, mark : String = \"-\", &block : String -> nil)\nend",
        "def log(level : Symbol, *parts : String, mark : String = <\"-\">, &block : fn(String) -> [nil]) {  }",
    );
    check("def f(*a)\nend", "def f(*a) {  }");
    check(
        "class A\n  def self.f(*_ : Int)\n  end\nend",
        "class A\n  def self.f(*_ : Int) {  }\nend",
    );
    // Inside it is an ordinary variable.
    check(
        "def f(*a : Int)\n  a - 1\nend",
        "def f(*a : Int) { ($a - 1) }",
    );
}

#[test]
fn wrong_rest_parameter() {
    let only_def = "`*` is only allowed on a parameter of `def`,";
    for (source, expected) in [
        (
            "def f(*a : Int, *b : Int)\nend",
            "1:17 a parameter with `*` already exists: `*a`".to_string(),
        ),
        (
            "def f(*a : Int = 1)\nend",
            "1:16 `*a` cannot have a default value: without arguments it is an empty array".into(),
        ),
        ("def f(*)\nend", "1:8 a parameter name is needed".into()),
        (
            "def f(a : Int, *, b : Int)\nend",
            "1:17 a parameter name is needed".into(),
        ),
        ("def f(**a)\nend", "1:7 there is no `**` operator".into()),
        (
            "def f(*a : Int, a : Int)\nend",
            "1:17 parameter `a` already exists".into(),
        ),
        (
            "def f(&b : nil -> nil, *a : Int)\nend",
            "1:24 the parameter with `&` must be last".into(),
        ),
        (
            "->(*a) { a }",
            format!("1:4 {only_def} a lambda cannot have it"),
        ),
        (
            "items.each { |*a| puts a }",
            format!("1:15 {only_def} a block cannot have it"),
        ),
        (
            "enum P\n  paid(*sums : Int)\nend",
            format!("2:8 {only_def} a variant cannot have it"),
        ),
    ] {
        assert_eq!(error(source), expected, "{source}");
    }
}

#[test]
fn splat_in_a_call() {
    for (source, expected) in [
        (
            "log(:info, *a, \"and\", *b, mark: \"*\", &show)",
            "log(:info, *a, <\"and\">, *b, mark: <\"*\">) &show",
        ),
        ("x = 1\nfoo *x", "x = 1; (foo * $x)"),
        ("x = 1\nfoo * x", "x = 1; (foo * $x)"),
        ("x = 1\nfoo 1, *x", "x = 1; foo(1, *$x)"),
        (
            "f(*items.map { |n| n + 1 })",
            "f(*items.map() {|n| ($n + 1) })",
        ),
        ("f(*(1..3))", "f(*(1..3))"),
        ("f(*a ? b : c)", "f(*(a ? b : c))"),
        ("f(*load)", "f(*load)"),
        ("f(\n  *a,\n  *b\n)", "f(*a, *b)"),
        ("a.f(*b)", "a.f(*b)"),
        ("a?.f(*b)", "{a?.f(*b)}"),
        ("f(2 *x)", "f((2 * x))"),
    ] {
        check(source, expected);
    }
}

#[test]
fn wrong_splat() {
    for (source, expected) in [
        (
            "log(mark: \"*\", *items)",
            "1:16 a positional argument after a named one is not allowed",
        ),
        ("f(*)", "1:3 a collection is needed after `*`: `*items`"),
        ("f(**a)", "1:3 there is no `**` operator"),
        ("f(&b, *a)", "1:3 the argument with `&` must be last"),
        ("[*]", "1:2 a collection is needed after `*`: `*items`"),
        ("(*a, 1)", "1:2 unexpected `*`"),
        ("{*a => 1}", "1:2 unexpected `*`"),
        ("1 + *a", "1:5 unexpected `*`"),
        ("x = *a", "1:5 write a new array in brackets: `[*a]`"),
        (
            "x = *a, *b",
            "1:5 write a new array in brackets: `[*a, *b]`",
        ),
        ("items[*a]", "1:7 unexpected `*`"),
    ] {
        assert_eq!(error(source), expected, "{source}");
    }
}

#[test]
fn splat_in_a_list() {
    check("[*a, 1]", "[*a, 1]");
    check("[0, *a.b, *[1]]", "[0, *a.b(), *[1]]");
    check("Set[*a, 1]", "set[*a, 1]");
    check("[*1..3]", "[*(1..3)]");
    check("[\n  *a,\n  *b,\n]", "[*a, *b]");
}

#[test]
fn place_of_a_splat_and_a_label() {
    let source = "f(1, *items.map(g), size: 2)";
    let body = parse(source).unwrap();
    let ExprKind::Call { args, .. } = &body[0].kind else {
        panic!("it is a call");
    };
    let span = args[1].value.span;
    assert_eq!(&source[span.start..span.end], "*items.map(g)");
    let span = args[2].name.as_ref().unwrap().span();
    assert_eq!(&source[span.start..span.end], "size");
}

// Tests

#[test]
fn test_next_to_code() {
    check(
        "def add(a : Int, b : Int) : Int\n  a + b\nend\n\ntest \"adds\" do\n  \
         assert add(2, 3) == 5\nend",
        "def add(a : Int, b : Int) : Int { ($a + $b) }; \
         test \"adds\" { assert (add(2, 3) == 5) }",
    );
    check("test \"a\" do\nend", "test \"a\" {  }");
    check("test \"a\" do 1 end", "test \"a\" { 1 }");
    // Variables of the file and of the test do not mix.
    check(
        "x = 1\ntest \"a\" do\n  x\n  y = 2\nend\nx\ny",
        "x = 1; test \"a\" { x; y = 2 }; $x; y",
    );
    check(
        "test \"a\" do\n  f\nrescue NotFound\n  1\nfinally\n  2\nend",
        "test \"a\" { begin { f } rescue NotFound { 1 } finally { 2 } }",
    );
}

#[test]
fn place_of_a_test() {
    let source = "puts 1\ntest \"sum\" do\n  assert true\nend\nputs 2";
    let body = parse(source).unwrap();
    let ExprKind::Test(test) = &body[1].kind else {
        panic!("a test is needed");
    };
    let text = |span: dzyga_syntax::Span| &source[span.start..span.end];
    assert_eq!(text(test.name_span), "\"sum\"");
    assert_eq!(text(body[1].span), "test \"sum\" do\n  assert true\nend");
    assert_eq!(text(test.body[0].span), "assert true");
}

#[test]
fn test_only_in_the_file() {
    let message = "`test` is only allowed directly in a file";
    for (source, place) in [
        ("if a\n  test \"a\" do\n  end\nend", "2:3"),
        ("def f\n  test \"a\" do\n  end\nend", "2:3"),
        ("class A\n  test \"a\" do\n  end\nend", "2:3"),
        ("module A\n  test \"a\" do\n  end\nend", "2:3"),
        ("items.each do |n|\n  test \"a\" do\n  end\nend", "2:3"),
        ("test \"b\" do\n  test \"a\" do\n  end\nend", "2:3"),
    ] {
        assert_eq!(error(source), format!("{place} {message}"), "{source}");
    }
}

#[test]
fn wrong_test_name() {
    check_error("n = 1\ntest \"total #{n}\" do\nend", "2:6", &["`#{}`"]);
    check_error("test \"\" do\nend", "1:6", &["empty"]);
    check_error("test Account do\nend", "1:6", &["name in quotes"]);
}

#[test]
fn test_without_do_or_end() {
    check_error("test \"a\"", "1:9", &["`do`"]);
    check_error("test \"a\"\nputs 1", "1:9", &["`do`"]);
    check_error("test \"a\" { assert true }", "1:10", &["`do`"]);
    let lost = "missing `end` for `test`";
    check_error("puts 1\ntest \"a\" do\n  assert true\n", "2:1", &[lost]);
    check_error("test \"a\" do |n|\nend", "1:13", &["parameters"]);
}

#[test]
fn nested_groups() {
    check(
        "describe Account do\n  context \"empty account\" do\n    it \"does not withdraw\" do\n    \
         end\n  end\nend",
        "group Account { group \"empty account\" { it \"does not withdraw\" {  } } }",
    );
    check(
        "describe \"login\" do\n  let a : Int = 1\n  let b = load 5\n  before do\n    c = a\n  \
         end\n  after do\n    c\n  end\n  it \"x\" do\n    b\n  end\n  \
         describe Shop::Cart do\n  end\nend",
        "group \"login\" { let a : Int = 1; let b = load(5); before { c = a }; after { c }; \
         it \"x\" { b }; group Shop::Cart {  } }",
    );
    check("describe A do end", "group A {  }");
}

#[test]
fn other_code_in_a_group() {
    let list = [
        "`around`",
        "`it`",
        "`let`",
        "`before`",
        "`after`",
        "`describe`",
        "`context`",
    ];
    for code in [
        "x = 5",
        "puts 1",
        "def helper\nend",
        "test \"a\" do\nend",
        "5",
        "it = 1",
    ] {
        let source = format!("describe Account do\n  {code}\nend");
        check_error(&source, "2:3", &list);
    }
    let source = "describe Account do\n  test \"a\" do\n  end\nend";
    check_error(source, "2:3", &["with `it`"]);
}

#[test]
fn group_words_outside_a_group() {
    let inside = "is only allowed inside `describe`";
    let around = "is only allowed in `describe` and `test_setup`";
    for (source, word) in [
        ("before do\nend", "`before`"),
        ("after do\nend", "`after`"),
        ("before tag: :db do\nend", "`before`"),
        ("around do |example|\nend", "`around`"),
        ("around tag: :db do |example|\nend", "`around`"),
    ] {
        check_error(source, "1:1", &[word, around]);
    }
    let source = "before_worker do |number|\nend";
    check_error(
        source,
        "1:1",
        &["`before_worker` is only allowed in `test_setup`"],
    );
    for (source, word) in [
        ("it \"a\" do\nend", "`it`"),
        ("context \"a\" do\nend", "`context`"),
        ("let a = 1", "`let`"),
        ("let a : Int = 1", "`let`"),
    ] {
        check_error(source, "1:1", &[word, inside]);
    }
    check_error("test \"b\" do\n  it \"a\" do\n  end\nend", "2:3", &[inside]);
    let only = "`describe` is only allowed directly in a file";
    check_error("if a\n  describe A do\n  end\nend", "2:3", &[only]);
    check_error("describe \"a\"", "1:13", &["`do`"]);
    check_error(
        "describe A do\n  it \"a\" do\n  end\n",
        "1:1",
        &["missing `end`"],
    );
}

#[test]
fn group_words_as_ordinary_names() {
    check(
        "def describe(n : Int) : String\n  n.to_s\nend\nputs describe(5)\ndescribe 5",
        "def describe(n : Int) : String { $n.to_s() }; puts(describe(5)); describe(5)",
    );
    check(
        "it = 1\nlet = 2\nbefore = 3\nafter = 4\ncontext = 5\nit + let\nbefore [0]",
        "it = 1; let = 2; before = 3; after = 4; context = 5; ($it + $let); $before[0]",
    );
    let own = "def it(s : String, &block)\nend\ndef before(&block)\nend\n";
    let body = parse(&format!("{own}it \"a\" do\nend\nbefore do\nend")).unwrap();
    for (call, called) in body[2..].iter().zip(["it", "before"]) {
        let block = |b: &Option<BlockArg>| matches!(b, Some(BlockArg::Code(_)));
        assert!(
            matches!(&call.kind, ExprKind::Call { name, block: b, .. } if name == called && block(b))
        );
    }
    // A group wins over an own function, a line without `do` stays a call.
    check(
        "def describe(s)\nend\ndescribe \"a\" do\nend\ndescribe \"a\"",
        "def describe(s) {  }; group \"a\" {  }; describe(<\"a\">)",
    );
    check("a.describe \"x\"\nb.let", "a.describe(<\"x\">); b.let()");
}

#[test]
fn write_to_a_let() {
    for code in [
        "balance = 5",
        "balance += 1",
        "balance ??= 1",
        "balance : Int = 5",
        "balance, other = 1, 2",
        "balance = 5 if true",
    ] {
        let source =
            format!("describe A do\n  it \"a\" do\n    {code}\n  end\n  let balance = 100\nend");
        check_error(
            &source,
            "3:5",
            &["`balance`", "in a `context`", "let balance"],
        );
    }
    // The name of an outer group is taken in a nested one too, and after the group it is free.
    check_error(
        "describe A do\n  let n = 1\n  context \"b\" do\n    it \"a\" do\n      n = 2\n    \
         end\n  end\nend",
        "5:7",
        &["`n`"],
    );
    check(
        "describe A do\n  let n = 1\nend\nn = 2\ntest \"a\" do\n  n = 3\nend",
        "group A { let n = 1 }; n = 2; test \"a\" { n = 3 }",
    );
}

#[test]
fn wrong_let() {
    let twice = "describe A do\n  let balance = 100\n  let balance = 100\nend";
    check_error(twice, "3:7", &["`let balance`", "already exists"]);
    check(
        "describe A do\n  let n = 1\n  context \"b\" do\n    let n = 2\n  end\nend",
        "group A { let n = 1; group \"b\" { let n = 2 } }",
    );
    let empty = "describe A do\n  let balance\nend";
    check_error(empty, "2:3", &["needs a value", "let balance = ..."]);
    let typed = "describe A do\n  let balance : Int\nend";
    check_error(typed, "2:3", &["let balance : Int = ..."]);
    for name in ["empty?", "save!"] {
        let source = format!("describe A do\n  let {name} = 1\nend");
        check_error(&source, "2:7", &["`?` or `!`"]);
    }
    check_error("describe A do\n  let N = 1\nend", "2:7", &["small letter"]);
    check_error("describe A do\n  let a: Int = 1\nend", "2:8", &["space"]);
}

#[test]
fn name_of_a_let_is_taken() {
    for (code, place) in [
        ("items.each { |n| puts n }", "4:19"),
        ("items.each { |(a, n)| puts n }", "4:23"),
        ("f = ->(n) { n }", "4:12"),
        ("for n in items\nend", "4:9"),
        ("begin\nrescue n : Error\nend", "5:8"),
        ("case 5\nin n then 1\nend", "5:4"),
    ] {
        let source = format!("describe A do\n  let n = 1\n  it \"a\" do\n    {code}\n  end\nend");
        check_error(&source, place, &["`n` is a `let`", "choose another name"]);
    }
}

#[test]
fn repeated_test_name() {
    let source = "test \"adds\" do\nend\ntest \"adds\" do\nend";
    check_error(source, "3:6", &["`adds`", "already exists"]);
    let source = "describe A do\n  it \"a\" do\n  end\n  it \"a\" do\n  end\nend";
    check_error(source, "4:6", &["`a`", "already exists"]);
}

#[test]
fn same_test_name_in_different_groups() {
    check(
        "describe Cart do\n  it \"empty\" do\n  end\n  context \"b\" do\n    \
         it \"empty\" do\n    end\n  end\nend\ndescribe Order do\n  it \"empty\" do\n  \
         end\nend\ntest \"empty\" do\nend",
        "group Cart { it \"empty\" {  }; group \"b\" { it \"empty\" {  } } }; \
         group Order { it \"empty\" {  } }; test \"empty\" {  }",
    );
}

#[test]
fn stubs() {
    check(
        "test \"a\" do\n  sent = stub Http.get(url : String) : String\n    url\n  end\n  \
         stub A::B.go(*a : Int, &b : Int -> nil) raises Lost\n  rescue Lost\n    1\n  end\n  \
         sent\nend",
        "test \"a\" { sent = stub Http.get(url : String) : String { $url }; \
         stub A::B.go(*a : Int, &b : fn(Int) -> [nil]) raises Lost { begin {  } rescue Lost { 1 } }; \
         $sent }",
    );
    check(
        "describe A do\n  before do\n    stub B.go\n    end\n  end\n  around do |example|\n    \
         [1].each do |n|\n      stub B.go\n        n\n      end\n    end\n  end\nend",
        "group A { before { stub B.go() {  } }; \
         around |example| { [1].each() {|n| stub B.go() { $n } } } }",
    );
    // A parameter is only visible in the body.
    check(
        "test \"a\" do\n  stub B.go(n : Int)\n    n\n  end\n  n\nend",
        "test \"a\" { stub B.go(n : Int) { $n }; n }",
    );
}

#[test]
fn where_stubs_are_not_allowed() {
    let only = "`stub` is only allowed in a test, `before` and `around`";
    let code = "stub Http.get(url : String) : String\n\"a\"\nend";
    check_error(code, "1:1", &[only]);
    for (before, place, after) in [
        ("def f\n  ", "2:3", "\nend"),
        ("describe A do\n  after do\n    ", "3:5", "\n  end\nend"),
        (
            "test_setup do\n  before_worker do\n    ",
            "3:5",
            "\n  end\nend",
        ),
        ("test \"a\" do\n  f = ->() { ", "2:14", " }\nend"),
        ("test \"a\" do\n  stub A.b\n    ", "3:5", "\n  end\nend"),
        ("module A\n  def f\n    ", "3:5", "\n  end\nend"),
    ] {
        check_error(&format!("{before}{code}{after}"), place, &[only]);
    }
    let value = "its value can only go to a variable";
    check_error(
        &format!("describe A do\n  let a = {code}\nend"),
        "2:11",
        &[value],
    );
    check_error(
        &format!("test \"a\" do\n  puts({code})\nend"),
        "2:8",
        &[value],
    );
    check_error(
        &format!("test \"a\" do\n  puts {code}\nend"),
        "2:8",
        &[value],
    );
}

#[test]
fn errors_in_stubs() {
    for (code, place, word) in [
        (
            "stub A.b(n : Int = 1)\nend",
            "2:22",
            "cannot have default values",
        ),
        (
            "stub A.b forall T\nend",
            "2:12",
            "not supported yet: `stub` of a function with `forall`",
        ),
        (
            "a = 1\nstub a.b\nend",
            "3:8",
            "not supported yet: `stub` of an object method",
        ),
        ("stub A.b 1\nend", "2:12", "expected new line"),
        (
            "stub A.b\nin 1 then 2\nend",
            "3:1",
            "not supported yet: `in` branches of `stub`",
        ),
    ] {
        check_error(&format!("test \"a\" do\n  {code}\nend"), place, &[word]);
    }
    check_error(
        "test \"a\" do\n  stub A.b\n",
        "2:3",
        &["missing `end` for `stub`"],
    );
}

#[test]
fn stub_as_an_ordinary_name() {
    check(
        "stub = 1\nstub + 1\nstub(1)",
        "stub = 1; ($stub + 1); stub(1)",
    );
    check(
        "def stub(x : Int) : Int\n  x\nend\nstub(5)\nstub 5",
        "def stub(x : Int) : Int { $x }; stub(5); stub(5)",
    );
    // The own function gets the result of a call.
    check(
        "def stub(x : Int) : Int\n  x\nend\na = \"b\"\nstub a.size",
        "def stub(x : Int) : Int { $x }; a = <\"b\">; stub($a.size())",
    );
}

#[test]
fn options_of_tests_and_groups() {
    check(
        "test \"a\", tags: [:slow, :db] do\nend\n\
         describe Shop::Cart, serial: true, timeout: 60 do\n  \
         it \"b\", serial: false,\n    timeout: 0.5 do\n  end\n  \
         context \"c\", tags: [] do\n  end\nend",
        "test \"a\" tags:slow,db {  }; group Shop::Cart timeout:60 serial:true { \
         it \"b\" timeout:0.5 serial:false {  }; group \"c\" {  } }",
    );
    let known = "`tags:`, `timeout:` and `serial:`";
    for (options, column, word) in [
        ("tags: :db", 17, "array of symbols"),
        ("tags: [\"db\"]", 17, "array of symbols"),
        ("timeout: 0", 20, "more than zero"),
        ("timeout: 0.0", 20, "more than zero"),
        ("timeout: -1", 20, "more than zero"),
        ("timeout: LIMIT", 20, "more than zero"),
        ("timeout: 1.minute", 20, "more than zero"),
        ("serial: 1", 19, "`true` or `false`"),
        ("tag: [:db]", 11, known),
        ("5", 11, known),
        ("tags", 11, known),
        ("tags: [:a], tags: [:b]", 23, "twice"),
    ] {
        for (before, after, line) in [("test", "", 1), ("describe A do\n  it", "\nend", 2)] {
            let source = format!("{before} \"a\", {options} do\nend{after}");
            // `it` has two spaces before it and is two letters shorter.
            check_error(&source, &format!("{line}:{column}"), &[word]);
        }
        let source = format!("describe \"a\", {options} do\nend");
        check_error(&source, &format!("1:{}", column + 4), &[word]);
    }
}

#[test]
fn arounds_and_tags_of_hooks() {
    check(
        "describe A do\n  before tag: :db do\n    a = 1\n  end\n  after tag: :db do end\n  \
         around do |example|\n    example.run\n  end\n  \
         around tag: :slow do |e|\n    e.run\n  end\nend",
        "group A { before tag:db { a = 1 }; after tag:db {  }; \
         around |example| { $example.run() }; around tag:slow |e| { $e.run() } }",
    );
    for (hook, place, word) in [
        ("around do", "2:3", "`around do |example|`"),
        ("around do |a, b|", "2:15", "only one parameter"),
        ("before :db do", "2:10", "`before tag: :db do`"),
        ("before tag: [:db] do", "2:15", "`before tag: :db do`"),
        ("after tags: :db do", "2:9", "`after tag: :db do`"),
        ("after tag: :a, tag: :b do", "2:16", "one tag"),
        ("before do |x|", "2:13", "cannot have parameters"),
        ("around { |example|", "2:10", "`do`"),
    ] {
        check_error(
            &format!("describe A do\n  {hook}\n  end\nend"),
            place,
            &[word],
        );
    }
}

#[test]
fn test_setup() {
    check(
        "test_setup do\n  timeout 0.5\n  before_worker do |number|\n    puts number\n  end\n  \
         before_worker do\n  end\n  before do\n  end\n  after tag: :db do\n  end\n  \
         around do |example|\n    example.run\n  end\nend\ntest_setup do end",
        "test_setup { timeout 0.5; before_worker |number| { puts($number) }; before_worker {  }; \
         before {  }; after tag:db {  }; around |example| { $example.run() } }; test_setup {  }",
    );
    let list = [
        "`timeout`",
        "`before_worker`",
        "`before`",
        "`after`",
        "`around`",
    ];
    for code in [
        "puts 1",
        "let a = 1",
        "it \"a\" do\nend",
        "x = 1",
        "5",
        "before = 1",
        "def f\nend",
    ] {
        check_error(&format!("test_setup do\n  {code}\nend"), "2:3", &list);
    }
    for (code, place, word) in [
        ("order :random", "2:3", "not supported yet: `order`"),
        ("timeout LIMIT", "2:11", "more than zero"),
        ("timeout 0", "2:11", "more than zero"),
        ("timeout", "2:3", "`timeout 30`"),
        ("timeout 1\n  timeout 2", "3:3", "twice"),
        ("before_worker 5 do\n  end", "2:17", "no arguments"),
        ("before_worker tag: :db do\n  end", "2:17", "no arguments"),
        (
            "before_worker do |a, b|\n  end",
            "2:22",
            "only one parameter",
        ),
    ] {
        check_error(&format!("test_setup do\n  {code}\nend"), place, &[word]);
    }
    for source in [
        "if true\n  test_setup do\n  end\nend",
        "test \"a\" do\n  test_setup do\n  end\nend",
    ] {
        check_error(
            source,
            "2:3",
            &["`test_setup` is only allowed directly in a file"],
        );
    }
    let list = ["`it`", "`around`"];
    check_error("describe A do\n  test_setup do\n  end\nend", "2:3", &list);
    check_error("test_setup do", "1:1", &["`end`"]);
    check(
        "def test_setup(x)\nend\ntest_setup(1)\ntest_setup do\nend",
        "def test_setup(x) {  }; test_setup(1); test_setup() {||  }",
    );
}

#[test]
fn deep_groups() {
    let source = "describe \"a\" do\n".repeat(1000);
    assert!(error(&source).contains("code nested too deep"));
}

/// Tests cut at any place give a tree or an error, not a crash.
#[test]
fn cut_tests_do_not_crash() {
    let source = "test \"a\" do\n  assert (1 == 1) && f\nrescue A\n  assert(2)\nend\n\
                  describe A::B do\n  let a : Int = 1\n  before do\n    assert x rescue 1\n  \
                  end\n  context \"b\" do\n    it \"c\" do\n      a = stub 1\n      b = stub A::B.go(c : Int) : \
                  Int\n        c\n      end\n    end\n  \
                  end\nend\n";
    for token in lex(source).tokens {
        for cut in [&source[..token.span.start], &source[token.span.start..]] {
            if let Err(errors) = parse(cut) {
                errors[0].render(&Sources::one("test", cut));
            }
        }
    }
}

// `assert`

#[test]
fn assert_takes_the_whole_condition() {
    check("assert (a || b) && c", "assert ((a || b) && c)");
    check(
        "assert acc.withdraw(80) == 20",
        "assert (acc.withdraw(80) == 20)",
    );
    check("assert 1 == 2 if ready", "if ready { assert (1 == 2) }");
    check("assert find 5", "assert find(5)");
    check("assert -1 < 0", "assert ((-1) < 0)");
    check("assert !a", "assert (!a)");
    check("assert a ? b : c", "assert (a ? b : c)");
    check(
        "assert (load(5) rescue false)",
        "assert (load(5) rescue false)",
    );
    check(
        "begin\n  assert f\nrescue A\n  1\nend",
        "begin { assert f } rescue A { 1 }",
    );
    check("if a then assert b end", "if a { assert b }");
}

#[test]
fn assert_as_an_ordinary_name() {
    check(
        "assert = 1\nputs assert + 1\nassert [0]",
        "assert = 1; puts(($assert + 1)); $assert[0]",
    );
    check(
        "def assert(a)\nend\nassert(1 == 1)\nassert (1 == 1)",
        "def assert(a) {  }; assert((1 == 1)); assert (1 == 1)",
    );
    check("a.assert(1)\nb.assert 1", "a.assert(1); b.assert(1)");
}

#[test]
fn assert_with_a_tight_paren() {
    check_error("assert(1 == 1)", "1:1", &["`assert 1 == 1`"]);
    check_error("x = 1\nassert(\n  x\n)", "2:1", &["`assert x`"]);
    check_error("assert()", "1:1", &["`assert a == b`"]);
}

#[test]
fn wrong_assert() {
    let apart = "`assert` is a separate statement";
    check_error("x = assert 1 == 1", "1:5", &[apart]);
    check_error("puts(assert 1 == 1)", "1:6", &[apart]);
    check_error("puts assert 1", "1:6", &[apart]);
    check_error("puts \"#{assert 1}\"", "1:9", &[apart]);
    let text = "assert a == b, \"not equal\"";
    check_error(text, "1:14", &["`assert` only has a condition"]);
    check_error(
        "assert load(5) rescue false",
        "1:16",
        &["`assert (load(5) rescue false)`"],
    );
    check_error("assert a = 5", "1:10", &["`==`"]);
}

// Words from Ruby

/// The word that calls had before.
#[test]
fn try_from_old_code() {
    let text = "there is no `try` keyword, just remove it: an error goes further by itself. Call \
                your own function with this name with parentheses: `try(...)`";
    for (code, place) in [
        ("puts try find(1)", "1:6"),
        ("x = try find(1) rescue 0", "1:5"),
        ("a + (try b)", "1:6"),
        ("a + try b", "1:5"),
        ("a ? try b : c", "1:5"),
        ("a ? b : try c", "1:9"),
        ("\"#{try find(1)}\"", "1:4"),
        ("try items.each do |n|\n  puts n\nend", "1:1"),
        ("x = 1\nx += try f", "2:6"),
        ("return try f", "1:8"),
        ("assert try f == 1", "1:8"),
        ("puts [try f, 1]", "1:7"),
        ("a ?? try b", "1:6"),
        ("try f if a", "1:1"),
        ("1 if try f", "1:6"),
        ("f(*try load)", "1:4"),
        // How a value can start.
        ("x = try [1]", "1:5"),
        ("x = try -1", "1:5"),
        ("x = try (a)", "1:5"),
        ("x = try raise e", "1:5"),
        ("x = try begin\n  1\nend", "1:5"),
        ("x = try case n\nin 1 then 2\nend", "1:5"),
        ("x = try if a then 1 else 2 end", "1:5"),
        ("x = try super", "1:5"),
        ("x = try @a", "1:5"),
        ("x = try unless a then 1 else 2 end", "1:5"),
        // Methods that call a block.
        (
            "decorator d\n  around do |call|\n    try call.run\n  end\nend",
            "3:5",
        ),
        (
            "def f(&block : Int -> Int)\n  try block.call(1)\nend",
            "2:3",
        ),
        ("try f.await", "1:1"),
        (
            "describe A do\n  around do |example|\n    try example.run\n  end\nend",
            "3:5",
        ),
        // A macro that nobody calls, and a function with this name.
        ("macro m(x)\n  quote\n    try $x\n  end\nend", "3:5"),
        ("def try(x : Int) : Int\n  x\nend\ntry 5", "4:1"),
        ("# dynamic\nputs try title(7)", "2:6"),
    ] {
        assert_eq!(error(code), format!("{place} {text}"), "{code}");
    }
}

#[test]
fn try_is_an_ordinary_name() {
    for source in [
        "try = 5\nputs try + 1\nputs try - 1\nputs try -1\nputs try [1]",
        "def try(x : Int) : Int\n  x\nend\nputs try(5)",
        "user.try 5\nuser.try(5).try",
        "f(try: 5)",
        ":try",
        "class A\n  try : Int\n  def f(b : Int)\n    try - 1\n    puts try\n    try [1]\n  end\nend",
        "def f(try : Int)\n  try\nend",
        "puts try, 1\nputs try if a\nputs a ? try : 1",
        "puts try(find(1))",
        "try { 1 }",
    ] {
        assert_eq!(parse(source).err(), None, "{source}");
    }
}

#[test]
fn until_from_ruby() {
    for (source, place) in [
        ("until done\n  1\nend", "1:1"),
        ("until (done)\n  1\nend", "1:1"),
        ("until -x > 1\n  1\nend", "1:1"),
        ("x = until done\n  1\nend", "1:5"),
        ("puts 1 until ready", "1:8"),
        ("return until ready", "1:8"),
        ("save until ready", "1:6"),
        ("raise A until ready", "1:9"),
        ("x = 1\nx += 1 until x > 3", "2:8"),
        ("begin\n  1\nend until ready", "3:5"),
        // After a call that could get an argument.
        ("x = 1\nputs x.abs until x > 3", "2:12"),
        ("puts go until ready", "1:9"),
        // In any body.
        ("def f\n  until a\n  end\nend", "2:3"),
        ("a.each do |x|\n  puts x until b\nend", "2:10"),
        ("a.each { |x| puts x until b }", "1:21"),
        ("class A\n  until a\n  end\nend", "2:3"),
        ("class A\n  def f\n    until a\n    end\n  end\nend", "3:5"),
        ("module A\n  until a\n  end\nend", "2:3"),
        ("test \"a\" do\n  until a\n  end\nend", "2:3"),
    ] {
        check_error(source, place, &["`while !(...)`"]);
    }
    let own = "def until(x : Int) : Int\n  x\nend\n";
    check_error(
        &format!("{own}until 5"),
        "4:1",
        &["`while !(...)`", "`until(...)`"],
    );
    parse(&format!("{own}until(5)")).unwrap();
}

#[test]
fn and_and_or() {
    for (source, place, advice) in [
        ("a = 2\nif a > 1 and b\nend", "2:10", "`&&`"),
        ("a = 2\nif a and b\nend", "2:6", "`&&`"),
        ("puts 1 or puts 2", "1:8", "`||`"),
        ("ready and go", "1:7", "`&&`"),
        ("ready and not go", "1:7", "`&&`"),
        ("user.ok? or go", "1:10", "`||`"),
        ("f(a) and go", "1:6", "`&&`"),
        ("f(1 or 2)", "1:5", "`||`"),
        ("[1 and 2]", "1:4", "`&&`"),
        ("a ? 1 or 2 : 3", "1:7", "`||`"),
    ] {
        check_error(source, place, &[advice]);
    }
}

#[test]
fn when_instead_of_in() {
    for (source, place) in [
        ("case n\nwhen 1\n  2\nend", "2:1"),
        ("case n\n  when String then 2\nend", "2:3"),
        ("case n\n  in 0 then 1\n  when 1 then 2\nend", "3:3"),
        (
            "case n\n  in 0\n    puts 1\n  when 1, 2\n    puts 2\nend",
            "4:3",
        ),
        (
            "def f(n : Int)\n  case n\n    in 0 then 1\n    when 1 then 2\n  end\nend",
            "4:5",
        ),
    ] {
        check_error(source, place, &["`in 1`"]);
    }
    // Not directly in the body of a branch it is an ordinary call.
    for source in [
        "when 5",
        "case n\n  in 0 then when(5)\nend",
        "case n\n  in 0\n    if a\n      when 5\n    end\nend",
        "case n\n  in 0 then 1\nend\nwhen 5",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
    }
}

#[test]
fn not_and_yield_inside_an_expression() {
    check_error("puts not ready", "1:6", &["`!`"]);
    check_error("a && not b", "1:6", &["`!`"]);
    check_error("puts yield 1", "1:6", &["`&block`", "`block.call(...)`"]);
}

#[test]
fn ruby_words_are_ordinary_names() {
    for source in [
        "until = 5\nputs until + 1\nputs until - 1\nputs until -1",
        "f(until: 5, not: 5)",
        "x.until 5",
        "x.until(5).and 6",
        ":until",
        "and = 5\nputs and + 1",
        "yield 5\nnot true\nwhen(5)\nwhen 5",
        "puts until, when",
        "class A\n  when : Int\n  until : Int\n  def f(when : Int)\n    until - 1\n  end\nend",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
    }
}

#[test]
fn borrow_of_a_parameter() {
    let kinds = "def f(a : borrow Array(Int), b : borrow mut Array(Float)) : Int\n  1\nend";
    let tree = "def f(a : borrow Array(Int), b : borrow mut Array(Float))";
    let parsed = parse(kinds).unwrap();
    let ExprKind::Def(def) = &parsed[0].kind else {
        panic!("not a def: {parsed:?}");
    };
    assert_eq!(def.params[0].borrow, Some(Borrow::Read));
    assert_eq!(def.params[1].borrow, Some(Borrow::Mut));
    assert!(expr(&parsed[0]).starts_with(tree), "{}", expr(&parsed[0]));
    parse("class A\n  def f(a : borrow Array(Int))\n  end\n  def self.g(a : borrow mut Array(Int))\n  end\nend")
        .unwrap();
    // A default value and a new line after it.
    parse("def f(a : borrow Array(Int) = [1],\n  b : Int)\nend").unwrap();
}

#[test]
fn borrow_only_of_a_parameter() {
    let cases = [
        ("a : borrow Array(Int) = [1]", "1:5"),
        ("struct A\n  a : borrow Array(Int)\nend", "2:7"),
        ("A : borrow Array(Int) = [1]", "1:5"),
        ("def f : borrow Array(Int)\nend", "1:9"),
        ("enum A\n  one(a : borrow Array(Int))\nend", "2:11"),
        ("def f(*a : borrow Array(Int))\nend", "1:12"),
        ("def f(a : Array(borrow Array(Int)))\nend", "1:17"),
        ("def f(a : borrow Array(borrow Array(Int)))\nend", "1:24"),
        ("def f(a : (borrow Array(Int)) -> Int)\nend", "1:12"),
        ("def f(&a : borrow Array(Int) -> Int)\nend", "1:12"),
        ("->(a : borrow Array(Int)) { 1 }", "1:8"),
    ];
    for (source, place) in cases {
        check_error(source, place, &["`borrow` is only allowed", "parameter"]);
    }
}

#[test]
fn borrow_of_other_types() {
    let cases = [
        ("def f(s : borrow String)\nend", "1:18", "`String`"),
        ("def f(s : borrow Set)\nend", "1:18", "`Set`"),
        ("def f(h : borrow Hash(Int))\nend", "1:18", "`Hash(Int)`"),
        ("def f(t : borrow (Int, Int))\nend", "1:18", "`(Int, Int)`"),
        ("def f(n : borrow mut Int)\nend", "1:22", "`Int`"),
        (
            "def f(a : borrow Array(Int)?)\nend",
            "1:18",
            "`Array(Int)?`",
        ),
        ("def f(a : borrow Array)\nend", "1:18", "`Array`"),
    ];
    for (source, place, ty) in cases {
        check_error(source, place, &["not supported yet", ty]);
    }
}

#[test]
fn borrow_of_a_struct_a_hash_and_a_set() {
    parse(
        "def f(a : borrow Point, b : borrow mut Shop::Size, c : borrow Pair(Int, Int),\n  \
         d : borrow Hash(String, Int), e : borrow mut Set(Int))\nend",
    )
    .unwrap();
}

#[test]
fn borrow_in_a_call() {
    for source in [
        "sum(borrow items)",
        "sum(a: borrow items)",
        "sum borrow mut items",
    ] {
        let message = error(source);
        assert!(
            message.contains("`borrow` is not written in a call"),
            "{message}"
        );
    }
    let message = "def f(a : mut Array(Int))\nend";
    check_error(message, "1:11", &["`borrow mut`"]);
    let message = "def f(a : move Array(Int))\nend";
    check_error(message, "1:11", &["not supported yet", "`move`"]);
    check_error("send(move buffer)", "1:6", &["not supported yet", "`move`"]);
}

#[test]
fn borrow_and_mut_are_ordinary_names() {
    check(
        "borrow = 1\nmut = 2\nputs borrow + mut",
        "borrow = 1; mut = 2; puts(($borrow + $mut))",
    );
    parse("def borrow(mut : Int)\n  mut\nend\nborrow(mut: 1)").unwrap();
}

#[test]
fn extensions() {
    check(
        "extend Int\n  def double : Int\n    self * 2\n  end\n\n  def shown(n : Int)\n  end\nend",
        "extend Int\n  def double() : Int { (self * 2) }\n  def shown(n : Int) {  }\nend",
    );
    check(
        "extend Shop::Item as Views\n  include Shop::Named\n  def a\n  end\n  private\n  def b\n    \
         a\n  end\nend\nuse Views",
        "extend Shop::Item as Views\n  include Shop::Named\n  def a() {  }\n  private\n  \
         def b() { a }\nend; use Views",
    );
    check("extend Point\nend", "extend Point\nend");
}

#[test]
fn what_cannot_be_in_an_extension() {
    let only = "an extension only adds methods";
    for (line, place) in [
        ("z : Int = 0", "2:3"),
        ("writable z : Int", "2:3"),
        ("lazy z : Int = 1", "2:3"),
        ("def self.zero : Point\n  end", "2:3"),
        ("def x=(value : Int)\n  end", "2:3"),
        ("puts 1", "2:3"),
        ("SIZE = 1", "2:3"),
        ("class A\n  end", "2:3"),
        ("abstract def a : Int", "2:3"),
    ] {
        check_error(&format!("extend Point\n  {line}\nend"), place, &[only]);
    }
    check_error(
        "extend Point\n  private include Named\nend",
        "2:3",
        &["`private`", "`include`"],
    );
}

#[test]
fn wrong_header_of_an_extension() {
    let soon = "not supported yet";
    check_error("extend Array(Int)\nend", "1:8", &[soon, "parentheses"]);
    check_error("extend User?\nend", "1:8", &[soon, "`?`"]);
    check_error(
        "extend int\nend",
        "1:8",
        &["capital letter", "`extend Int`"],
    );
    let capital = "the name of an extension starts with a capital letter";
    check_error("extend Int as units\nend", "1:15", &[capital]);
    check_error("extend Int as\nend", "1:14", &["expected extension name"]);
    check_error(
        "extend Int\n  def a\n  end",
        "1:1",
        &["missing `end` for `extend`"],
    );
    let capital = "the name of an extension or a module starts with a capital letter";
    check_error("use units", "1:5", &[capital, "`use TimeUnits`"]);
    check_error("use A, B", "1:6", &["on its own line"]);
}

#[test]
fn extensions_only_directly_in_a_file() {
    let soon = "not supported yet: `extend` inside a module";
    check_error("module A\n  extend Int\n  end\nend", "2:3", &[soon]);
    for (source, place) in [
        ("class A\n  LINE\nend", "2:3"),
        ("def f\n  LINE\nend", "2:3"),
        ("if true\n  LINE\nend", "2:3"),
        ("module A\n  def f\n    LINE\n  end\nend", "3:5"),
        ("test \"a\" do\n  LINE\nend", "2:3"),
        ("extend Int\n  def f\n    LINE\n  end\nend", "3:5"),
    ] {
        for word in ["extend", "use"] {
            let source = source.replace("LINE", &format!("{word} Units"));
            let only = format!("`{word}` is only allowed directly in a file");
            check_error(&source, place, &[&only]);
        }
    }
    let only = "`use` is only allowed directly in a file";
    check_error("module A\n  use Units\nend", "2:3", &[only]);
}

#[test]
fn extend_and_use_are_ordinary_names() {
    check(
        "extend = 5\nputs extend\nuse = 1\nputs use",
        "extend = 5; puts($extend); use = 1; puts($use)",
    );
    check("extend(5)\nuse 1", "extend(5); use(1)");
    check("a.extend\na.use 1", "a.extend(); a.use(1)");
}

#[test]
fn decorated_methods() {
    check(
        "class A\n  @logged\n  @retry(times: 3)\n  def f\n  end\nend",
        "class A\n  @logged @retry(times: 3) def f() {  }\nend",
    );
    check("@logged\n\n# text\n\ndef f\nend", "@logged def f() {  }");
    check(
        "module A\n  @a(1)\n  def f\n  end\nend",
        "module A\n  @a(1) def f() {  }\nend",
    );
    check(
        "extend Int\n  @a\n  def f\n  end\nend",
        "extend Int\n  @a def f() {  }\nend",
    );
    check(
        "class A\n  @logged\n  private def f : Int\n    1\n  end\nend",
        "class A\n  private @logged def f() : Int { 1 }\nend",
    );
}

#[test]
fn decorators_only_before_def() {
    let words = ["only allowed before `def`"];
    for (source, place) in [
        ("class A\n  @logged\n  x : Int\nend", "2:3"),
        ("@logged\nclass User\nend", "1:1"),
        ("mixin A\n  @logged\n  abstract def f\nend", "2:3"),
        ("@logged\nputs 1", "1:1"),
        ("class A\n  def f\n  end\n  @logged\nend", "4:3"),
        ("@logged(1)", "1:1"),
        ("module A\n  @logged\n  B = 1\nend", "2:3"),
        ("extend Int\n  @logged\n  include B\nend", "2:3"),
    ] {
        check_error(source, place, &words);
    }
}

#[test]
fn fields_with_at() {
    for (source, place, name) in [
        ("def f\n  puts @name\nend", "2:8", "`name`"),
        ("def f\n  @count += 1\nend", "2:3", "`count`"),
        ("def f\n  @name\nend", "2:3", "`name`"),
        ("[1].map { |n| @name }", "1:15", "`name`"),
        ("->() { @name }", "1:8", "`name`"),
        ("@name = 5", "1:1", "`name`"),
    ] {
        check_error(source, place, &["a field is written without `@`", name]);
    }
    check_error("x = @", "1:5", &["unexpected `@`"]);
}

#[test]
fn wrong_names_of_decorators() {
    check_error("@ logged\ndef f\nend", "1:1", &["right after `@`"]);
    check_error("@Logged\ndef f\nend", "1:2", &["small letter"]);
    check_error("@Http\ndef f\nend", "1:2", &["small letter"]);
    check_error("@Http::cached\ndef f\nend", "1:8", &["`@Http.cached`"]);
    check_error("@Http.Cached\ndef f\nend", "1:7", &["small letter"]);
    check_error("@http.cached\ndef f\nend", "1:1", &["`http`"]);
    check_error("@::cached\ndef f\nend", "1:4", &["capital letter"]);
    check_error("@Http.\ndef f\nend", "1:7", &["name of a decorator"]);
    check_error("@logged!\ndef f\nend", "1:2", &["`?` or `!`"]);
    check_error("@logged def f\nend", "1:9", &["expected new line"]);
}

#[test]
fn full_names_of_decorators() {
    check(
        "@Web.get(\"/\")\n@Web::Admin.only\n@::Web.logged\ndef f\nend",
        "@Web.get(<\"/\">) @Web::Admin.only @::Web.logged def f() {  }",
    );
}

#[test]
fn arguments_after_at() {
    check(
        "@a(1, -2, 1.5, \"a\", :b, nil, true, A::B, [1], {1 => 2}, Set[1], (1, 2))\ndef f\nend",
        "@a(1, (-2), 1.5, <\"a\">, :b, nil, true, A::B, [1], hash{1 => 2}, set[1], tuple(1, 2)) def f() {  }",
    );
    let words = ["a literal, a constant or a collection"];
    check_error("@retry(times: count())\ndef f\nend", "1:15", &words);
    check_error("@retry(times: 1 + 2)\ndef f\nend", "1:15", &words);
    check_error("@retry([x])\ndef f\nend", "1:8", &words);
    check_error("@retry(\"#{1}\")\ndef f\nend", "1:8", &words);
    check_error(
        "@retry(&:a)\ndef f\nend",
        "1:8",
        &["a block cannot be given"],
    );
}

#[test]
fn declared_decorators() {
    check(
        "decorator a(n : Int = 1)\n  x : Int = n\n  around do |call|\n    y = x\n    call.run\n  end\nend",
        "decorator a(n : Int = 1)\n  x : Int = $n\n  around |call| { y = $x; $call.run() }\nend",
    );
    // A field below is seen too.
    check(
        "decorator a\n  around do |c|\n    x += 1\n  end\n  x : Int = 0\nend\ndecorator = 5\nputs decorator",
        "decorator a()\n  x : Int = 0\n  around |c| { $x += 1 }\nend; decorator = 5; puts($decorator)",
    );
}

#[test]
fn wrong_decorators() {
    let around = "around do |call|";
    for (body, place, word) in [
        ("", "1:11", around),
        ("x : Int = 1", "1:11", around),
        (
            "around do |call|\nend\naround do |call|\nend",
            "4:1",
            around,
        ),
        ("around do\nend", "2:1", around),
        ("around do |a, b|\nend", "2:13", around),
        ("around { |call| 1 }", "2:8", around),
        ("around", "2:1", around),
        ("def helper\nend", "2:1", "fields and one `around"),
        ("puts 1", "2:1", "fields and one `around"),
        ("count : Int", "2:1", "`count : Int = 0`"),
        ("private count : Int = 0", "2:1", "no modifiers"),
        ("lazy count : Int = 0", "2:1", "no modifiers"),
        ("n : Int = 0", "2:1", "already a parameter"),
        ("x : Int = 0\nx : Int = 0", "3:1", "already exists"),
        ("around do |n|\nend", "2:12", "already exists"),
        ("around do |call|\nnext 5\nend", "3:1", "`return`"),
        ("around do |call|\nbreak\nend", "3:1", "`return`"),
    ] {
        let source = format!("decorator a(n : Int)\n{body}\nend");
        check_error(&source, place, &[word]);
    }
    check_error("decorator A\nend", "1:11", &["small letter"]);
    check_error("decorator a(x)\nend", "1:13", &["needs a type"]);
    for param in ["&x : Int -> Int", "*x : Int", "x : borrow Array(Int)"] {
        check_error(
            &format!("decorator a({param})\nend"),
            "1:13",
            &["cannot have"],
        );
    }
}

#[test]
fn decorators_only_in_a_file_and_a_module() {
    let declared = "decorator logged\nend\nend";
    for place in ["class A", "mixin A", "def f", "if true"] {
        check_error(
            &format!("{place}\n{declared}"),
            "2:1",
            &["only allowed directly in a file or a module"],
        );
    }
}

#[test]
fn decorator_in_a_module() {
    let decorator = "decorator logged\naround do |call|\ncall.run\nend\nend\n";
    let shown = "decorator logged()\n  around |call| { $call.run() }\nend";
    for source in [
        format!("module Web\n{decorator}end"),
        format!("module Web\ninternal {decorator}end"),
    ] {
        let body = parse(&source).unwrap();
        let ExprKind::Module(web) = &body[0].kind else {
            panic!("{:?}", body[0]);
        };
        assert_eq!(show(&web.body), shown, "{source}");
    }
    parse(&format!("internal {decorator}")).unwrap();
    for body in ["@logged", "x = 1"] {
        check_error(&format!("internal {body}\ndef f\nend"), "1:1", &[]);
    }
    check_error(&format!("class A\ninternal {decorator}end"), "2:1", &[]);
}

// Macros

#[test]
fn macro_declaration() {
    check("macro m\nend", "macro m() {  }");
    check(
        "macro twice(x, &body)\n  y = x.value\n  quote\n    $body\n    $x\n  end\nend",
        "macro twice(x, &body) { y = $x.value(); quote { $body; $x;  } }",
    );
    for (source, place, words) in [
        ("macro m(x : Int)\nend", "1:9", "no types"),
        ("macro m(x = 1)\nend", "1:9", "no default values"),
        ("macro m(*xs)\nend", "1:9", "`*`"),
        ("macro m(&body, x)\nend", "1:9", "must be last"),
        ("macro if(x)\nend", "1:7", "`if` is a keyword"),
        ("macro unless(x)\nend", "1:7", "`unless` is a keyword"),
        ("macro M(x)\nend", "1:7", ""),
        ("macro m(x)\n", "1:1", "`end`"),
    ] {
        check_error(source, place, &[words]);
    }
}

#[test]
fn macro_in_a_module() {
    let source = "module Spec\n  macro twice(x)\n    quote\n      $x * 2\n    end\n  end\nend";
    let body = parse(source).unwrap();
    let ExprKind::Module(spec) = &body[0].kind else {
        panic!("{:?}", body[0]);
    };
    let [twice] = spec.body.as_slice() else {
        panic!("{:?}", spec.body);
    };
    assert!(matches!(&twice.kind, ExprKind::Macro(one) if one.name == "twice"));

    let with_internal = |around: &str| {
        format!(
            "{around}\n  internal macro named_test(name, &body)\n    quote\n    end\n  end\nend"
        )
    };
    check_internal(&with_internal("module Spec"), &["Spec.named_test"]);
    check_error(&with_internal("mixin Spec"), "2:3", &["`internal`"]);
}

#[test]
fn macro_in_a_wrong_place() {
    for around in ["class A", "struct A", "def f", "if true", "[1].each do |x|"] {
        let source = format!("{around}\n  macro m(x)\n  end\nend");
        check_error(&source, "2:3", &["`macro` is only allowed"]);
    }
    let source = "module A\n  def f\n    macro m(x)\n    end\n  end\nend";
    check_error(source, "3:5", &["in a module", "`macro` is only allowed"]);
    let source = "macro a()\n  quote\n    macro m(x)\n    end\n  end\nend";
    check_error(source, "3:5", &["`macro` is only allowed"]);
}

#[test]
fn quote_in_a_wrong_place() {
    check_error(
        "quote\n  1\nend",
        "1:1",
        &["`quote`", "only allowed in `macro`"],
    );
    let source = "def f\n  quote\n    1\n  end\nend";
    check_error(source, "2:3", &["`quote`", "only allowed in `macro`"]);
    let source = "macro a()\n  quote\n    quote\n      1\n    end\n  end\nend";
    check_error(source, "3:5", &["`quote` inside `quote`"]);
    let source = "macro a()\n  quote\n    1 + * 2\n  end\nend";
    check_error(source, "3:9", &["`*`"]);
    check_error("macro a()\n  quote\n    1\n", "2:3", &["`quote`"]);
}

/// Everything that can be in a file, in a type and in a function.
#[test]
fn code_in_quote() {
    for code in [
        "x : Int = 1\nprivate\nlazy y : Int = 2\ndef f : Int\n  1\nend",
        "include Named\nname : String",
        "return 5",
        "break if true",
        "class A\n  x : Int\nend\nmodule B\nend\nLIMIT = 1",
        "test \"a\" do\n  assert true\nend\ntest \"a #{$x}\" do\nend",
        "def $(\"#{x}=\")(value : $x)\n  self.$(x) = value\nend",
        "$(x) : $x = 0\nputs \"#{$x}: #{$(x)}\"",
        "class $(x)\nend\n$x.$(x)($(x): 1)",
        "f = ->($(x) : Int) { $x + 1 }",
        "case $x\nin $x\n  1\nin _\n  2\nend",
        "$x += 1\n$(x) = 2",
    ] {
        let source = format!("macro m(x)\n  quote\n{code}\n  end\nend");
        parse(&source).unwrap_or_else(|errors| panic!("{code}\n{}", errors[0].message));
    }
}

#[test]
fn dollar_in_a_wrong_place() {
    check_error("puts $stdout", "1:6", &["there are no global variables"]);
    check_error("puts $(1)", "1:6", &["`$`"]);
    let source = "macro m(name)\n  x = $name\nend";
    check_error(source, "2:7", &["only allowed inside `quote`"]);
    let source = "macro m(name)\n  quote\n    puts $nmae\n  end\nend";
    check_error(source, "3:11", &["`nmae`"]);
    let source = "macro m(name)\n  quote\n    puts $ name\n  end\nend";
    check_error(source, "3:10", &["`$`"]);
}

#[test]
fn unfinished_macro_is_not_an_error_yet() {
    for text in [
        "macro m(x)",
        "macro m(x)\n  quote\n    $x",
        "macro m(x)\n  quote\n  end",
    ] {
        let broken = Part::new(text, 0).read().err().expect("it is not finished");
        assert!(broken.unfinished, "{text}");
    }
}

/// `timestamps` with no parameters and `audited` are macros of the file.
fn check_known(source: &str, expected: Result<usize, (&str, &[&str])>) {
    let names = ["timestamps", "audited"].into_iter().zip(0..);
    let files = BodyNames {
        macros: names.map(|(name, id)| (name.to_string(), id)).collect(),
        ..BodyNames::default()
    };
    let names = Names {
        bodies: HashMap::from([(Vec::new(), files)]),
        ..Names::default()
    };
    let known = Known {
        names: Rc::new(names),
        ..Known::default()
    };
    let mut part = Part::new(source, 0);
    part.macros = Macros::Known(&known);
    match (part.read(), expected) {
        (Ok(read), Ok(calls)) => assert_eq!(read.calls.len(), calls, "{source}"),
        (Ok(_), Err(_)) => panic!("an error is expected: {source}"),
        (Err(broken), Ok(_)) => panic!("{source}\n{}", broken.errors[0].message),
        (Err(broken), Err((place, words))) => {
            let mut sources = Sources::default();
            sources.add("a.dzg", source);
            let error = &broken.errors[0];
            let (line, col) = sources.line_col(error.span.start);
            assert_eq!(
                format!("{line}:{col}"),
                place,
                "{source}\n{}",
                error.message
            );
            for word in words {
                assert!(error.message.contains(word), "{}", error.message);
            }
        }
    }
}

#[test]
fn macro_calls_in_types() {
    for kind in ["class", "struct", "mixin", "module"] {
        let field = if kind == "module" { "" } else { "  x : Int\n" };
        let source = format!(
            "{kind} A\n{field}  audited :theme, String\n  timestamps()\n  def f\n  end\nend"
        );
        check_known(&source, Ok(2));
        let source = format!("{kind} A\n  audited :theme do\n    x : Int = 1\n  end\nend");
        check_known(&source, Ok(1));
        let source = format!("{kind} A\n  timestamps\nend");
        check_known(&source, Err(("2:3", &["`timestamps()`"])));
        for code in ["puts 1", "audted :theme"] {
            let source = format!("{kind} A\n  {code}\nend");
            check_known(&source, Err(("2:3", &["can only be"])));
        }
    }
    // Only the outer call is counted, the inner one is found in its result.
    check_known(
        "audited(audited(1))\nx = timestamps + 1\n[1].audited",
        Ok(2),
    );
}

#[test]
fn helpers_of_tests() {
    check(
        "describe A do\n  include Shop::B\n  let subject = 1\n  should be_ok\n  should have(5,\n    \
         n: 2)\n  it_behaves_like \"list\"\n  it_behaves_like \"list\" do\n    let a = 1\n  end\nend",
        "group A { include Shop::B; let subject = 1; should be_ok() \"should be_ok\"; \
         should have(5, 2) \"should have(5, n: 2)\"; behaves \"list\" {  }; \
         behaves \"list\" { let a = 1 } }",
    );
    check(
        "shared_examples \"list\" do\n  it \"a\" do\n    assert items.empty?\n  end\nend",
        "shared_examples \"list\" { it \"a\" { assert items.empty?() } }",
    );
    check(
        "matcher have(n : Int)\n  match do |a|\n    a == n\n  end\nend",
        "matcher have(n : Int) |a| { ($a == $n) }",
    );
    check(
        "matcher be_ok\n  match do |a|\n    a\n  end\nend",
        "matcher be_ok() |a| { $a }",
    );
    check(
        "test_setup do\n  include A\n  include B, tag: :db\n  before do\n  end\nend",
        "test_setup { mixins -: A; mixins db: A B; before {  } }",
    );
    check(
        "mixin A\n  let a = 1\n  let b : Int = a\n  def f : Int\n    a\n  end\nend",
        "mixin A\n  let a = 1\n  let b : Int = a\n  def f() : Int { a }\nend",
    );
}

#[test]
fn own_names_like_helpers() {
    check(
        "def matcher(x : Int) : Int\n  x\nend\nmatcher(5)\ndef should(x : Int) : Int\n  x\nend\n\
         should(5)",
        "def matcher(x : Int) : Int { $x }; matcher(5); def should(x : Int) : Int { $x }; should(5)",
    );
    check(
        "shared_examples = 1\nit_behaves_like = 2\nputs shared_examples",
        "shared_examples = 1; it_behaves_like = 2; puts($shared_examples)",
    );
}

#[test]
fn wrong_helpers() {
    let group = |line: &str| format!("describe \"a\" do\n  {line}\nend");
    let only = "directly in a file";
    let one = "there can only be one `match do |value| ... end`";
    for (source, place, words) in [
        ("def f\n  shared_examples \"a\" do\n  end\nend", "2:3", only),
        ("def f\n  matcher be_ok\n  end\nend", "2:3", only),
        ("should be_ok(1)", "1:1", "inside `describe`"),
        ("it_behaves_like \"a\"", "1:1", "inside `describe`"),
        ("shared_examples \"\" do\nend", "1:17", "empty"),
        ("shared_examples \"a#{1}\" do\nend", "1:17", "`#{}`"),
        (
            "matcher be_empty\nend",
            "1:1",
            "no `match do |value| ... end`",
        ),
        ("matcher a\n  puts 1\nend", "2:3", one),
        (
            "matcher a\n  match do |x|\n    x\n  end\n  match do |x|\n    x\n  end\nend",
            "5:3",
            one,
        ),
        (
            "matcher a\n  match do\n    true\n  end\nend",
            "2:3",
            "`match do |value|`",
        ),
        ("matcher a(&f : Int -> Int)\nend", "1:11", "`&`"),
        (
            "mixin A\n  let a = 1\n  let a = 2\nend",
            "3:7",
            "already exists",
        ),
        ("mixin A\n  private let a = 1\nend", "2:3", "`private`"),
        (
            "mixin A\n  let a = 1\n  def f\n    a = 2\n  end\nend",
            "4:5",
            "is a `let`",
        ),
        ("class A\n  let a = 1\nend", "2:3", "directly in a class"),
        ("test_setup do\n  include A, B\nend", "2:12", "one tag"),
        ("test_setup do\n  include A, tag: 5\nend", "2:19", "one tag"),
    ] {
        check_error(source, place, &[words]);
    }
    for (line, place, words) in [
        ("include A, B", "2:12", "one `include` takes one mixin"),
        ("should be_ok 5", "2:16", "in parentheses"),
        ("should be_ok\n  should be_ok", "3:3", "already exists"),
        (
            "it \"should be_ok\" do\n  end\n  should be_ok",
            "4:3",
            "already exists",
        ),
        ("it_behaves_like", "2:18", "`it_behaves_like \"...\"`"),
        (
            "it_behaves_like \"a\" do\n    it \"b\" do\n    end\n  end",
            "3:5",
            "only be `let`",
        ),
        ("have_balance 5", "2:3", "there can only be"),
    ] {
        check_error(&group(line), place, &[words]);
    }
}

#[test]
fn macro_calls_in_groups() {
    let source = "describe \"a\" do\n  audited 5\n  context \"b\" do\n    timestamps()\n  end\nend";
    check_known(source, Ok(2));
    check_known("shared_examples \"a\" do\n  audited 5\nend", Ok(1));
    check_known(
        "describe \"a\" do\n  timestamps\nend",
        Err(("2:3", &["`timestamps()`"])),
    );
    check_known(
        "describe \"a\" do\n  audted 5\nend",
        Err(("2:3", &["there can only be"])),
    );
}

#[test]
fn group_code_in_quotes() {
    for code in [
        "it \"a #{$x}\" do\n  assert $x\nend",
        "let a = $x\nbefore tag: :db do\n  a = 1\nend",
        "include Named, tag: :api",
        "should be_ok($x)\nit_behaves_like \"a\"",
        "describe \"a\" do\n  $x\n  it \"b\" do\n  end\nend",
        "context \"a\", tags: [:db] do\n  around do |example|\n    example.run\n  end\nend",
        "matcher ok\n  match do |a|\n    a == $x\n  end\nend",
    ] {
        let source = format!("macro m(x)\n  quote\n{code}\n  end\nend");
        if let Err(errors) = parse(&source) {
            panic!("{source}\n{}", errors[0].message);
        }
    }
    check_error(
        "macro m(x)\n  quote\n    it \"a\" do\n      1 + * 2\n    end\n  end\nend",
        "4:11",
        &[],
    );
}

#[test]
fn factories() {
    check(
        "x = 5\nfactory Shop::User do\n  name = x\n\n  email = sequence { |n| n }\n  \
         trait :admin do\n    role = :admin\n  end\n  trait = 5\nend\nputs x",
        "x = 5; factory Shop::User { name = x; email = sequence() {|n| $n }; trait = 5; \
         trait :admin { role = :admin } }; puts($x)",
    );
    check("factory A do a = 5 end", "factory A { a = 5 }");
    check("factory A do\nend", "factory A {  }");
    check(
        "def factory(x : Int) : Int\n  x\nend\nfactory(5)\nfactory 5",
        "def factory(x : Int) : Int { $x }; factory(5); factory(5)",
    );
    check("factory = 5\nputs factory", "factory = 5; puts($factory)");
}

#[test]
fn wrong_factories() {
    let only = "there can only be `field = value`";
    for (line, place) in [
        ("puts 1", "2:3"),
        ("name += \"a\"", "2:3"),
        ("def helper", "2:3"),
        ("name", "2:3"),
        ("NAME = 5", "2:3"),
        ("trait :a do\n    puts 1\n  end", "3:5"),
        ("trait :a do\n    trait :b do\n    end\n  end", "3:5"),
    ] {
        check_error(&format!("factory A do\n  {line}\nend"), place, &[only]);
    }
    for (source, place, words) in [
        ("factory \"user\" do\nend", "1:9", "class or a struct"),
        ("factory A, 5 do\nend", "1:10", "expected `do`"),
        ("factory A do |x|\nend", "1:14", "cannot have parameters"),
        ("factory A do\n  a = 5", "1:1", "`end`"),
        ("factory A do\n  a = 5 b = 6\nend", "2:9", "unexpected `b`"),
        (
            "test \"a\" do\n  factory A do\n  end\nend",
            "2:3",
            "directly in a file",
        ),
        (
            "module A\n  factory A do\n  end\nend",
            "2:3",
            "directly in a module",
        ),
    ] {
        check_error(source, place, &[words]);
    }
}

/// Names of declarations with `internal`.
#[track_caller]
fn check_internal(source: &str, expected: &[&str]) {
    let tree =
        dzyga_syntax::parse_one(source, 0).unwrap_or_else(|errors| panic!("{source}\n{errors:?}"));
    let declared = dzyga_syntax::docs::declarations(&tree);
    let names = declared.iter().filter(|one| one.is_internal);
    let names: Vec<&str> = names.map(|one| &*one.name).collect();
    assert_eq!(names, expected, "{source}");
}

#[test]
fn internal() {
    // Everything inside is closed too.
    check_internal(
        "module Http\n  internal class Parser\n    x : Int\n    def f\n    end\n  end\n  \
         internal def go\n  end\n  def open\n  end\nend",
        &[
            "Http::Parser",
            "Http::Parser.x",
            "Http::Parser.f",
            "Http.go",
        ],
    );
    let file = "internal struct A\nend\ninternal enum B\n  ok\nend\ninternal mixin C\nend\n\
                internal module D\n  X = 5\nend\ninternal def e\nend\ndef f\nend";
    check_internal(file, &["A", "B", "B.ok", "C", "D", "D::X", "e"]);
    let body = "class A\n  @memoized\n  internal def a : Int\n    5\n  end\n  internal def self.b\n  \
                end\n  internal class C\n  end\n  def d\n  end\nend";
    check_internal(body, &["A.a", "A.b", "A::C"]);
    check_internal("extend Int\n  internal def a\n  end\nend", &["Int.a"]);

    let only = "`internal` is only written before `class`, `struct`, `module`, `mixin`, `enum`, `type`, \
                `actor` and `def`, directly in a file, a module or a type and never with `private`";
    for (source, place) in [
        ("class A\n  internal private def a\n  end\nend", "2:3"),
        ("class A\n  private internal def a\n  end\nend", "2:11"),
        ("class A\n  private\n  internal def a\n  end\nend", "3:3"),
        ("class A\n  private\n  internal class B\n  end\nend", "3:3"),
        ("internal error Lost\nend", "1:1"),
        ("internal x = 5", "1:1"),
        ("module A\n  internal X = 5\nend", "2:3"),
        ("class A\n  internal x : Int\nend", "2:3"),
        ("mixin A\n  internal abstract def a\nend", "2:3"),
        ("internal extend Int\nend", "1:1"),
        ("def f\n  internal class A\n  end\nend", "2:3"),
    ] {
        check_error(source, place, &[only]);
    }

    // An ordinary name.
    check(
        "internal = 5\nputs internal",
        "internal = 5; puts($internal)",
    );
    check(
        "class A\n  internal : Int\nend",
        "class A\n  internal : Int\nend",
    );
}

#[test]
fn debugger() {
    check("debugger", "debugger");
    check("debugger if x()", "if x() { debugger }");
    check("debugger unless x()", "if (!x()) { debugger }");
    check("tool().debugger", "tool().debugger()");
    for source in [
        "debugger(1)",
        "debugger 5",
        "debugger { 1 }",
        "debugger do\n1\nend",
    ] {
        check_error(source, "1:1", &["`debugger` is a separate command"]);
    }
    check_error("x = debugger", "1:5", &["`debugger` is a separate command"]);
    check_error("debugger!", "1:1", &["without `!`"]);
    check_error("debugger = 5", "1:1", &["another name for the variable"]);
    check_error(
        "a, debugger = f()",
        "1:4",
        &["another name for the variable"],
    );
    check_error("for debugger in f()\nend", "1:5", &["another name"]);
    check_error("f { |debugger| 1 }", "1:6", &["another name"]);
}

#[test]
fn actor_is_an_ordinary_name() {
    let source = "actor = 1\nputs actor\nclass Film\n  actor : String\nend";
    let tree = parse(source).unwrap();
    assert!(matches!(tree[0].kind, ExprKind::Assign { .. }), "{tree:?}");
    let ExprKind::Class(film) = &tree[2].kind else {
        panic!("{tree:?}");
    };
    assert_eq!(film.fields[0].name, "actor");
}

#[test]
fn wrong_actors() {
    let capital = &["the name of an actor starts with a capital letter"];
    check_error("actor account\nend", "1:7", capital);
    check_error("module A\n  actor account\n  end\nend", "2:9", capital);
    check_error("actor Bank::Account\nend", "1:11", &["module Bank"]);
    check_error("actor A < B\nend", "1:9", &["an actor has no inheritance"]);
    check_error("if true\n  actor Account\n  end\nend", "2:3", &["`actor`"]);
    check_error("actor Account\n  def f\n  end\n", "1:1", &["`end`"]);
    let source = "actor Account\n  writable balance : Int\nend";
    check_error(source, "2:3", &["`writable`", "only methods"]);
}

#[test]
fn actor_can_be_internal() {
    for source in [
        "internal actor A\nend",
        "class B\n  internal actor A\n  end\nend",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {e:?}"));
    }
}

#[test]
fn contracts() {
    check(
        "def f(n : Int) : Int\n  ensures result > old(n)\n\n  requires n > 0\n  in 1 then 2\nend",
        "def f(n : Int) : Int { ensures ($result > old($n)); requires ($n > 0); case params in 1 { 2 } }",
    );
    check(
        "class A\n  invariant a > 0\n  a : Int\n  invariant !a.zero? rescue false\nend",
        "class A\n  a : Int\n  invariant (a > 0)\n  invariant ((!a.zero?()) rescue false)\nend",
    );
    // `i` of a block inside `old` is another variable.
    check(
        "def f(a : Array(Int))\n  ensures a.all? { |i| i > old(a.count { |i| i > 1 }) }\nend",
        "def f(a : Array(Int)) { ensures $a.all?() {|i| ($i > old($a.count() {|i| ($i > 1) })) };  }",
    );
}

#[test]
fn contract_words_are_ordinary_names() {
    check(
        "requires = 1\nrequires + 1",
        "requires = 1; ($requires + 1)",
    );
    check(
        "def ensures(n : Int)\nend\nensures(1)",
        "def ensures(n : Int) {  }; ensures(1)",
    );
    check(
        "def f(n : Int)\n  old = 1\n  result = old\n  result\nend",
        "def f(n : Int) { old = 1; result = $old; $result }",
    );
    check(
        "def old(n : Int) : Int\n  n\nend\nputs old(1)",
        "def old(n : Int) : Int { $n }; puts(old(1))",
    );
    check(
        "class A\n  result : Int\n  def f : Int\n    result\n  end\nend",
        "class A\n  result : Int\n  def f() : Int { result }\nend",
    );
}

#[test]
fn wrong_contracts() {
    let cases = [
        (
            "def f(n : Int)\n  puts n\n  requires n > 0\nend",
            "3:3",
            "at the start of a `def`",
        ),
        ("requires 1 > 0", "1:1", "at the start of a `def`"),
        (
            "struct A\n  a : Int\n  invariant a > 0\nend",
            "3:3",
            "in `class`, `actor` and a struct of one value",
        ),
        (
            "mixin A\n  invariant a > 0\nend",
            "2:3",
            "in `class` and `actor`",
        ),
        (
            "extend Int\n  invariant a > 0\nend",
            "2:3",
            "in `class` and `actor`",
        ),
        (
            "error A\n  invariant a > 0\nend",
            "2:3",
            "in `class` and `actor`",
        ),
        (
            "module A\n  invariant a > 0\nend",
            "2:3",
            "in `class` and `actor`",
        ),
        (
            "class A\n  private invariant a > 0\nend",
            "2:3",
            "`private` is not written before",
        ),
        (
            "class A\n  lazy invariant a > 0\nend",
            "2:3",
            "`lazy` is only allowed on a field",
        ),
        (
            "def f(a : Int)\n  requires a > 0, a < 5\nend",
            "2:17",
            "takes one condition",
        ),
        (
            "def f(a : Int)\n  requires a > 0 if a\nend",
            "2:18",
            "there is no `if` after it",
        ),
        (
            "def f(a : Bool, b : Bool)\n  requires a unless b\nend",
            "2:14",
            "there is no `unless` after it: `requires a || b`",
        ),
        (
            "class A\n  a : Bool\n  invariant a unless a\nend",
            "3:15",
            "there is no `unless` after it",
        ),
        (
            "class A\n  invariant a > 0, a < 5\nend",
            "2:18",
            "takes one condition",
        ),
        (
            "def f(a : Int)\n  requires old(a) > 0\nend",
            "2:12",
            "only allowed in `ensures`",
        ),
        (
            "def f(a : Int) : Int\n  requires result > 0\n  1\nend",
            "2:12",
            "only in `ensures`",
        ),
        (
            "class A\n  invariant old(a) > 0\nend",
            "2:13",
            "only allowed in `ensures`",
        ),
        (
            "class A\n  invariant result > 0\nend",
            "2:13",
            "only in `ensures`",
        ),
        (
            "def f(a : Int)\n  old(a)\nend",
            "2:3",
            "only allowed in `ensures`",
        ),
        (
            "def f(a : Int) : Int\n  puts result\n  1\nend",
            "2:8",
            "only in `ensures`",
        ),
        (
            "def f(a : Int)\n  ensures result > 0\nend",
            "2:11",
            "`f` returns nothing",
        ),
        (
            "def f(a : Int)\n  ensures a > old(old(a))\nend",
            "2:19",
            "cannot be inside `old`",
        ),
        (
            "def f(a : Int) : Int\n  ensures a > old(result)\n  1\nend",
            "2:19",
            "take it out",
        ),
        (
            "def f(a : Int)\n  ensures old a\nend",
            "2:11",
            "in parentheses",
        ),
        (
            "def f(a : Int)\n  ensures old() > 1\nend",
            "2:11",
            "takes a value",
        ),
        (
            "def f(a : Int)\n  ensures old(a, a) > 1\nend",
            "2:16",
            "takes one value",
        ),
        (
            "def f(a : Array(Int))\n  ensures a.all? { |i| i == old(i) }\nend",
            "2:33",
            "`i` is not known before the method",
        ),
    ];
    for (source, place, words) in cases {
        let message = error(source);
        assert!(message.contains(place), "{source}\n{message}");
        assert!(message.contains(words), "{source}\n{message}");
    }
}

#[test]
fn single_and_main_are_ordinary_names_elsewhere() {
    check(
        "single = 1\nmain = 2\nputs single\nputs main + single",
        "single = 1; main = 2; puts($single); puts(($main + $single))",
    );
    check("single 5\nmain(5)", "single(5); main(5)");
    parse("class A\n  main : Int = 1\n  single : Int\nend").unwrap();
    parse("internal single actor Cache\nend\nmodule A\n  main actor Ui\n  end\nend").unwrap();
}

#[test]
fn key_and_idle_stop() {
    check(
        "actor A\n  key id : Int\n  idle_stop 2.minutes\nend",
        "actor A\n  key id : Int\n  idle_stop 120.seconds\nend",
    );
    // In other places these are ordinary names.
    check(
        "key = 1\nidle_stop = 2\nputs key + idle_stop",
        "key = 1; idle_stop = 2; puts(($key + $idle_stop))",
    );
    parse("class A\n  key : Int = 1\n  idle_stop : Int\nend").unwrap();
}

#[test]
fn wrong_single_actor() {
    for (source, place, words) in [
        (
            "single actor cache\nend",
            "1:14",
            "starts with a capital letter",
        ),
        (
            "single main actor Cache\nend",
            "1:8",
            "only one of these words",
        ),
        (
            "main single actor Cache\nend",
            "1:6",
            "only one of these words",
        ),
        ("single class Cache\nend", "1:1", "`single actor Cache`"),
        ("single actor A < B\nend", "1:16", "no inheritance"),
    ] {
        check_error(source, place, &[words]);
    }
}

#[test]
fn single_actor_only_in_a_file_and_a_module() {
    let place = "is only allowed directly in a file or a module";
    for (source, at) in [
        ("def f\n  single actor A\n  end\nend", "2:3"),
        ("if true\n  main actor A\n  end\nend", "2:3"),
        (
            "class B\n  x : Int = 1\n  single actor A\n  end\nend",
            "3:3",
        ),
        ("actor B\n  main actor A\n  end\nend", "2:3"),
        (
            "module M\n  class B\n    single actor A\n    end\n  end\nend",
            "3:5",
        ),
    ] {
        check_error(source, at, &[place]);
    }
}

#[test]
fn shared_table() {
    check(
        "shared Sessions : Table(String, User)",
        "shared(Sessions String User)",
    );
    check("shared = 1\nputs shared", "shared = 1; puts($shared)");
}

#[test]
fn wrong_shared_table() {
    let cases = [
        ("shared hits : Table(Int, Int)", "1:8 the name of a shared"),
        ("shared Hits", "1:8 a shared table needs the types"),
        ("shared Hits : Hash(Int, Int)", "1:15 the type of a shared"),
        ("shared Hits : Table(Int)", "1:15 the type of a shared"),
        (
            "shared Hits : Table(Int, Int) = {}",
            "1:31 a shared table has",
        ),
    ];
    for (source, message) in cases {
        let found = error(source);
        assert!(found.starts_with(message), "{source}\n{found}");
        if !message.contains("has") {
            assert!(found.contains("shared Sessions : Table("), "{found}");
        }
    }
    for around in ["def f", "if true", "class A"] {
        let found = error(&format!("{around}\n  shared Hits : Table(Int, Int)\nend"));
        let message = "2:3 `shared` is only allowed directly in a file or a module";
        assert!(found.starts_with(message), "{around}\n{found}");
    }
}

// `supervisor`

#[test]
fn supervisor() {
    let source = "supervisor Root\n  restart :rest\n  limit 3, within: 5.seconds\n\n  \
                  # Goes first.\n  child Shop::Metrics\n  pool Mailer, size: 4\nend\nputs 1";
    let tree = "supervisor(Root restart(Rest) limit(3 5s) child(Shop::Metrics) pool(Mailer 4)); \
                puts(1)";
    check(source, tree);
    check("supervisor Root\nend", "supervisor(Root )");
}

#[test]
fn supervisor_words_are_ordinary_names() {
    check(
        "child = 1\npool 5\nrestart(2)\nlimit = 3\nsupervisor = 4\nputs supervisor, child",
        "child = 1; pool(5); restart(2); limit = 3; supervisor = 4; puts($supervisor, $child)",
    );
    check("x = 1\nsupervisor x", "x = 1; supervisor($x)");
}

#[test]
fn wrong_line_in_a_supervisor() {
    let limit = "`limit 3, within: 5.seconds`";
    let pool = "`pool Mailer, size: 4`";
    let cases = [
        ("restart :two", "2:11", "`restart :one`"),
        ("restart", "2:3", "`restart :one`"),
        ("limit 3", "2:9", limit),
        ("limit 3, within: 5", "2:20", limit),
        ("limit 3, within: 0.seconds", "2:20", limit),
        ("limit n, within: 5.seconds", "2:9", limit),
        ("pool Mailer", "2:8", pool),
        ("pool Mailer, size: 0", "2:22", pool),
        ("child metrics", "2:9", "`child Metrics`"),
        ("puts 1", "2:3", "`child Metrics`"),
    ];
    for (line, place, words) in cases {
        check_error(&format!("supervisor Root\n  {line}\nend"), place, &[words]);
    }
}

#[test]
fn repeated_line_in_a_supervisor() {
    for (line, word) in [
        ("restart :all", "`restart`"),
        ("limit 3, within: 5.seconds", "`limit`"),
    ] {
        let source = format!("supervisor Root\n  {line}\n  {line}\nend");
        check_error(&source, "3:3", &[word, "already"]);
    }
}

#[test]
fn supervisor_is_only_in_a_file() {
    for start in ["module A", "def f", "if true", "class A"] {
        let source = format!("{start}\n  supervisor Root\n  end\nend");
        check_error(&source, "2:3", &["directly in a file"]);
    }
}

#[test]
fn supervisor_with_another_name() {
    let source = "supervisor Payments\nend";
    check_error(source, "1:12", &["not supported yet"]);
}

#[test]
fn on_error_in_a_supervisor() {
    check(
        "supervisor Root\n  on_error Shop::Billing do |e, place|\n    puts e\n  end\n  child A\nend",
        "supervisor(Root child(A) on_error(Shop::Billing)(e : Error, place : String) { puts($e) })",
    );
    let form = "`on_error Billing do |e, place, actor|`";
    for (line, place) in [
        ("on_error do |e|\n  end", "2:12"),
        ("on_error billing do |e|\n  end", "2:12"),
        ("on_error Billing", "2:12"),
        ("on_error Billing do |a, b, c, d|\n  end", "2:33"),
    ] {
        check_error(&format!("supervisor Root\n  {line}\nend"), place, &[form]);
    }
}

// `on_error`

#[test]
fn on_error() {
    check(
        "on_error do |e, place, actor|\n  puts e\nend\nputs 1",
        "on_error(e : Error, place : String, actor : String?) { puts($e) }; puts(1)",
    );
    check("on_error do\nend", "on_error() {  }");
    check(
        "on_error do |e|\n  1\nrescue Error\n  2\nend",
        "on_error(e : Error) { begin { 1 } rescue Error { 2 } }",
    );
}

#[test]
fn on_error_is_an_ordinary_name() {
    check(
        "on_error = 5\nputs on_error",
        "on_error = 5; puts($on_error)",
    );
    check(
        "def on_error(x : Int)\nend\non_error(1)",
        "def on_error(x : Int) {  }; on_error(1)",
    );
    check("job.on_error do |e|\n  1\nend", "job.on_error() {|e| 1 }");
    check(
        "def f\n  on_error do\n    1\n  end\nend",
        "def f() { on_error() {|| 1 } }",
    );
}

#[test]
fn on_error_is_only_in_a_file() {
    for start in ["module A", "class A", "if true", "test \"a\" do", "loop do"] {
        let source = format!("{start}\n  on_error do |e|\n  end\nend");
        check_error(&source, "2:3", &["`on_error`", "directly in a file"]);
    }
}

#[test]
fn wrong_parameters_of_on_error() {
    for (params, place) in [
        ("a, b, c, d", "1:23"),
        ("e = 1", "1:16"),
        ("(a, b)", "1:14"),
        ("e : Error", "1:16"),
    ] {
        let source = format!("on_error do |{params}|\nend");
        check_error(&source, place, &["`on_error do |e, place, actor|`"]);
    }
}

#[test]
fn on_error_of_an_actor_in_a_file() {
    check_error("on_error Billing do |e|\nend", "1:10", &["all errors"]);
}

// `::` before a name

#[test]
fn root_path_in_a_call() {
    check("puts ::Http::MAX", "puts(::Http::MAX)");
    check("puts(::Http::MAX)", "puts(::Http::MAX)");
    check("puts ::A, ::B", "puts(::A, ::B)");
    check("::Http::Url.new(1)", "::Http::Url.new(1)");
    check("a = [::A, 1..::B]", "a = [::A, (1..::B)]");
    check("f\n::A.b", "f; ::A.b()");
}

#[test]
fn root_path_in_types() {
    let head = "def load(url : ::Http::Url, all : Array(::Http::Url)) : ::Http::Page? \
                raises ::Http::Timeout, ::Http::Refused";
    let body = parse(&format!("{head}\nend")).unwrap();
    assert_eq!(
        show(&body).matches("::Http::").count(),
        5,
        "{}",
        show(&body)
    );
}

#[test]
fn root_path_before_a_small_letter() {
    let text = "only a name with a capital letter can come after `::`: `::Http`";
    assert_eq!(error("::format(5)"), format!("1:3 {text}"));
    assert_eq!(error("puts ::format(5)"), format!("1:8 {text}"));
}

#[test]
fn root_path_in_a_declaration() {
    check_error("class ::User\nend", "1:7", &["class name", "`::`"]);
    check_error("module ::Shop\nend", "1:8", &["module name", "`::`"]);
    check_error("::MAX = 5", "1:1", &["`::MAX`"]);
}

// `rust def`

#[test]
fn rust_def() {
    let source = "rust def one(a : Int, b : String = \"x\") : Int raises RustError
internal rust def two
module A
  # Text.
  rust def three : Bool
  internal rust def four(a : (Int, String?))
end
puts 1
";
    let tree = dzyga_syntax::parse_one(source, 0).unwrap_or_else(|errors| panic!("{errors:?}"));
    let declared = dzyga_syntax::docs::declarations(&tree);
    let names: Vec<_> = declared
        .iter()
        .map(|one| (&*one.name, one.is_internal))
        .collect();
    let expected = [
        ("one", false),
        ("two", true),
        ("A", false),
        ("A.three", false),
        ("A.four", true),
    ];
    assert_eq!(names, expected);
}

#[test]
fn rust_is_an_ordinary_name() {
    check("rust = 1\nputs rust", "rust = 1; puts($rust)");
    check("class A\n  rust : Int\nend", "class A\n  rust : Int\nend");
}

#[test]
fn rust_def_in_a_wrong_place() {
    let only = "`rust def` is only allowed directly in a file or a module";
    for (source, place) in [
        ("class A\n  rust def f\nend", "2:3"),
        ("struct A\n  rust def f\nend", "2:3"),
        ("mixin A\n  rust def f\nend", "2:3"),
        ("actor A\n  rust def f\nend", "2:3"),
        ("extend Int\n  rust def f\nend", "2:3"),
        ("class A\n  private rust def f\nend", "2:11"),
        ("class A\n  internal rust def f\nend", "2:12"),
        ("def f\n  rust def g\nend", "2:3"),
        ("if true\n  rust def g\nend", "2:3"),
    ] {
        check_error(source, place, &[only]);
    }
}

#[test]
fn wrong_rust_def() {
    for (source, place, words) in [
        ("rust def ready? : Bool", "1:10", "`ready?`"),
        ("rust def go!", "1:10", "`go!`"),
        ("rust def match(a : Int) : Int", "1:10", "keyword in Rust"),
        ("rust def f(a : T) : T forall T", "1:30", "`forall`"),
        ("rust def f(&block)", "1:12", "`&block`"),
        ("rust def f(*rest : Int)", "1:12", "`*rest`"),
        ("rust def f(a, b) : Int", "1:12", "needs a type: `a : Int`"),
        ("rust def f(a : Int)\n  requires a > 1", "2:3", "one line"),
        ("rust def f : Int\n  ensures result > 1", "2:3", "one line"),
        ("rust def f : Int\n  1\nend", "3:1", "`end`"),
    ] {
        check_error(source, place, &[words]);
    }
}

#[test]
fn cut_rust_def() {
    let source = "internal rust def f(a : (Int, String?) = 1, b : Int) : Int raises RustError\n";
    for end in 0..=source.len() {
        let _ = parse(&source[..end]);
        let _ = parse(&source[end..]);
    }
}

#[test]
fn patches() {
    let source = "# Why\npatch Http::Client, until: \"1.4.0\"\n  # What\n  private def a(b : Int) : Int raises E\n    original + original(b) + original(b) { |x| x }\n  rescue e : E\n    original.size\n  end\n\n  def self.open\n    puts \"#{original}\"\n  end\nend";
    check(
        source,
        "patch Http::Client, until: \"1.4.0\"\n  private def a(b : Int) : Int raises E { begin { \
         ((original + original($b)) + original($b) {|x| $x }) } rescue $e : E { original.size() } }\n  \
         def self.open() { puts(<#{original}>) }\nend",
    );
    check(
        "patch = 1\noriginal = 2\nuntil_now = 3\npatch + original",
        "patch = 1; original = 2; until_now = 3; ($patch + $original)",
    );
}

#[test]
fn wrong_patches() {
    let body = "\n  def a\n  end\nend";
    for (header, at) in [
        ("patch Http::Client, until: 1.4", "1.4"),
        ("patch Http::Client, until: \"1.#{x}\"", "\"1.#{x}\""),
        ("patch Http::Client, since: \"1.4.0\"", "since"),
        ("patch Http::Client, \"1.4.0\"", "\"1.4.0\""),
        ("patch Array(Int)", "("),
    ] {
        let source = format!("{header}{body}");
        let found = parse(&source).unwrap_err().remove(0);
        assert!(
            source[found.span.start..].starts_with(at),
            "{header}: {found:?}"
        );
        if header.contains("until") {
            assert!(found.message.contains("until: \"1.4.0\""), "{found:?}");
        }
    }
    for line in [
        "total : Int = 0",
        "include Cache",
        "LIMIT = 1",
        "private",
        "rust def b : Int",
        "class A\n  end",
    ] {
        let source = format!("patch Http::Client\n  {line}{body}");
        let found = parse(&source).unwrap_err().remove(0);
        assert!(
            source[found.span.start..].starts_with(line),
            "{line}: {found:?}"
        );
    }
    let message = error("patch Http::Client\nend");
    assert!(message.contains("no method in this patch"), "{message}");
    let message = error("patch Http::Client\n  def a\n    original { 1 }\n  end\nend");
    assert!(message.contains("`original(...) { ... }`"), "{message}");
}

#[test]
fn places_of_patches() {
    let patch = "patch Http::Url\n  def a\n  end\nend";
    for around in ["module A", "class A", "def a", "if true", "mixin A"] {
        let source = format!("{around}\n{patch}\nend");
        let found = parse(&source).unwrap_err().remove(0);
        assert_eq!(found.span.start, around.len() + 1, "{found:?}");
        assert!(
            found
                .message
                .contains("`patch` is only allowed directly in a file"),
            "{found:?}"
        );
    }
}

#[test]
fn second_names_of_types() {
    check(
        "type Rows = Array(Int)\ninternal type Pairs(T) =\n  Array((T, T))",
        "type Rows = Array(Int); type Pairs(T) = Array(tuple(T, T))",
    );
    check("type = 5\ntype", "type = 5; $type");
    for (source, expected) in [
        ("type Rows", ""),
        (
            "type rows = Array(Int)",
            "1:6 the name of a type starts with a capital letter",
        ),
        (
            "type Id = Int | String",
            "1:15 a value of several types is an `enum`",
        ),
        (
            "def f\n  type Rows = Array(Int)\nend",
            "2:3 `type` inside other code",
        ),
    ] {
        if expected.is_empty() {
            assert!(parse(source).is_ok(), "{source}");
        } else {
            let error = error(source);
            assert!(error.starts_with(expected), "{source}: {error}");
        }
    }
}
