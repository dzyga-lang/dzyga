//! The library: `Log`, `JSON`, `File`, input and the environment.

use dzyga_ir::{InstrKind, TimerWord};

use super::Around;

pub fn problem(_: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::Log { .. } => "`Log`",
        InstrKind::Marks { .. } | InstrKind::OnlyMarks { .. } => "`marks`",
        InstrKind::Type(_) => "a type as an argument",
        InstrKind::ToJson(_) => "`to_json`",
        InstrKind::ParseJson { .. } => "`JSON`",
        InstrKind::Timer {
            word: TimerWord::Every,
            ..
        } => "`every`",
        InstrKind::Timer { .. } => "`after`",
        InstrKind::Publish(_) => "`Events.publish`",
        InstrKind::Gets { .. } => "`gets`",
        InstrKind::EnvVar(_) => "`ENV`",
        InstrKind::Environment => "`Dzyga.env`",
        InstrKind::ReadFile(_) => "`File`",
        InstrKind::Quote { .. } => "`quote`",
        InstrKind::Rust { .. } => "`rust def`",
        _ => return None,
    };
    Some(what.into())
}
