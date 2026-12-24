use std::fs;
use std::path::{Path, PathBuf};

use dzyga_syntax::ast::{
    Arg, BlockArg, Branch, Class, ClassKind, Def, Enum, Expr, ExprKind, Group, GroupItemKind,
    GroupName, Let, Mark, Param, Pattern, PatternKind, Slot, SlotKind, StrPiece, Type, TypeKind,
};
use dzyga_syntax::{Sources, lex, parse};

/// Дерево со всеми скобками. `$x` это переменная, `x` имя, которое парсер не нашёл,
/// `{a?.b()}` цепочка с `?.` до её конца.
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
        ExprKind::Super { args, block } => {
            let args = args.as_ref();
            let args = args.map_or(String::new(), |args| format!("({})", list(args, arg)));
            let block = block.as_ref().map_or(String::new(), block_arg);
            format!("super{args}{block}")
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
        ExprKind::Try(value) => format!("(try {})", expr(value)),
        ExprKind::Splat(value) => format!("*{}", expr(value)),
        ExprKind::Ternary { condition, yes, no } => {
            format!("({} ? {} : {})", expr(condition), expr(yes), expr(no))
        }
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
        ExprKind::Class(class) => show_class(class),
        ExprKind::Enum(declared) => show_enum(declared),
        ExprKind::Module(module) => {
            format!("module {}\n{}end", module.name, items(&module.body))
        }
        ExprKind::Lambda(lambda) => {
            let params = list(&lambda.params, param);
            format!("->({params}) {{ {} }}", show(&lambda.body))
        }
        ExprKind::Assert(condition) => format!("assert {}", expr(condition)),
        ExprKind::Test(test) => format!("test {:?} {{ {} }}", test.name, show(&test.body)),
        ExprKind::Group(group) => show_group(group),
    }
}

fn show_group(group: &Group) -> String {
    let name = match &group.name {
        GroupName::Text(name) => format!("{name:?}"),
        GroupName::Path(path) => path.join("::"),
    };
    let items = group.items.iter().map(|item| match &item.kind {
        GroupItemKind::Let(value) => show_let(value),
        GroupItemKind::Before(body) => format!("before {{ {} }}", show(body)),
        GroupItemKind::After(body) => format!("after {{ {} }}", show(body)),
        GroupItemKind::Test(test) => format!("it {:?} {{ {} }}", test.name, show(&test.body)),
        GroupItemKind::Group(group) => show_group(group),
    });
    let items: Vec<String> = items.collect();
    format!("group {name} {{ {} }}", items.join("; "))
}

fn show_let(value: &Let) -> String {
    let written = value
        .ty
        .as_ref()
        .map_or(String::new(), |t| format!(" : {}", ty(t)));
    format!("let {}{written} = {}", value.name, expr(&value.value))
}

/// `in образцы if условие { тело }`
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

fn show_enum(declared: &Enum) -> String {
    let mut text = format!("enum {}\n", declared.name);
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

/// Обе записи блока выглядят одинаково: ` {|a, b| ... }`. Лямбда вместо блока: ` &$f`.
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
        text += &format!(" : {}", ty(t));
    }
    if let Some(value) = &p.default {
        text += &format!(" = {}", expr(value));
    }
    text
}

fn show_def(def: &Def) -> String {
    let params = list(&def.params, param);
    let mut head = format!("def {}({params})", def.name);
    if let Some(result) = &def.result {
        head += &format!(" : {}", ty(result));
    }
    if !def.raises.is_empty() {
        head += &format!(" raises {}", list(&def.raises, ty));
    }
    if !def.forall.is_empty() {
        head += &format!(" forall {}", def.forall.join(", "));
    }
    format!("{head} {{ {} }}", show(&def.body))
}

