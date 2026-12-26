//! Values that consist of parts: structs, tuples, variants, ranges and `T?`. In memory the parts
//! lie one after another. An `enum` is the number of the variant and the data of all variants in a
//! row, the data of the other variants is never read. If a variant can contain the same `enum`, its
//! data lies in the heap as `{ shape, data... }`, and here is only the address. Nobody can change it,
//! so copies of the value share it.

use std::fmt::Write;

use dzyga_ir::{Access, ClassId, EnumId, Field, InstrKind, Ty, VarId};
use dzyga_runtime::ARRAY_IN_JOIN;
use dzyga_runtime::error_kind::ErrorKind;
use dzyga_syntax::Span;

use super::arrays::{DATA, SIZE, stored};
use super::heap::bytes;
use super::{Code, Module, llvm};
use crate::check::is_compiled;
use crate::optional::{data, part_number};
use crate::structs::{is_boxed, parts};

/// Whether a value of this type is always worked with through a pointer.
pub fn in_memory(ty: Ty) -> bool {
    matches!(
        ty,
        Ty::Struct(_) | Ty::Optional(_) | Ty::Enum(_) | Ty::Tuple(_) | Ty::Range
    )
}

/// The address of the data of a variant among the types of the fields. It takes the same place as a
/// string, and the GC works with it in the same way.
const BOX: Ty = Ty::Text;

/// Where the data of a variant is.
enum Data {
    /// Among the fields of the value, from this one.
    Here(usize),
    /// In the heap, the address is in this field.
    Heap(usize),
}

/// The name of a field in a helper. Data in the heap has its own numbers from one, so its names have
/// the variant too.
fn field_name(whole: &str, i: usize) -> String {
    match whole.strip_prefix("%b") {
        Some(variant) => format!("b{variant}_{i}"),
        None => i.to_string(),
    }
}

/// Whether there is nothing to keep: `nil` in a tuple.
pub fn is_empty(ty: Ty) -> bool {
    matches!(ty, Ty::Nil | Ty::Never)
}

/// The instruction that compares two numbers, symbols or `Bool`s.
fn same_values(ty: Ty) -> &'static str {
    match ty {
        Ty::Float => "fcmp oeq",
        _ => "icmp eq",
    }
}

/// The call that adds a value that is not in memory to the line being printed.
pub fn add_value(ty: Ty, value: &str) -> String {
    let (name, arg) = match ty {
        Ty::Int => ("dzyga_text_int", "i64"),
        Ty::Float => ("dzyga_text_float", "double"),
        Ty::Symbol => ("show_symbol", "i64"),
        Ty::Text => ("dzyga_text_quoted", "ptr"),
        _ => ("dzyga_text_bool", "i1 zeroext"),
    };
    format!("call void @{name}({arg} {value})")
}

/// The code of a helper that puts pointers to part `i` of both sides into `%a{i}` and `%b{i}`.
fn both_parts([a, b]: [&str; 2], [left, right]: [&str; 2], i: usize, name: &str) -> String {
    let sides = [("a", a, left), ("b", b, right)].into_iter();
    let lines = sides.map(|(side, ty, from)| {
        format!("  %{side}{name} = getelementptr inbounds {ty}, ptr {from}, i32 0, i32 {i}\n")
    });
    lines.collect()
}

