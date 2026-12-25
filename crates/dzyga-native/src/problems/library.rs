//! The library: `Log`, `JSON`, `File`, input and the environment.

use dzyga_ir::InstrKind;

use super::Around;

pub fn problem(_: Around, kind: &InstrKind) -> Option<String> {
    let what = match kind {
        InstrKind::Log { .. } => "`Log`",
        InstrKind::ToJson(_) => "`to_json`",
        InstrKind::ParseJson { .. } => "`JSON`",
        InstrKind::Gets => "`gets`",
        InstrKind::EnvVar(_) => "`ENV`",
        InstrKind::Environment => "`Dzyga.env`",
        InstrKind::ReadFile(_) => "`File`",
        InstrKind::Quote { .. } => "`quote`",
        _ => return None,
    };
    Some(what.into())
}