/// Поля и методы на отдельных строках: сначала все поля, потом все методы, потом остальное.
/// Если в теле есть строка `private`, то всё по порядку в файле.
fn show_class(class: &Class) -> String {
    let word = match class.kind {
        ClassKind::Class => "class",
        ClassKind::Struct => "struct",
        ClassKind::Error => "error",
    };
    let parent = class.parent.as_ref();
    let parent = parent.map_or(String::new(), |parent| {
        format!(" < {}", parent.path.join("::"))
    });
    let mut text = format!("{word} {}{parent}\n", class.name);
    let above = |span: dzyga_syntax::Span| class.privates.contains(&span);
    let line = |span: &dzyga_syntax::Span| (span.start, "  private\n".to_string());
    let mut lines: Vec<(usize, String)> = class.privates.iter().map(line).collect();
    for field in &class.fields {
        let mark = match field.mark {
            Some((_, span)) if above(span) => "",
            Some((Mark::Private, _)) => "private ",
            Some((Mark::Writable, _)) => "writable ",
            None => "",
        };
        let lazy = if field.lazy { "lazy " } else { "" };
        let mut line = format!("  {mark}{lazy}{} : {}", field.name, ty(&field.ty));
        if let Some(value) = &field.default {
            line += &format!(" = {}", expr(value));
        }
        lines.push((field.span.start, line + "\n"));
    }
    for method in &class.methods {
        let private = match method.private {
            Some(span) if !above(span) => "private ",
            _ => "",
        };
        let def = show_def(&method.def);
        let def = if method.on_class {
            def.replacen("def ", "def self.", 1)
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

/// Тело модуля или константы и типы класса, с отступом.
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

/// Как `check`, но `x`, `y` и `items` уже переменные.
#[track_caller]
fn check_locals(source: &str, expected: &str) {
    check(
        &format!("x = 1\ny = 2\nitems = 3\n{source}"),
        &format!("x = 1; y = 2; items = 3; {expected}"),
    );
}

/// Первая ошибка: `строка:столбец сообщение`.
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
    check("try a..b", "(try (a..b))");
    check("try a rescue b", "((try a) rescue b)");
    check("v = try a rescue b", "v = ((try a) rescue b)");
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
    check_error("a > b > c", "1:7", &["два сравнения подряд"]);
}

#[test]
fn compound_bit_assignments() {
    check_locals("x |= 1", "$x |= 1");
    check_locals("x ^= 1", "$x ^= 1");
    check_locals("x >>= 1", "$x >>= 1");
    check("user.flags &= 3", "user.flags() &= 3");
    check_locals("items[0] <<= 2", "$items[0] <<= 2");
    check_error("MAX |= 1", "1:1", &["константу `MAX` менять нельзя"]);
    check_error("a, b |= t", "1:6", &["`|=` работает с одной переменной"]);
    check_error("a = b |= 1", "1:7", &["не ждали здесь: `|=`"]);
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
    let message = "два сравнения подряд писать нельзя, соедини их через `&&`";
    assert_eq!(error("a < b < c"), format!("1:7 {message}"));
    assert_eq!(error("a == b != c"), format!("1:8 {message}"));
    assert_eq!(error("a..b..c"), "1:5 два диапазона подряд писать нельзя");
}

#[test]
fn try_in_the_middle_needs_parens() {
    check("a + (try b)", "(a + (try b))");
    check("puts try f(1)", "puts((try f(1)))");
    check("try f 1", "(try f(1))");
    assert!(error("a + try b").contains("берём в скобки"));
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
        "1:5 непонятный минус, напиши `foo - 1` или `foo(-1)`"
    );
    assert_eq!(
        error("a.b -x"),
        "1:5 непонятный минус, напиши `a.b - x` или `a.b(-x)`"
    );
}

#[test]
fn variable_is_known_only_after_assignment() {
    check("x = x\nx = x", "x = x; $x = $x");
    // `+=` переменную не создаёт: это может быть поле.
    check("n += 1\nn", "n += 1; n");
    // Снаружи переменная из тела не видна.
    assert!(error("if a\n  v = 1\n  v\nend\nv").starts_with("5:1"));
    assert!(error("for n in 1..2\n  n\nend\nn").starts_with("4:1"));
    // `def` не видит переменные верхнего уровня, а они его параметры.
    check(
        "x = 1\ndef f(a : Int)\n  x\n  a\nend\nx\na",
        "x = 1; def f(a : Int) { x; $a }; $x; a",
    );
}

#[test]
fn variable_lives_until_end() {
    assert_eq!(
        error("if a\n  v = 1\nend\nputs v"),
        "4:6 `v` создана внутри `if` и здесь не видна. Напиши `v = if ...` или создай её до `if`"
    );
    assert_eq!(
        error("while a\n  v = 1\nend\nputs \"#{v}\""),
        "4:9 `v` создана внутри `while` и здесь не видна. Создай её до `while`"
    );
    assert!(error("if a\n  v = 1\nelse\n  v\nend").starts_with("4:3"));
    assert!(error("if a\n  v = 1\nend\nv += 1").starts_with("4:1"));
    // Новая переменная с тем же именем, вызов с аргументом и своя функция.
    check("if a\n  v = 1\nend\nv = 2\nv", "if a { v = 1 }; v = 2; $v");
    check("if a\n  v = 1\nend\nv 2", "if a { v = 1 }; v(2)");
    check(
        "if a\n  v = 1\nend\nv\ndef v\nend",
        "if a { v = 1 }; v; def v() {  }",
    );
    // Переменная, созданная до `if`, внутри меняется.
    check("v = 1\nif a\n  v = 2\nend\nv", "v = 1; if a { $v = 2 }; $v");
}

#[test]
fn new_variable_with_trailing_if() {
    assert_eq!(
        error("v = 1 if a"),
        "1:1 `v` больше нигде не видна, напиши `v = if ... then ... end`"
    );
    check(
        "v = 1\nv = try a rescue b if c",
        "v = 1; if c { $v = ((try a) rescue b) }",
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
        assert!(error(bad).contains("не ждали здесь"), "{bad}");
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
    assert_eq!(error("puts add 2, 3"), "1:6 здесь нужны скобки: `add(...)`");
    assert!(error("f(a: 1, 2)").contains("после именованного нельзя"));
    assert!(error("f(a: 1, a: 2)").contains("уже есть"));
    assert!(error("f(1,)").contains("не ждали здесь: `)`"));
}

#[test]
fn lines() {
    check("a +\n  b", "(a + b)");
    check("v =\n  1", "v = 1");
    check("a\n  # пояснение\n  .b\n  ?.c", "{a.b()?.c()}");
    check("a # раз\n- b", "a; (-b)");
    check("[1,\n 2]", "[1, 2]");
    check("v = 1..\nb", "v = (1..); b");
    check("", "");
    check("\n\n# пусто\n", "");
    assert!(error("a b c d e)").contains("скобки"));
    assert_eq!(error("1 2"), "1:3 не ждали здесь: `2`");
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
    assert_eq!(error("a = b = 0"), "1:7 не ждали здесь: `=`");
    assert!(error("f(x = 1)").starts_with("1:5"));
    assert!(error("MAX += 5").contains("менять нельзя"));
    assert!(error("MAX ??= 5").contains("менять нельзя"));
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
        assert!(error(bad).contains("сюда нельзя присвоить"), "{bad}");
    }
    assert!(error("x: Int = 1").contains("нужен пробел"));
    assert!(error("x : Int").contains("значение переменной"));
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
    // Точки и индекс.
    check("a?.b.c[0].d", "{a?.b().c()[0].d()}");
    check("a?.b?.c.d", "{a?.b()?.c().d()}");
    // Скобки.
    check("(a?.b).c", "{a?.b()}.c()");
    // Оператор.
    check("a?.b.c ?? d.e", "({a?.b().c()} ?? d.e())");
    check("-a?.b + 1", "((-{a?.b()}) + 1)");
    // Новая строка.
    check("a?.b\n  .c", "{a?.b().c()}");
    // Аргументы и блок цепочку не кончают, внутри них цепочки свои.
    check("a?.f(b?.c, d.e).g", "{a?.f({b?.c()}, d.e()).g()}");
    check("a?.each { |n| n?.x }.y", "{a?.each() {|n| {$n?.x()} }.y()}");
    check("a?.f 1, 2", "{a?.f(1, 2)}");
    check("a.b.c", "a.b().c()");
}

#[test]
fn bang_in_a_declared_name() {
    let message = "`save!` не объявляют: он сам получается из `def save`";
    for (source, place) in [
        ("def save! : Int\n  1\nend", "1:5"),
        ("module M\n  def save! : Int\n    1\n  end\nend", "2:7"),
        ("class A\n  def save! : Int\n    1\n  end\nend", "2:7"),
        ("struct A\n  def save! : Int\n    1\n  end\nend", "2:7"),
        ("class A\n  def self.save! : Int\n    1\n  end\nend", "2:12"),
    ] {
        assert_eq!(error(source), format!("{place} {message}"), "{source}");
    }
    let param = "у параметра в имени не бывает `!`";
    assert_eq!(error("def f(x! : Int)\nend"), format!("1:7 {param}"));
    assert_eq!(error("def f(&x!)\nend"), format!("1:8 {param}"));
    assert_eq!(error("items.each { |x!| puts 1 }"), format!("1:15 {param}"));
    assert_eq!(error("->(x! : Int) { 1 }"), format!("1:4 {param}"));
    assert_eq!(
        error("for x! in items\nend"),
        "1:5 у переменной в имени не бывает `!`"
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
    assert_eq!(error("break"), "1:1 `break` вне цикла и блока");
    assert_eq!(error("x = 1\nif a\n  b"), "2:1 не хватает `end` для `if`");
    assert!(error("while a do\nend").contains("новая строка"));
    assert!(error("end").contains("не ждали здесь: `end`"));
}

// Блоки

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
    assert!(error("a.map { |n n }").contains("`,` или `|`"));
    assert!(error("a.map { | | 1 }").contains("нужно имя параметра"));
}

#[test]
fn unclosed_block() {
    let brace = "не хватает `}` для `{`";
    let word = "не хватает `end` для `do`";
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
    // Команды внутри блока считаются отдельно.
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
    let message = "нужно: новая строка, а здесь `do`";
    assert_eq!(error("while ready do\nend"), format!("1:13 {message}"));
    assert_eq!(error("for n in items do\nend"), format!("1:16 {message}"));
}

#[test]
fn block_goes_only_to_a_call() {
    assert_eq!(
        error("x = 1\nx { 2 }"),
        "2:3 `x` это переменная, блок ей передать нельзя"
    );
    assert_eq!(
        error("a.map { 1 } { 2 }"),
        "1:13 у этого вызова блок уже есть"
    );
    assert!(error("1 do\nend").contains("не ждали здесь: `do`"));
    assert!(error("a.b { 1 } = 2").contains("сюда нельзя присвоить"));
}

#[test]
fn names_of_block_parameters() {
    let taken = "`n` уже есть, назови параметр блока иначе";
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
    // После блока имя снова свободно.
    check(
        "a.b { |n| n }\na.b { |n| n }",
        "a.b() {|n| $n }; a.b() {|n| $n }",
    );
}

#[test]
fn variable_from_a_block() {
    assert_eq!(
        error("a.each { |n| v = n }\nputs v"),
        "2:6 `v` создана внутри блока и здесь не видна. Создай её до блока"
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
        let expected = format!("значение у `{word}` бывает только в блоке");
        assert!(error(source).ends_with(&expected), "{source}");
    }
}

// Лямбды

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
    let body = "нужно: тело лямбды, `{ ... }` или `do ... end`, а здесь";
    let cases = [
        (
            "f = -> { 5 }",
            "1:5 у лямбды нужны скобки: `->() { ... }`".to_string(),
        ),
        ("->(x : Int)\n{ x }", format!("1:12 {body} конец строки")),
        ("->(x : Int)", format!("1:12 {body} конец кода")),
        (
            "f = ->(x : Int) do\n  x\n",
            "1:17 не хватает `end` для `do`".to_string(),
        ),
        (
            "f = ->(x : Int) {\n  x\n",
            "1:17 не хватает `}` для `{`".to_string(),
        ),
        (
            "->(x : Int = 1) { x }",
            "1:12 у параметра лямбды не бывает значения по умолчанию".to_string(),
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
    let taken = "`x` уже есть, назови параметр лямбды иначе";
    assert_eq!(error("x = 1\n->(x : Int) { x }"), format!("2:4 {taken}"));
    assert_eq!(
        error("def f(x : Int)\n  ->(x) { x }\nend"),
        format!("2:6 {taken}")
    );
    assert_eq!(
        error("->(a, a) { a }"),
        "1:7 `a` уже есть, назови параметр лямбды иначе"
    );
    check("->(_, _) { 1 }", "->(_, _) { 1 }");
    // После лямбды имя снова свободно.
    check("->(n) { n }\n->(n) { n }", "->(n) { $n }; ->(n) { $n }");
}

#[test]
fn variable_from_a_lambda() {
    assert_eq!(
        error("f = ->() { v = 1 }\nputs v"),
        "2:6 `v` создана внутри лямбды и здесь не видна. Создай её до лямбды"
    );
    assert!(error("f = ->(n) { n }\nputs n").starts_with("2:6"));
    // Своей переменной лямбда ещё не видит.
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
        let expected = format!("{place} `{word}` в лямбде нет, выйти из неё можно через `return`");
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
    let last = "аргумент с `&` должен быть последним";
    assert_eq!(error("repeat(&double, 3, 1)"), format!("1:8 {last}"));
    assert_eq!(error("repeat(&a, &b)"), format!("1:8 {last}"));
    assert_eq!(
        error("items.map(&double) { |n| n }"),
        "1:20 у этого вызова блок уже есть"
    );
    assert_eq!(
        error("items.map &double do |n|\n  n\nend"),
        "1:19 у этого вызова блок уже есть"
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
    assert!(error("def f\n  def g\n  end\nend").contains("внутри другого кода"));
    assert!(error("if a\n  def g\n  end\nend").contains("внутри другого кода"));
    assert!(error("def f(a : Int, a : Int)\nend").contains("уже есть"));
    assert!(error("def f(&a : Int -> Int, b : Int)\nend").contains("последним"));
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
        "1:9 тип лямбды берём в скобки: `(Int -> User)`"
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
    assert!(error(r##""#{}""##).contains("нужно выражение"));
    assert_eq!(error(r##""a #{1 2}""##), "1:8 не ждали здесь: `2`");
}

#[test]
fn minus_inside_interpolation() {
    check(
        r##"x = 1
"#{x -1}""##,
        "x = 1; <#{($x - 1)}>",
    );
    assert!(error(r##""#{x -1}""##).starts_with("1:6 непонятный минус"));
}

#[test]
fn errors_point_to_the_right_place() {
    let cases = [
        ("greet(name: \"Аня\", \"Привет\")", "1:20 обычный аргумент"),
        ("x: Int = 1", "1:2 перед типом нужен пробел: `x : Int`"),
        ("f(1, 2,)", "1:8 не ждали здесь: `)`"),
        ("def f\n  def g\n  end\nend", "2:3 `def` внутри"),
        ("if a\n  def g\n  end\nend", "2:3 `def` внутри"),
        ("def f(a : Int, a : Int)\nend", "1:16 параметр `a` уже есть"),
        ("next", "1:1 `next` вне цикла"),
        ("for n in 1..2 do\nend", "1:15 нужно: новая строка"),
        ("1 = 2", "1:1 сюда нельзя присвоить"),
        ("a + try b", "1:5 `try` посередине"),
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
fn names_what_it_cannot_do_yet() {
    let cases = [
        ("enum Option(T)\n  none\nend", "`enum` с параметрами"),
        ("enum A\n  def text : String\n  end\nend", "методы в `enum`"),
        (
            "case a\n  in [a, b] then 1\nend",
            "разбирать массивы в ветке `in`",
        ),
        (
            "case a\n  in (a, b) then 1\nend",
            "разбирать кортежи в ветке `in`",
        ),
        ("struct Pair(T)\nend", "структуры с параметрами"),
        ("class IntStack < Stack(Int)\nend", "родителя с параметрами"),
        ("class Stack(T)\nend", "классы с параметрами"),
        ("class A\n  include B\nend", "`include` внутри класса"),
        ("module A\n  actor Account\n  end\nend", "`actor`"),
        (
            "module A\n  internal class Parser\n  end\nend",
            "`internal`",
        ),
        ("actor Account\nend", "`actor`"),
        ("private def f\nend", "`private`"),
        ("stub Http.get(url : String) : String", "`stub`"),
        (
            "->((a, b)) { a }",
            "разбирать кортежи в параметрах `def` и лямбды",
        ),
        (
            "def f((a, b) : (Int, Int))\nend",
            "разбирать кортежи в параметрах `def` и лямбды",
        ),
        ("sql\"x\"", "макрос `sql\"...\"`"),
        ("def f(n : Int)\n  requires n > 0\nend", "`requires`"),
        ("def f(a : borrow Int)\nend", "`borrow`"),
        ("f(move a)", "`move`"),
        ("internal class A\nend", "`internal`"),
        ("Stack(Int).new", "тип с параметрами в выражении"),
    ];
    for (source, what) in cases {
        let message = error(source);
        assert!(
            message.ends_with(&format!("пока не умею {what}")),
            "{message}"
        );
    }
    // Те же слова как обычные имена.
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
        "try ".repeat(deep),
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
        assert!(error(&source).contains("слишком глубокая вложенность"));
    }
    assert!(error(&format!("1{}", " + 1".repeat(deep))).contains("слишком длинное"));
    assert!(error(&format!("1{}", " | 1".repeat(deep))).contains("слишком длинное"));
    assert!(error(&format!("a{}", ".b".repeat(deep))).contains("слишком длинное"));
}

// `&:имя`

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
        panic!("нужен вызов с блоком");
    };
    let span = block.span();
    assert_eq!(&source[span.start..span.end], "&:to_i!");
}

#[test]
fn wrong_method_name_instead_of_a_block() {
    let last = "аргумент с `&` должен быть последним";
    check_error("repeat(&:abs, 3, 1)", "1:8", &[last]);
    let taken = "у этого вызова блок уже есть";
    check_error("items.map(&:name) { |n| n }", "1:19", &[taken]);
    check_error("items.map &:name do |n| n end", "1:18", &[taken]);

    let name = "после `&:` нужно имя метода";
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

// Коллекции и кортежи

/// Ошибка целиком, без текста программы.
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
    // Лямбда и блок внутри значения закрывают свои скобки сами.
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
    // Дальше первой команды и после параметров это не `Hash`.
    check_error("puts {\n  a\n  1 => 2\n}", "3:5", &["не ждали здесь"]);
    check_error("puts { |a| a => 1 }", "1:14", &["не ждали здесь"]);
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
    let lost = "не хватает `}` для `{`";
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
    // Скобка есть, забыли запятую.
    check_error("x = {\n  1 => 2\n  3 => 4\n}", "3:3", &["`,` или `}`"]);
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
    assert!(error("ITEMS[]").contains("нужен индекс"));
    check_error("x = Set [1]", "1:9", &["пробел не нужен"]);
    assert!(error("Set[0] = 1").contains("сюда нельзя присвоить"));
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
    let short = "в кортеже минимум два значения";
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
    check_error("x = {\"a\" => 1,}", "1:15", &["не ждали здесь: `}`"]);
    check_error("Set[1,]", "1:7", &["не ждали здесь: `]`"]);
    check_error("(1, 2,)", "1:7", &["не ждали здесь: `)`"]);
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
        check_error(source, place, &["в скобках минимум два имени"]);
    }
}

#[test]
fn names_in_groups_of_a_block() {
    check_error(
        "a = 1\npairs.each { |(a, b)| puts b }",
        "2:16",
        &["`a` уже есть"],
    );
    check_error("f { |(x, y), x| y }", "1:14", &["`x` уже есть"]);
    check_error("f { |(x, x)| x }", "1:10", &["`x` уже есть"]);
    check("f { |(_, _), _| 1 }", "f() {|(_, _), _| 1 }");
    check_error("f { |(x, y)| x }\nputs y", "2:6", &["внутри блока"]);
    check_error(
        "class A\n  x : Int\n  def f\n    a { |(x, y)| y }\n  end\nend",
        "4:11",
        &["`x` это поле"],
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
    // Имя снаружи занять можно.
    check("a = 1\nfor (a, b) in t\nend", "a = 1; for (a, b) in t {  }");
    check_error(
        "for a, b, c in items\nend",
        "1:11",
        &["`for (a, b, c) in ...`"],
    );
    check_error("for a, a in t\nend", "1:8", &["`a` здесь уже есть"]);
    check_error("for (a) in t\nend", "1:5", &["минимум два"]);
    check_error("for a, b in t\nend\nb", "3:1", &["внутри `for`"]);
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
    assert!(error("puts a, b = 1").contains("сюда нельзя присвоить"));
    // Переменная из закрытого тела здесь создаётся заново.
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
        ("*a, *b = items", "1:5", "только одно место с `*`"),
        ("*a = items", "1:1", "`a = [*items]`"),
        ("*_ = items", "1:1", "ещё одно место"),
        ("a, * = items", "1:4", "`*_`"),
        ("*, a = items", "1:1", "`*_`"),
        ("a, *user.names = items", "1:4", "только переменные"),
        ("a, *MAX = items", "1:4", "только переменная"),
        ("a, *items[0] = items", "1:4", "только переменные"),
        ("a, *(b, c) = items", "1:4", "только переменная"),
        ("(a, *b), c = t", "1:5", "`*` в скобках"),
        ("pairs.each { |(a, *b)| puts a }", "1:19", "`*` в скобках"),
        ("pairs.each { |*b| puts b }", "1:15", "`*`"),
        ("for (a, *b) in pairs\nend", "1:9", "`*` в скобках"),
        ("for *a in pairs\nend", "1:5", "имя переменной"),
        ("a, *a = items", "1:5", "`a` здесь уже есть"),
        ("*a, a = items", "1:5", "`a` здесь уже есть"),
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
        // Без начала `..` не бывает целым диапазоном, поэтому ждём конец на новой строке.
        ("x = ..\n  5", "x = (..5)"),
        ("x = 1..\n5", "x = (1..); 5"),
    ] {
        check(source, expected);
    }
    for (source, place, part) in [
        ("..5", "1:1", "`(..5)`"),
        ("x = 1\n  ..5", "2:3", "прошлую строку"),
        ("x == ..5", "1:6", "`(..5)`"),
        ("1 + ..5", "1:5", "`(..5)`"),
        ("a ?? ..5", "1:6", "`(..5)`"),
        ("!..5", "1:2", "`(..5)`"),
        ("x = ..", "1:5", "нужен конец"),
        ("items[..]", "1:7", "нужен конец"),
        ("x = (...)", "1:6", "нужен конец"),
        ("x = ..5..6", "1:8", "два диапазона подряд"),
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
        check_error(source, place, &["только переменные"]);
    }
    check_error("a, a = t", "1:4", &["`a` здесь уже есть"]);
    check_error("a, (b, a) = t", "1:8", &["`a` здесь уже есть"]);
    check_error("a : Int, b = t", "1:3", &["тип у них не пишем"]);
    check_error("a, b : Int = t", "1:6", &["тип у них не пишем"]);
    check_error("a, b += t", "1:6", &["`+=`"]);
    check_error("a, b ??= t", "1:6", &["`??=`"]);
    check_error("(a, b) = t", "1:1", &["`a, b = ...`"]);
    check_error("((a, b), c) = t", "1:1", &["`(a, b), c = ...`"]);
    check_error("(a), b = t", "1:1", &["минимум два"]);
    check_error("a, b = t = 1", "1:10", &["не ждали здесь: `=`"]);
    let field = "class A\n  writable count : Int\n  def f\n    count, sum = t\n  end\nend";
    check_error(field, "4:5", &["`count` это поле"]);
    let param = "class A\n  a : Int\n  def f(a : Int)\n    a, b = t\n  end\nend";
    check_error(param, "4:5", &["`a` здесь параметр", "`self.a`"]);
}

#[test]
fn several_variables_with_trailing_if() {
    check_error("a = 1\na, b = t if ready", "2:4", &["`b` больше нигде"]);
    check_error("(a, b), _ = t if ready", "1:2", &["`a` больше нигде"]);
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
    ] {
        check_error(source, place, &["берём в скобки", advice]);
    }
    check_error("x = 1,", "1:6", &["не ждали здесь: `,`"]);
    check(
        "def f\n  return (1, 2)\nend",
        "def f() { return tuple(1, 2) }",
    );
}

// Классы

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
        ("class user\nend", "1:7 имя класса пишем с большой буквы"),
        (
            "class A\n  puts 1\nend",
            "2:3 прямо в классе могут быть только поля, `def`, константы",
        ),
        (
            "class A\n  5\nend",
            "2:3 прямо в классе могут быть только поля, `def`, константы",
        ),
        ("class A end", "1:9 нужно: новая строка"),
        ("if a\n  class User\n  end\nend", "2:3 `class` внутри"),
        ("def f\n  class User\n  end\nend", "2:3 `class` внутри"),
        ("f { class User\n  end }", "1:5 `class` внутри"),
        ("while a\n  class User\n  end\nend", "2:3 `class` внутри"),
        (
            "f = ->() do\n  class User\n  end\nend",
            "2:3 `class` внутри",
        ),
        ("x = class User\nend", "1:5 `class` внутри"),
        (
            "class A\n  def f\n    class B\n    end\n  end\nend",
            "3:5 `class` внутри",
        ),
        ("puts 1\nclass A\n  x : Int\n", "2:1 не хватает `end`"),
        (
            "class A\n  def f\n    def g\n    end\n  end\nend",
            "3:5 `def` внутри",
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
    // Слова пометок остаются обычными именами.
    check(
        "class A\n  private : Int\n  private writable : Int\nend",
        "class A\n  private : Int\n  private writable : Int\nend",
    );
    let cases = [
        (
            "count = 0",
            "2:3 у поля нужен тип, например `count : Int = 0`",
        ),
        ("name", "2:3 у поля нужен тип, например `name : Int = 0`"),
        (
            "name: String",
            "2:7 перед типом нужен пробел: `name : String`",
        ),
        ("private writable name : String", "2:11 пометка уже есть"),
        ("writable private name : String", "2:12 пометка уже есть"),
        (
            "writable def name : String\n  end",
            "2:3 `writable` бывает только у поля",
        ),
        ("writable", "2:3 после `writable` нужно поле"),
        ("name : String\n  name : Int", "3:3 поле `name` уже есть"),
        ("next : Int", "2:3 `next` это слово языка"),
        ("ready? : Bool", "2:3 у поля в имени не бывает `?` и `!`"),
        ("ready! : Bool", "2:3 у поля в имени не бывает `?` и `!`"),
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
        // Место среди операторов.
        (
            "x = a || b ? 1 : 2 rescue 3",
            "x = (((a || b) ? 1 : 2) rescue 3)",
        ),
        ("try a ? b : c", "(try (a ? b : c))"),
        ("a ? 1..2 : 3", "(a ? (1..2) : 3)"),
        ("a ? 1 : 2..3", "(a ? 1 : (2..3))"),
        ("1..2 ? 3 : 4", "((1..2) ? 3 : 4)"),
        ("puts 1 if a ? b : c", "if (a ? b : c) { puts(1) }"),
        ("a ? b : c if d", "if d { (a ? b : c) }"),
        ("a ? (try b) : (try c)", "(a ? (try b) : (try c))"),
        // Подряд.
        ("a ? 1 : b ? 2 : 3", "(a ? 1 : (b ? 2 : 3))"),
        ("a ? b ? 1 : 2 : 3", "(a ? (b ? 1 : 2) : 3)"),
        // Имя с `?` и символы.
        ("list.empty? ? 1 : 2", "(list.empty?() ? 1 : 2)"),
        ("ready? ? 1 : 2", "(ready? ? 1 : 2)"),
        ("ok ? :yes : :no", "(ok ? :yes : :no)"),
        // Другие записи с `?` и `:`.
        ("a ?? b ? c : d", "((a ?? b) ? c : d)"),
        ("a?.b ? c : d", "({a?.b()} ? c : d)"),
        ("x : Int? = a ? 1 : 2", "x : Int? = (a ? 1 : 2)"),
        ("f(size: a ? 1 : 2)", "f(size: (a ? 1 : 2))"),
        (
            "puts size: a ? 1 : 2, b: 3",
            "puts(size: (a ? 1 : 2), b: 3)",
        ),
        (
            "puts n > 3 ? \"да\" : \"нет\"",
            "puts(((n > 3) ? <\"да\"> : <\"нет\">))",
        ),
        (
            "puts n > 3 ? \"да\" : \"нет\", 5",
            "puts(((n > 3) ? <\"да\"> : <\"нет\">), 5)",
        ),
        ("x = {a ? 1 : 2 => 3}", "x = hash{(a ? 1 : 2) => 3}"),
        ("a ? {\"x\" => 1} : {}", "(a ? hash{<\"x\"> => 1} : hash{})"),
        ("a ? f(x ?.b) : c", "(a ? f({x?.b()}) : c)"),
        ("a ? x ?.b : c", "(a ? {x?.b()} : c)"),
        ("a ? -1 : b - 1", "(a ? (-1) : (b - 1))"),
        ("a ? [1] : b[0]", "(a ? [1] : b[0])"),
        // Новая строка после `?` и `:`.
        ("x = a ?\n  b :\n  c\ny", "x = (a ? b : c); y"),
        ("x = a ? # раз\n\n  b : # два\n  c", "x = (a ? b : c)"),
        ("f(\n  a ?\n    b :\n    c,\n)", "f((a ? b : c))"),
        (
            "puts a ? b : c, d ?\n  1 :\n  2",
            "puts((a ? b : c), (d ? 1 : 2))",
        ),
    ] {
        check(source, tree);
    }
}

/// Строка после `?`, `:` и оператора похожа на поле, но это продолжение значения.
#[test]
fn ternary_in_a_field() {
    let field = |value: &str| format!("class A\n  limit : Int = {value}\n  last : Int?\nend");
    for (value, tree) in [
        ("DEBUG ?\n    low :\n    high", "(DEBUG ? low : high)"),
        (
            "DEBUG ? 1 :\n    # пояснение\n    low ? 2 : 3",
            "(DEBUG ? 1 : (low ? 2 : 3))",
        ),
        ("DEBUG ? 1 +\n    low : 3", "(DEBUG ? (1 + low) : 3)"),
        ("a ? b ?\n    c :\n    d :\n    e", "(a ? (b ? c : d) : e)"),
    ] {
        check(&field(value), &field(tree));
        // Поля `low` нет, поэтому переменную с таким именем создать можно.
        let source = field(value).replace(
            "\nend",
            "\n  def f\n    low = 1\n    c = 2\n    d = low + c\n  end\nend",
        );
        let tree = show(&parse(&source).unwrap());
        assert!(tree.contains("d = ($low + $c)"), "{tree}");
    }
    // `?` у типа строку не продолжает.
    let source = "class A\n  a : Int ?\n  b : Int?\n  def f\n    b = 1\n    b\n  end\nend";
    let tree = show(&parse(source).unwrap());
    assert!(tree.contains("b = 1; b }"), "{tree}");
}

#[test]
fn errors_in_ternary() {
    let vars = "x = 1\nb = 2\nf = 3\n";
    let cases = [
        // Нет пробела.
        ("y = x ?1 : 2", "4:7 вокруг `?` и `:` нужны пробелы"),
        ("y = x? 1 : 2", "4:5 `x?` это имя вместе с `?`"),
        ("y = ready? 1 : 2", "4:5 `ready?` это имя вместе с `?`"),
        ("ready? 1 : 2", "4:1 `ready?` это имя вместе с `?`"),
        ("puts ready? 1 : 2", "4:6 `ready?` это имя вместе с `?`"),
        ("puts(b, ready? 1 : 2)", "4:9 `ready?` это имя вместе с `?`"),
        (
            "puts [1].empty? 1 : 2",
            "4:10 `empty?` это имя вместе с `?`",
        ),
        ("y = x?1:2", "4:5 `x?` это имя вместе с `?`"),
        ("y = f(x)? 1 : 2", "4:9 вокруг `?` и `:` нужны пробелы"),
        ("y = x[0]? 1 : 2", "4:9 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? 1:2", "4:10 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? 1 :2", "4:11 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? 1: 2", "4:10 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? 1:b", "4:10 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? b: 3", "4:10 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? c: 3", "4:10 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? b :c", "4:11 вокруг `?` и `:` нужны пробелы"),
        ("y = x ? c :d", "4:11 вокруг `?` и `:` нужны пробелы"),
        ("y = x ?.abs : 1", "4:7 `?.` это вызов с проверкой на `nil`"),
        (
            "puts(x ?.abs : 1)",
            "4:8 `?.` это вызов с проверкой на `nil`",
        ),
        // Знак на новой строке.
        (
            "y = x ? b\n  : c",
            "5:3 строка уже закончилась, поставь `:` в конце предыдущей",
        ),
        (
            "y = x ? b\n  :c",
            "5:3 строка уже закончилась, поставь `:` в конце предыдущей",
        ),
        ("y = x\n  ? b : c", "5:3 `?` ставь в той же строке"),
        // Нет второй части.
        ("y = x ? b", "4:7 после `?` нужны `:` и второе значение"),
        (
            "y = x ? b\nputs 1",
            "4:7 после `?` нужны `:` и второе значение",
        ),
        ("y = (x ? b)", "4:8 после `?` нужны `:` и второе значение"),
    ];
    for (code, expected) in cases {
        let message = error(&format!("{vars}{code}"));
        assert!(message.starts_with(expected), "{code}\n{message}");
        assert!(message.contains("`a ? b :"), "{code}\n{message}");
    }
    for (code, expected) in [
        (
            "x ? try b : c",
            "4:5 `try` посередине выражения берём в скобки",
        ),
        (
            "x ? b : try c",
            "4:9 `try` посередине выражения берём в скобки",
        ),
        ("x ? add 1, 2 : 3", "4:5 здесь нужны скобки: `add(...)`"),
        ("x ? add :ok : 3", "4:5 здесь нужны скобки: `add(...)`"),
        ("x ? 1 : add 2", "4:9 здесь нужны скобки: `add(...)`"),
        (
            "x ? b.include? 1 : 2",
            "4:5 здесь нужны скобки: `b.include?(...)`",
        ),
        ("x ? 1 : 2 : 3", "4:11 не ждали здесь: `:`"),
        ("x ? 1 : 2 = 3", "4:1 сюда нельзя присвоить"),
        ("x ? 1 + raise b : 2", "4:9 `raise` это отдельная команда"),
        ("x ? : 2", "4:5 не ждали здесь: `:`"),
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
    // Пометка есть у всего, что ниже строки, кроме `def self.`.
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
    // Поля с такими именами остаются полями, а запись в одну строку новой не мешает.
    check(
        "class A\n  public : Int\n  protected : Int\n  private\n  private : Int\nend",
        "class A\n  public : Int\n  protected : Int\n  private\n  private : Int\nend",
    );
}

#[test]
fn errors_near_a_private_line() {
    let open = "в языке нет: открытое пиши выше строки `private`";
    let only = "`private` бывает только в классе и структуре";
    let cases = [
        (
            "class A\n  private\n  writable name : String\nend",
            "3:3 поле уже `private`".to_string(),
        ),
        ("class A\n  public\nend", format!("2:3 `public` {open}")),
        (
            "class A\n  private\n  protected\n  a : Int\nend",
            format!("3:3 `protected` {open}"),
        ),
        (
            "class A\n  public def f\n  end\nend",
            format!("2:3 `public` {open}"),
        ),
        (
            "class A\n  private :name\nend",
            "2:11 имя после `private` не пишут".into(),
        ),
        ("module A\n  private\nend", format!("2:3 {only}")),
        ("enum A\n  ok\n  private\nend", format!("3:3 {only}")),
        (
            "error A\n  private\nend",
            "2:3 у полей `error` не бывает `private`".into(),
        ),
        (
            "class A\n  private\n  writable\nend",
            "3:3 после `writable` нужно поле".into(),
        ),
        (
            "class A\n  private\n  a : Int\n  a : Int\nend",
            "4:3 поле `a` уже есть".into(),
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
        "1:5 сеттер `email=` бывает только в классе"
    );
    assert!(error("class A\n  def ok?=(v : Int)\n  end\nend").starts_with("2:7 у сеттера"));
}

/// Программа с методом, поля стоят ниже него.
fn method(body: &str) -> String {
    format!(
        "class A\n  def f(name : Int)\n    {body}\n  end\n  private count : Int = 0\n  name : Int\nend"
    )
}

/// Дерево тела этого метода.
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
    assert!(error(&method("other = 1 if name > 10")).starts_with("3:5 `other` больше"));
    assert_eq!(
        error(&method("count -1")),
        "3:11 непонятный минус, напиши `count - 1` или `count(-1)`"
    );
    // За классом это снова обычное имя.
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
        ("count : Int = 0", "3:5 `count` это поле"),
        ("for count in 1..2\nend", "3:9 `count` это поле"),
        ("[1].each { |count| 1 }", "3:17 `count` это поле"),
        ("g = ->(count : Int) { 1 }", "3:12 `count` это поле"),
        ("name = 1", "3:5 `name` здесь параметр"),
        ("name += 1", "3:5 `name` здесь параметр"),
        ("self = 1", "3:5 сюда нельзя присвоить"),
    ];
    for (body, expected) in cases {
        let message = error(&method(body));
        assert!(message.starts_with(expected), "{message}");
    }
    assert!(error(&method("name = 1")).ends_with("через `self.name`"));
}

#[test]
fn method_with_the_name_of_a_closed_variable() {
    let body = "if true\n      v = 1\n    end\n    v";
    assert!(error(&method(body)).contains("создана внутри `if`"));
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
    let gone = "6:10 `voice` создана внутри `if`";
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
        // По кругу: здесь это не зависает, об ошибке скажет перевод в IR.
        "class Animal < Dog\nend".into(),
        "class Animal < Animal\nend".into(),
    ] {
        assert!(error(&format!("{dog}{others}")).starts_with(gone));
    }
    // Чтение прямо в файле к классам не относится.
    let source = format!("class Animal\n{method}end\nif true\n  voice = 1\nend\nputs voice");
    assert!(error(&source).contains("создана внутри `if`"));
}

// Наследование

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
            "1:12 нужно: имя родителя, а здесь конец строки",
        ),
        (
            "class Dog < animal\nend",
            "1:13 имя родителя пишем с большой буквы: `class Dog < Animal`",
        ),
        (
            "class Dog < Animal, Walker\nend",
            "1:19 у класса может быть только один родитель",
        ),
        ("class Dog < Animal puts 1\nend", "1:20 нужно: новая строка"),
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
    let message = "у `super` с блоком нужны скобки: `super(...) { ... }`";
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
        "1:7 непонятный минус, напиши `super - 1` или `super(-1)`"
    );
    for source in ["super = 5", "super += 5", "super() = 5"] {
        assert_eq!(error(source), "1:1 сюда нельзя присвоить значение");
    }
    assert_eq!(
        error("puts super 1"),
        "1:6 здесь нужны скобки: `super(...)`"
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
    assert!(error("class A < Http::\nend").starts_with("1:17 нужно: имя родителя"));
    assert!(error("class A < Http::client\nend").starts_with("1:17 имя родителя пишем"));
}

// Модули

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
    assert_eq!(expr(currency), "CURRENCY = <\"грн\">");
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
    let only = "прямо в модуле могут быть только `def`, константы, классы, структуры, `enum`, `error` и модули";
    let cases = [
        ("module shop\nend", "1:8 имя модуля пишем с большой буквы"),
        ("module\nend", "1:7 нужно: имя модуля"),
        (
            "module Shop::Cart\nend",
            "1:12 в имени здесь нет `::`, пиши `module Cart` внутри `module Shop`",
        ),
        ("module A\n  puts 1\nend", &format!("2:3 {only}")),
        ("module A\n  x = 5\nend", &format!("2:3 {only}")),
        ("module A\n  name : String\nend", &format!("2:3 {only}")),
        ("module A\n  if a\n  end\nend", &format!("2:3 {only}")),
        ("if a\n  module Shop\n  end\nend", "2:3 `module` внутри"),
        ("def f\n  module Shop\n  end\nend", "2:3 `module` внутри"),
        ("while a\n  module Shop\n  end\nend", "2:3 `module` внутри"),
        ("f { module Shop\n  end }", "1:5 `module` внутри"),
        ("f = ->() { module Shop\n  end }", "1:12 `module` внутри"),
        ("x = module Shop\nend", "1:5 `module` внутри"),
        ("puts 1\nmodule A\n  X = 1\n", "2:1 не хватает `end`"),
        ("module A\n  def f\n  end\n", "1:1 не хватает `end`"),
        (
            "module A\n  def f\n    def g\n    end\n  end\nend",
            "3:5 `def` внутри",
        ),
        (
            "module A\n  X = f { def g\n  end }\nend",
            "2:11 `def` внутри",
        ),
        (
            "module A\n  private def f\n  end\nend",
            "2:3 `private` бывает только в классе",
        ),
        (
            "module A\n  MAX += 5\nend",
            "2:3 константу `MAX` менять нельзя",
        ),
        ("module A\n  def email=(v : Int)\n  end\nend", "2:7 сеттер"),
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
        "1:7 вызывают через точку: `Shop.format`"
    );
    assert_eq!(
        error("Shop.CURRENCY"),
        "1:6 имя с большой буквы берут через `::`: `Shop::CURRENCY`"
    );
    assert_eq!(
        error("puts Shop::Cart.MAX"),
        "1:17 имя с большой буквы берут через `::`: `Shop::Cart::MAX`"
    );
    assert_eq!(
        error("Shop::MAX = 6"),
        "1:1 константу `Shop::MAX` снаружи ни создать, ни изменить нельзя"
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
            "2:11 нужно: точка и имя метода",
        ),
        ("class A\n  def self.\n  end\nend", "2:12 нужно: имя метода"),
        (
            "module A\n  def self.format\n  end\nend",
            "2:7 в модуле `self.` не нужен, пиши `def format`",
        ),
        (
            "def self.format\nend",
            "1:5 `def self.` бывает только в классе и структуре",
        ),
        // Параметр с именем поля: `self` в совете здесь не помог бы.
        (
            "class A\n  name : Int\n  def self.f(name : Int)\n    name = 1\n  end\nend",
            "4:5 `name` здесь параметр, менять его нельзя. Заведи переменную",
        ),
        // После `def self.` обычный метод читаем как раньше.
        (
            "class A\n  x : Int\n  def self.f\n  end\n  def g(x : Int)\n    x = 1\n  end\nend",
            "6:5 `x` здесь параметр, менять его нельзя. Поле пиши через `self.x`",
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
            "4:17 `name` это поле, назови параметр блока иначе",
        ),
        (
            "->(name : Int) { name }",
            "4:8 `name` это поле, назови параметр лямбды иначе",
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
    let module = "модуль бывает только прямо в файле и в другом модуле";
    let private = "`private` бывает только у поля и `def`";
    let cases = [
        ("module Shop\n  end", format!("2:3 {module}")),
        ("private MAX = 5", format!("2:3 {private}")),
        ("private class Item\n  end", format!("2:3 {private}")),
        (
            "writable MAX = 5",
            "2:3 `writable` бывает только у поля".into(),
        ),
        ("MAX += 5", "2:3 константу `MAX` менять нельзя".into()),
    ];
    for (line, expected) in cases {
        for word in ["class", "struct"] {
            assert_eq!(error(&format!("{word} A\n  {line}\nend")), expected);
        }
    }
    let path = "::`, пиши `class Item` внутри `module Shop`";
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
        // Методы внешнего класса вложенному не видны.
        format!("class Order\n{class}{v}end"),
    ] {
        assert!(error(&bad).contains("создана внутри `if`"), "{bad}");
    }
}

// Структуры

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
            "1:8 имя структуры пишем с большой буквы",
        ),
        (
            "struct Point < Base\nend",
            "1:14 у `struct` нет наследования",
        ),
        (
            "struct A\n  lazy total : Int = 5\nend",
            "2:3 у `struct` нет `lazy`",
        ),
        (
            "struct A\n  private lazy total : Int = 5\nend",
            "2:11 у `struct` нет `lazy`",
        ),
        ("if a\n  struct Point\n  end\nend", "2:3 `struct` внутри"),
        ("def f\n  struct Point\n  end\nend", "2:3 `struct` внутри"),
        ("x = struct Point\nend", "1:5 `struct` внутри"),
        ("puts 1\nstruct A\n  x : Int\n", "2:1 не хватает `end`"),
        (
            "struct A\n  5\nend",
            "2:3 прямо в структуре могут быть только поля, `def`, константы",
        ),
        (
            "struct A\n  def f\n    def g\n    end\n  end\nend",
            "3:5 `def` внутри",
        ),
    ];
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{message}");
    }
    // `lazy` остаётся обычным именем.
    check("struct A\n  lazy : Int\nend", "struct A\n  lazy : Int\nend");
}