impl Module<'_> {
    /// Types of what lies in such a value.
    pub fn fields(&self, ty: Ty) -> Vec<Ty> {
        match ty {
            // The value and whether it is there.
            Ty::Optional(id) => vec![self.program.types.item(id), Ty::Bool],
            // The first one is the number of the variant.
            Ty::Enum(id) => {
                let mut fields = vec![Ty::Int];
                for (n, variant) in self.program.enums[id].variants.iter().enumerate() {
                    match is_boxed(self.program, id, n) {
                        true => fields.push(BOX),
                        false => fields.extend(&variant.types),
                    }
                }
                fields
            }
            Ty::Range => vec![Ty::Int; 3],
            ty => parts(self.program, ty),
        }
    }

    fn data_of(&self, id: EnumId, variant: usize) -> Data {
        let before = self.program.enums[id].variants[..variant].iter();
        let sizes = before
            .enumerate()
            .map(|(n, known)| match is_boxed(self.program, id, n) {
                true => 1,
                false => known.types.len(),
            });
        let start = 1 + sizes.sum::<usize>();
        match is_boxed(self.program, id, variant) {
            true => Data::Heap(start),
            false => Data::Here(start),
        }
    }

    /// Writes the description of this type and of everything in it, if they are not there yet.
    pub fn use_type(&mut self, ty: Ty) {
        let mut queue = vec![ty];
        while let Some(ty) = queue.pop() {
            let types = &self.program.types;
            if let Ty::Array(id) = ty {
                queue.push(types.item(id));
                continue;
            }
            let is_described = in_memory(ty) && ty != Ty::Range && is_compiled(types, ty);
            if !is_described || !self.used.insert(ty) {
                continue;
            }
            let fields = self.fields(ty);
            let texts = fields.iter().map(|field| match field {
                field if is_empty(*field) => "{}".into(),
                field => llvm(*field),
            });
            let texts = texts.collect::<Vec<_>>().join(", ");
            writeln!(self.layouts, "{} = type {{ {texts} }}", llvm(ty)).unwrap();
            queue.extend(fields);
            if let Ty::Enum(id) = ty {
                queue.extend(self.use_boxes(id));
            }
        }
    }

    /// Writes descriptions of the data in the heap and gives the types in it.
    fn use_boxes(&mut self, id: EnumId) -> Vec<Ty> {
        let mut found = Vec::new();
        for (n, variant) in self.program.enums[id].variants.iter().enumerate() {
            if !is_boxed(self.program, id, n) {
                continue;
            }
            let mut parts = vec!["i64".to_string()];
            parts.extend(variant.types.iter().map(|ty| match ty {
                ty if is_empty(*ty) => "{}".into(),
                ty => llvm(*ty).into(),
            }));
            writeln!(self.layouts, "%b{id}_{n} = type {{ {} }}", parts.join(", ")).unwrap();
            found.extend(&variant.types);
        }
        found
    }

    // Symbols

    /// The number of a symbol.
    pub fn symbol(&mut self, name: &str) -> usize {
        let found = self.symbols.iter().position(|known| **known == *name);
        found.unwrap_or_else(|| {
            self.symbols.push(name.into());
            self.symbols.len() - 1
        })
    }

    /// Names of the symbols and functions that print them: with a colon and without it.
    pub fn symbol_table(&mut self) -> String {
        let names = self.symbols.clone();
        let texts = names.iter().map(|name| {
            let text = self.text(name);
            format!("{{ ptr, i64 }} {{ {text} }}")
        });
        let texts = texts.collect::<Vec<_>>().join(", ");
        let (count, colon) = (names.len(), self.text(":"));
        format!(
            "@symbols = private unnamed_addr constant [{count} x {{ ptr, i64 }}] [{texts}]\n\
             define internal void @text_symbol(i64 %id) nounwind {{\n  \
             %p = getelementptr inbounds {{ ptr, i64 }}, ptr @symbols, i64 %id\n  \
             %name = load ptr, ptr %p\n  \
             %l = getelementptr inbounds {{ ptr, i64 }}, ptr %p, i32 0, i32 1\n  \
             %len = load i64, ptr %l\n  \
             call void @dzyga_text(ptr %name, i64 %len)\n  ret void\n}}\n\
             define internal void @show_symbol(i64 %id) nounwind {{\n  \
             call void @dzyga_text({colon})\n  call void @text_symbol(i64 %id)\n  ret void\n}}\n"
        )
    }

    // Printing

    /// The function that adds a value of this type to the line being printed, as it looks inside
    /// other values.
    pub fn show(&mut self, ty: Ty) -> String {
        // A range has nothing in it.
        let suffix = match ty {
            Ty::Range => "",
            _ => self.suffix(),
        };
        let name = match ty {
            Ty::Array(id) => format!("@showarray{id}{suffix}"),
            Ty::Class(id) => format!("@showobject{id}{suffix}"),
            Ty::Struct(id) => format!("@show{id}{suffix}"),
            Ty::Optional(id) => format!("@showopt{id}{suffix}"),
            Ty::Enum(id) => format!("@showenum{id}{suffix}"),
            Ty::Tuple(id) => format!("@showtuple{id}{suffix}"),
            _ => "@showrange".into(),
        };
        if !self.shown.insert(name.clone()) {
            return name;
        }
        let body = match ty {
            Ty::Array(id) => self.show_array(self.program.types.item(id)),
            Ty::Struct(id) => self.show_struct(id),
            Ty::Class(id) => self.show_object(id, false),
            Ty::Optional(_) => self.go_inside(false) + &self.show_optional(ty),
            Ty::Enum(id) => self.go_inside(true) + &self.show_enum(id),
            Ty::Tuple(_) => {
                let fields = self.fields(ty).into_iter().enumerate();
                let fields = fields.map(|(i, field)| (i, String::new(), field)).collect();
                let start = self.go_inside(true) + &self.check_shown("tuples", "");
                start + &self.show_fields([&llvm(ty), "%x"], "(", fields)
            }
            _ => "  %r = load %range, ptr %x\n  %s = extractvalue %range %r, 0\n  \
                  %e = extractvalue %range %r, 1\n  %k = extractvalue %range %r, 2\n  \
                  call void @dzyga_text_range(i64 %s, i64 %e, i64 %k)\n  ret void\n"
                .into(),
        };
        let [params, _] = match ty {
            Ty::Range => [""; 2],
            ty => self.show_context(ty),
        };
        writeln!(
            self.helpers,
            "define internal void {name}({params}ptr %x) nounwind {{\n{body}}}"
        )
        .unwrap();
        name
    }

    /// Adds the value at this pointer to the line. `name` is a free name for the value.
    pub fn show_part(&mut self, ty: Ty, pointer: &str, name: &str) -> String {
        if is_empty(ty) {
            return format!("  call void @dzyga_text({})\n", self.text("nil"));
        }
        if in_memory(ty) {
            let [_, args] = match ty {
                Ty::Range => [""; 2],
                ty => self.show_context(ty),
            };
            return format!("  call void {}({args}ptr {pointer})\n", self.show(ty));
        }
        if let Ty::Array(_) | Ty::Class(_) = ty {
            let ([_, args], show) = (self.show_context(ty), self.show(ty));
            return format!(
                "  {name} = load ptr, ptr {pointer}\n  call void {show}({args}ptr {name})\n"
            );
        }
        let add = add_value(ty, name);
        format!("  {name} = load {}, ptr {pointer}\n  {add}\n", llvm(ty))
    }

    /// `open`, these fields separated by commas, and `)`. Each one is its number, the text before
    /// it and its type. `whole` is where they lie: the type in LLVM and the pointer.
    fn show_fields(
        &mut self,
        [whole, pointer]: [&str; 2],
        open: &str,
        fields: Vec<(usize, String, Ty)>,
    ) -> String {
        let mut body = String::new();
        let mut before = open.to_string();
        for (i, name, ty) in fields {
            before += &name;
            if !before.is_empty() {
                let text = self.text(&before);
                writeln!(body, "  call void @dzyga_text({text})").unwrap();
            }
            before = ", ".into();
            let field = field_name(whole, i);
            writeln!(
                body,
                "  %p{field} = getelementptr inbounds {whole}, ptr {pointer}, i32 0, i32 {i}"
            )
            .unwrap();
            body += &self.show_part(ty, &format!("%p{field}"), &format!("%v{field}"));
        }
        let end = if before == ", " {
            ")".into()
        } else {
            before + ")"
        };
        let end = self.text(&end);
        writeln!(body, "  call void @dzyga_text({end})\n  ret void").unwrap();
        body
    }

    fn show_struct(&mut self, id: ClassId) -> String {
        let class = &self.program.classes[id];
        if let Some(method) = class.method("to_s") {
            if self.deep {
                return self.show_later(id, method.func);
            }
            // It can print something itself.
            let to_s = self.own_to_s(Ty::Struct(id), method.func);
            return format!(
                "  %line = call ptr @dzyga_text_save()\n  \
                 %text = call ptr {to_s}(ptr %heap, ptr %site, i32 %calls, ptr %x)\n  \
                 call void @dzyga_text_saved(ptr %line)\n  \
                 call void @dzyga_text_string(ptr %text)\n  ret void\n"
            );
        }
        let fields = class.fields.iter().enumerate();
        let visible = fields.filter(|(_, field)| field.access != Access::Private);
        let label = |field: &Field| match class.is_wrapper {
            true => String::new(),
            false => format!("{}: ", field.name),
        };
        let fields = visible.map(|(i, field)| (i, label(field), field.ty));
        let (fields, ty) = (fields.collect(), Ty::Struct(id));
        if !self.deep {
            return self.show_fields([&llvm(ty), "%x"], &format!("{}(", class.name), fields);
        }
        let name = self.text(&class.name);
        let mut body = if self.looks_around(id) {
            let around = self.show_around(Ty::Struct(id));
            format!(
                "  %inner = alloca {{ ptr, ptr, i64 }}\n  %deeper = add nuw i32 %depth, 1\n  \
                 call void @dzyga_text({name})\n{around}"
            )
        } else {
            format!("{}  call void @dzyga_text({name})\n", self.go_inside(true))
        };
        body += &self.check_shown("structs", "");
        body + &self.show_fields([&llvm(ty), "%x"], "(", fields)
    }

    /// Adds the `T?` at this pointer to the line as in `#{}`: `nil` is an empty text. Goes to the
    /// block `shown` or falls through.
    pub fn show_there(&mut self, ty: Ty, pointer: &str) -> String {
        self.show_some(ty, pointer, "")
    }

    /// `end` makes the names different when a struct of one value has `T?` inside.
    fn show_some(&mut self, ty: Ty, pointer: &str, end: &str) -> String {
        let show = match self.bare(ty) {
            Ty::Array(_) => self.join_inside(),
            bare => self.show_wrapped(bare, pointer, end),
        };
        format!(
            "  %f{end} = getelementptr inbounds {}, ptr {pointer}, i32 0, i32 1\n  \
             %there{end} = load i1, ptr %f{end}\n  \
             br i1 %there{end}, label %some{end}, label %shown\nsome{end}:\n{show}",
            llvm(ty)
        )
    }

    /// The same for any value: `OrderId` looks like the value inside it.
    pub fn show_wrapped(&mut self, ty: Ty, pointer: &str, end: &str) -> String {
        let y = format!("%y{end}");
        match self.unwrapped(ty) {
            Ty::Text => {
                format!(
                    "  {y} = load ptr, ptr {pointer}\n  call void @dzyga_text_string(ptr {y})\n"
                )
            }
            Ty::Symbol => {
                format!("  {y} = load i64, ptr {pointer}\n  call void @text_symbol(i64 {y})\n")
            }
            inner @ Ty::Optional(_) => self.show_some(inner, pointer, &format!("{end}x")),
            inner => self.show_part(inner, pointer, &y),
        }
    }

    /// The type whose text a value of this type has: `OrderId` by itself looks like `Int`. The
    /// value inside lies in the same place.
    pub fn unwrapped(&self, mut ty: Ty) -> Ty {
        while let Ty::Struct(id) = ty {
            let class = &self.program.classes[id];
            match class.wrapped() {
                Some(inner) if class.method("to_s").is_none() => ty = inner,
                _ => break,
            }
        }
        ty
    }

    /// `join` met an array inside the array.
    pub fn join_inside(&mut self) -> String {
        let reason = self.text(&ErrorKind::Type.title(ARRAY_IN_JOIN));
        format!("  call void @dzyga_panic_ready(ptr %site, {reason})\n  unreachable\nnever:\n")
    }

    fn show_optional(&mut self, ty: Ty) -> String {
        let show = self.show_part(self.bare(ty), "%x", "%v");
        let (nil, ty) = (self.text("nil"), llvm(ty));
        format!(
            "  %p = getelementptr inbounds {ty}, ptr %x, i32 0, i32 1\n  \
             %there = load i1, ptr %p\n  br i1 %there, label %some, label %none\n\
             some:\n{show}  ret void\n\
             none:\n  call void @dzyga_text({nil})\n  ret void\n"
        )
    }

    fn show_enum(&mut self, id: EnumId) -> String {
        let program = self.program;
        let mut body = format!(
            "  %variant = load i64, ptr %x\n{}",
            self.switch("%variant", id)
        );
        for (n, variant) in program.enums[id].variants.iter().enumerate() {
            writeln!(body, "variant{n}:").unwrap();
            if variant.types.is_empty() {
                let name = self.text(&variant.name);
                writeln!(body, "  call void @dzyga_text({name})\n  ret void").unwrap();
                continue;
            }
            body += &self.check_shown("variants", &n.to_string());
            let (whole, pointer, start) = self.data_at(id, n, "x", &mut body);
            let data = variant.data.iter().zip(&variant.types).enumerate();
            let data = data.map(|(i, (name, ty))| (start + i, format!("{name}: "), *ty));
            let open = format!("{}(", variant.name);
            body += &self.show_fields([&whole, &pointer], &open, data.collect());
        }
        body
    }

    /// Where the data of the variant lies if the value is at `%{side}`: the type in LLVM, the pointer
    /// and the number of the first field.
    fn data_at(
        &self,
        id: EnumId,
        variant: usize,
        side: &str,
        body: &mut String,
    ) -> (String, String, usize) {
        let whole = llvm(Ty::Enum(id));
        match self.data_of(id, variant) {
            Data::Here(start) => (whole.into(), format!("%{side}"), start),
            Data::Heap(field) => {
                let name = format!("%{side}box{variant}");
                writeln!(
                    body,
                    "  {name}p = getelementptr inbounds {whole}, ptr %{side}, i32 0, i32 {field}\n  \
                     {name} = load ptr, ptr {name}p"
                )
                .unwrap();
                (format!("%b{id}_{variant}"), name, 1)
            }
        }
    }

    /// Goes to the block of the variant with this number: `variant0` and so on.
    fn switch(&self, number: &str, id: EnumId) -> String {
        let count = self.program.enums[id].variants.len();
        let ways = (1..count).map(|n| format!("i64 {n}, label %variant{n} "));
        let ways: String = ways.collect();
        format!("  switch i64 {number}, label %variant0 [ {ways}]\n")
    }

    // Comparing

    /// The function that compares two values in memory, the types can differ: `(1, 2)` and
    /// `(1, nil)`. `%site` is the place of the comparison, for a `panic` about deep recursion.
    pub fn equal(&mut self, a: Ty, b: Ty) -> String {
        let key = (a, b, self.deep);
        if let Some(name) = self.compared.get(&key) {
            return name.clone();
        }
        let name = format!("@equal{}", self.compared.len());
        self.compared.insert(key, name.clone());
        let can_be_nil = |ty| is_empty(ty) || matches!(ty, Ty::Optional(_));
        let own = match a {
            Ty::Struct(id) => self.program.classes[id].method("=="),
            _ => None,
        };
        let body = match (a, own) {
            _ if can_be_nil(a) || can_be_nil(b) => {
                self.go_inside_pair(false) + &self.equal_optionals([a, b])
            }
            (Ty::Struct(id), Some(_)) if self.deep => self.equal_later(id),
            (Ty::Struct(id), Some(own)) => self.own_equal(id, own.func),
            (Ty::Enum(id), _) => self.go_inside_pair(true) + &self.equal_enums(id),
            (Ty::Class(id), _) => match b {
                Ty::Class(other) => self.equal_objects(id, other),
                _ => "  ret i1 false\n".into(),
            },
            (Ty::Array(_), _) => self.go_inside_pair(true) + &self.equal_arrays([a, b]),
            _ => {
                let fields = self.fields(a).into_iter().zip(self.fields(b));
                let fields: Vec<_> = fields.enumerate().collect();
                let mut body = self.go_inside_pair(true);
                body += &match a {
                    Ty::Struct(_) => self.check_compared("structs", ""),
                    Ty::Tuple(_) => self.check_compared("tuples", ""),
                    _ => String::new(),
                };
                body += &self.equal_fields([&llvm(a), &llvm(b)], ["%a", "%b"], &fields);
                match fields.is_empty() {
                    true => body,
                    false => body + "differ:\n  ret i1 false\n",
                }
            }
        };
        let params = if self.deep {
            "ptr %heap, ptr %site, i32 %depth, ptr %a, ptr %b".into()
        } else {
            let heap = self.equal_context(a);
            format!("{heap}ptr %a, ptr %b, ptr %site, i32 %calls")
        };
        writeln!(
            self.helpers,
            "define internal i1 {name}({params}) nounwind {{\n{body}}}"
        )
        .unwrap();
        name
    }

    /// How deep the parts of these values are.
    fn go_inside_pair(&self, is_level: bool) -> String {
        if !self.deep {
            return String::new();
        }
        format!("  %deeper = add nuw i32 %depth, {}\n", u8::from(is_level))
    }

    /// The call that compares two values at these pointers.
    fn call_equal(&mut self, [a, b]: [Ty; 2], [left, right]: [&str; 2]) -> String {
        let equal = self.equal(a, b);
        if self.deep {
            return format!(
                "call i1 {equal}(ptr %heap, ptr %site, i32 %deeper, ptr {left}, ptr {right})"
            );
        }
        let heap = self.equal_context(a);
        format!("call i1 {equal}({heap}ptr {left}, ptr {right}, ptr %site, i32 %calls)")
    }

    /// `%a` and `%b` are headers.
    fn equal_arrays(&mut self, types: [Ty; 2]) -> String {
        let mut body = self.check_compared("arrays", "");
        for side in ["a", "b"] {
            for (part, ty, name) in [(DATA, "ptr", "data"), (SIZE, "i64", "size")] {
                writeln!(
                    body,
                    "  %{side}{name}p = getelementptr inbounds %array, ptr %{side}, i32 0, i32 {part}\n  \
                     %{side}{name} = load {ty}, ptr %{side}{name}p"
                )
                .unwrap();
            }
        }
        body += "  %alike = icmp eq i64 %asize, %bsize\n  br i1 %alike, label %start, label %differ\n\
                 start:\n  br label %check\n\
                 check:\n  %i = phi i64 [ 0, %start ], [ %next, %pass ]\n  \
                 %more = icmp ult i64 %i, %asize\n  br i1 %more, label %look, label %end\nlook:\n";
        let items = types.map(|ty| match ty {
            Ty::Array(id) => self.program.types.item(id),
            _ => unreachable!("types do not let it through"),
        });
        for (side, item) in ["a", "b"].into_iter().zip(items) {
            writeln!(
                body,
                "  %{side}i = getelementptr inbounds {}, ptr %{side}data, i64 %i",
                stored(item)
            )
            .unwrap();
        }
        let same = self.equal_part(items, "i", &mut body);
        body + &format!(
            "  %same = {same}\n  br i1 %same, label %pass, label %differ\n\
             pass:\n  %next = add nuw i64 %i, 1\n  br label %check\n\
             end:\n  ret i1 true\ndiffer:\n  ret i1 false\n"
        )
    }

    /// Compares fields left to right and goes to `differ` at the first difference.
    fn equal_fields(
        &mut self,
        whole: [&str; 2],
        pointers: [&str; 2],
        fields: &[(usize, (Ty, Ty))],
    ) -> String {
        let mut body = String::new();
        for (i, (a, b)) in fields {
            let name = field_name(whole[0], *i);
            body += &both_parts(whole, pointers, *i, &name);
            let same = self.equal_part([*a, *b], &name, &mut body);
            writeln!(
                body,
                "  %same{name} = {same}\n  br i1 %same{name}, label %next{name}, label %differ\n\
                 next{name}:"
            )
            .unwrap();
        }
        body + "  ret i1 true\n"
    }

    /// The instruction that compares the values at `%a{i}` and `%b{i}`.
    fn equal_part(&mut self, [a, b]: [Ty; 2], i: &str, body: &mut String) -> String {
        if in_memory(a) || in_memory(b) {
            return self.call_equal([a, b], [&format!("%a{i}"), &format!("%b{i}")]);
        }
        if is_empty(a) || is_empty(b) {
            return format!("icmp eq i1 {}, {}", is_empty(a), is_empty(b));
        }
        if a != b && [a, b].contains(&Ty::Text) {
            return "icmp eq i1 true, false".into();
        }
        if let (Ty::Array(_), Ty::Array(_)) | (Ty::Class(_), Ty::Class(_)) = (a, b) {
            writeln!(
                body,
                "  %av{i} = load ptr, ptr %a{i}\n  %bv{i} = load ptr, ptr %b{i}"
            )
            .unwrap();
            return self.call_equal([a, b], [&format!("%av{i}"), &format!("%bv{i}")]);
        }
        let wide = if a == b { a } else { Ty::Float };
        let mut values = Vec::new();
        for (side, ty) in [("a", a), ("b", b)] {
            let value = format!("%{side}v{i}");
            writeln!(body, "  {value} = load {}, ptr %{side}{i}", llvm(ty)).unwrap();
            if ty == wide {
                values.push(value);
            } else {
                writeln!(body, "  {value}f = sitofp i64 {value} to double").unwrap();
                values.push(value + "f");
            }
        }
        if wide == Ty::Text {
            let [a, b] = &values[..] else {
                unreachable!("there are two sides");
            };
            return format!("call zeroext i1 @dzyga_string_equal(ptr {a}, ptr {b})");
        }
        let (compare, ty) = (same_values(wide), llvm(wide));
        format!("{compare} {ty} {}, {}", values[0], values[1])
    }

    /// An own `==` does not see `nil`.
    fn equal_optionals(&mut self, types: [Ty; 2]) -> String {
        let mut body = String::new();
        let mut there = Vec::new();
        for (side, ty) in ["a", "b"].into_iter().zip(types) {
            there.push(match ty {
                Ty::Optional(_) => {
                    let ty = llvm(ty);
                    writeln!(
                        body,
                        "  %{side}p = getelementptr inbounds {ty}, ptr %{side}, i32 0, i32 1\n  \
                         %{side}t = load i1, ptr %{side}p"
                    )
                    .unwrap();
                    format!("%{side}t")
                }
                ty => (!is_empty(ty)).to_string(),
            });
        }
        let (a, b) = (&there[0], &there[1]);
        writeln!(
            body,
            "  %both = and i1 {a}, {b}\n  br i1 %both, label %values, label %empty\nvalues:"
        )
        .unwrap();
        let same = self.equal_part(types.map(|ty| self.bare(ty)), "", &mut body);
        body + &format!(
            "  %same = {same}\n  ret i1 %same\n\
             empty:\n  %alike = icmp eq i1 {a}, {b}\n  ret i1 %alike\n"
        )
    }

    fn equal_enums(&mut self, id: EnumId) -> String {
        let program = self.program;
        let mut body = format!(
            "  %av = load i64, ptr %a\n  %bv = load i64, ptr %b\n  %same = icmp eq i64 %av, %bv\n  \
             br i1 %same, label %data, label %differ\ndata:\n{}",
            self.switch("%av", id)
        );
        for (n, variant) in program.enums[id].variants.iter().enumerate() {
            writeln!(body, "variant{n}:").unwrap();
            body += &self.check_compared("variants", &n.to_string());
            let (whole, a, start) = self.data_at(id, n, "a", &mut body);
            let (_, b, _) = self.data_at(id, n, "b", &mut body);
            let data = variant.types.iter().enumerate();
            let data: Vec<_> = data.map(|(i, ty)| (start + i, (*ty, *ty))).collect();
            body += &self.equal_fields([&whole; 2], [&a, &b], &data);
        }
        body + "differ:\n  ret i1 false\n"
    }
}

