//! `dzyga doc --html`: a site that opens from the disk. Everything from the code and from comments
//! goes through `escape` or through the Markdown writer.

use std::collections::{BTreeMap, HashMap, HashSet};

use dzyga_syntax::docs::{Comment, CommentLine, CommentPart};
use dzyga_syntax::{Op, TokenKind, lex_at};
use pulldown_cmark::{BrokenLink, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag};
use pulldown_cmark::{TagEnd, html};

use super::check::is_name;
use super::export::{Item, Page};
use super::show::flat;
use super::{Docs, Entry, names_near};

const PAGE_START: &str = "<!doctype html>\n<!-- Made by dzyga doc -->\n";
const STYLE_START: &str = "/* Made by dzyga doc */\n";

/// How files of the site start.
pub const MARKS: [&str; 2] = [PAGE_START, STYLE_START];

const STYLE: &str = include_str!("style.css");

/// Titles of groups on a page and what is in them.
const GROUPS: &[(&str, &[&str])] = &[
    (
        "Types",
        &[
            "module", "class", "struct", "actor", "mixin", "enum", "error",
        ],
    ),
    ("Second names of types", &["type"]),
    ("Variants", &["variant"]),
    ("Fields", &["field"]),
    ("Constants", &["constant"]),
    ("Functions", &["function"]),
    ("Methods", &["method"]),
    ("Macros", &["macro"]),
    ("Decorators", &["decorator"]),
];

/// `name` is the name of the project.
pub fn site(docs: &Docs, items: &[Item], name: &str) -> Vec<Page> {
    let site = Site::new(docs, items, name);
    let mut pages = vec![
        Page {
            name: "style.css".into(),
            text: format!("{STYLE_START}{STYLE}"),
        },
        Page {
            name: "index.html".into(),
            text: site.index(),
        },
    ];
    let types = site.types.iter().map(|(name, ty)| Page {
        name: ty.file.clone(),
        text: site.type_page(name, ty),
    });
    pages.extend(types);
    pages
}

struct Site<'s, 'd, 'a> {
    docs: &'s Docs<'a>,
    name: &'s str,
    /// By the full name.
    types: BTreeMap<&'s str, Type<'s, 'd, 'a>>,
    /// Functions and everything else directly in files.
    top: Vec<&'s Item<'d, 'a>>,
    /// Where on its page a declaration is. Types have the whole page.
    ids: HashMap<*const Entry<'a>, String>,
}

/// What is on the page of a type or a module.
#[derive(Default)]
struct Type<'s, 'd, 'a> {
    file: String,
    /// A module can have several. A built-in type has none.
    parts: Vec<&'s Item<'d, 'a>>,
    members: Vec<&'s Item<'d, 'a>>,
}

impl<'s, 'd, 'a> Site<'s, 'd, 'a> {
    fn new(docs: &'s Docs<'a>, items: &'s [Item<'d, 'a>], name: &'s str) -> Self {
        let mut types: BTreeMap<&str, Type> = BTreeMap::new();
        let mut top = Vec::new();
        for item in items {
            let is_type = item.entry.is_type();
            if is_type {
                types.entry(&item.name).or_default().parts.push(item);
            }
            if let Some(outer) = item.outer {
                types.entry(outer).or_default().members.push(item);
            } else if !is_type {
                top.push(item);
            }
        }
        // For some systems `HTTP.html` and `Http.html` are the same file.
        let mut used = HashSet::from(["index".to_string()]);
        for (name, ty) in &mut types {
            ty.file = unique(&name.replace("::", "-"), |name| {
                used.insert(name.to_lowercase())
            }) + ".html";
        }
        let mut ids = HashMap::new();
        for members in types.values().map(|ty| &ty.members).chain([&top]) {
            let mut used = HashSet::new();
            for item in members.iter().filter(|item| !item.entry.is_type()) {
                let id = unique(&own_name(item), |id| used.insert(id.to_string()));
                ids.insert(std::ptr::from_ref(item.entry), id);
            }
        }
        Self {
            docs,
            name,
            types,
            top,
            ids,
        }
    }

