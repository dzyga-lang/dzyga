//! What tests share: mixins in groups, `shared_examples`, `matcher` and `should`.

use std::collections::HashSet;

use super::{ClassKind, Keyword, Op, Parsed, Parser, Span, TokenKind, fail};
use crate::ast::{
    Behaves, Class, Def, Expr, ExprKind, Group, GroupItemKind, GroupName, Include, Matcher,
    SetupMixin, Should,
};

const IN_MATCHER: &str = "directly in `matcher` there can only be one `match do |value| ... end`";
const ONE_TAG: &str = "`include` in `test_setup` can only have one tag: `include Named, tag: :api`";

/// A type that the program does not see.
pub fn hidden_class(kind: ClassKind, name: &str, place: Span, includes: Vec<Include>) -> Class {
    Class {
        kind,
        single: None,
        key: None,
        idle_stop: None,
        name: name.into(),
        name_span: place,
        is_wrapper: false,
        params: Vec::new(),
        parent: None,
        parent_args: Vec::new(),
        includes,
        lets: Vec::new(),
        invariants: Vec::new(),
        fields: Vec::new(),
        methods: Vec::new(),
        items: Vec::new(),
        privates: Vec::new(),
    }
}

/// One mixin for hooks without a tag and one for each tag. A hook with a tag sees mixins without a
/// tag too.
pub fn setup_mixins(includes: Vec<(Include, Option<String>)>, place: Span) -> Vec<SetupMixin> {
    if includes.is_empty() {
        return Vec::new();
    }
    let mut tags = vec![None];
    for (_, tag) in &includes {
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    let mixins = tags.into_iter().map(|tag| {
        let own = includes
            .iter()
            .filter(|(_, other)| other.is_none() || *other == tag);
        let own = own.map(|(include, _)| include.clone()).collect();
        SetupMixin {
            tag,
            class: hidden_class(ClassKind::Mixin, "test_setup", place, own),
        }
    });
    mixins.collect()
}

impl Parser<'_> {
    /// Whether one of the words of this file starts a line here. `word` is the name we are at.
    pub(super) fn at_helper(&self, word: &str) -> bool {
        let kind = |at: usize| self.tokens.get(self.pos + at).map(|t| &t.kind);
        match word {
            "shared_examples" | "it_behaves_like" => {
                matches!(kind(1), Some(TokenKind::Str { .. }))
            }
            "should" => matches!(kind(1), Some(TokenKind::Name(_))),
            "matcher" => {
                let after = self.tokens.get(self.pos + 2);
                matches!(kind(1), Some(TokenKind::Name(_)))
                    && after.is_none_or(|next| match next.kind {
                        TokenKind::Newline | TokenKind::Keyword(Keyword::Do) => true,
                        TokenKind::Op(Op::LParen) => !next.space_before,
                        _ => false,
                    })
            }
            _ => false,
        }
    }

    /// `include Named, tag: :api` in `test_setup`.
    pub(super) fn tagged_include(&mut self) -> Parsed<(Include, Option<String>)> {
        let include = self.one_include()?;
        if !self.at_op(Op::Comma) {
            return Ok((include, None));
        }
        if !self.is_label(self.pos + 1, &["tag"]) {
            return fail(self.span(), ONE_TAG);
        }
        self.pos += 3;
        let value = self.with_do(false, Self::value)?;
        let tag = match value.kind {
            ExprKind::Symbol(tag) => Some(tag),
            _ if self.has_hole(value.span) => None,
            _ => return fail(value.span, ONE_TAG),
        };
        if self.at_op(Op::Comma) {
            return fail(self.span(), ONE_TAG);
        }
        Ok((include, tag))
    }

    /// `shared_examples "list" do ... end`, we are at the first word.
    pub(super) fn shared_examples(&mut self) -> Parsed<ExprKind> {
        self.enter()?;
        let word = self.bump_span();
        let (name, name_span) = self.title(word)?;
        self.open_body()?;
        let mut group = Group {
            name: GroupName::Text(name),
            name_span,
            options: crate::ast::TestOptions::default(),
            class: hidden_class(ClassKind::Class, "", name_span, Vec::new()),
            included: None,
            items: Vec::new(),
        };
        self.group_body(word, &mut group)?;
        self.depth -= 1;
        Ok(ExprKind::Shared(Box::new(group)))
    }

    /// `it_behaves_like "list"` and maybe `do ... end` with other `let`.
    pub(super) fn behaves(&mut self) -> Parsed<Behaves> {
        let word = self.bump_span();
        let (name, name_span) = self.title(word)?;
        let mut lets = Vec::new();
        if !self.at_keyword(Keyword::Do) {
            return Ok(Behaves {
                name,
                name_span,
                lets,
            });
        }
        self.open_body()?;
        let visible = self.lets.len();
        self.lets.extend(self.find_lets());
        let mut known = HashSet::new();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            if !self.at_name("let") || self.is_ordinary() {
                let message = "after `it_behaves_like` there can only be `let` in `do ... end`";
                return fail(self.span(), message);
            }
            lets.push(self.let_value(&mut known)?);
            self.locals.clear();
            self.gone.clear();
            if self.at_keyword(Keyword::End) {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.lets.truncate(visible);
        Ok(Behaves {
            name,
            name_span,
            lets,
        })
    }

    /// `should have_balance(50)`: a test in one line.
    pub(super) fn should(&mut self) -> Parsed<Should> {
        let word = self.bump_span();
        let name_span = self.span();
        let name = match self.peek() {
            Some(TokenKind::Name(name)) => name.clone(),
            _ => return self.expected("the name of a `matcher`"),
        };
        self.pos += 1;
        let args = match self.call_args()? {
            None => Vec::new(),
            Some(args) if args.block.is_some() => {
                return self.unsupported("a block in `should`");
            }
            Some(args) => args.list,
        };
        if !(self.at_newline() || self.peek().is_none() || self.at_keyword(Keyword::End)) {
            let message = "`should` has the name of a `matcher` and its arguments in \
                           parentheses: `should have_balance(50)`";
            return fail(self.span(), message);
        }
        let span = self.span_from(word.start);
        let text = self.text(span);
        let text = match text.contains('\n') {
            true => text.lines().map(str::trim).collect::<Vec<_>>().join(" "),
            false => text.to_string(),
        };
        if !self.tests.insert(text.clone()) {
            return fail(span, format!("test `{text}` already exists here"));
        }
        Ok(Should {
            text,
            name,
            name_span,
            args,
            span,
        })
    }

    /// `matcher have_balance(amount : Int)` with one `match` in it.
    pub(super) fn matcher(&mut self) -> Parsed<ExprKind> {
        self.enter()?;
        let word = self.bump_span();
        let name_span = self.span();
        let name = self.name("a name is needed after `matcher`")?;
        if name.ends_with('!') {
            return fail(name_span, "the name of a `matcher` cannot have `!`");
        }
        let outer = std::mem::take(&mut self.locals);
        let outer_gone = std::mem::take(&mut self.gone);
        let params = if self.at_op(Op::LParen) && !self.space_before() {
            self.params()?
        } else {
            Vec::new()
        };
        if let Some(block) = params.iter().find(|param| param.block) {
            return fail(block.span, "a `matcher` cannot have a parameter with `&`");
        }
        if !self.at_newline() {
            return self.expected("new line");
        }
        self.macros.params.clone_from(&self.locals);
        self.skip_newlines();
        let mut found = None;
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            if !self.at_name("match") || self.is_ordinary() {
                return fail(self.span(), IN_MATCHER);
            }
            if found.is_some() {
                return fail(self.span(), IN_MATCHER);
            }
            found = Some(self.match_body()?);
            self.end_of_line_or_end()?;
        }
        self.close(word)?;
        self.locals = outer;
        self.gone = outer_gone;
        self.macros.params.clear();
        let Some((value, body)) = found else {
            let message = format!("`matcher {name}` has no `match do |value| ... end`");
            return fail(word, message);
        };
        self.depth -= 1;
        let def = Def {
            name,
            name_span,
            params,
            result: None,
            raises: Vec::new(),
            forall: Vec::new(),
            decorators: Vec::new(),
            contracts: Vec::new(),
            body,
        };
        Ok(ExprKind::Matcher(Box::new(Matcher { value, def })))
    }

    fn end_of_line_or_end(&mut self) -> Parsed<()> {
        if !self.at_keyword(Keyword::End) {
            self.end_of_line()?;
            self.skip_newlines();
        }
        Ok(())
    }

    /// `match do |value| ... end`: the name of the value and the statements.
    fn match_body(&mut self) -> Parsed<((String, Span), Vec<Expr>)> {
        const NEEDS_VALUE: &str = "`match` gets the value that is checked: `match do |value|`";
        let word = self.bump_span();
        if !self.eat_keyword(Keyword::Do) {
            return self.expected("`do`");
        }
        if !self.eat_op(Op::Pipe) {
            return fail(word, NEEDS_VALUE);
        }
        let span = self.span();
        let visible = self.locals.len();
        let value = self.new_param("block")?;
        if !self.eat_op(Op::Pipe) {
            return fail(self.span(), NEEDS_VALUE);
        }
        let body = self.statements()?;
        let body = self.guarded(body, visible + 1, "`match`")?;
        self.close(word)?;
        self.locals.truncate(visible);
        Ok(((value, span), body))
    }

    /// A line that is only written in a group, in the code of a macro.
    pub(super) fn loose_group_line(&mut self) -> Parsed<Expr> {
        let start = self.start();
        if self.at_name("let") && !self.is_ordinary() {
            self.let_value(&mut HashSet::new())?;
        } else {
            self.group_item()?;
        }
        // Only the text of the code matters.
        Ok(self.expr(start, ExprKind::Return(None)))
    }

    /// The items of a group and `end`. We are after `do`.
    pub(super) fn group_body(&mut self, word: Span, group: &mut Group) -> Parsed<()> {
        let visible = self.lets.len();
        self.lets.extend(self.find_lets());
        let outer_tests = std::mem::take(&mut self.tests);
        let outer_place = self.macros.enter_place(word.start);
        let mut lets = HashSet::new();
        let outer_reads = self.gone_reads.len();
        self.skip_newlines();
        while self.peek().is_some() && !self.at_keyword(Keyword::End) {
            let start = self.start();
            if self.at_keyword(Keyword::Include) {
                let include = self.include()?;
                group.class.includes.push(include);
            } else if self.at_name("let") && !self.is_ordinary() {
                let value = self.let_value(&mut lets)?;
                group.class.lets.push(value);
                self.locals.clear();
                self.gone.clear();
            } else {
                let kind = self.group_item()?;
                // Variables from the value of `let` are not visible further.
                self.locals.clear();
                self.gone.clear();
                let span = self.span_from(start);
                let item = |kind: GroupItemKind| crate::ast::GroupItem { kind, span };
                group.items.extend(kind.map(item));
            }
            if self.at_keyword(Keyword::End) {
                break;
            }
            self.end_of_line()?;
            self.skip_newlines();
        }
        self.close(word)?;
        self.macros.place = outer_place;
        self.lets.truncate(visible);
        let mixins = group.class.includes.iter();
        let mixins = mixins.filter_map(|include| include.mixin.path.last().cloned());
        let mixins: Vec<String> = mixins.collect();
        for read in &mut self.gone_reads[outer_reads..] {
            read.ancestors.extend(mixins.iter().cloned());
        }
        self.tests = outer_tests;
        Ok(())
    }
}