impl Code<'_, '_> {
    /// The pointer to a part of the value at `pointer`.
    pub fn part_of(&mut self, whole: Ty, pointer: &str, part: usize) -> String {
        self.value(&format!(
            "getelementptr inbounds {}, ptr {pointer}, i32 0, i32 {part}",
            llvm(whole)
        ))
    }

    /// Copies a value from one place to another where the type can be wider: `(Int, Int?)` takes
    /// `(1, 2)`, and an `enum` takes a symbol.
    pub fn convert(&mut self, from: Ty, source: &str, to: Ty, target: &str) {
        match (from, to) {
            _ if from == to && in_memory(to) => self.copy_memory(to, source, target),
            (Ty::Optional(_), Ty::Optional(_)) => {
                let flag = self.part_of(from, source, 1);
                let there = self.value(&format!("load i1, ptr {flag}"));
                let (from, bare) = (self.module.bare(from), self.module.bare(to));
                self.convert(from, source, bare, target);
                self.set_there(to, target, &there);
            }
            (from, Ty::Optional(_)) if is_empty(from) => self.clear(to, target),
            (from, to) if is_empty(from) || is_empty(to) => {}
            (_, Ty::Optional(_)) => {
                self.convert(from, source, self.module.bare(to), target);
                self.set_there(to, target, "true");
            }
            (Ty::Optional(_), _) => self.convert(self.module.bare(from), source, to, target),
            (Ty::Tuple(_), Ty::Tuple(_)) => {
                let parts = self.module.fields(from).into_iter();
                let parts: Vec<_> = parts.zip(self.module.fields(to)).collect();
                for (i, (one, other)) in parts.into_iter().enumerate() {
                    let source = self.part_of(from, source, i);
                    let target = self.part_of(to, target, i);
                    self.convert(one, &source, other, &target);
                }
            }
            (from, to) if in_memory(from) => self.copy_memory(to, source, target),
            (from, to) => {
                let value = self.value(&format!("load {}, ptr {source}", llvm(from)));
                self.put(from, &value, to, target);
            }
        }
    }