// Поля `lazy`

#[test]
fn lazy_fields() {
    // «Обычная и `private`» и «Внутри класса»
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
    // «Поле с именем `lazy`»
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
        panic!("это не класс");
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
    \"гость\"
  end
  lazy total : Int =
    a +
    b
  size : Int = 1
end";
    let body = parse(source).unwrap();
    let ExprKind::Class(class) = &body[0].kind else {
        panic!("это не класс");
    };
    let fields: Vec<_> = class.fields.iter().map(|f| (&*f.name, f.lazy)).collect();
    assert_eq!(fields, [("user", true), ("total", true), ("size", false)]);
    let value = class.fields[0].default.as_ref().unwrap();
    assert!(matches!(value.kind, ExprKind::Begin(_)));
    assert!(source[..value.span.end].ends_with("  end"));
}

/// Имя `lazy` поля известно и методу, который стоит выше.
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
    let only_read = "`lazy` не бывает `writable`: снаружи такое поле только читают";
    let private_first = "`private` пишут первым: `private lazy total : Int = 5`";
    let only_field = "`lazy` бывает только у поля";
    let in_error = "у полей `error` не бывает `lazy`: значения дают в `new`";
    let cases = [
        // «Нет значения или типа»
        (
            "class A\n  lazy total : Int\nend",
            "2:8",
            "у поля `lazy` нужно значение: `lazy total : Int = ...`",
        ),
        (
            "class A\n  lazy total = 5\nend",
            "2:8",
            "у поля нужен тип, например `lazy total : Int = 0`",
        ),
        (
            "class A\n  lazy\nend",
            "2:3",
            "после `lazy` нужно поле со значением: `lazy total : Int = 5`",
        ),
        // «Другие пометки»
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
            "пометка уже есть: `lazy`",
        ),
        // «Не поле»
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
        // «`error` и модуль»
        ("error A\n  lazy total : Int = 5\nend", "2:3", in_error),
        (
            "module A\n  lazy total : Int = 5\nend",
            "2:3",
            "`lazy` бывает только у поля класса",
        ),
        (
            "lazy total : Int = 5",
            "1:1",
            "`lazy` бывает только у поля класса",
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
        ("[ ](i : Int) : Int", "2:7 этот оператор пишем слитно: `[]`"),
        ("[] =(i : Int)", "2:10 этот оператор пишем слитно: `[]=`"),
        ("+ (a : A) : A", "2:9 нужно: новая строка"),
        ("&&(a : A) : Bool", "2:7 оператор `&&` определить нельзя"),
        ("+%(a : A) : A", "2:7 оператор `+%` определить нельзя"),
        ("|(a : A) : A", "2:7 оператор `|` определить нельзя"),
        ("&(a : A) : A", "2:7 оператор `&` определить нельзя"),
        (">>(n : Int) : A", "2:7 оператор `>>` определить нельзя"),
        ("~ : A", "2:7 оператор `~` определить нельзя"),
        ("!(a : A) : A", "2:7 оператор `!` определить нельзя"),
        (
            "!=(a : A) : Bool",
            "2:7 `!=` не определяют, он получается из `==`",
        ),
        (
            "<(a : A) : Bool",
            "2:7 `<` не определяют, он получается из `<=>`",
        ),
        (
            ">=(a : A) : Bool",
            "2:7 `>=` не определяют, он получается из `<=>`",
        ),
        ("(a : A)", "2:7 нужно: имя функции"),
    ];
    for (def, expected) in cases {
        let message = error(&format!("struct A\n  def {def}\n  end\nend"));
        assert!(message.starts_with(expected), "{message}");
    }
    assert_eq!(
        error("def +(other : Int) : Int\nend"),
        "1:5 операторы бывают только в `class` и `struct`"
    );
}

