//! `dzyga doc --json` and `dzyga doc --html`.

mod common;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The files of a project, `Spinfile` is added.
fn save(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let mut all: Vec<(&str, &[u8])> = vec![("Spinfile", b"")];
    all.extend(files.iter().map(|(name, text)| (*name, text.as_bytes())));
    common::save_project(&format!("doc_export_{name}"), &all)
}

fn dzyga(folder: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_dzyga"))
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (out.status.code(), text(out.stdout), text(out.stderr))
}

fn json(folder: &Path) -> String {
    let (code, out, errors) = dzyga(folder, &["doc", "--json"]);
    assert_eq!((code, &*errors), (Some(0), ""));
    out
}

/// The line of the declaration with this name.
#[track_caller]
fn line<'a>(json: &'a str, name: &str) -> &'a str {
    let start = format!("{{\"name\":\"{name}\",");
    let line = json.lines().find(|line| line.starts_with(&start));
    line.unwrap_or_else(|| panic!("no {name}: {json}"))
        .trim_end_matches(',')
}

fn names(json: &str) -> Vec<&str> {
    let lines = json.lines().filter_map(|line| {
        let rest = line.strip_prefix("{\"name\":\"")?;
        rest.split('"').next()
    });
    lines.collect()
}

type Site = BTreeMap<String, String>;

/// Every file in the folder and its text.
fn files(folder: &Path) -> Site {
    let files = fs::read_dir(folder).unwrap().map(|file| {
        let file = file.unwrap();
        let name = file.file_name().into_string().unwrap();
        (name, fs::read_to_string(file.path()).unwrap())
    });
    files.collect()
}

/// Makes the site of the project.
#[track_caller]
fn site(folder: &Path) -> Site {
    let done = (Some(0), "doc/index.html\n".to_string(), String::new());
    assert_eq!(dzyga(folder, &["doc", "--html"]), done);
    files(&folder.join("doc"))
}

#[track_caller]
fn check_has(page: &str, parts: &[&str]) {
    for part in parts {
        assert!(page.contains(part), "no {part}: {page}");
    }
}

#[track_caller]
fn check_lacks(page: &str, parts: &[&str]) {
    for part in parts {
        assert!(!page.contains(part), "{part} is here: {page}");
    }
}

const ACCOUNT: &str = "error NotEnoughMoney
end

# Money.
class Account
  # What is left.
  balance : Int = 0

  # Takes money.
  #
  #   acc.withdraw(80)  # => 20
  def withdraw(sum : Int) : Int raises NotEnoughMoney
    requires sum > 0
    ensures balance >= 0
    raise NotEnoughMoney.new if sum > balance
    balance -= sum
  end
end
";

const CLOSED: &str = "# Text.
class Account
  private def check
  end
  def open
  end
end
internal class Parser
  def go
  end
end
extend Parser
  def stop
  end
end
";

// What gets there

#[test]
fn closed() {
    let folder = save("closed", &[("a.dzg", CLOSED)]);
    let json = json(&folder);
    assert_eq!(names(&json), ["Account", "Account.open"]);
    let site = site(&folder);
    let names: Vec<&String> = site.keys().collect();
    assert_eq!(names, ["Account.html", "index.html", "style.css"]);
    for page in ["Account.html", "index.html"] {
        check_lacks(&site[page], &["check", "Parser", "go", "stop"]);
    }
}

#[test]
fn from_another_folder() {
    let folder = save("other_folder", &[("lib/a.dzg", ACCOUNT)]);
    let from_root = json(&folder);
    assert_eq!(json(&folder.join("lib")), from_root);
    check_has(&from_root, &["\"file\":\"lib/a.dzg\""]);

    let first = site(&folder);
    let (code, out, _) = dzyga(&folder.join("lib"), &["doc", "--html"]);
    assert_eq!((code, &*out), (Some(0), "../doc/index.html\n"));
    assert_eq!(files(&folder.join("doc")), first);
    assert!(!folder.join("lib/doc").exists());
}

#[test]
fn twice() {
    let folder = save("twice", &[("a.dzg", ACCOUNT), ("b.dzg", CLOSED)]);
    assert_eq!(site(&folder), site(&folder));
}

// JSON

#[test]
fn json_of_an_empty_project() {
    let folder = save("empty", &[]);
    assert_eq!(json(&folder), "{\"format\":1,\"declarations\":[]}\n");
    check_has(&site(&folder)["index.html"], &["Nothing is declared"]);
}