    /// Writes a value that is not in memory to a place where the type can be wider.
    pub fn put(&mut self, from: Ty, value: &str, to: Ty, target: &str) {
        match (from, to) {
            (_, Ty::Optional(_)) => {
                self.put(from, value, self.module.bare(to), target);
                self.set_there(to, target, "true");
            }
            (Ty::Symbol, Ty::Enum(id)) => {
                let number = self.variant_of(id, value);
                self.line(&format!("store i64 {number}, ptr {target}"));
            }
            (Ty::Int, Ty::Float) => {
                let value = self.value(&format!("sitofp i64 {value} to double"));
                self.line(&format!("store double {value}, ptr {target}"));
            }
            _ => self.line(&format!("store {} {value}, ptr {target}", llvm(to))),
        }
    }

    /// The number of the variant with the name of this symbol. Types let through only symbols that
    /// have one.
    fn variant_of(&mut self, id: EnumId, symbol: &str) -> String {
        let program = self.module.program;
        let mut found = "-1".to_string();
        for (n, variant) in program.enums[id].variants.iter().enumerate() {
            if variant.types.is_empty() {
                let name = self.module.symbol(&variant.name);
                let same = self.value(&format!("icmp eq i64 {symbol}, {name}"));
                found = self.value(&format!("select i1 {same}, i64 {n}, i64 {found}"));
            }
        }
        found
    }