#[track_caller]
fn check_errors(cases: &[(&str, &str)]) {
    for (source, expected) in cases {
        let message = error(source);
        assert!(message.starts_with(expected), "{source}\n{message}");
    }
}

/// Как `check_errors`, но это образец в `case`: он начинается в `2:6`.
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
        ("enum status\n  ok\nend", "1:6 имя `enum` пишем с большой"),
        ("enum\n  ok\nend", "1:5 нужно: имя `enum`"),
        (
            "enum Status\n  Ok\nend",
            "2:3 имя варианта пишем с маленькой",
        ),
        ("enum Status\n  Ok(a : Int)\nend", "2:3 имя варианта пишем"),
        (
            "enum Status\n  ok?\nend",
            "2:3 у варианта в имени не бывает",
        ),
        (
            "enum Shop::Status\n  ok\nend",
            "1:10 в имени здесь нет `::`, пиши `enum Status` внутри `module Shop`",
        ),
        ("enum Status\nend", "1:1 в `enum Status` нужен хотя бы один"),
        ("enum Status\n  ok\n  ok\nend", "3:3 вариант `ok` уже есть"),
        (
            "x = Payment::pending",
            "1:14 вызывают через точку: `Payment.pending`",
        ),
        ("enum A\n  MAX = 5\nend", "2:3 здесь нужен вариант"),
        ("enum A\n  private ok\nend", "2:3 здесь нужен вариант"),
        ("enum A\n  ok error\nend", "2:3 здесь нужен вариант"),
        ("if a\n  enum B\n    ok\n  end\nend", "2:3 `enum` внутри"),
        ("def f\n  enum B\n    ok\n  end\nend", "2:3 `enum` внутри"),
        ("x = enum B\n  ok\nend", "1:5 `enum` внутри"),
        (
            "case a\n  in 0\n    enum B\n      ok\n    end\nend",
            "3:5 `enum` внутри",
        ),
        (
            "case a\n  in 0\n    class B\n    end\nend",
            "3:5 `class` внутри",
        ),
        (
            "case a\n  in 0\n    module B\n    end\nend",
            "3:5 `module` внутри",
        ),
        ("puts 1\nenum A\n  ok\n", "2:1 не хватает `end`"),
        ("class A\n  private enum B\n  ok\nend\nend", "2:3 `private`"),
        (
            "enum A\n  paid(sum)\nend",
            "2:8 нужен тип, например `sum : Int`",
        ),
        (
            "enum A\n  ok()\nend",
            "2:3 вариант без данных пишем без скобок: `ok`",
        ),
        (
            "enum A\n  paid(sum : Int = 0)\nend",
            "2:18 у данных варианта",
        ),
        (
            "enum A\n  run(&block)\nend",
            "2:7 в варианте нельзя хранить блок",
        ),
        (
            "enum A\n  pair(a : Int, a : Int)\nend",
            "2:17 `a` в этом варианте",
        ),
        (
            "p = :paid(100)",
            "1:5 вариант с данными пишем с именем `enum`, например `Payment.paid(100)`",
        ),
        ("p = :paid(1", "1:5 вариант с данными"),
    ]);
}