#[test]
fn json_of_a_method() {
    let folder = save("method", &[("account.dzg", ACCOUNT)]);
    let json = json(&folder);
    assert!(json.starts_with("{\"format\":1,\"declarations\":[\n{\"name\""));
    assert!(json.ends_with("}\n]}\n"), "{json}");
    let expected = "{\"name\":\"Account.withdraw\",\"kind\":\"method\",\"in\":\"Account\",\
        \"signature\":\"Account.withdraw(sum : Int) : Int\",\"text\":\"Takes money.\",\
        \"examples\":[\"acc.withdraw(80)  # => 20\"],\"raises\":[\"NotEnoughMoney\"],\
        \"requires\":[\"sum > 0\"],\"ensures\":[\"balance >= 0\"],\"invariant\":[],\
        \"includes\":[],\"abstract\":false,\"use\":null,\"file\":\"account.dzg\",\"line\":12}";
    assert_eq!(line(&json, "Account.withdraw"), expected);
}

#[test]
fn json_of_a_type() {
    let source = "class User
end
mixin Drafts
  abstract def area : Int
end
class Admin < User
  include Drafts
  include Enumerable(Int)
  invariant level > 0
  level : Int = 1
end
";
    let folder = save("type", &[("a.dzg", source)]);
    let json = json(&folder);
    let admin = [
        "\"in\":null",
        "\"signature\":\"class Admin < User\"",
        "\"text\":\"\"",
        "\"invariant\":[\"level > 0\"]",
        "\"includes\":[\"Drafts\",\"Enumerable(Int)\"]",
        "\"abstract\":false",
    ];
    check_has(line(&json, "Admin"), &admin);
    check_has(line(&json, "Drafts.area"), &["\"abstract\":true"]);
}

const EXTENSIONS: &str = "extend Int as TimeUnits
  # Text.
  def minutes : Int
    self * 60
  end
end
class Cart
end
extend Cart
  def print
  end
end
";

#[test]
fn json_of_an_extension() {
    let folder = save("extension", &[("a.dzg", EXTENSIONS)]);
    let json = json(&folder);
    let minutes = [
        "\"kind\":\"method\"",
        "\"in\":\"Int\"",
        "\"use\":\"TimeUnits\"",
    ];
    check_has(line(&json, "Int.minutes"), &minutes);
    check_has(
        line(&json, "Cart.print"),
        &["\"in\":\"Cart\"", "\"use\":null"],
    );
}

const ALL_KINDS: &str = "class A
  x : Int = 0
  def self.find
  end
  def find
  end
end
struct B
  y : Int = 0
end
error C
end
mixin D
end
actor E
end
enum F
  ok
end
module G
end
def h
end
LIMIT = 5
shared Hits : Table(String, Int)
macro i
  quote
  end
end
decorator j
  around do |call|
    try call.run
  end
end
";

#[test]
fn json_of_each_kind() {
    let folder = save("kinds", &[("a.dzg", ALL_KINDS)]);
    let json = json(&folder);
    let kinds = [
        ("A", "class"),
        ("A.x", "field"),
        ("A.self.find", "method"),
        ("A.find", "method"),
        ("B", "struct"),
        ("B.y", "field"),
        ("C", "error"),
        ("D", "mixin"),
        ("E", "actor"),
        ("F", "enum"),
        ("F.ok", "variant"),
        ("G", "module"),
        ("h", "function"),
        ("LIMIT", "constant"),
        // A shared table is shown like a constant.
        ("Hits", "constant"),
        ("i", "macro"),
        ("j", "decorator"),
    ];
    assert_eq!(names(&json), kinds.map(|(name, _)| name));
    for (name, kind) in kinds {
        check_has(line(&json, name), &[&format!("\"kind\":\"{kind}\"")]);
    }
    let (page, index) = (&site(&folder)["A.html"], &site(&folder)["index.html"]);
    check_has(page, &["<h2>Fields</h2>", "<h2>Methods</h2>"]);
    let groups = ["Types", "Constants", "Functions", "Macros", "Decorators"];
    check_has(
        index,
        &groups
            .map(|name| format!("<h2>{name}</h2>"))
            .each_ref()
            .map(|name| &**name),
    );
}