    fn index(&self) -> String {
        let mut body = format!("<h1>{}</h1>\n", escape(self.name));
        if self.types.is_empty() && self.top.is_empty() {
            body += "<p>Nothing is declared in this project yet.</p>\n";
        }
        if !self.types.is_empty() {
            body += "<h2>Types</h2>\n<ul class=\"types\">\n";
            for (name, ty) in &self.types {
                body += &self.type_line(name, ty);
            }
            body += "</ul>\n";
        }
        self.add_groups(&mut body, &self.top);
        self.page(self.name, None, &body)
    }

    fn type_page(&self, name: &str, ty: &Type) -> String {
        let mut body = format!("<h1><code>{}</code></h1>\n", self.title(name, ty));
        if ty.parts.is_empty() {
            let name = escape(name);
            body += &format!("<p>Methods that the project adds to <code>{name}</code>.</p>\n");
        }
        for part in &ty.parts {
            self.add_about(&mut body, part, name);
        }
        self.add_groups(&mut body, &ty.members);
        self.page(&format!("{name} - {}", self.name), Some(name), &body)
    }

    /// The first line of the page.
    fn title(&self, name: &str, ty: &Type) -> String {
        match ty.parts.first() {
            Some(first) => {
                // A link to this same page would lead nowhere.
                let (word, rest) = first.signature.split_once(name).unwrap_or_default();
                format!("{word}{}", escape(name)) + &self.code(rest, first.outer.unwrap_or(""))
            }
            None => format!("extend {}", escape(name)),
        }
    }

    /// A type in a list: its name and what it is for.
    fn type_line(&self, name: &str, ty: &Type) -> String {
        let word = ty.parts.first().map_or("extend", |first| first.kind);
        let (file, shown) = (address(&ty.file), escape(name));
        let mut text = format!("<li><code>{word} <a href=\"{file}\">{shown}</a></code>\n");
        let mut texts = ty.parts.iter().flat_map(|part| parts_of(part));
        let first = texts.find_map(|part| match part {
            CommentPart::Text(lines) => Some(lines),
            CommentPart::Code(_) => None,
        });
        if let Some(lines) = first {
            let end = lines.iter().position(|line| line.text.is_empty());
            text += &self.markdown(&lines[..end.unwrap_or(lines.len())], name);
        }
        text + "</li>\n"
    }

    fn add_groups(&self, body: &mut String, items: &[&Item]) {
        for (title, kinds) in GROUPS {
            let own = items.iter().filter(|item| kinds.contains(&item.kind));
            let own: Vec<_> = own.collect();
            if own.is_empty() {
                continue;
            }
            *body += &format!("<h2>{title}</h2>\n");
            if *title == "Types" {
                *body += "<ul class=\"types\">\n";
                let mut seen = HashSet::new();
                for item in own.iter().filter(|item| seen.insert(&item.name)) {
                    *body += &self.type_line(&item.name, &self.types[&*item.name]);
                }
                *body += "</ul>\n";
            } else {
                own.iter().for_each(|item| self.add_member(body, item));
            }
        }
    }

    fn add_member(&self, body: &mut String, item: &Item) {
        let id = &self.ids[&std::ptr::from_ref(item.entry)];
        let outer = item.outer.unwrap_or("");
        let signature = self.docs.signature(item.entry, &own_name(item));
        let signature = self.code(&signature, outer);
        let (id, to) = (escape(id), address(id));
        *body += &format!(
            "<section id=\"{id}\">\n<h3><code>{signature}</code> \
             <a class=\"place\" href=\"#{to}\" aria-label=\"Link to this place\">#</a></h3>\n"
        );
        if item.is_abstract {
            *body += "<p class=\"note\">Abstract: a type with this mixin must have it.</p>\n";
        }
        if let Some(name) = item.needs {
            let name = escape(name);
            *body += &format!("<p class=\"note\">Works after <code>use {name}</code>.</p>\n");
        }
        self.add_about(body, item, outer);
        *body += "</section>\n";
    }