// Ветки

#[test]
fn branches_of_the_example() {
    let body = parse(&example("matching")).unwrap();
    let ExprKind::Def(size) = &body[7].kind else {
        panic!("{:?}", body[7]);
    };
    assert_eq!(size.name, "size");
    assert_eq!(
        show(&size.body),
        "case params in 0 { <\"пусто\"> } \
         in $x if ($x < 10) { left = (10 - $x); <\"мало, до десяти ещё \" #{$left}> } \
         in _ { <\"много\"> }"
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
        let expected = format!("2:{column} в образце с `|` новых имён не бывает");
        assert!(message.starts_with(&expected), "{pattern}\n{message}");
        assert!(message.contains("`_` или отдельные ветки"), "{message}");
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
        ("1.5..3", "2:6 границы диапазона в ветке это целые числа"),
        ("1..2.5", "2:9 границы диапазона"),
        ("1..-2.5", "2:9 границы диапазона"),
        ("\"a\"..\"z\"", "2:6 границы диапазона"),
        ("0..MAX", "2:9 границы диапазона"),
        ("1..n", "2:9 границы диапазона"),
        ("n..1", "2:6 границы диапазона"),
        ("..MAX", "2:8 границы диапазона"),
        ("..2.5", "2:8 границы диапазона"),
        ("..", "2:6 после `..` нужен конец"),
        ("...", "2:6 после `..` нужен конец"),
        ("..5..6", "2:9 нужно: `then` или новая строка"),
        ("1..2..3", "2:10 нужно: `then` или новая строка"),
    ]);
}

