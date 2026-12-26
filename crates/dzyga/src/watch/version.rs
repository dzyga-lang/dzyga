//! A checked version of the program: for the command and for the program that is running.

use std::io::{self, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use dzyga_interp::{Next, Renewer};
use dzyga_ir::lower_files;
use dzyga_ir::reload::{Reload, Version};
use dzyga_syntax::ast::ExprKind;
use dzyga_syntax::{Error, Sources, Tree};

use super::link::{Answer, Bundle, Desk};
use crate::as_warnings;
use crate::project::Project;
use crate::rust::signatures;

pub struct Checked {
    pub bundle: Bundle,
    pub version: Version,
    /// The texts of all macros.
    macros: Vec<String>,
    /// `use` of modules, see `uses`.
    uses: Vec<(String, String)>,
    has_debugger: bool,
    /// What macros have written with `dbg`.
    log: Vec<u8>,
    warnings: Vec<Error>,
}

/// Why there is no program.
struct Broken {
    log: Vec<u8>,
    warnings: Vec<Error>,
    errors: Vec<Error>,
}

/// The files with `use` of a module and the names of these modules.
fn uses(trees: &[Tree], sources: &Sources) -> Vec<(String, String)> {
    let all = || trees.iter().flat_map(|tree| &tree.body);
    let extensions = all().filter_map(|expr| match &expr.kind {
        ExprKind::Extend(extend) => Some(extend.name.as_ref()?.name.as_str()),
        _ => None,
    });
    let extensions: Vec<&str> = extensions.collect();
    let uses = all().filter_map(|expr| match &expr.kind {
        ExprKind::Use(path) => {
            let name = path.path.join("::");
            let file = sources.file(sources.place(path.span).0.start);
            (!extensions.contains(&name.as_str())).then(|| (file.name.clone(), name))
        }
        _ => None,
    });
    let mut uses: Vec<_> = uses.collect();
    uses.sort();
    uses
}

fn compile(project: &mut Project, main: usize) -> Result<Checked, Broken> {
    let mut log = Vec::new();
    let (trees, macros) = match project.open(&mut log) {
        Ok(opened) => opened,
        Err(errors) => {
            return Err(Broken {
                log,
                warnings: Vec::new(),
                errors,
            });
        }
    };
    let mut lowered = lower_files(&trees, main, &project.sources);
    let warnings = as_warnings(std::mem::take(&mut lowered.warnings));
    let has_debugger = !lowered.debuggers.is_empty();
    let program = match lowered.checked() {
        Ok(program) => program,
        Err(errors) => {
            return Err(Broken {
                log: Vec::new(),
                warnings,
                errors,
            });
        }
    };
    let sources = &project.sources;
    let macros = macros.macros().iter();
    let macros = macros.map(|one| sources.text(one.span).to_string());
    Ok(Checked {
        bundle: Bundle::new(project, main),
        version: Version::new(Rc::new(program), Rc::new(sources.clone())),
        macros: macros.collect(),
        uses: uses(&trees, sources),
        has_debugger,
        log,
        warnings,
    })
}

impl Checked {
    /// Shows errors itself.
    pub fn new(project: &mut Project, main: usize) -> Result<Self, ()> {
        compile(project, main).map_err(|broken| {
            // Nobody else can hear about this problem.
            let _ = io::stderr().write_all(&broken.log);
            project.show(broken.warnings);
            project.show(broken.errors);
        })
    }

    /// `None` if the program has to start again.
    pub fn reload(&self, new: &Self) -> Option<Reload> {
        let is_same_text = self.bundle == new.bundle;
        // Another program runs functions in Rust, and it is ready only before the start.
        let signatures = |of: &Self| signatures(&of.version.program);
        if signatures(self) != signatures(new) {
            return None;
        }
        let has_debugger = self.has_debugger || new.has_debugger;
        if is_same_text || has_debugger || self.macros != new.macros || self.uses != new.uses {
            return None;
        }
        self.version.reload(&new.version)
    }

    /// The same version with the numbers of the program that is running.
    pub fn running(&self, version: Version) -> Self {
        Self {
            bundle: self.bundle.clone(),
            version,
            macros: self.macros.clone(),
            uses: self.uses.clone(),
            has_debugger: self.has_debugger,
            log: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// What a new process would say at the start.
    pub fn show_warnings(&self) {
        let _ = io::stderr().write_all(&self.log);
        let sources = &self.version.sources;
        for warning in sources.explain_all(self.warnings.clone()) {
            eprintln!("{}", warning.render(sources));
        }
    }
}

/// Gives new versions to the program in this process.
pub struct Renewal {
    desk: Desk,
    /// The version that is running.
    current: Version,
    /// The number of the last new one.
    number: u64,
}

impl Renewal {
    pub fn new(desk: Desk, current: Version) -> Self {
        Self {
            desk,
            current,
            number: 0,
        }
    }

    pub fn sources(&self) -> &Sources {
        &self.current.sources
    }
}

impl Renewer for Renewal {
    fn flag(&self) -> Arc<AtomicBool> {
        self.desk.flag.clone()
    }

    fn next(&mut self) -> Next {
        let Some((number, bundle)) = self.desk.take() else {
            return Next::Nothing;
        };
        self.number = number;
        // The command has already checked this version and has shown its warnings.
        let project = bundle.project().ok();
        let new = project.and_then(|(mut project, main)| compile(&mut project, main).ok());
        match new.and_then(|new| self.current.reload(&new.version)) {
            Some(reload) => Next::New(Box::new(reload)),
            None => {
                self.refuse();
                Next::Refused
            }
        }
    }

    fn done(&mut self, version: Version) {
        self.current = version;
        self.desk.answer(Answer::Done(self.number));
    }

    fn refuse(&mut self) {
        self.desk.answer(Answer::Refused(self.number));
    }
}

/// `None` if there will be no new versions.
pub fn desk(path: &Path) -> Option<Desk> {
    if path == Path::new(super::link::NONE) {
        return None;
    }
    Desk::open(path).ok()
}