    /// Everything after the signature. `near` is where names are looked for.
    fn add_about(&self, body: &mut String, item: &Item, near: &str) {
        for part in parts_of(item) {
            *body += &match part {
                CommentPart::Text(lines) => self.markdown(&lines, near),
                CommentPart::Code(lines) => {
                    format!("<pre><code>{}</code></pre>\n", escape(&flat(&lines)))
                }
            };
        }
        let lists = [
            ("Includes", &item.includes),
            ("Errors", &item.raises),
            ("Requires", &item.requires),
            ("Ensures", &item.ensures),
            ("Invariant", &item.invariants),
        ];
        *body += "<dl>\n";
        for (title, codes) in lists.iter().filter(|(_, codes)| !codes.is_empty()) {
            *body += &format!("<dt>{title}</dt>\n");
            for code in *codes {
                *body += &format!("<dd><code>{}</code></dd>\n", self.code(code, near));
            }
        }
        let (file, line) = (escape(&item.file), item.line);
        *body += &format!("<dt>File</dt>\n<dd>{file}:{line}</dd>\n</dl>\n");
    }

    /// `current` is the name of the type on this page.
    fn page(&self, title: &str, current: Option<&str>, body: &str) -> String {
        let mark = |is_current| {
            if is_current {
                " aria-current=\"page\""
            } else {
                ""
            }
        };
        let mut links = String::new();
        for (name, ty) in &self.types {
            let (file, mark) = (address(&ty.file), mark(current == Some(name)));
            links += &format!("<li><a href=\"{file}\"{mark}>{}</a></li>\n", escape(name));
        }
        let (title, name) = (escape(title), escape(self.name));
        let mark = mark(current.is_none());
        format!(
            "{PAGE_START}<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n\
             <title>{title}</title>\n<link rel=\"stylesheet\" href=\"style.css\">\n</head>\n\
             <body>\n<nav>\n<a class=\"home\" href=\"index.html\"{mark}>{name}</a>\n\
             <ul>\n{links}</ul>\n</nav>\n<main>\n{body}</main>\n</body>\n</html>\n"
        )
    }

    /// The code where names of types of the project are links.
    fn code(&self, code: &str, near: &str) -> String {
        let tokens = lex_at(code, 0).tokens;
        let mut text = String::new();
        let (mut done, mut i) = (0, 0);
        while i < tokens.len() {
            let first = i;
            i += 1;
            // `::Http`
            let is_root = tokens[first].kind == TokenKind::Op(Op::ColonColon);
            let name = if is_root {
                tokens.get(i)
            } else {
                tokens.get(first)
            };
            if !name.is_some_and(|name| matches!(name.kind, TokenKind::Const(_))) {
                continue;
            }
            i += usize::from(is_root);
            while let [dots, name, ..] = &tokens[i..]
                && dots.kind == TokenKind::Op(Op::ColonColon)
                && matches!(name.kind, TokenKind::Const(_))
            {
                i += 2;
            }
            let (start, end) = (tokens[first].span.start, tokens[i - 1].span.end);
            let name = &code[start..end];
            let full = self.docs.type_near(name, near);
            if let Some(ty) = full.and_then(|full| self.types.get(&*full)) {
                let (before, file) = (escape(&code[done..start]), address(&ty.file));
                text += &format!("{before}<a href=\"{file}\">{}</a>", escape(name));
                done = end;
            }
        }
        text + &escape(&code[done..])
    }

    /// Where the open declaration that is called so inside `near` is shown.
    fn address_of(&self, name: &str, near: &str) -> Option<String> {
        names_near(name, near).find_map(|full| {
            let found = self.docs.find(&full).into_iter();
            found
                .filter_map(|entry| self.address_of_entry(entry))
                .next()
        })
    }

    /// `None` if it is not on the site.
    fn address_of_entry(&self, entry: &Entry<'a>) -> Option<String> {
        if entry.is_type() {
            let ty = self.types.get(&*entry.declared.name)?;
            return (!ty.parts.is_empty()).then(|| address(&ty.file));
        }
        let id = address(self.ids.get(&std::ptr::from_ref(entry))?);
        let file = match &*entry.declared.outer {
            "" => "index.html",
            outer => &self.types.get(outer)?.file,
        };
        Some(format!("{}#{id}", address(file)))
    }