/// Узлы не растут: от их размера зависит, сколько стека занимает вложенный код.
#[test]
fn size_of_nodes() {
    assert_eq!(size_of::<Expr>(), 112);
    assert_eq!(size_of::<Pattern>(), 128);
    assert_eq!(size_of::<Arg>(), 136);
    assert_eq!(size_of::<Param>(), 232);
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
        ("then 5", "2:6 нужно: образец"),
        (
            "MAX",
            "2:6 константу в ветке не пишем, сравни в условии: `in n if n == MAX`",
        ),
        ("\"a#{x}\"", "2:6 в строке после `in` не бывает `#{}`"),
        (
            "Payment.paid(sum)",
            "2:6 в ветке имя `enum` не пишем: `:paid(sum)`",
        ),
        (
            "Payment.pending",
            "2:6 в ветке имя `enum` не пишем: `:pending`",
        ),
        (
            ":pending()",
            "2:14 вариант без данных пишем без скобок: `:pending`",
        ),
        ("Point()", "2:11 назови хотя бы одно поле"),
        ("Point(0, 5)", "2:12 у полей нужны имена"),
        ("Point(x: 0, x: 1)", "2:18 поле `x` в этой ветке уже есть"),
        (":paid(sum: 5)", "2:12 данные варианта идут по порядку"),
        (":pair(a, a)", "2:15 `a` в этой ветке уже есть"),
        ("P(a:, b: a)", "2:15 `a` в этой ветке уже есть"),
        ("d: Dog", "2:7 перед типом нужен пробел: `d : Dog`"),
        ("d : 5", "2:10 нужно: имя класса"),
        ("0, 1", "2:7 у `case` одно значение"),
        ("ok?", "2:6 у переменной в имени"),
        ("n + 1", "2:8 нужно: `then` или новая строка"),
        ("f(1)", "2:7 нужно: `then` или новая строка"),
        ("0 \"ноль\"", "2:8 нужно: `then` или новая строка"),
    ]);
    for part in [":a(", ":a(0 | ", "P(x: "] {
        let deep = format!("case v\n  in {} then 1\nend", part.repeat(100_000));
        assert!(error(&deep).contains("слишком глубокая вложенность"));
    }
}

#[test]
fn errors_in_case() {
    check_errors(&[
        (
            "case\n  in 0 then 1\nend",
            "1:5 нужно: значение после `case`",
        ),
        (
            "case a, b\n  in 0 then 1\nend",
            "1:7 у `case` может быть только одно",
        ),
        ("case a\nend", "2:1 нужно: ветка `in`"),
        ("case a\n  puts 1\nend", "2:3 нужно: ветка `in`"),
        (
            "case a\n  in 0 then 1\n  else 2\nend",
            "3:3 `else` здесь нет, для остальных значений пиши `in _`",
        ),
        ("x = 1\ncase x\n  in 0 then 1\n", "2:1 не хватает `end`"),
        ("x = 1\ncase x\n", "2:1 не хватает `end`"),
    ]);
}

#[test]
fn errors_in_branches_of_def() {
    check_errors(&[
        (
            "def report(a : Int, b : Int)\n  in :ok then 1\nend",
            "2:6 в ветке нужно по образцу на параметр: параметров 2, а образцов 1",
        ),
        (
            "def f(a : Int, b : Int)\n  in a, a then 1\nend",
            "2:9 `a` в этой",
        ),
        ("def f : Int\n  in _ then 1\nend", "2:3 параметров нет"),
        (
            "def f(&b : Int -> Int)\n  in _ then 1\nend",
            "2:3 параметров нет",
        ),
        (
            "def f(n : Int)\n  in 0 then 1\n  else 2\nend",
            "3:3 `else` здесь нет",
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
        let expected = format!("{place} ветки `in` бывают в `case`");
        assert!(message.starts_with(&expected), "{source}\n{message}");
    }
}

#[test]
fn names_of_a_branch_are_seen_only_inside() {
    let message = "`sum` создана внутри ветки `in` и здесь не видна";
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
            let expected = format!("5:{column} `name` это поле, назови переменную иначе");
            assert_eq!(error(&source), expected);
        }
    }
}

