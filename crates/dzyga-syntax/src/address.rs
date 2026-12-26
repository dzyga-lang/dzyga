//! Addresses of spins. They come from the `Spinfile`s of other people and are given to `git`.

/// What is wrong with the address, if it is. A good one cannot be taken for an option or a command
/// by `git` and `ssh`.
pub fn wrong_address(address: &str) -> Option<String> {
    let is_allowed = |c: char| c.is_ascii_alphanumeric() || "-._~/:@%+=,&?$!*()[]".contains(c);
    if let Some(c) = address.chars().find(|c| !is_allowed(*c)) {
        return Some(format!("an address of a spin cannot have {c:?}"));
    }
    let forms = "write the address like this: `https://example.com/http`, \
                 `git@example.com:team/http`, `ssh://git@example.com/http` or `file:///srv/http`";
    if let Some(path) = address.strip_prefix("file://") {
        let is_right = path.len() > 1 && path.starts_with('/');
        return (!is_right).then(|| forms.to_string());
    }
    // Even in the path: a token can have `/`.
    if address.starts_with("https://") && address.contains('@') {
        return Some(
            "an address with `https` cannot have a name, a password or a token before `@`: \
             everybody will see it. Keep them in the settings of `git`"
                .to_string(),
        );
    }
    let schemes = ["https://", "ssh://"];
    let found = schemes
        .iter()
        .find_map(|scheme| address.strip_prefix(scheme));
    let (place, path) = match found {
        Some(rest) => rest.split_once('/').unwrap_or((rest, "")),
        // `git@example.com:team/http`
        None => match address.split_once(':') {
            Some((place, path)) if place.contains('@') && !path.starts_with(['-', ':']) => {
                (place, path)
            }
            _ => return Some(forms.to_string()),
        },
    };
    let (user, host) = match place.rsplit_once('@') {
        Some((user, host)) => (Some(user), host),
        None => (None, place),
    };
    if user.is_some_and(|user| user.contains(':')) {
        return Some("do not write a password in an address: everybody will see it".to_string());
    }
    let is_strange =
        |name: &str| name.is_empty() || name.starts_with('-') || name.contains(['%', '/', '@']);
    let is_wrong = is_strange(host) || user.is_some_and(is_strange) || path.is_empty();
    is_wrong.then(|| forms.to_string())
}

/// The same text with `*` instead of everything before `@` in addresses with `http` and `https`.
pub fn hide_tokens(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        shown.push_str(before);
        rest = after;
        if before.ends_with("http://") || before.ends_with("https://") {
            let end = rest.find(|c: char| c.is_whitespace() || "'\"`".contains(c));
            let secret = rest[..end.unwrap_or(rest.len())].rfind('@').unwrap_or(0);
            shown.extend(rest[..secret].chars().map(|_| '*'));
            rest = &rest[secret..];
        }
    }
    shown + rest
}

/// Whether the addresses look like one repository.
pub fn is_same_address(one: &str, other: &str) -> bool {
    fn plain(address: &str) -> &str {
        let address = address.trim_end_matches('/');
        address.strip_suffix(".git").unwrap_or(address)
    }
    plain(one) == plain(other)
}