#[test]
fn json_with_special_characters() {
    let source = "# A \"b\" \\ c\td, привіт \u{1}.\n#\n#   x = 1\n#   x\ndef f\nend\n";
    let folder = save("characters", &[("a.dzg", source)]);
    let text = "\"text\":\"A \\\"b\\\" \\\\ c\\u0009d, привіт \\u0001.\"";
    let example = "\"examples\":[\"x = 1\\nx\"]";
    check_has(line(&json(&folder), "f"), &[text, example]);
}

const SHOP: [(&str, &str); 2] = [
    (
        "lib/a.dzg",
        "# First.
module Shop
  # Nothing inside.
  error Empty
  end
  # What a person buys.
  # On two lines.
  #
  # And more.
  class Cart
    size : Int = 0
    # The sum of `size`.
    #
    #   cart.total  # => 5
    def total : Int raises Empty
      requires size > 0
      5
    end
  end
  def total(cart : Cart) : Int
    1
  end
end
",
    ),
    (
        "lib/b.dzg",
        "# Second.\nmodule Shop\n  def other\n  end\nend\n",
    ),
];

#[test]
fn module_in_two_files() {
    let folder = save("module", &SHOP);
    let json = json(&folder);
    let parts = json
        .lines()
        .filter(|line| line.starts_with("{\"name\":\"Shop\","));
    let parts: Vec<&str> = parts.collect();
    assert_eq!(parts.len(), 2);
    check_has(parts[0], &["\"text\":\"First.\"", "\"file\":\"lib/a.dzg\""]);
    check_has(
        parts[1],
        &["\"text\":\"Second.\"", "\"file\":\"lib/b.dzg\""],
    );

    let page = &site(&folder)["Shop.html"];
    let parts = [
        "First.",
        "Second.",
        "id=\"total\"",
        "id=\"other\"",
        "lib/a.dzg:2",
        "lib/b.dzg:2",
    ];
    check_has(page, &parts);
}

// The site

#[test]
fn page_of_a_class() {
    let folder = save("page", &SHOP);
    let site = site(&folder);
    let parts = [
        "<h1><code>class Shop::Cart</code></h1>",
        "<section id=\"total\">",
        "<code>total : Int</code>",
        "<p>The sum of <code>size</code>.</p>",
        "<pre><code>cart.total  # =&gt; 5</code></pre>",
        "<dt>Errors</dt>\n<dd><code><a href=\"Shop-Empty.html\">Empty</a></code></dd>",
        "<dt>Requires</dt>\n<dd><code>size &gt; 0</code></dd>",
        "<dd>lib/a.dzg:15</dd>",
    ];
    check_has(&site["Shop-Cart.html"], &parts);
    // The first paragraph of the description.
    let index = &site["index.html"];
    let text = "<a href=\"Shop-Cart.html\">Shop::Cart</a></code>\n\
                <p>What a person buys.\nOn two lines.</p>\n</li>";
    check_has(index, &[text]);
    check_lacks(index, &["And more."]);
    // `Cart` is seen from inside the module.
    let total = "total(cart : <a href=\"Shop-Cart.html\">Cart</a>) : Int</code>";
    check_has(&site["Shop.html"], &[total]);
}

#[test]
fn directly_in_a_file() {
    let source = "# At most.\nLIMIT = 5\n# Adds.\ndef with_fee(sum : Int) : Int\n  sum\nend\n\
                  # Makes.\nmacro nothing(name)\n  quote\n  end\nend\n\
                  # Writes.\ndecorator logged\n  around do |call|\n    try call.run\n  end\nend\n";
    let folder = save("top", &[("a.dzg", source)]);
    let index = &site(&folder)["index.html"];
    let parts = [
        "<code>LIMIT</code>",
        "At most.",
        "<code>with_fee(sum : Int) : Int</code>",
        "Adds.",
        "<code>nothing(name)</code>",
        "Makes.",
        "<code>logged</code>",
        "Writes.",
        "a.dzg:4",
    ];
    check_has(index, &parts);
}

#[test]
fn names_that_differ_in_case() {
    let source = "class HTTP\nend\nclass Http\nend\nclass Index\nend\n";
    let folder = save("case", &[("a.dzg", source)]);
    let site = site(&folder);
    let names: Vec<&String> = site.keys().collect();
    let expected = [
        "HTTP.html",
        "Http-2.html",
        "Index-2.html",
        "index.html",
        "style.css",
    ];
    assert_eq!(names, expected);
    check_has(&site["Http-2.html"], &["<h1><code>class Http</code></h1>"]);
}