    /// New tuples and variants, and what lies in them.
    pub fn with_parts(&mut self, target: VarId, kind: &InstrKind) {
        let program = self.module.program;
        match kind {
            InstrKind::Tuple(parts) => self.write_parts(target, 0, parts),
            InstrKind::Variant { of, variant, data } => match self.module.data_of(*of, *variant) {
                Data::Here(start) => {
                    self.line(&format!("store i64 {variant}, ptr %v{target}"));
                    self.write_parts(target, start, data);
                }
                Data::Heap(field) => self.new_box(target, (*of, *variant), field, data),
            },
            InstrKind::Part {
                value,
                index,
                from_end,
            } => {
                let whole = self.module.bare(self.stored[*value]);
                let fields = self.module.fields(whole);
                let part = part_number(fields.len(), *index, *from_end);
                let part = part.expect("types have checked the number of parts");
                self.read_part(target, *value, part, fields[part]);
            }
            InstrKind::Data { value, name, index } => {
                let ty = self.module.bare(self.stored[*value]);
                let Ty::Enum(id) = ty else {
                    unreachable!("only a variant has data");
                };
                let variant = program.enums[id].variant(name);
                let variant = variant.expect("the branch has checked the name");
                let found = data(program, ty, name, *index);
                let found = found.expect("the branch has checked the number of data");
                match self.module.data_of(id, variant) {
                    Data::Here(start) => self.read_part(target, *value, start + index, found),
                    Data::Heap(field) => {
                        let pointer = self.pointer(*value);
                        let place = self.part_of(ty, &pointer, field);
                        let data = self.value(&format!("load ptr, ptr {place}"));
                        let place = self.box_part((id, variant), &data, *index);
                        self.read(target, found, &place);
                    }
                }
            }
            _ => unreachable!("only tuples and variants get here"),
        }
    }

