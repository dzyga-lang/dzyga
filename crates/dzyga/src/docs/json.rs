//! `dzyga doc --json`. The format is described in the spec `export-docs`: a program reads it, so a
//! field that changes its meaning needs a new number in `format`.

use std::fmt::Write;

use super::export::Item;
use super::show::{examples_of, text_of};

/// Each declaration is on its own line.
pub fn text(items: &[Item]) -> String {
    let items: Vec<String> = items.iter().map(object).collect();
    let before = if items.is_empty() { "" } else { "\n" };
    let items = items.join(",\n");
    format!("{{\"format\":1,\"declarations\":[{before}{items}{before}]}}\n")
}

fn object(item: &Item) -> String {
    let fields = [
        ("name", string(&item.name)),
        ("kind", string(item.kind)),
        ("in", or_null(item.outer)),
        ("signature", string(&item.signature)),
        ("text", string(&text_of(&item.parts).unwrap_or_default())),
        ("examples", array(&examples_of(&item.parts))),
        ("raises", array(&item.raises)),
        ("requires", array(&item.requires)),
        ("ensures", array(&item.ensures)),
        ("invariant", array(&item.invariants)),
        ("includes", array(&item.includes)),
        ("abstract", item.is_abstract.to_string()),
        ("use", or_null(item.needs)),
        ("file", string(&item.file)),
        ("line", item.line.to_string()),
    ];
    let fields = fields.map(|(name, value)| format!("\"{name}\":{value}"));
    format!("{{{}}}", fields.join(","))
}

fn or_null(text: Option<&str>) -> String {
    text.map_or("null".into(), string)
}

fn array(texts: &[String]) -> String {
    let texts: Vec<String> = texts.iter().map(|text| string(text)).collect();
    format!("[{}]", texts.join(","))
}

fn string(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < ' ' => {
                write!(out, "\\u{:04x}", u32::from(c)).expect("writing to a string works");
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