const EXAMPLES: [&str; 21] = [
    "hello",
    "variables",
    "functions",
    "control_flow",
    "blocks",
    "lambdas",
    "fields",
    "classes",
    "inheritance",
    "modules",
    "matching",
    "enums",
    "nil",
    "collections",
    "errors",
    "short_forms",
    "ruby_syntax",
    "ruby_operators",
    "numbers",
    "script",
    "tests",
];

fn example(name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    fs::read_to_string(dir.join(format!("{name}.dzg"))).unwrap()
}

/// Дерево лежит рядом в `trees`. Обновить: `UPDATE_TREES=1 cargo test`.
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

/// Программа, оборванная в любом месте, даёт дерево или ошибку, но не падение.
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

#[test]
fn error_declarations() {
    check("error Timeout\nend", "error Timeout\nend");
    check(
        "module Shop\n  error Timeout\n  end\nend\nclass A\n  error Timeout\n    id : Int\n  end\nend\nstruct B\n  error Timeout\n  end\nend",
        "module Shop\n  error Timeout\n  end\nend; class A\n  error Timeout\n    id : Int\n  end\nend; struct B\n  error Timeout\n  end\nend",
    );
    check_errors(&[
        ("error A\n  private code : Int\nend", "2:3 у полей `error`"),
        ("error A\n  writable code : Int\nend", "2:3 у полей `error`"),
        (
            "error A\n  def text : String\n  end\nend",
            "2:3 в `error` бывают только поля",
        ),
        (
            "error A\n  LIMIT = 5\nend",
            "2:3 в `error` бывают только поля",
        ),
        ("error A\n  puts 1\nend", "2:3 в `error` бывают только поля"),
        (
            "error A\n  error B\n  end\nend",
            "2:3 в `error` бывают только поля",
        ),
        ("error Timeout < Failed\nend", "1:15 "),
        ("error Failed(T)\nend", "1:13 "),
        ("error Shop::Failed\nend", "1:11 "),
        ("def f\n  error Timeout\n  end\nend", "2:3 `error` внутри"),
        ("if a\n  error Timeout\n  end\nend", "2:3 `error` внутри"),
        ("while a\n  error Timeout\n  end\nend", "2:3 `error` внутри"),
        ("a do\n  error Timeout\n  end\nend", "2:3 `error` внутри"),
        ("puts 1\nerror A\n  id : Int\n", "2:1 не хватает `end`"),
    ]);
}

#[test]
fn error_is_an_ordinary_name() {
    for source in [
        "error = 5",
        "error(1)",
        ":error",
        "log.error \"нет\"",
        "error NotFound.new",
        "error X, 1",
        "def error(text : String)\nend\nerror \"нет\"",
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
        ("e = 1\nx = raise e", "2:5 `raise` это отдельная команда"),
        ("e = 1\nf(raise e)", "2:3 `raise` это отдельная команда"),
        ("e = 1\n1 + raise e", "2:5 `raise` это отдельная команда"),
        ("e = 1\nx ??= raise e", "2:7 `raise` это отдельная команда"),
        ("e = 1\nx = a ?? raise e rescue 5", "2:18 ловить в той же"),
        ("x = a ?? raise", "1:10 после `raise` нужна ошибка"),
        ("x = a ?? raise \"нет\"", "1:16 бросают только ошибку"),
        ("raise NotFound, \"нет\"", "1:15 "),
        ("e = 1\nraise e rescue 5", "2:9 "),
    ]);
    assert!(error("begin\n  f()\nrescue e : Error\n  raise\nend").contains("`raise e`"));
    assert!(error("raise NotFound, \"нет\"").contains("NotFound.new(message: ...)"));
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
    // Вызов без скобок там же, где он бывает и без `raise`.
    check("x = a ?? raise make 1, 2", "x = (a ?? raise make(1, 2))");
    assert!(error("f(a ?? raise make 1, 2)").contains("нужны скобки: `make(...)`"));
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
    // `??` забирает всё, как и раньше.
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
        // Операторы в скобках и блоке не в счёт, как и имена `if:` и `.end`.
        ("a || raise f(b || c) && d", "1:22"),
        ("a || raise b.map { |x| x || 1 } && c", "1:33"),
        ("a || raise f(if: 1) || c", "1:21"),
        ("a || raise b.end || c", "1:18"),
    ] {
        check_error(source, place, &["скобки", "`(a && raise e) || b`"]);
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
        ("a || raise", "1:6 после `raise` нужна ошибка"),
        ("a ? raise : 1", "1:5 после `raise` нужна ошибка"),
        ("a && raise \"нет\"", "1:12 бросают только ошибку"),
        ("a || raise e rescue 5", "1:14 ловить в той же"),
        ("a ? 1 : raise e rescue 5", "1:17 ловить в той же"),
        ("a ? raise e", "1:3 после `?` нужны `:`"),
        (
            "a ? raise make 1 : 2",
            "1:11 здесь нужны скобки: `make(...)`",
        ),
    ]);
}