    /// A variant whose data lies in the heap. Nobody has the value yet, so the GC can see it half
    /// ready: there are zeros where nothing is written.
    fn new_box(
        &mut self,
        target: VarId,
        (id, variant): (EnumId, usize),
        field: usize,
        values: &[VarId],
    ) {
        self.flush();
        let whole = self.module.bare(self.stored[target]);
        let (heap, shape) = (self.heap(), self.module.box_shape(id, variant));
        let size = bytes(&format!("%b{id}_{variant}"));
        let data = self.value(&format!("call ptr @dzyga_box({heap}{shape}, i64 {size})"));
        let types = &self.module.program.enums[id].variants[variant].types;
        for (i, (value, ty)) in values.iter().zip(types).enumerate() {
            let place = self.box_part((id, variant), &data, i);
            self.write_value(*value, *ty, &place);
        }
        let own = format!("%v{target}");
        self.line(&format!("store i64 {variant}, ptr {own}"));
        let place = self.part_of(whole, &own, field);
        self.line(&format!("store ptr {data}, ptr {place}"));
        self.is_written(target);
    }

    fn box_part(&mut self, (id, variant): (EnumId, usize), data: &str, index: usize) -> String {
        self.value(&format!(
            "getelementptr inbounds %b{id}_{variant}, ptr {data}, i32 0, i32 {}",
            index + 1
        ))
    }