#[test]
fn extensions() {
    let folder = save("extensions", &[("a.dzg", EXTENSIONS)]);
    let site = site(&folder);
    let int = [
        "extend Int",
        "<section id=\"minutes\">",
        "<code>use TimeUnits</code>",
    ];
    check_has(&site["Int.html"], &int);
    check_has(&site["Cart.html"], &["<section id=\"print\">"]);
    check_lacks(&site["Cart.html"], &["Works after"]);
}

/// What stands in `name="..."`.
fn values<'a>(page: &'a str, name: &str) -> Vec<&'a str> {
    let start = format!(" {name}=\"");
    let parts = page.split(&start).skip(1);
    parts.map(|part| part.split('"').next().unwrap()).collect()
}

/// `%3C` and `&lt;` as the browser sees them.
fn plain(text: &str) -> String {
    let mut parts = text.split('%');
    let mut bytes = parts.next().unwrap().as_bytes().to_vec();
    for part in parts {
        bytes.push(u8::from_str_radix(&part[..2], 16).unwrap());
        bytes.extend(&part.as_bytes()[2..]);
    }
    let text = String::from_utf8(bytes).unwrap();
    let text = text.replace("&lt;", "<").replace("&gt;", ">");
    text.replace("&#39;", "'").replace("&amp;", "&")
}

#[test]
fn all_links() {
    let source = "# [Money.+] [Money.<=>] [User.self.find] [User.find] [LIMIT] [f]
# [Status.ok] [Money] [Ruby](https://www.ruby-lang.org)
def f(a : Money, b : Array(User?)) : User
  a
end
LIMIT = 5
struct Money
  def +(other : Money) : Money
    self
  end
  def <=>(other : Money) : Int
    0
  end
end
class Money2 < User
  def []=(i : Int, x : Int)
  end
end
class User
  def find
  end
  # See [find].
  def self.find
  end
  def ok?
  end
end
# [User.ok?]
enum Status
  ok
end
";
    let folder = save("links", &[("a.dzg", source)]);
    let site = site(&folder);
    let mut found = HashSet::new();
    for (name, page) in site.iter().filter(|(name, _)| name.ends_with(".html")) {
        check_lacks(page, &["<script", "<img", "@import", "url("]);
        let ids = values(page, "id");
        let unique: HashSet<&&str> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len(), "{name}: {ids:?}");
        // Every page is in the list.
        for other in site.keys().filter(|name| name.ends_with(".html")) {
            check_has(page, &[&format!("href=\"{other}\"")]);
        }
        for link in values(page, "href") {
            found.insert(link.to_string());
            if link == "https://www.ruby-lang.org" {
                continue;
            }
            let (file, id) = link.split_once('#').unwrap_or((link, ""));
            let file = if file.is_empty() { name } else { file };
            let target = site.get(file).unwrap_or_else(|| panic!("{name}: {link}"));
            let ids: Vec<String> = values(target, "id").into_iter().map(plain).collect();
            assert!(id.is_empty() || ids.contains(&plain(id)), "{name}: {link}");
        }
    }
    let expected = [
        "Money.html#%2B",
        "Money.html#%3C%3D%3E",
        "#%5B%5D%3D",
        "User.html#self.find",
        "User.html#find",
        "User.html#ok%3F",
        "Status.html#ok",
        "index.html#LIMIT",
        "https://www.ruby-lang.org",
    ];
    for link in expected {
        assert!(found.contains(link), "no {link}: {found:?}");
    }
    // Types in the signature.
    let f = "f(a : <a href=\"Money.html\">Money</a>, b : Array(<a href=\"User.html\">User</a>?)) \
             : <a href=\"User.html\">User</a></code>";
    check_has(&site["index.html"], &[f]);
    let title = "<h1><code>class Money2 &lt; <a href=\"User.html\">User</a></code></h1>";
    check_has(&site["Money2.html"], &[title]);
}

// Descriptions

/// The index page of a project with one function that has this comment.
fn described(name: &str, lines: &[&str]) -> String {
    let lines: String = lines.iter().map(|line| format!("# {line}\n")).collect();
    let source = format!("{lines}def f(x : String = \"<i>\")\nend\n");
    let folder = save(name, &[("a.dzg", &source)]);
    site(&folder).remove("index.html").unwrap()
}

