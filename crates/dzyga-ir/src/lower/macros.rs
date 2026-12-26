//! Bodies of macros: a separate small dynamic program that runs before the program itself.

use std::collections::HashSet;
use std::rc::Rc;

use dzyga_syntax::ast::{Arg, BlockArg, Def, Expr, ExprKind, Macro, Param, Quote, Type, TypeKind};
use dzyga_syntax::names::is_root;
use dzyga_syntax::{Error, MARK, Span};

use super::library::TextId;
use super::scopes::path_names;
use super::{Builder, Context, Lowered, Owner, Place, builtins, end_of, lower_items};
use crate::{End, FuncId, InstrKind, Program, Ty, VarId};

/// The program with the bodies of these macros and the number of the function of each one.
pub struct MacroProgram {
    pub program: Program,
    pub functions: Vec<FuncId>,
}

/// Lowers the bodies of macros. Names of the program around are not visible in them.
pub fn lower_macros(macros: &[Macro]) -> Result<MacroProgram, Vec<Error>> {
    let names: Vec<String> = (0..macros.len())
        .map(|id| format!("macro{MARK}{id}"))
        .collect();
    let body: Vec<Expr> = macros
        .iter()
        .zip(&names)
        .map(|(declared, name)| as_def(declared, name))
        .collect();
    let mut library = Vec::new();
    let program = loop {
        let mut cx = Context::new(Rc::default());
        let program = lower_in(&mut cx, &body, &library);
        let wanted = cx.wanted.take();
        if wanted.is_empty() {
            break program?;
        }
        library.extend(wanted);
    };
    let find = |name: &String| {
        let found = program.functions.iter().position(|f| f.name == *name);
        found.expect("every macro is a function")
    };
    let functions = names.iter().map(find).collect();
    Ok(MacroProgram { program, functions })
}

/// `library` is the numbers of its texts.
fn lower_in(cx: &mut Context, body: &[Expr], library: &[TextId]) -> Result<Program, Vec<Error>> {
    cx.files = vec![0];
    cx.dynamic = HashSet::from([0]);
    cx.in_macro = true;
    let items = cx.collect(&[body], library, None, Program::FIRST_OWN);
    // Nobody runs this one, it only holds its place.
    let mut main = Builder::new(cx, Place::File, Owner::FILE, Program::MAIN, &[]);
    let nil = main.emit(InstrKind::Nil, end_of(body));
    main.end(End::Return(nil));
    let mut main = main.finish("<main>".into(), 0);
    main.result = Ty::Nil;
    let mut functions = vec![main];
    functions.extend(builtins());
    lower_items(cx, items, &mut functions, &mut Vec::new());
    cx.check()?;
    let program = Program {
        functions,
        classes: cx.program_classes(),
        enums: cx.program_enums(),
        constants: cx.constants.clone(),
        configs: Vec::new(),
        types: cx.types.clone(),
        tests: Vec::new(),
        before_worker: Vec::new(),
        on_error: None,
        root: crate::Root::default(),
        code_errors: cx.code_errors(),
        misses: [None; 2],
        duration: None,
        is_checked: false,
        has_boundary: false,
        created: Default::default(),
        tracked: Default::default(),
    };
    let lowered = Lowered {
        type_errors: cx.take_type_errors(),
        warnings: Vec::new(),
        unsupported: Vec::new(),
        debuggers: Vec::new(),
        debug: None,
        seen: Vec::new(),
        program: Ok(program),
    };
    lowered.checked()
}

fn as_def(declared: &Macro, name: &str) -> Expr {
    let span = declared.name_span;
    let params = declared.params.iter().chain(&declared.block);
    let params = params.map(|param| Param {
        name: param.name.clone(),
        block: false,
        rest: false,
        borrow: None,
        borrow_span: param.span,
        ty: None,
        default: None,
        span: param.span,
    });
    let result = Type {
        kind: TypeKind::Named {
            path: vec!["Dynamic".into()],
            args: Vec::new(),
        },
        span,
        named: None,
    };
    let def = Def {
        name: name.to_string(),
        name_span: span,
        params: params.collect(),
        result: Some(result),
        raises: Vec::new(),
        forall: Vec::new(),
        decorators: Vec::new(),
        contracts: Vec::new(),
        body: declared.body.clone(),
    };
    Expr {
        kind: ExprKind::Def(Box::new(def)),
        span,
    }
}

/// What a macro can do with `File`.
pub(super) const NO_FILE: &str =
    "a macro can only read a file, the path goes from the root of the project: `File.read!(path)`";

/// `File` in the code of a macro.
pub(super) fn is_file(receiver: &Expr) -> bool {
    path_names(receiver).is_some_and(|path| match path[..] {
        [name] => name == "File",
        [root, name] => is_root(root) && name == "File",
        _ => false,
    })
}

impl Builder<'_> {
    /// `File.read!(path)`
    pub(super) fn read_file(
        &mut self,
        name: &str,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        match args {
            [path]
                if name == "read!"
                    && block.is_none()
                    && path.name.is_none()
                    && !path.is_splat() =>
            {
                let path = self.value(&path.value);
                self.emit(InstrKind::ReadFile(path), span)
            }
            _ => {
                self.cx.error(span, NO_FILE);
                self.emit(InstrKind::Nil, span)
            }
        }
    }

    /// `quote ... end`: the values of all `$` in it.
    pub(super) fn quote(&mut self, quote: &Quote, span: Span) -> VarId {
        let holes = quote.holes.iter();
        let values = holes.map(|hole| self.value(&hole.value)).collect();
        let kind = InstrKind::Quote {
            id: quote.start,
            values,
        };
        self.emit_typed(kind, Ty::Dynamic, span)
    }

    /// `compile_error "text"`: a `panic` that is shown at the call of the macro.
    pub(super) fn compile_error(
        &mut self,
        args: &[Arg],
        block: Option<&BlockArg>,
        span: Span,
    ) -> VarId {
        if !self.cx.in_macro {
            let message = "`compile_error` is only allowed in `macro`";
            self.cx.error(span, message);
            self.check_rest("compile_error", args, block);
            return self.emit(InstrKind::Nil, span);
        }
        let [arg] = args else {
            let message = "`compile_error` takes one argument, the text: `compile_error \"text\"`";
            self.cx.error(span, message);
            return self.emit(InstrKind::Nil, span);
        };
        if block.is_some() || arg.name.is_some() || arg.is_splat() {
            self.cx.error(
                span,
                "`compile_error` takes one ordinary argument, the text",
            );
            return self.emit(InstrKind::Nil, span);
        }
        let text = self.value(&arg.value);
        let mark = self.emit(InstrKind::Str(MARK.to_string().into()), span);
        let text = self.emit(InstrKind::Text(text), span);
        let text = self.emit(InstrKind::Concat(vec![mark, text]), span);
        self.emit(InstrKind::Panic(text), span)
    }
}