    /// The text of a description. Tags in it are shown as they are written, and nothing is loaded.
    fn markdown(&self, lines: &[CommentLine], near: &str) -> String {
        let lines: Vec<&str> = lines.iter().map(|line| &*line.text).collect();
        let text = lines.join("\n");
        let names = |link: BrokenLink| {
            let name = Some(&*link.reference).filter(|name| is_name(name))?;
            Some((self.address_of(name, near)?.into(), CowStr::from("")))
        };
        let parser =
            Parser::new_with_broken_link_callback(&text, Options::ENABLE_TABLES, Some(names));
        // Whether the links around are shown as links.
        let mut open: Vec<bool> = Vec::new();
        let events = parser.filter_map(|event| {
            Some(match event {
                Event::Html(text) | Event::InlineHtml(text) => Event::Text(text),
                Event::Start(Tag::HtmlBlock) => Event::Start(Tag::Paragraph),
                Event::End(TagEnd::HtmlBlock) => Event::End(TagEnd::Paragraph),
                Event::Start(Tag::Heading { level, .. }) => Event::Start(Tag::Heading {
                    level: lower(level),
                    id: None,
                    classes: Vec::new(),
                    attrs: Vec::new(),
                }),
                Event::End(TagEnd::Heading(level)) => Event::End(TagEnd::Heading(lower(level))),
                Event::Start(
                    Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        id,
                    }
                    | Tag::Image {
                        link_type,
                        dest_url,
                        title,
                        id,
                    },
                ) => {
                    let is_shown = !open.contains(&true) && is_safe(link_type, &dest_url);
                    open.push(is_shown);
                    if !is_shown {
                        return None;
                    }
                    Event::Start(Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        id,
                    })
                }
                Event::End(TagEnd::Link | TagEnd::Image) => {
                    if !open.pop().unwrap_or(false) {
                        return None;
                    }
                    Event::End(TagEnd::Link)
                }
                other => other,
            })
        });
        let mut out = String::new();
        html::push_html(&mut out, events);
        out
    }
}

/// Whether the address may be on the site.
fn is_safe(kind: LinkType, address: &str) -> bool {
    match kind {
        // Our own links to names, and `<a@example.com>`.
        LinkType::ReferenceUnknown
        | LinkType::CollapsedUnknown
        | LinkType::ShortcutUnknown
        | LinkType::Email => true,
        _ => {
            let address = address.to_ascii_lowercase();
            let known = ["http://", "https://", "mailto:"];
            known.iter().any(|start| address.starts_with(start))
        }
    }
}

/// `h1`, `h2` and `h3` belong to the page itself.
fn lower(level: HeadingLevel) -> HeadingLevel {
    match level {
        HeadingLevel::H1 => HeadingLevel::H4,
        HeadingLevel::H2 => HeadingLevel::H5,
        _ => HeadingLevel::H6,
    }
}

/// Text and examples of the description.
fn parts_of(item: &Item) -> Vec<CommentPart> {
    item.comment.as_ref().map_or(Vec::new(), Comment::parts)
}

/// `total`, `self.find`
fn own_name(item: &Item) -> String {
    let own = item.entry.own_name();
    if item.entry.on_class() {
        format!("self.{own}")
    } else {
        own.to_string()
    }
}

/// The name or, if it is taken, the name with a number.
fn unique(name: &str, mut take: impl FnMut(&str) -> bool) -> String {
    let numbered = (2..).map(|number| format!("{name}-{number}"));
    let mut names = std::iter::once(name.to_string()).chain(numbered);
    names.find(|name| take(name)).expect("numbers do not end")
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A file or a place on a page the way an address has it: `%3C%3D%3E` for `<=>`.
fn address(name: &str) -> String {
    let mut out = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
            out.push(char::from(byte));
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}