#[test]
fn tags_in_a_comment() {
    let lines = [
        "Text <script>alert(1)</script> and a < b & c.",
        "",
        "<script>alert(2)</script>",
        "",
        "  f(\"<b>\")",
        "",
        "```\"><script>",
        "<script>",
        "```",
        "",
        "[a](https://a.com/\"onclick=\"x) [b](https://a.com '\"><script>')",
    ];
    let page = described("tags", &lines);
    check_lacks(&page, &["<script", "<b>", "<i>", "\"onclick"]);
    let parts = [
        "Text &lt;script&gt;alert(1)&lt;/script&gt; and a &lt; b &amp; c.",
        "&lt;script&gt;alert(2)&lt;/script&gt;",
        "<pre><code>f(&quot;&lt;b&gt;&quot;)</code></pre>",
        "f(x : String = &quot;&lt;i&gt;&quot;)",
    ];
    check_has(&page, &parts);
}

#[test]
fn markdown() {
    let lines = [
        "# Title",
        "",
        "- one `code`",
        "- **two**",
        "",
        "  example(1)",
        "",
        "After.",
        "",
        "```",
        "fenced",
        "```",
        "",
        "| a | b |",
        "|---|---|",
        "| 1 | 2 |",
    ];
    let page = described("markdown", &lines);
    let parts = [
        "<h4>Title</h4>",
        "<li>one <code>code</code></li>",
        "<li><strong>two</strong></li>",
        "<pre><code>example(1)</code></pre>\n<p>After.</p>",
        "<pre><code>fenced\n</code></pre>",
        "<td>1</td>",
    ];
    check_has(&page, &parts);
}

#[test]
fn links_to_names() {
    let source = "class Account
  private pin : Int = 0
  # [deposit] [Account.deposit] [Account.pin] [Account.depozit] [String] `[Account]`
  def deposit
  end
end
";
    let folder = save("names", &[("a.dzg", source)]);
    let page = &site(&folder)["Account.html"];
    let text = "<p>[deposit] <a href=\"Account.html#deposit\">Account.deposit</a> [Account.pin] \
                [Account.depozit] [String] <code>[Account]</code></p>";
    check_has(page, &[text]);
}

#[test]
fn unsafe_addresses() {
    let lines = [
        "[a](javascript:alert(1)) [b](../secret) ![logo](https://example.com/a.png)",
        "[c](JAVASCRIPT:x) [d](&#106;avascript:x) <javascript:y> [e](data:text/html,x)",
        "[![f](https://example.com/f.png)](https://example.com) <me@example.com>",
        "",
        "[g]",
        "",
        "[g]: javascript:z",
    ];
    let page = described("addresses", &lines);
    let parts = [
        "<p>a b <a href=\"https://example.com/a.png\">logo</a>\nc d javascript:y e\n\
         <a href=\"https://example.com\">f</a> \
         <a href=\"mailto:me@example.com\">me@example.com</a></p>",
        "<p>g</p>",
    ];
    check_has(&page, &parts);
    check_lacks(&page, &["<img", "=\"javascript", "secret"]);
}

// The folder

#[test]
fn removed_class() {
    let folder = save(
        "removed",
        &[("a.dzg", "class Cart\nend\nclass Http\nend\n")],
    );
    let doc = folder.join("doc");
    assert!(site(&folder).contains_key("Cart.html"));
    fs::write(doc.join("notes.html"), "<!doctype html>\nMine.").unwrap();
    fs::write(doc.join("logo.png"), "png").unwrap();
    // The new page takes the place of the old one even if the case of names does not matter.
    fs::write(folder.join("a.dzg"), "class HTTP\nend\n").unwrap();
    let site = site(&folder);
    let names: Vec<&String> = site.keys().collect();
    let expected = [
        "HTTP.html",
        "index.html",
        "logo.png",
        "notes.html",
        "style.css",
    ];
    assert_eq!(names, expected);
    assert_eq!(site["notes.html"], "<!doctype html>\nMine.");
    assert_eq!(site["logo.png"], "png");
}

#[test]
fn someone_elses_index() {
    let files_of_project = [("a.dzg", ACCOUNT), ("doc/index.html", "Mine.")];
    let folder = save("own_index", &files_of_project);
    let (code, out, errors) = dzyga(&folder, &["doc", "--html"]);
    assert_eq!((code, &*out), (Some(1), ""));
    check_has(&errors, &["`index.html`", "`-o PATH`"]);
    let left = files(&folder.join("doc"));
    assert_eq!(left, [("index.html".into(), "Mine.".into())].into());
}

