//! `dzyga doc --json`. The format is described in the spec `export-docs`: a program reads it, so a
//! field that changes its meaning needs a new number in `format`.

use super::export::Item;
use super::show::{examples_of, text_of};
use crate::lsp::json::{Json, object};

/// Each declaration is on its own line.
pub fn text(items: &[Item]) -> String {
    let items: Vec<String> = items
        .iter()
        .map(|item| declaration(item).to_string())
        .collect();
    let before = if items.is_empty() { "" } else { "\n" };
    let items = items.join(",\n");
    format!("{{\"format\":1,\"declarations\":[{before}{items}{before}]}}\n")
}

fn declaration(item: &Item) -> Json {
    let comment = item.comment.as_ref();
    let text = comment.and_then(text_of).unwrap_or_default();
    let examples = comment.map(examples_of).unwrap_or_default();
    object([
        ("name", item.name.as_str().into()),
        ("kind", item.kind.into()),
        ("in", or_null(item.outer)),
        ("signature", item.signature.as_str().into()),
        ("text", text.into()),
        ("examples", list(&examples)),
        ("raises", list(&item.raises)),
        ("requires", list(&item.requires)),
        ("ensures", list(&item.ensures)),
        ("invariant", list(&item.invariants)),
        ("includes", list(&item.includes)),
        ("abstract", item.is_abstract.into()),
        ("use", or_null(item.needs)),
        ("file", item.file.as_str().into()),
        ("line", item.line.into()),
    ])
}

fn or_null(text: Option<&str>) -> Json {
    text.map_or(Json::Null, Json::from)
}

fn list(texts: &[String]) -> Json {
    let texts = texts.iter().map(|text| Json::from(text.as_str()));
    texts.collect::<Vec<_>>().into()
}