    fn write_parts(&mut self, target: VarId, start: usize, values: &[VarId]) {
        let whole = self.module.bare(self.stored[target]);
        let fields = self.module.fields(whole);
        for (value, part) in values.iter().zip(start..) {
            let place = self.part_of(whole, &format!("%v{target}"), part);
            self.write_value(*value, fields[part], &place);
        }
        self.is_written(target);
    }

    fn read_part(&mut self, target: VarId, value: VarId, part: usize, ty: Ty) {
        let whole = self.module.bare(self.stored[value]);
        let pointer = self.pointer(value);
        let place = self.part_of(whole, &pointer, part);
        self.read(target, ty, &place);
    }

    // `in` branches

    /// Whether the value matches the pattern.
    pub fn matches(&mut self, target: VarId, kind: &InstrKind, span: Span) {
        let (value, same) = match kind {
            InstrKind::IsLiteral { value, literal } => {
                let same = match self.stored[*value] {
                    ty if is_empty(ty) => "false".into(),
                    _ => self.binary(dzyga_ir::BinaryOp::Eq, *value, *literal, span),
                };
                (value, same)
            }
            InstrKind::InRange { value, range } => (value, self.in_range(*range, *value)),
            InstrKind::IsVariant { value, name, .. } => {
                let same = match self.module.bare(self.ty(*value)) {
                    Ty::Enum(id) => {
                        let variant = self.module.program.enums[id].variant(name);
                        let variant = variant.expect("types have checked the name");
                        let pointer = self.pointer(*value);
                        let own = self.value(&format!("load i64, ptr {pointer}"));
                        self.value(&format!("icmp eq i64 {own}, {variant}"))
                    }
                    Ty::Symbol => {
                        let (own, name) = (self.load(*value), self.module.symbol(name));
                        self.value(&format!("icmp eq i64 {own}, {name}"))
                    }
                    _ => "false".into(),
                };
                (value, same)
            }
            InstrKind::IsClass { value, class } => {
                let types = &self.module.program.types;
                let same = match self.module.bare(self.ty(*value)) {
                    Ty::Struct(id) => (types.base(id) == types.base(*class)).to_string(),
                    Ty::Class(id) => self.is_class(*value, id, *class),
                    _ => "false".into(),
                };
                (value, same)
            }
            _ => unreachable!("only patterns get here"),
        };
        // Without a value the memory has anything, and `select` does not look at it.
        let there = self.is_there(*value);
        let same = match &*there {
            "true" => same,
            _ => self.value(&format!("select i1 {there}, i1 {same}, i1 false")),
        };
        self.store(target, Ty::Bool, &same);
    }