#[test]
fn raise_of_a_string() {
    let text = error("raise \"нет связи\"");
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
        ("rescue NotFound,\n  1", "4:3 ", "имя ошибки"),
        ("rescue _ : NotFound\n  1", "3:", "`rescue NotFound`"),
        ("rescue _ : A, B\n  1", "3:", "`rescue A, B`"),
        ("rescue NotFound\n  1\nelse\n  2", "5:1", "`else`"),
    ] {
        let text = error(&begin(rest));
        assert!(text.starts_with(place), "{rest}\n{text}");
        assert!(text.contains(part), "{rest}\n{text}");
    }
    check_errors(&[
        ("x = begin\n  f()\n", "1:5 не хватает `end`"),
        ("x = begin\n  f()\nrescue A\n  1\n", "1:5 не хватает `end`"),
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

/// Переменные видны только в своей части.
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
    // Внутри это обычная переменная.
    check(
        "def f(*a : Int)\n  a - 1\nend",
        "def f(*a : Int) { ($a - 1) }",
    );
}

#[test]
fn wrong_rest_parameter() {
    let only_def = "`*` бывает только у параметра `def`, у";
    for (source, expected) in [
        (
            "def f(*a : Int, *b : Int)\nend",
            "1:17 параметр с `*` уже есть: `*a`".to_string(),
        ),
        (
            "def f(*a : Int = 1)\nend",
            "1:16 у `*a` не бывает значения по умолчанию: без аргументов это пустой массив".into(),
        ),
        ("def f(*)\nend", "1:8 нужно имя параметра".into()),
        (
            "def f(a : Int, *, b : Int)\nend",
            "1:17 нужно имя параметра".into(),
        ),
        ("def f(**a)\nend", "1:7 оператора `**` нет".into()),
        (
            "def f(*a : Int, a : Int)\nend",
            "1:17 параметр `a` уже есть".into(),
        ),
        (
            "def f(&b : nil -> nil, *a : Int)\nend",
            "1:24 параметр с `&` должен быть последним".into(),
        ),
        ("->(*a) { a }", format!("1:4 {only_def} лямбды его нет")),
        (
            "items.each { |*a| puts a }",
            format!("1:15 {only_def} блока его нет"),
        ),
        (
            "enum P\n  paid(*sums : Int)\nend",
            format!("2:8 {only_def} варианта его нет"),
        ),
    ] {
        assert_eq!(error(source), expected, "{source}");
    }
}

#[test]
fn splat_in_a_call() {
    for (source, expected) in [
        (
            "log(:info, *a, \"и\", *b, mark: \"*\", &show)",
            "log(:info, *a, <\"и\">, *b, mark: <\"*\">) &show",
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
        ("f(*try load)", "f(*(try load))"),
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
            "1:16 обычный аргумент после именованного нельзя",
        ),
        ("f(*)", "1:3 после `*` нужна коллекция: `*items`"),
        ("f(**a)", "1:3 оператора `**` нет"),
        ("f(&b, *a)", "1:3 аргумент с `&` должен быть последним"),
        ("[*]", "1:2 после `*` нужна коллекция: `*items`"),
        ("(*a, 1)", "1:2 не ждали здесь: `*`"),
        ("{*a => 1}", "1:2 не ждали здесь: `*`"),
        ("1 + *a", "1:5 не ждали здесь: `*`"),
        ("x = *a", "1:5 новый массив пишем в скобках: `[*a]`"),
        ("x = *a, *b", "1:5 новый массив пишем в скобках: `[*a, *b]`"),
        ("items[*a]", "1:7 не ждали здесь: `*`"),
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
        panic!("это вызов");
    };
    let span = args[1].value.span;
    assert_eq!(&source[span.start..span.end], "*items.map(g)");
    let span = args[2].name.as_ref().unwrap().span();
    assert_eq!(&source[span.start..span.end], "size");
}

// Тесты

#[test]
fn test_next_to_code() {
    check(
        "def add(a : Int, b : Int) : Int\n  a + b\nend\n\ntest \"складывает\" do\n  \
         assert add(2, 3) == 5\nend",
        "def add(a : Int, b : Int) : Int { ($a + $b) }; \
         test \"складывает\" { assert (add(2, 3) == 5) }",
    );
    check("test \"a\" do\nend", "test \"a\" {  }");
    check("test \"a\" do 1 end", "test \"a\" { 1 }");
    // Переменные файла и теста не смешиваются.
    check(
        "x = 1\ntest \"a\" do\n  x\n  y = 2\nend\nx\ny",
        "x = 1; test \"a\" { x; y = 2 }; $x; y",
    );
    check(
        "test \"a\" do\n  try f\nrescue NotFound\n  1\nfinally\n  2\nend",
        "test \"a\" { begin { (try f) } rescue NotFound { 1 } finally { 2 } }",
    );
}

#[test]
fn place_of_a_test() {
    let source = "puts 1\ntest \"сумма\" do\n  assert true\nend\nputs 2";
    let body = parse(source).unwrap();
    let ExprKind::Test(test) = &body[1].kind else {
        panic!("нужен тест");
    };
    let text = |span: dzyga_syntax::Span| &source[span.start..span.end];
    assert_eq!(text(test.name_span), "\"сумма\"");
    assert_eq!(text(body[1].span), "test \"сумма\" do\n  assert true\nend");
    assert_eq!(text(test.body[0].span), "assert true");
}

#[test]
fn test_only_in_the_file() {
    let message = "`test` бывает только прямо в файле";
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
    check_error("n = 1\ntest \"итог #{n}\" do\nend", "2:6", &["`#{}`"]);
    check_error("test \"\" do\nend", "1:6", &["пуст"]);
    check_error("test Account do\nend", "1:6", &["название в кавычках"]);
}

#[test]
fn test_without_do_or_end() {
    check_error("test \"a\"", "1:9", &["`do`"]);
    check_error("test \"a\"\nputs 1", "1:9", &["`do`"]);
    check_error("test \"a\" { assert true }", "1:10", &["`do`"]);
    let lost = "не хватает `end` для `test`";
    check_error("puts 1\ntest \"a\" do\n  assert true\n", "2:1", &[lost]);
    check_error("test \"a\" do |n|\nend", "1:13", &["параметров"]);
}

#[test]
fn nested_groups() {
    check(
        "describe Account do\n  context \"счёт пустой\" do\n    it \"не снимает\" do\n    \
         end\n  end\nend",
        "group Account { group \"счёт пустой\" { it \"не снимает\" {  } } }",
    );
    check(
        "describe \"вход\" do\n  let a : Int = 1\n  let b = load 5\n  before do\n    c = a\n  \
         end\n  after do\n    c\n  end\n  it \"x\" do\n    b\n  end\n  \
         describe Shop::Cart do\n  end\nend",
        "group \"вход\" { let a : Int = 1; let b = load(5); before { c = a }; after { c }; \
         it \"x\" { b }; group Shop::Cart {  } }",
    );
    check("describe A do end", "group A {  }");
}

#[test]
fn other_code_in_a_group() {
    let list = [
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
    check_error(source, "2:3", &["через `it`"]);
}

#[test]
fn group_words_outside_a_group() {
    let inside = "бывает только внутри `describe`";
    for (source, word) in [
        ("it \"a\" do\nend", "`it`"),
        ("context \"a\" do\nend", "`context`"),
        ("before do\nend", "`before`"),
        ("after do\nend", "`after`"),
        ("let a = 1", "`let`"),
        ("let a : Int = 1", "`let`"),
    ] {
        check_error(source, "1:1", &[word, inside]);
    }
    check_error("test \"b\" do\n  it \"a\" do\n  end\nend", "2:3", &[inside]);
    let only = "`describe` бывает только прямо в файле";
    check_error("if a\n  describe A do\n  end\nend", "2:3", &[only]);
    check_error("describe \"a\"", "1:13", &["`do`"]);
    check_error(
        "describe A do\n  it \"a\" do\n  end\n",
        "1:1",
        &["не хватает `end`"],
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
    // Группа важнее своей функции, строка без `do` остаётся вызовом.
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
        check_error(&source, "3:5", &["`balance`", "в `context`", "let balance"]);
    }
    // Имя внешней группы занято и во вложенной, а после группы свободно.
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
    check_error(twice, "3:7", &["`let balance`", "уже есть"]);
    check(
        "describe A do\n  let n = 1\n  context \"b\" do\n    let n = 2\n  end\nend",
        "group A { let n = 1; group \"b\" { let n = 2 } }",
    );
    let empty = "describe A do\n  let balance\nend";
    check_error(empty, "2:3", &["нужно значение", "let balance = ..."]);
    let typed = "describe A do\n  let balance : Int\nend";
    check_error(typed, "2:3", &["let balance : Int = ..."]);
    for name in ["empty?", "save!"] {
        let source = format!("describe A do\n  let {name} = 1\nend");
        check_error(&source, "2:7", &["`?` и `!`"]);
    }
    check_error("describe A do\n  let N = 1\nend", "2:7", &["маленькой"]);
    check_error("describe A do\n  let a: Int = 1\nend", "2:8", &["пробел"]);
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
        check_error(&source, place, &["`n` это `let`", "иначе"]);
    }
}

#[test]
fn repeated_test_name() {
    let source = "test \"складывает\" do\nend\ntest \"складывает\" do\nend";
    check_error(source, "3:6", &["`складывает`", "уже есть"]);
    let source = "describe A do\n  it \"a\" do\n  end\n  it \"a\" do\n  end\nend";
    check_error(source, "4:6", &["`a`", "уже есть"]);
}

#[test]
fn same_test_name_in_different_groups() {
    check(
        "describe Cart do\n  it \"пустой\" do\n  end\n  context \"b\" do\n    \
         it \"пустой\" do\n    end\n  end\nend\ndescribe Order do\n  it \"пустой\" do\n  \
         end\nend\ntest \"пустой\" do\nend",
        "group Cart { it \"пустой\" {  }; group \"b\" { it \"пустой\" {  } } }; \
         group Order { it \"пустой\" {  } }; test \"пустой\" {  }",
    );
}

#[test]
fn what_tests_cannot_do_yet() {
    let stub = "пока не умею `stub`";
    let source = "test \"a\" do\n  sent = stub Http.get(url : String) : String\nend";
    check_error(source, "2:10", &[stub]);
    check_error("stub Http.get(url : String) : String", "1:1", &[stub]);
    check_error(
        "test \"a\", tags: [:slow] do\nend",
        "1:11",
        &["пока не умею `tags:`"],
    );
    check_error(
        "describe A do\n  before tag: :db do\n  end\nend",
        "2:10",
        &["пока не умею `tag:`"],
    );
    check_error(
        "describe A do\n  it \"a\", timeout: 5 do\n  end\nend",
        "2:11",
        &["пока не умею `timeout:`"],
    );
    check_error(
        "describe A do\n  after 5 do\n  end\nend",
        "2:9",
        &["пока не умею"],
    );
    check(
        "stub = 1\nstub + 1\nstub(1)",
        "stub = 1; ($stub + 1); stub(1)",
    );
}

#[test]
fn deep_groups() {
    let source = "describe \"a\" do\n".repeat(1000);
    assert!(error(&source).contains("слишком глубокая вложенность"));
}

/// Тесты, оборванные в любом месте, дают дерево или ошибку, но не падение.
#[test]
fn cut_tests_do_not_crash() {
    let source = "test \"a\" do\n  assert (1 == 1) && try f\nrescue A\n  assert(2)\nend\n\
                  describe A::B do\n  let a : Int = 1\n  before do\n    assert x rescue 1\n  \
                  end\n  context \"b\" do\n    it \"c\" do\n      a = stub 1\n    end\n  \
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
        "assert try acc.withdraw(80) == 20",
        "assert (try (acc.withdraw(80) == 20))",
    );
    check("assert 1 == 2 if ready", "if ready { assert (1 == 2) }");
    check("assert find 5", "assert find(5)");
    check("assert -1 < 0", "assert ((-1) < 0)");
    check("assert !a", "assert (!a)");
    check("assert a ? b : c", "assert (a ? b : c)");
    check(
        "assert (try load(5) rescue false)",
        "assert ((try load(5)) rescue false)",
    );
    check(
        "begin\n  assert try f\nrescue A\n  1\nend",
        "begin { assert (try f) } rescue A { 1 }",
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
    let apart = "`assert` это отдельная команда";
    check_error("x = assert 1 == 1", "1:5", &[apart]);
    check_error("puts(assert 1 == 1)", "1:6", &[apart]);
    check_error("puts assert 1", "1:6", &[apart]);
    check_error("puts \"#{assert 1}\"", "1:9", &[apart]);
    let text = "assert a == b, \"не равны\"";
    check_error(text, "1:14", &["у `assert` только условие"]);
    check_error(
        "assert try load(5) rescue false",
        "1:20",
        &["`assert (try load(5) rescue false)`"],
    );
    check_error("assert a = 5", "1:10", &["`==`"]);
}

// Слова из Ruby

#[test]
fn unless_and_until() {
    for (source, place, advice) in [
        ("unless ready\n  1\nend", "1:1", "`if !(...)`"),
        ("unless !ready\n  1\nelse\n  2\nend", "1:1", "`if !(...)`"),
        ("unless (ready)\n  1\nend", "1:1", "`if !(...)`"),
        ("unless -x > 1\n  1\nend", "1:1", "`if !(...)`"),
        ("x = until done\n  1\nend", "1:5", "`while !(...)`"),
        ("puts 1 unless ready", "1:8", "`if !(...)`"),
        ("return unless ready", "1:8", "`if !(...)`"),
        ("save unless ready", "1:6", "`if !(...)`"),
        ("raise A unless ready", "1:9", "`if !(...)`"),
        ("x = 1\nx += 1 until x > 3", "2:8", "`while !(...)`"),
        ("begin\n  1\nend until ready", "3:5", "`while !(...)`"),
        // В любом теле.
        ("def f\n  unless a\n  end\nend", "2:3", "`if !(...)`"),
        (
            "a.each do |x|\n  puts x unless b\nend",
            "2:10",
            "`if !(...)`",
        ),
        ("a.each { |x| puts x unless b }", "1:21", "`if !(...)`"),
        ("class A\n  unless a\n  end\nend", "2:3", "`if !(...)`"),
        (
            "class A\n  def f\n    until a\n    end\n  end\nend",
            "3:5",
            "`while !(...)`",
        ),
        ("module A\n  unless a\n  end\nend", "2:3", "`if !(...)`"),
        (
            "test \"a\" do\n  unless a\n  end\nend",
            "2:3",
            "`if !(...)`",
        ),
    ] {
        check_error(source, place, &[advice]);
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
    // Не прямо в теле ветки это обычный вызов.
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
    check_error(
        "puts yield 1",
        "1:6",
        &["`&block`", "`try block.call(...)`"],
    );
}

#[test]
fn ruby_words_are_ordinary_names() {
    for source in [
        "until = 5\nputs until + 1\nputs until - 1\nputs until -1",
        "f(until: 5, not: 5)",
        "x.until 5",
        "x.unless(5).and 6",
        ":unless",
        "and = 5\nputs and + 1",
        "yield 5\nnot true\nwhen(5)\nwhen 5",
        "puts until, when",
        "class A\n  when : Int\n  until : Int\n  def f(unless : Int)\n    until - 1\n  end\nend",
    ] {
        parse(source).unwrap_or_else(|e| panic!("{source}: {}", e[0].message));
    }
}