#[test]
fn file_instead_of_a_folder() {
    let folder = save("file", &[("a.dzg", ACCOUNT)]);
    for path in ["a.dzg", "a.dzg/site"] {
        let (code, out, errors) = dzyga(&folder, &["doc", "--html", "-o", path]);
        assert_eq!((code, &*out), (Some(1), ""));
        check_has(&errors, &["a.dzg"]);
    }
    assert_eq!(fs::read_to_string(folder.join("a.dzg")).unwrap(), ACCOUNT);
}

#[test]
fn own_folder() {
    let folder = save("own_folder", &[("lib/a.dzg", ACCOUNT)]);
    let args = ["doc", "--html", "-o", "../out/site"];
    let done = (
        Some(0),
        "../out/site/index.html\n".to_string(),
        String::new(),
    );
    assert_eq!(dzyga(&folder.join("lib"), &args), done);
    assert!(files(&folder.join("out/site")).contains_key("Account.html"));
    assert!(!folder.join("doc").exists());
}

// The call

#[track_caller]
fn check_usage(folder: &Path, args: &[&str], problem: &str) {
    let (code, out, errors) = dzyga(folder, args);
    assert_eq!((code, &*out), (Some(2), ""), "{errors}");
    let start = format!("dzyga: {problem}\n");
    assert!(errors.starts_with(&start), "{errors}");
    check_has(&errors, &["dzyga doc --html [-o PATH]", "dzyga doc --json"]);
}

#[test]
fn wrong_calls() {
    let folder = save("wrong_calls", &[("a.dzg", ACCOUNT)]);
    let check = |args: &[&str], problem: &str| check_usage(&folder, args, problem);
    let both = "choose one of `--html` and `--json`";
    check(&["doc", "--html", "--json"], both);
    let extra = "`dzyga doc --html` shows the whole project, `Account` is extra";
    check(&["doc", "--html", "Account"], extra);
    let extra = "`dzyga doc --json` shows the whole project, `Account` is extra";
    check(&["doc", "--json", "Account"], extra);
    check(&["doc", "--html", "-o"], "no path after `-o`");
    check(&["doc", "--html", "-o", ""], "no path after `-o`");
    let alone = "`-o` works only with `--html`";
    check(&["doc", "-o", "site"], alone);
    check(&["doc", "--json", "-o", "site"], alone);
    let left: HashSet<String> = fs::read_dir(&folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(left, ["Spinfile", "a.dzg"].map(String::from).into());

    let outside = common::save_project("doc_export_no_project", &[("a.dzg", b"")]);
    let no_project = "there is no `Spinfile` here or above";
    check_usage(&outside, &["doc", "--html"], no_project);
    check_usage(&outside, &["doc", "--json"], no_project);
}

#[test]
fn error_in_a_file() {
    let broken = [("lib/a.dzg", ACCOUNT), ("lib/b.dzg", "def (\n")];
    let folder = save("broken", &broken);
    let (code, out, errors) = dzyga(&folder, &["doc", "--json"]);
    assert_eq!(code, Some(1));
    line(&out, "Account");
    assert!(errors.starts_with("lib/b.dzg:1:5: "), "{errors}");

    let (code, out, errors) = dzyga(&folder, &["doc", "--html"]);
    assert_eq!((code, &*out), (Some(1), ""));
    assert!(errors.starts_with("lib/b.dzg:1:5: "), "{errors}");
    assert!(!folder.join("doc").exists());
}

#[test]
fn single_actor() {
    let text = "# Counts.\nsingle actor Metrics\nend\nmain actor Ui\nend\n";
    let folder = save("single_actor", &[("a.dzg", text)]);
    let json = json(&folder);
    let actor = "\"kind\":\"actor\"";
    let signature = "\"signature\":\"single actor Metrics\"";
    check_has(line(&json, "Metrics"), &[actor, signature]);
    check_has(
        line(&json, "Ui"),
        &[actor, "\"signature\":\"main actor Ui\""],
    );
    let site = site(&folder);
    check_has(&site["index.html"], &["<h2>Types</h2>", "Metrics.html"]);
    let title = "<h1><code>single actor Metrics</code></h1>";
    check_has(&site["Metrics.html"], &[title, "Counts."]);
}
