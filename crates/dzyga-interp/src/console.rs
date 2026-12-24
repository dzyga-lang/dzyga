//! Состояние консоли между вводами: значения констант и переменных.

use std::io::Write;

use dzyga_ir::{FuncId, Program};
use dzyga_syntax::Sources;

use crate::input::Input;
use crate::output::Output;
use crate::run::{Stop, execute, no_constants};
use crate::value::Value;

/// Куда пишет ввод консоли.
pub struct Streams<'a> {
    /// Проект и все вводы: по ним `dbg` называет место и выражение.
    pub sources: &'a Sources,
    pub out: &'a mut dyn Write,
    /// Поток ошибок для `dbg`.
    pub errors: &'a mut dyn Write,
}

/// Значения, которые остаются между вводами.
pub struct Session {
    constants: Vec<Option<Value>>,
    /// Ячейки переменных консоли по порядку.
    cells: Vec<Value>,
}

impl Session {
    /// Вычисляет константы проекта. `ARGS` пустой.
    pub fn start(program: &Program, input: &mut Input, streams: Streams) -> Result<Self, Stop> {
        let mut session = Self {
            constants: no_constants(program, Vec::new()),
            cells: Vec::new(),
        };
        session.execute(program, Program::MAIN, input, streams)?;
        Ok(session)
    }

    /// Выполняет функцию ввода. Даёт текст последнего значения, а после объявления `None`.
    /// Новым переменным даёт пустые ячейки, потом их нужно убрать через `keep`.
    pub fn run(
        &mut self,
        program: &Program,
        func: FuncId,
        input: &mut Input,
        streams: Streams,
    ) -> Result<Option<String>, Stop> {
        self.constants.resize(program.constants.len(), None);
        let cells = program.functions[func].cells;
        self.cells.resize_with(cells, Value::empty_cell);
        let result = self.execute(program, func, input, streams)?;
        Ok(match result {
            Value::Str(text) => Some(text.to_string()),
            _ => None,
        })
    }

    /// Убирает переменные, до присваивания которых выполнение не дошло. О каждой говорит,
    /// осталась ли она.
    pub fn keep(&mut self) -> Vec<bool> {
        let kept: Vec<bool> = self
            .cells
            .iter()
            .map(|cell| !cell.is_empty_cell())
            .collect();
        self.cells.retain(|cell| !cell.is_empty_cell());
        kept
    }

    pub fn has_constant(&self, id: usize) -> bool {
        self.constants[id].is_some()
    }

    fn execute(
        &mut self,
        program: &Program,
        func: FuncId,
        input: &mut Input,
        streams: Streams,
    ) -> Result<Value, Stop> {
        let mut output = Output {
            out: streams.out,
            errors: streams.errors,
            sources: streams.sources,
        };
        let cells = self.cells.clone();
        execute(
            program,
            func,
            cells,
            &mut self.constants,
            input,
            &mut output,
        )
    }
}