    /// No branch matched. In an ordinary file the branches take everything, so the program does not
    /// get here.
    pub fn no_branch(&mut self, def: Option<&str>, values: &[VarId], span: Span) {
        self.flush();
        let owner = def.unwrap_or("case");
        let mut before = format!("no `in` branch matched in `{owner}`: ");
        for value in values {
            let text = self.module.text(&before);
            self.line(&format!("call void @dzyga_text({text})"));
            before = ", ".into();
            let ty = self.stored[*value];
            // An own `to_s` could end the program with another reason, so `run` does not call it.
            let traits = self.module.traits(ty);
            let is_shown = !traits.is_shared && !traits.calls_to_s;
            if is_shown && is_compiled(&self.module.program.types, ty) {
                let pointer = self.pointer(*value);
                let name = format!("%n{}", self.name());
                let show = self.module.show_part(ty, &pointer, &name);
                self.text.push_str(&show);
            }
        }
        let site = self.site_of(span);
        self.line(&format!("call void @dzyga_panic_match({site})"));
    }

    // Comparing

    /// Whether one of the sides is not a struct and still lies in memory.
    pub fn compares_parts(&self, sides: [VarId; 2]) -> bool {
        sides.iter().any(|side| {
            let ty = self.module.bare(self.ty(*side));
            matches!(
                ty,
                Ty::Enum(_) | Ty::Tuple(_) | Ty::Range | Ty::Array(_) | Ty::Class(_)
            )
        })
    }

    /// Whether two values are equal. Both of them are there.
    pub fn equal_values(&mut self, sides: [VarId; 2], span: Span) -> String {
        let types = sides.map(|side| self.module.bare(self.ty(side)));
        let (variant, symbol, id) = match types {
            [Ty::Enum(id), Ty::Symbol] => (sides[0], sides[1], id),
            [Ty::Symbol, Ty::Enum(id)] => (sides[1], sides[0], id),
            [a, b] => return self.equal_in_memory([a, b], sides, span),
        };
        let symbol = self.load(symbol);
        let symbol = self.variant_of(id, &symbol);
        let pointer = self.pointer(variant);
        let own = self.value(&format!("load i64, ptr {pointer}"));
        self.value(&format!("icmp eq i64 {own}, {symbol}"))
    }
}
