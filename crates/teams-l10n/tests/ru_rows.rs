//! Each English text that the app's sources give to `tr`, `trf`, `trc` or `plural` has a Russian row. The check
//! reads a text only where a call spells it: a string literal, a string constant that the file defines or names by
//! `use` or path, or an `if` or a `match` whose every branch is one of those, also when a helper function passes it on
//! to a translated place (such as `row("Follow the system language", …)`) that the call names through its file, a
//! `use` item, a glob import or a path. Each other translated argument (a variable, a field, a call's result, an
//! argument of a helper found only by its name, of helpers that do not agree, or of a helper that passes it on to
//! one of those) is in `ru_rows_unread.txt`, with its count in the file, so a new one fails the check until someone
//! looks at it.

#![cfg(test)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use teams_l10n::ru;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Punct(char),
}

/// What a translated place takes: a text of the word tables, a text that `trc` also looks up in its context, or the
/// `other` form of a count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    Word,
    Context,
    Count,
}

/// A function's parameter that reaches a translated place, by its position (without `self`).
type Places = HashSet<(usize, Kind)>;

/// The translating functions of `teams-l10n` and `teams-ui`'s `l10n`: the argument each takes its English at.
fn base_places(name: &str) -> Option<(usize, Kind)> {
    match name {
        "tr" | "trf" | "tr_shared" => Some((0, Kind::Word)),
        "translate" => Some((1, Kind::Word)),
        "trc" => Some((1, Kind::Context)),
        "translate_in_context" => Some((2, Kind::Context)),
        "plural" => Some((2, Kind::Count)),
        "plural_in" => Some((3, Kind::Count)),
        _ => None,
    }
}

/// The argument that names the context of a call to `trc` or `translate_in_context`.
fn context_argument(name: &str) -> Option<usize> {
    match name {
        "trc" => Some(0),
        "translate_in_context" => Some(1),
        _ => None,
    }
}

fn is_l10n(module: &str) -> bool {
    module == "l10n" || module == "teams_l10n"
}

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The Rust sources of each crate's `src`, without this crate and without test modules.
fn sources() -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let crates = workspace().join("crates");
    let mut names: Vec<_> = fs::read_dir(&crates)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name != "teams-l10n")
        .collect();
    names.sort();
    for name in names {
        let src = crates.join(&name).join("src");
        if src.is_dir() {
            collect(&src, &name, &mut found);
        }
    }
    found
}

fn collect(dir: &Path, krate: &str, found: &mut Vec<(String, PathBuf)>) {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                collect(&path, krate, found);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
        {
            found.push((krate.to_owned(), path));
        }
    }
}

fn tokens(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let next = chars.get(at + 1).copied();
        if c == '/' && next == Some('/') {
            while at < chars.len() && chars[at] != '\n' {
                at += 1;
            }
        } else if c == '/' && next == Some('*') {
            at = block_comment_end(&chars, at);
        } else if c == '"' {
            let (text, end) = string(&chars, at + 1);
            out.push(Token::Str(text));
            at = end;
        } else if let Some((text, end)) = raw_string(&chars, at) {
            out.push(Token::Str(text));
            at = end;
        } else if c == '\'' {
            at = char_or_lifetime_end(&chars, at);
        } else if c.is_alphabetic() || c == '_' {
            let start = at;
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
            out.push(Token::Ident(chars[start..at].iter().collect()));
        } else if c.is_ascii_digit() {
            while at < chars.len() && (chars[at].is_alphanumeric() || chars[at] == '_') {
                at += 1;
            }
        } else {
            if !c.is_whitespace() {
                out.push(Token::Punct(c));
            }
            at += 1;
        }
    }
    out
}

/// `tokens` without the items under `#[cfg(test)]`.
fn without_tests(tokens: &[Token]) -> Vec<Token> {
    let attribute = [
        Token::Punct('#'),
        Token::Punct('['),
        Token::Ident("cfg".to_owned()),
        Token::Punct('('),
        Token::Ident("test".to_owned()),
        Token::Punct(')'),
        Token::Punct(']'),
    ];
    let mut kept = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at..].starts_with(&attribute) {
            let item = at + attribute.len();
            let Some(end) = (item..tokens.len()).find(|&i| matches!(tokens[i], Token::Punct('{' | ';'))) else {
                break;
            };
            at = if tokens[end] == Token::Punct('{') {
                closing(tokens, end) + 1
            } else {
                end + 1
            };
        } else {
            kept.push(tokens[at].clone());
            at += 1;
        }
    }
    kept
}

fn block_comment_end(chars: &[char], start: usize) -> usize {
    let mut depth = 0;
    let mut at = start;
    while at + 1 < chars.len() {
        match (chars[at], chars[at + 1]) {
            ('/', '*') => {
                depth += 1;
                at += 2;
            }
            ('*', '/') => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return at;
                }
            }
            _ => at += 1,
        }
    }
    chars.len()
}

/// A string's text from after its opening quote, unescaped, and the index after its closing quote.
fn string(chars: &[char], mut at: usize) -> (String, usize) {
    let mut text = String::new();
    while at < chars.len() && chars[at] != '"' {
        if chars[at] == '\\' {
            at += 1;
            match chars.get(at) {
                Some('n') => text.push('\n'),
                Some('t') => text.push('\t'),
                Some('u') => {
                    let close = (at..chars.len()).find(|&i| chars[i] == '}').unwrap();
                    let hex: String = chars[at + 2..close].iter().collect();
                    text.push(char::from_u32(u32::from_str_radix(&hex, 16).unwrap()).unwrap());
                    at = close;
                }
                Some('\n') => {
                    while chars.get(at + 1).is_some_and(|c| c.is_whitespace()) {
                        at += 1;
                    }
                }
                Some(&other) => text.push(other),
                None => {}
            }
        } else {
            text.push(chars[at]);
        }
        at += 1;
    }
    (text, at + 1)
}

/// A raw string (`r"…"`, `r#"…"#`, `br"…"`) that starts at `start`: its text and the index after it.
fn raw_string(chars: &[char], start: usize) -> Option<(String, usize)> {
    if start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        return None;
    }
    let mut at = start;
    if chars[at] == 'b' {
        at += 1;
    }
    if chars.get(at) != Some(&'r') {
        return None;
    }
    at += 1;
    let hashes = chars[at..].iter().take_while(|&&c| c == '#').count();
    at += hashes;
    if chars.get(at) != Some(&'"') {
        return None;
    }
    let open = at + 1;
    let mut end = open;
    while end < chars.len() {
        if chars[end] == '"' && chars[end + 1..].iter().take(hashes).filter(|&&c| c == '#').count() == hashes {
            return Some((chars[open..end].iter().collect(), end + 1 + hashes));
        }
        end += 1;
    }
    None
}

fn char_or_lifetime_end(chars: &[char], start: usize) -> usize {
    if chars.get(start + 1) == Some(&'\\') {
        return (start + 2..chars.len())
            .find(|&i| chars[i] == '\'')
            .map_or(chars.len(), |i| i + 1);
    }
    if chars.get(start + 2) == Some(&'\'') {
        return start + 3;
    }
    start + 1
}

/// The index of the bracket that closes the one at `open`.
fn closing(tokens: &[Token], open: usize) -> usize {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Punct('(' | '[' | '{') => depth += 1,
            Token::Punct(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    return at;
                }
            }
            _ => {}
        }
    }
    tokens.len()
}

/// The arguments between the brackets at `open` and `close`, split at their top-level commas.
fn arguments(tokens: &[Token], open: usize, close: usize, angles: bool) -> Vec<&[Token]> {
    let mut split = Vec::new();
    let mut depth = 0isize;
    let mut angle = 0usize;
    let mut start = open + 1;
    let mut bars = false;
    for at in open + 1..close {
        if tokens[at] == Token::Punct('|') && (bars || at == start || tokens[at - 1] == Token::Ident("move".to_owned()))
        {
            bars = !bars;
            continue;
        }
        if bars {
            continue;
        }
        match &tokens[at] {
            Token::Punct('(' | '[' | '{') => depth += 1,
            Token::Punct(')' | ']' | '}') => depth -= 1,
            Token::Punct('<')
                if angles
                    || angle > 0
                    || tokens.get(at.wrapping_sub(2)..at) == Some(&[Token::Punct(':'), Token::Punct(':')]) =>
            {
                angle += 1;
            }
            Token::Punct('>') if angle > 0 && !matches!(tokens[at - 1], Token::Punct('-' | '=')) => angle -= 1,
            Token::Punct(',') if depth == 0 && angle == 0 => {
                split.push(&tokens[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    if start < close {
        split.push(&tokens[start..close]);
    }
    split
}

fn without_borrow(argument: &[Token]) -> &[Token] {
    match argument {
        [Token::Punct('&'), rest @ ..] => rest,
        _ => argument,
    }
}

/// The string constants that a file's arguments can name: its own, and those of the files that its `use` items or
/// a path name.
struct Constants<'a> {
    sources: &'a [Source<'a>],
    index: &'a Index<'a>,
    by_file: &'a [HashMap<String, String>],
    from: usize,
}

impl Constants<'_> {
    /// The text of the constant at `path` (`NAME`, `module::NAME`, `crate::module::NAME`).
    fn get(&self, path: &[String]) -> Option<String> {
        let source = &self.sources[self.from];
        let (name, parents) = path.split_last()?;
        let file = match parents {
            [] if self.by_file[self.from].contains_key(name) => self.from,
            [] => {
                let (krate, module) = source.imports.get(name)?;
                *self.index.by_module.get(&(krate.as_str(), module.as_slice()))?
            }
            parents => {
                let (krate, module) = path_module(source, parents, self.index.crates)?;
                *self.index.by_module.get(&(krate.as_str(), module.as_slice()))?
            }
        };
        self.by_file[file].get(name).cloned()
    }
}

/// `.as_ref()`, `.into()` and the other conversions that keep a text as it is.
fn only_conversions(rest: &[Token]) -> bool {
    rest.chunks(4).all(|chunk| {
        matches!(chunk, [Token::Punct('.'), Token::Ident(name), Token::Punct('('), Token::Punct(')')]
            if ["as_ref", "as_str", "clone", "into", "to_owned", "to_string"].contains(&name.as_str()))
    }) && rest.len().is_multiple_of(4)
}

/// A path (`a::b::NAME`) and the tokens after it.
fn path(tokens: &[Token]) -> Option<(Vec<String>, &[Token])> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(Token::Ident(name)) = tokens.get(at) {
        found.push(name.clone());
        if tokens.get(at + 1..at + 3) != Some(&[Token::Punct(':'), Token::Punct(':')]) {
            return Some((found, &tokens[at + 1..]));
        }
        at += 3;
    }
    None
}

/// The literal text an argument gives, as such or through a string constant.
fn literal(argument: &[Token], constants: &Constants<'_>) -> Option<String> {
    match without_borrow(argument) {
        [Token::Ident(word), Token::Punct('('), inner @ .., Token::Punct(')')] if word == "Some" => {
            literal(inner, constants)
        }
        [Token::Punct('{'), inner @ .., Token::Punct('}')] => literal(inner, constants),
        [Token::Str(text), rest @ ..] if only_conversions(rest) => Some(text.clone()),
        [
            Token::Ident(kind),
            Token::Punct(':'),
            Token::Punct(':'),
            Token::Ident(_),
            Token::Punct('('),
            Token::Str(text),
            Token::Punct(')'),
        ] if kind == "SharedString" || kind == "String" => Some(text.clone()),
        tokens => {
            let (path, rest) = path(tokens)?;
            only_conversions(rest).then(|| constants.get(&path)).flatten()
        }
    }
}

fn names_parameter(argument: &[Token], parameter: &str) -> bool {
    matches!(without_borrow(argument), [Token::Ident(name), rest @ ..] if name == parameter && only_conversions(rest))
}

/// The texts an argument gives when the call spells each one: a literal, a string constant, or an `if` or a `match`
/// whose every branch is one of those. `None` for any other argument: a token scan cannot know what a variable, a
/// field or a call's result holds.
fn texts(argument: &[Token], constants: &Constants<'_>) -> Option<Vec<String>> {
    if let Some(text) = literal(argument, constants) {
        return Some(vec![text]);
    }
    match without_borrow(argument) {
        [Token::Ident(word), rest @ ..] if word == "if" => if_texts(rest, constants),
        [Token::Ident(word), rest @ ..] if word == "match" => {
            let open = block(rest)?;
            (closing(rest, open) + 1 == rest.len()).then_some(())?;
            arm_texts(&rest[open + 1..rest.len() - 1], constants)
        }
        _ => None,
    }
}

/// The index of the first `{` outside brackets: the block after an `if`'s condition or a `match`'s value.
fn block(tokens: &[Token]) -> Option<usize> {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Punct('{') if depth == 0 => return Some(at),
            Token::Punct('(' | '[') => depth += 1,
            Token::Punct(')' | ']') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    None
}

/// The texts of `<condition> { … } else …` after an `if`, when each branch is a literal or a string constant.
fn if_texts(rest: &[Token], constants: &Constants<'_>) -> Option<Vec<String>> {
    let open = block(rest)?;
    let close = closing(rest, open);
    let mut found = vec![literal(&rest[open..=close], constants)?];
    match rest.get(close + 1..)? {
        [Token::Ident(word), Token::Ident(next), more @ ..] if word == "else" && next == "if" => {
            found.extend(if_texts(more, constants)?);
        }
        [Token::Ident(word), last @ ..] if word == "else" => found.push(literal(last, constants)?),
        _ => return None,
    }
    Some(found)
}

/// The texts of a `match`'s arms (`pattern => value`), when each value is a literal or a string constant.
fn arm_texts(arms: &[Token], constants: &Constants<'_>) -> Option<Vec<String>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < arms.len() {
        let arrow = at
            + arms[at..]
                .windows(2)
                .position(|pair| pair == [Token::Punct('='), Token::Punct('>')])?;
        let start = arrow + 2;
        let end = if arms.get(start) == Some(&Token::Punct('{')) {
            closing(arms, start) + 1
        } else {
            start + arguments(arms, start.wrapping_sub(1), arms.len(), false).first()?.len()
        };
        found.push(literal(&arms[start..end], constants)?);
        at = end + usize::from(arms.get(end) == Some(&Token::Punct(',')));
    }
    Some(found)
}

/// A call: the function's name, the path before it (`Self`, `super::a`, a module), whether it is a method, and the
/// token ranges of its arguments.
struct Call<'a> {
    name: &'a str,
    path: Vec<String>,
    method: bool,
    at: usize,
    arguments: Vec<&'a [Token]>,
}

fn calls(tokens: &[Token]) -> Vec<Call<'_>> {
    let mut found = Vec::new();
    for at in 1..tokens.len().saturating_sub(1) {
        if let (Token::Ident(name), Token::Punct('(')) = (&tokens[at], &tokens[at + 1]) {
            if matches!(&tokens[at - 1], Token::Ident(word) if word == "fn") {
                continue;
            }
            let mut path = Vec::new();
            let mut start = at;
            while let Some([Token::Ident(word), Token::Punct(':'), Token::Punct(':')]) =
                tokens.get(start.wrapping_sub(3)..start)
            {
                path.insert(0, word.clone());
                start -= 3;
            }
            let method = tokens[at - 1] == Token::Punct('.');
            let close = closing(tokens, at + 1);
            found.push(Call {
                name,
                path,
                method,
                at,
                arguments: arguments(tokens, at + 1, close, false),
            });
        }
    }
    found
}

/// A function or a closure that a `let` names: its parameters (without `self`), whether it takes `self`, its body's
/// token range in its file, the calls in its body, and the names its body binds again, each with the index in its
/// file from where the binding holds. A closure has the token range where its name holds: from the end of its `let`
/// to the end of the block that holds it.
struct Function<'a> {
    name: &'a str,
    parameters: Vec<Option<&'a str>>,
    receiver: bool,
    body: Range<usize>,
    calls: Vec<Call<'a>>,
    bound: Vec<(&'a str, usize)>,
    scope: Option<Range<usize>>,
}

impl Function<'_> {
    /// The position of the parameter that `argument` at index `at` of the file names, when no binding of that name
    /// holds there.
    fn parameter(&self, argument: &[Token], at: usize) -> Option<usize> {
        self.parameters.iter().position(|parameter| {
            parameter.is_some_and(|name| {
                names_parameter(argument, name) && !self.bound.iter().any(|&(bound, from)| bound == name && from <= at)
            })
        })
    }
}

/// The names that a body (from index `start` of its file) binds, each with the index from where it holds: after a
/// `let` statement, at the block of a `let` in a condition (`if let`, `while let`, `&& let`), after a `for`, a
/// closure's bars or a `match` arm's `=>`. A `let x = x.into();` or an `x.map(|x| …)` keeps the same text, and is no
/// new binding.
fn bound(body: &[Token], start: usize) -> Vec<(&str, usize)> {
    let mut found = Vec::new();
    for (at, token) in body.iter().enumerate() {
        let (pattern, from): (&[Token], usize) = match token {
            Token::Ident(word) if word == "let" => {
                let Some(equals) = (at..body.len()).find(|&i| matches!(body[i], Token::Punct('=' | ';'))) else {
                    continue;
                };
                let end = statement_end(body, equals);
                let pattern = &body[at + 1..equals];
                if !matches!(
                    body.get(at.wrapping_sub(1)),
                    None | Some(Token::Punct(';' | '{' | '}' | ']'))
                ) {
                    (pattern, equals + block(&body[equals..]).unwrap_or(0))
                } else if let [Token::Ident(name), ..] = pattern
                    && body[equals] == Token::Punct('=')
                    && names_parameter(&body[equals + 1..end], name)
                {
                    continue;
                } else {
                    (pattern, end)
                }
            }
            Token::Ident(word) if word == "for" => {
                let end = (at..body.len())
                    .find(|&i| body[i] == Token::Ident("in".to_owned()))
                    .unwrap_or(at + 1);
                (&body[at + 1..end], end)
            }
            Token::Punct('|')
                if at > 0
                    && (matches!(body[at - 1], Token::Punct('(' | ',' | '='))
                        || body[at - 1] == Token::Ident("move".to_owned())) =>
            {
                let end = (at + 1..body.len())
                    .find(|&i| body[i] == Token::Punct('|'))
                    .unwrap_or(at + 1);
                let pattern = &body[at + 1..end];
                if let [Token::Ident(name)] = pattern
                    && at >= 4
                    && matches!(&body[at - 4..at - 1], [Token::Ident(receiver), Token::Punct('.'), Token::Ident(_)]
                        if receiver == name)
                    && body.get(at.wrapping_sub(5)) != Some(&Token::Punct('.'))
                {
                    continue;
                }
                (pattern, end)
            }
            Token::Punct('=') if body.get(at + 1) == Some(&Token::Punct('>')) => (arm_pattern(&body[..at]), at),
            _ => continue,
        };
        found.extend(pattern.iter().filter_map(|token| match token {
            Token::Ident(name) => Some((name.as_str(), start + from)),
            _ => None,
        }));
    }
    found
}

/// The index of the `;` that ends the statement at `from`, outside brackets.
fn statement_end(tokens: &[Token], from: usize) -> usize {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(from) {
        match token {
            Token::Punct('(' | '[' | '{') => depth += 1,
            Token::Punct(')' | ']' | '}') => depth = depth.saturating_sub(1),
            Token::Punct(';') if depth == 0 => return at,
            _ => {}
        }
    }
    tokens.len()
}

/// The pattern of the `match` arm whose `=>` follows `before`, without its guard: back to the `{` or `,` that starts
/// the arm, or the `}` of the arm before it.
fn arm_pattern(before: &[Token]) -> &[Token] {
    let mut depth = 0usize;
    let mut start = 0;
    for at in (0..before.len()).rev() {
        match before[at] {
            Token::Punct('}') if depth == 0 && ends_arm_block(before, at) => {
                start = at + 1;
                break;
            }
            Token::Punct(')' | ']' | '}') => depth += 1,
            Token::Punct('{' | ',') if depth == 0 => {
                start = at + 1;
                break;
            }
            Token::Punct('(' | '[' | '{') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let pattern = &before[start..];
    let guard = pattern
        .iter()
        .position(|token| *token == Token::Ident("if".to_owned()))
        .unwrap_or(pattern.len());
    &pattern[..guard]
}

/// Whether the `}` at `close` ends an arm's block (`=> { … }`), not a struct pattern (`Kind::Named { label }`).
fn ends_arm_block(tokens: &[Token], close: usize) -> bool {
    let mut depth = 0usize;
    for at in (0..=close).rev() {
        match tokens[at] {
            Token::Punct(')' | ']' | '}') => depth += 1,
            Token::Punct('(' | '[' | '{') => {
                depth -= 1;
                if depth == 0 {
                    return tokens.get(at.wrapping_sub(2)..at) == Some(&[Token::Punct('='), Token::Punct('>')]);
                }
            }
            _ => {}
        }
    }
    false
}

/// The parameter names of a parameter list: `name: Type`, `mut name: Type`, a closure's bare `name`; `None` for a
/// pattern.
fn parameter_names(parameters: Vec<&[Token]>) -> Vec<Option<&str>> {
    parameters
        .into_iter()
        .map(|parameter| match parameter {
            [Token::Ident(word), Token::Ident(name)]
            | [Token::Ident(word), Token::Ident(name), Token::Punct(':'), ..]
                if word == "mut" =>
            {
                Some(name.as_str())
            }
            [Token::Ident(name)] | [Token::Ident(name), Token::Punct(':'), ..] if name != "_" => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

/// Each closure that `let NAME = |…| …;` or `let NAME = move |…| …;` binds in a file.
fn closures(tokens: &[Token]) -> Vec<Function<'_>> {
    let mut found = Vec::new();
    for at in 0..tokens.len() {
        let [Token::Ident(word), Token::Ident(name), Token::Punct('='), next, ..] = &tokens[at..] else {
            continue;
        };
        let bar = if *next == Token::Ident("move".to_owned()) {
            at + 4
        } else {
            at + 3
        };
        if word != "let" || tokens.get(bar) != Some(&Token::Punct('|')) {
            continue;
        }
        let Some(close) = (bar + 1..tokens.len()).find(|&i| tokens[i] == Token::Punct('|')) else {
            continue;
        };
        let end = statement_end(tokens, at);
        let body = close..end;
        found.push(Function {
            name,
            parameters: parameter_names(arguments(tokens, bar, close, true)),
            receiver: false,
            calls: calls(&tokens[body.clone()]),
            bound: bound(&tokens[body.clone()], body.start),
            body,
            scope: Some(end..block_end(tokens, end)),
        });
    }
    found
}

/// The index of the bracket that closes the block that holds index `from`.
fn block_end(tokens: &[Token], from: usize) -> usize {
    let mut depth = 0usize;
    for (at, token) in tokens.iter().enumerate().skip(from) {
        match token {
            Token::Punct('(' | '[' | '{') => depth += 1,
            Token::Punct(')' | ']' | '}') if depth == 0 => return at,
            Token::Punct(')' | ']' | '}') => depth -= 1,
            _ => {}
        }
    }
    tokens.len()
}

/// Each function and each closure that a `let` names in a file.
fn functions(tokens: &[Token]) -> Vec<Function<'_>> {
    let mut found = closures(tokens);
    for at in 0..tokens.len().saturating_sub(2) {
        let (Token::Ident(word), Token::Ident(name)) = (&tokens[at], &tokens[at + 1]) else {
            continue;
        };
        if word != "fn" {
            continue;
        }
        let Some(open) = (at + 2..tokens.len()).find(|&i| tokens[i] == Token::Punct('(')) else {
            continue;
        };
        let close = closing(tokens, open);
        let is_receiver = |parameter: &[Token]| {
            parameter
                .iter()
                .any(|token| matches!(token, Token::Ident(word) if word == "self"))
        };
        let receiver = arguments(tokens, open, close, true)
            .first()
            .is_some_and(|first| is_receiver(first));
        let parameters = parameter_names(
            arguments(tokens, open, close, true)
                .into_iter()
                .filter(|parameter| !is_receiver(parameter))
                .collect(),
        );
        let Some(body) = (close..tokens.len()).find(|&i| matches!(tokens[i], Token::Punct('{' | ';'))) else {
            continue;
        };
        if tokens[body] == Token::Punct(';') {
            continue;
        }
        let end = closing(tokens, body);
        found.push(Function {
            name,
            parameters,
            receiver,
            body: body..end,
            calls: calls(&tokens[body..end]),
            bound: bound(&tokens[body..end], body),
            scope: None,
        });
    }
    found
}

/// Each `const NAME: &str = "…";` of a file, without a name that the file gives two texts.
fn constants(tokens: &[Token]) -> HashMap<String, String> {
    let mut found: HashMap<String, Option<String>> = HashMap::new();
    for window in tokens.windows(8) {
        if let [
            Token::Ident(word),
            Token::Ident(name),
            Token::Punct(':'),
            Token::Punct('&'),
            Token::Ident(kind),
            Token::Punct('='),
            Token::Str(text),
            Token::Punct(';'),
        ] = window
            && word == "const"
            && kind == "str"
        {
            found
                .entry(name.clone())
                .and_modify(|known| {
                    if known.as_ref() != Some(text) {
                        *known = None;
                    }
                })
                .or_insert_with(|| Some(text.clone()));
        }
    }
    found
        .into_iter()
        .filter_map(|(name, text)| Some((name, text?)))
        .collect()
}

/// The module path of a source file in its crate: `crates/c/src/a/b.rs` and `crates/c/src/a/b/mod.rs` are `a::b`.
fn module_of(src: &Path, path: &Path) -> Vec<String> {
    let mut module: Vec<String> = path
        .strip_prefix(src)
        .unwrap()
        .with_extension("")
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    if module.len() == 1 && (module[0] == "lib" || module[0] == "main")
        || module.last().is_some_and(|last| last == "mod")
    {
        module.pop();
    }
    module
}

/// A crate (by its directory) and a module path in it.
type Module = (String, Vec<String>);

/// Each name a file's `use` items bring in, with the module it comes from; and the modules of its `use a::*` items.
fn imports(
    tokens: &[Token],
    krate: &str,
    module: &[String],
    crates: &HashSet<String>,
) -> (HashMap<String, Module>, Vec<Module>) {
    let mut found = HashMap::new();
    let mut globs = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at] == Token::Ident("use".to_owned()) {
            let end = (at..tokens.len())
                .find(|&i| tokens[i] == Token::Punct(';'))
                .unwrap_or(tokens.len());
            let mut paths = Vec::new();
            use_tree(&tokens[at + 1..end], &mut Vec::new(), &mut paths);
            for (path, alias) in paths {
                match resolve_use(&path, krate, module, crates) {
                    Some((source, name)) if name == "*" => globs.push(source),
                    Some((source, name)) => {
                        found.insert(alias.unwrap_or(name), source);
                    }
                    None => {}
                }
            }
            at = end;
        }
        at += 1;
    }
    (found, globs)
}

/// Expands a `use` tree (`a::{b, c::d as e}`) into its full paths and aliases.
fn use_tree(tokens: &[Token], prefix: &mut Vec<String>, out: &mut Vec<(Vec<String>, Option<String>)>) {
    let mut at = 0;
    let depth = prefix.len();
    while at < tokens.len() {
        match &tokens[at] {
            Token::Ident(word) if word == "as" => {
                if let Some(Token::Ident(alias)) = tokens.get(at + 1) {
                    out.push((prefix.clone(), Some(alias.clone())));
                }
                prefix.truncate(depth);
                at += 2;
                continue;
            }
            Token::Ident(word) => prefix.push(word.clone()),
            Token::Punct('*') => prefix.push("*".to_owned()),
            Token::Punct('{') => {
                let close = closing(tokens, at);
                for part in arguments(tokens, at, close, false) {
                    use_tree(part, &mut prefix.clone(), out);
                }
                prefix.truncate(depth);
                at = close + 1;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    if prefix.len() > depth {
        out.push((prefix.clone(), None));
    }
    prefix.truncate(depth);
}

/// The crate and module a `use` path's last name comes from, and that name.
fn resolve_use(
    path: &[String],
    krate: &str,
    module: &[String],
    crates: &HashSet<String>,
) -> Option<((String, Vec<String>), String)> {
    let (name, parents) = match path.split_last()? {
        (last, parents) if last == "self" => parents.split_last()?,
        split => split,
    };
    let (first, rest) = parents.split_first()?;
    let mut target = module.to_vec();
    let source = match first.as_str() {
        "crate" => {
            target.clear();
            krate.to_owned()
        }
        "self" => krate.to_owned(),
        "super" => {
            target.pop();
            krate.to_owned()
        }
        other if crates.contains(&other.replace('_', "-")) => {
            target.clear();
            other.replace('_', "-")
        }
        other => {
            target.push(other.to_owned());
            krate.to_owned()
        }
    };
    for part in rest {
        if part == "super" {
            target.pop();
        } else {
            target.push(part.clone());
        }
    }
    Some(((source, target), name.clone()))
}

/// The module that the path `parents` names in `source`: through a `use` item of its first word, else as a `use`
/// path reads it.
fn path_module(source: &Source<'_>, parents: &[String], crates: &HashSet<String>) -> Option<Module> {
    let first = parents.first()?;
    if let Some((krate, module)) = source.imports.get(first) {
        return Some((krate.clone(), [module.as_slice(), parents].concat()));
    }
    let path = [parents, &[String::new()]].concat();
    Some(resolve_use(&path, source.krate, &source.module, crates)?.0)
}

/// A source file with what the check needs of it.
struct Source<'a> {
    krate: &'a str,
    module: Vec<String>,
    place: String,
    functions: Vec<Function<'a>>,
    imports: HashMap<String, Module>,
    globs: Vec<Module>,
}

/// What a call can mean: a translating function, the definitions (by source and function index) that its file, its
/// `use` items or its path name, or only a guess: each definition of that name in the crate.
enum Target {
    Base(Places),
    Named(Vec<(usize, usize)>),
    Guessed(Vec<(usize, usize)>),
}

/// Where the definitions are: each function name of a crate, each file by its crate and module, and the crates.
struct Index<'a> {
    by_name: HashMap<(&'a str, &'a str), Vec<(usize, usize)>>,
    by_module: HashMap<(&'a str, &'a [String]), usize>,
    crates: &'a HashSet<String>,
}

impl<'a> Index<'a> {
    fn new(sources: &'a [Source<'a>], crates: &'a HashSet<String>) -> Self {
        let mut by_name: HashMap<(&str, &str), Vec<(usize, usize)>> = HashMap::new();
        let mut by_module = HashMap::new();
        for (from, source) in sources.iter().enumerate() {
            // a crate's `lib.rs` and `main.rs` are both its root; the sorted files make `lib.rs` the one found
            by_module
                .entry((source.krate, source.module.as_slice()))
                .or_insert(from);
            for (index, function) in source.functions.iter().enumerate() {
                if function.scope.is_some() {
                    continue;
                }
                by_name
                    .entry((source.krate, function.name))
                    .or_default()
                    .push((from, index));
            }
        }
        Self {
            by_name,
            by_module,
            crates,
        }
    }

    /// The definitions in source `from` that `call` can name.
    fn in_file(&self, sources: &[Source<'_>], from: usize, call: &Call<'_>) -> Option<Vec<(usize, usize)>> {
        let found: Vec<(usize, usize)> = self
            .by_name
            .get(&(sources[from].krate, call.name))?
            .iter()
            .copied()
            .filter(|&(source, index)| source == from && fits(call, &sources[source].functions[index]))
            .collect();
        (!found.is_empty()).then_some(found)
    }

    fn in_module(
        &self,
        sources: &[Source<'_>],
        (krate, module): (&str, &[String]),
        call: &Call<'_>,
    ) -> Option<Vec<(usize, usize)>> {
        let from = *self.by_module.get(&(krate, module))?;
        self.in_file(sources, from, call)
    }

    /// The definitions that `call` names in source `from`: its own, else those of the module that its `use` item of
    /// the name names, else one that a glob import brings in, `depth` globs deep.
    fn visible(
        &self,
        sources: &[Source<'_>],
        from: usize,
        call: &Call<'_>,
        depth: usize,
    ) -> Option<Vec<(usize, usize)>> {
        let source = &sources[from];
        if let Some(found) = self.in_file(sources, from, call) {
            return Some(found);
        }
        if let Some((krate, module)) = source.imports.get(call.name) {
            return self.in_module(sources, (krate, module), call);
        }
        let next = depth.checked_sub(1)?;
        source.globs.iter().find_map(|(krate, module)| {
            let glob = *self.by_module.get(&(krate.as_str(), module.as_slice()))?;
            self.visible(sources, glob, call, next)
        })
    }

    /// The module that the path of `call` in source `from` names: as its `use` items or a `use` path read it, else,
    /// for a path from a name, as it reads in the module of a glob import.
    fn module_of_path(&self, sources: &[Source<'_>], from: usize, call: &Call<'_>) -> Option<Module> {
        let exists = |(krate, module): &Module| self.by_module.contains_key(&(krate.as_str(), module.as_slice()));
        let source = &sources[from];
        path_module(source, &call.path, self.crates).filter(exists).or_else(|| {
            if call
                .path
                .first()
                .is_some_and(|first| ["crate", "self", "super"].contains(&first.as_str()))
            {
                return None;
            }
            source.globs.iter().find_map(|(krate, module)| {
                let glob = *self.by_module.get(&(krate.as_str(), module.as_slice()))?;
                path_module(&sources[glob], &call.path, self.crates).filter(exists)
            })
        })
    }

    /// What `call` at index `at` of source `from` can mean: the innermost closure of the name whose scope holds the
    /// call; else a definition in the call's own file, or one that its `use` items, its glob imports or its path name;
    /// else each definition of the name in the crate.
    fn resolve(&self, call: &Call<'_>, (from, at): (usize, usize), sources: &[Source<'_>]) -> Target {
        let source = &sources[from];
        let closure = source
            .functions
            .iter()
            .enumerate()
            .filter(|(_, function)| {
                function.name == call.name && function.scope.as_ref().is_some_and(|scope| scope.contains(&at))
            })
            .max_by_key(|(_, function)| function.body.start);
        if let Some((index, _)) = closure
            && !call.method
            && call.path.is_empty()
        {
            return Target::Named(vec![(from, index)]);
        }
        if let Some(place) = base_places(call.name)
            && !call.method
            && match call.path.last() {
                Some(word) => is_l10n(word),
                None => {
                    source.imports.get(call.name).is_some_and(|(krate, module)| {
                        krate == "teams-l10n" || module.last().is_some_and(|last| is_l10n(last))
                    }) || !self.by_name.contains_key(&(source.krate, call.name))
                }
            }
        {
            return Target::Base(Places::from([place]));
        }
        let chosen = match call.path.as_slice() {
            _ if call.method => self.in_file(sources, from, call),
            [] => self.visible(sources, from, call, 2),
            [word] if word == "Self" || word == "self" => self.visible(sources, from, call, 2),
            _ => self
                .module_of_path(sources, from, call)
                .and_then(|(krate, module)| self.in_module(sources, (&krate, &module), call)),
        };
        chosen.map_or_else(
            || {
                Target::Guessed(
                    self.by_name
                        .get(&(source.krate, call.name))
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|&(source, index)| fits(call, &sources[source].functions[index]))
                        .collect(),
                )
            },
            Target::Named,
        )
    }
}

/// Whether `call` can name `function`: one with as many parameters as the call has arguments, where a method call
/// names a function that takes `self`, a call by a type's path (`Self::f`, `Row::f`) any function, and each other
/// call a function without `self`.
fn fits(call: &Call<'_>, function: &Function<'_>) -> bool {
    let by_type = call
        .path
        .last()
        .is_some_and(|word| word.starts_with(char::is_uppercase));
    let receiver_argument = usize::from(function.receiver && !call.method);
    function.parameters.len() + receiver_argument == call.arguments.len()
        && if call.method {
            function.receiver
        } else {
            by_type || !function.receiver
        }
}

/// The places of a call: those that each definition it names translates; and the arguments that only some of them
/// translate, that a guessed definition translates, or that a definition passes on to such a place, which the scan
/// cannot tell. Both by the call's arguments, also the receiver of a call by a type's path (`Row::f(&row, …)`).
#[derive(Clone, Default)]
struct Resolved {
    common: Places,
    disputed: BTreeSet<usize>,
}

fn places_of(call: &Call<'_>, target: &Target, sources: &[Source<'_>], reached: &[Vec<Resolved>]) -> Resolved {
    let definitions = match target {
        Target::Base(places) => {
            return Resolved {
                common: places.clone(),
                disputed: BTreeSet::new(),
            };
        }
        Target::Named(definitions) | Target::Guessed(definitions) => definitions,
    };
    let mut common: Option<Places> = None;
    let mut all = Places::new();
    let mut disputed = BTreeSet::new();
    for &(source, index) in definitions {
        let shift = usize::from(sources[source].functions[index].receiver && !call.method);
        let reach = &reached[source][index];
        let places: Places = reach.common.iter().map(|&(at, kind)| (at + shift, kind)).collect();
        disputed.extend(reach.disputed.iter().map(|at| at + shift));
        all.extend(places.iter().copied());
        common = Some(match common {
            Some(common) => common.intersection(&places).copied().collect(),
            None => places,
        });
    }
    let mut common = common.unwrap_or_default();
    if matches!(target, Target::Guessed(_)) {
        common.clear();
    }
    disputed.extend(all.difference(&common).map(|&(argument, _)| argument));
    Resolved { common, disputed }
}

/// The parameters of `function` that `call` passes to its places `reached`.
fn passed_on(function: &Function<'_>, call: &Call<'_>, reached: &Resolved) -> Resolved {
    let at = function.body.start + call.at;
    let parameter = |argument: usize| function.parameter(call.arguments.get(argument)?, at);
    Resolved {
        common: reached
            .common
            .iter()
            .filter_map(|&(argument, kind)| Some((parameter(argument)?, kind)))
            .collect(),
        disputed: reached
            .disputed
            .iter()
            .filter_map(|&argument| parameter(argument))
            .collect(),
    }
}

/// The parameters of each function that reach a translated place, through helpers too, until no more do; and those
/// that reach a place the scan cannot tell.
fn reached(sources: &[Source<'_>], index: &Index<'_>) -> Vec<Vec<Resolved>> {
    let targets: Vec<Vec<Vec<Target>>> = sources
        .iter()
        .enumerate()
        .map(|(from, source)| {
            source
                .functions
                .iter()
                .map(|function| {
                    function
                        .calls
                        .iter()
                        .map(|call| index.resolve(call, (from, function.body.start + call.at), sources))
                        .collect()
                })
                .collect()
        })
        .collect();
    let mut reached: Vec<Vec<Resolved>> = sources
        .iter()
        .map(|source| vec![Resolved::default(); source.functions.len()])
        .collect();
    loop {
        let mut more = false;
        for (from, source) in sources.iter().enumerate() {
            for (at, function) in source.functions.iter().enumerate() {
                let passed: Vec<Resolved> = function
                    .calls
                    .iter()
                    .zip(&targets[from][at])
                    .map(|(call, target)| passed_on(function, call, &places_of(call, target, sources, &reached)))
                    .collect();
                let reach = &mut reached[from][at];
                for Resolved { common, disputed } in passed {
                    let before = (reach.common.len(), reach.disputed.len());
                    reach.common.extend(common);
                    reach.disputed.extend(disputed);
                    more |= before != (reach.common.len(), reach.disputed.len());
                }
            }
        }
        if !more {
            return reached;
        }
    }
}

/// What the scan of the workspace's sources finds.
fn translated() -> Scan {
    let files: Vec<(String, PathBuf, Vec<Token>)> = sources()
        .into_iter()
        .map(|(krate, path)| {
            let text = fs::read_to_string(&path).unwrap();
            let tokens = without_tests(&tokens(&text));
            (krate, path, tokens)
        })
        .collect();
    scan(&files)
}

/// What the scan of the sources finds: each English text it translates, with its kind and where it stands; and each
/// translated argument it cannot read a text from, by where it stands.
struct Scan {
    found: Vec<(Kind, String, String)>,
    unread: BTreeMap<String, usize>,
}

impl Scan {
    fn unread(&mut self, line: String) {
        *self.unread.entry(line).or_default() += 1;
    }

    /// Records the texts of `call`'s translated `argument`, or the argument as unread.
    fn argument(
        &mut self,
        source: &Source<'_>,
        call: &Call<'_>,
        argument: &[Token],
        (kind, context): (Kind, Option<String>),
        constants: &Constants<'_>,
    ) {
        let Some(texts) = texts(argument, constants) else {
            if !names_a_parameter(argument, call.at, &source.functions) && !translated_already(argument) {
                self.unread(format!("{}: {}({})", source.place, call.name, shown(argument)));
            }
            return;
        };
        for text in texts {
            let label = context
                .as_ref()
                .map_or(text.clone(), |context| format!("{context}\u{1f}{text}"));
            self.found
                .push((kind, label, format!("{} ({})", source.place, call.name)));
        }
    }
}

/// The English texts that `files` (crate, path under `crates/<crate>/src`, tokens) translate.
fn scan(files: &[(String, PathBuf, Vec<Token>)]) -> Scan {
    let crates_dir = workspace().join("crates");
    let crates: HashSet<String> = files.iter().map(|(krate, _, _)| krate.clone()).collect();
    let sources: Vec<Source<'_>> = files
        .iter()
        .map(|(krate, path, tokens)| {
            let module = module_of(&crates_dir.join(krate).join("src"), path);
            let (imports, globs) = imports(tokens, krate, &module, &crates);
            Source {
                krate,
                imports,
                globs,
                module,
                place: path.strip_prefix(workspace()).unwrap_or(path).display().to_string(),
                functions: functions(tokens),
            }
        })
        .collect();
    let index = Index::new(&sources, &crates);
    let reached = reached(&sources, &index);
    let mut scan = Scan {
        found: Vec::new(),
        unread: BTreeMap::new(),
    };
    let by_file: Vec<HashMap<String, String>> = files.iter().map(|(_, _, tokens)| constants(tokens)).collect();
    for (from, ((_, _, tokens), source)) in files.iter().zip(&sources).enumerate() {
        let constants = Constants {
            sources: &sources,
            index: &index,
            by_file: &by_file,
            from,
        };
        for call in calls(tokens) {
            let places = places_of(
                &call,
                &index.resolve(&call, (from, call.at), &sources),
                &sources,
                &reached,
            );
            for argument in places.disputed.iter().filter_map(|&at| call.arguments.get(at)) {
                if !translated_already(argument) {
                    scan.unread(format!(
                        "{}: {}({}) of an unknown helper",
                        source.place,
                        call.name,
                        shown(argument)
                    ));
                }
            }
            for (index, kind) in places.common {
                let Some(argument) = call.arguments.get(index) else {
                    continue;
                };
                let context = context_argument(call.name)
                    .and_then(|at| call.arguments.get(at))
                    .and_then(|argument| literal(argument, &constants));
                scan.argument(source, &call, argument, (kind, context), &constants);
            }
        }
        for name in passed_as_values(tokens, &index, from, &sources) {
            scan.unread(format!("{}: {name} as a value", source.place));
        }
    }
    scan
}

/// Whether `argument` gives no text (`None`) or one a translating call of its own gives, which the scan reads there.
fn translated_already(argument: &[Token]) -> bool {
    match without_borrow(argument) {
        [Token::Ident(word)] => word == "None",
        [Token::Ident(name), Token::Punct('('), ..] => base_places(name).is_some(),
        _ => false,
    }
}

/// Whether `argument` names a parameter of a function whose body holds the call at `at`: its callers give the texts.
fn names_a_parameter(argument: &[Token], at: usize, functions: &[Function<'_>]) -> bool {
    functions
        .iter()
        .any(|function| function.body.contains(&at) && function.parameter(argument, at).is_some())
}

/// The translating functions a file passes as a value (`label.map(tr)`), whose texts the scan cannot read. A `use`
/// item names them without a value.
fn passed_as_values(tokens: &[Token], index: &Index<'_>, from: usize, sources: &[Source<'_>]) -> Vec<String> {
    let mut in_use = vec![false; tokens.len()];
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at] == Token::Ident("use".to_owned()) {
            while at < tokens.len() && tokens[at] != Token::Punct(';') {
                in_use[at] = true;
                at += 1;
            }
        }
        at += 1;
    }
    (1..tokens.len().saturating_sub(1))
        .filter(|&at| !in_use[at])
        .filter_map(|at| {
            let (Token::Punct('(' | ','), Token::Ident(name), Token::Punct(')' | ',')) =
                (&tokens[at - 1], &tokens[at], &tokens[at + 1])
            else {
                return None;
            };
            let call = Call {
                name,
                path: Vec::new(),
                method: false,
                at,
                arguments: Vec::new(),
            };
            matches!(index.resolve(&call, (from, at), sources), Target::Base(_)).then(|| name.clone())
        })
        .collect()
}

/// An argument's tokens as one line of source.
fn shown(argument: &[Token]) -> String {
    let mut line = String::new();
    for (at, token) in argument.iter().enumerate() {
        let after_word = at > 0 && matches!(argument[at - 1], Token::Ident(_) | Token::Str(_));
        match token {
            Token::Ident(name) => {
                if after_word {
                    line.push(' ');
                }
                line.push_str(name);
            }
            Token::Str(text) => line.extend(format!("{text:?}").chars()),
            Token::Punct(c) => line.push(*c),
        }
    }
    line
}

/// Whether the Russian tables have a row for a translated text.
fn has_row(kind: Kind, label: &str) -> bool {
    let words: HashSet<&str> = ru::TABLES
        .iter()
        .flat_map(|words| words.iter())
        .map(|(english, _)| *english)
        .collect();
    match kind {
        Kind::Count => ru::PLURALS
            .iter()
            .flat_map(|counts| counts.iter())
            .any(|(other, _)| *other == label),
        Kind::Word => words.contains(label),
        // a helper may pass its context on, unread: then any context's row may be the one looked up
        Kind::Context => match label.split_once('\u{1f}') {
            Some((context, english)) => {
                words.contains(english)
                    || ru::IN_CONTEXT
                        .iter()
                        .any(|(place, text, _)| *place == context && *text == english)
            }
            None => words.contains(label) || ru::IN_CONTEXT.iter().any(|(_, text, _)| *text == label),
        },
    }
}

#[test]
fn every_translated_text_of_the_sources_has_a_russian_row() {
    let found = translated().found;
    assert!(found.len() > 1000, "the scan found only {} texts", found.len());
    let missing: BTreeSet<String> = found
        .iter()
        .filter(|(kind, label, _)| !no_words(label) && !has_row(*kind, label))
        .map(|(kind, label, place)| format!("{kind:?} {:?} in {place}", label.replace('\u{1f}', " / ")))
        .collect();
    assert!(
        missing.is_empty(),
        "{} texts have no Russian row:\n{}",
        missing.len(),
        missing.into_iter().collect::<Vec<_>>().join("\n")
    );
}

/// A web address, or a text with no letters outside its `{n}` places and its `%` directives: no language changes it.
fn no_words(label: &str) -> bool {
    if (label.starts_with("http://") || label.starts_with("https://")) && !label.contains(' ') {
        return true;
    }
    let mut letters = false;
    let mut chars = label.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => {
                for inner in chars.by_ref() {
                    if !"-_0^#:".contains(inner) {
                        break;
                    }
                }
            }
            '{' => {
                for inner in chars.by_ref() {
                    if inner == '}' {
                        break;
                    }
                }
            }
            c if c.is_alphabetic() => letters = true,
            _ => {}
        }
    }
    !letters
}

#[test]
fn the_scan_finds_a_text_a_helper_passes_on() {
    let found = translated().found;
    assert!(
        found
            .iter()
            .any(|(_, label, place)| label == "Follow the system language" && place.contains("settings_view")),
        "the scan misses the settings rows' labels"
    );
}

/// A synthetic source file for the scan, with texts that have no Russian row.
const SYNTHETIC: &str = r#"
        use crate::l10n::{tr, trc};
        use teams_l10n::translate;
        const NOTE: &str = "A note with no Russian row";
        fn in_call(text: &str) -> &str {
            trc("call", text)
        }
        fn row(label: &str, note: Option<&str>) -> String {
            format!("{}{}", tr(label), note.map(|note| tr(note)).unwrap_or_default())
        }
        fn label(text: &str) -> String {
            row(text, None)
        }
        fn page() {
            row("Settings", Some(NOTE));
            label("A label with no Russian row");
            tr(if wide { "Chat" } else if narrow { "A branch with no Russian row" } else { NOTE });
            tr(match filter {
                Filter::All => "Chat",
                Filter::Unread => "An arm with no Russian row",
            });
            tr(match filter { Filter::All => "Chat", Filter::Unread => other() });
            tr(filter.name());
            tr(segment.label);
            tr(segment.label);
            translate(language, "A language's text with no Russian row");
            in_call("Speaker");
            [1].map(tr);
        }
        #[cfg(test)]
        mod tests {
            fn shown() { tr("Test words are not looked up"); }
        }
    "#;

#[test]
fn a_text_without_a_russian_row_is_found_also_through_a_helper_and_a_constant() {
    let path = workspace().join("crates/synthetic/src/page.rs");
    let scan = scan(&[("synthetic".to_owned(), path, without_tests(&tokens(SYNTHETIC)))]);
    let found = scan.found;
    let missing: BTreeSet<&str> = found
        .iter()
        .filter(|(kind, label, _)| !has_row(*kind, label))
        .map(|(_, label, _)| label.as_str())
        .collect();
    assert_eq!(
        missing,
        BTreeSet::from([
            "A branch with no Russian row",
            "A label with no Russian row",
            "A language's text with no Russian row",
            "A note with no Russian row",
            "An arm with no Russian row",
        ]),
        "{found:?}"
    );
    assert!(found.iter().any(|(_, label, _)| label == "Settings"));
    assert!(found.contains(&(
        Kind::Context,
        "Speaker".to_owned(),
        "crates/synthetic/src/page.rs (in_call)".to_owned()
    )));
    assert_eq!(
        scan.unread,
        BTreeMap::from([
            ("crates/synthetic/src/page.rs: tr as a value".to_owned(), 1),
            (
                "crates/synthetic/src/page.rs: tr(match filter{Filter::All=>\"Chat\",Filter::Unread=>other()})"
                    .to_owned(),
                1
            ),
            ("crates/synthetic/src/page.rs: tr(filter.name())".to_owned(), 1),
            ("crates/synthetic/src/page.rs: tr(segment.label)".to_owned(), 2),
        ])
    );
}

/// The translated arguments the scan cannot read a text from, each looked at: its texts have Russian rows.
const UNREAD: &str = include_str!("ru_rows_unread.txt");

#[test]
fn the_scan_reads_every_translated_argument_but_the_listed_ones() {
    let unread: BTreeSet<String> = translated()
        .unread
        .into_iter()
        .map(|(line, count)| if count == 1 { line } else { format!("{line} ×{count}") })
        .collect();
    let listed: BTreeSet<String> = UNREAD
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    let new: Vec<&String> = unread.difference(&listed).collect();
    let gone: Vec<&String> = listed.difference(&unread).collect();
    assert!(
        new.is_empty() && gone.is_empty(),
        "tests/ru_rows_unread.txt is out of date.\nNot listed: give each text a Russian row, then list it:\n{}\n\
         Listed but read now or gone: remove it:\n{}",
        new.iter().map(|line| line.as_str()).collect::<Vec<_>>().join("\n"),
        gone.iter().map(|line| line.as_str()).collect::<Vec<_>>().join("\n"),
    );
}

/// Synthetic files for the helpers that a call names through a glob import, a path or only by a guess, for a
/// parameter that a `let`, an `if let`, a let chain, a struct pattern or a closure binds again, and for the scope of a
/// local closure.
const PARENT: &str = r#"
        use crate::l10n::tr;
        const OFF: &str = "Off";
        fn state(title: &str) -> String {
            tr(title)
        }
        fn shadowed(hint: &str, off: bool) -> String {
            let hint = if off { OFF } else { hint };
            tr(hint)
        }
        fn kept(tip: impl Into<String>) -> String {
            let tip = tip.into();
            tr(&tip)
        }
        fn alt(label: &str, other: Option<&str>) -> String {
            if let Some(label) = other { tr(label) } else { String::new() }
        }
        fn chained(label: &str, on: bool, other: Option<&str>) -> String {
            if on && let Some(label) = other { tr(label) } else { String::new() }
        }
        fn scoped(on: bool) {
            if on {
                let state = |words: &str| words.len();
                state("Not read");
            }
            state("A text after a closure's block with no Russian row");
        }
        fn named(kind: Kind, name: &str) -> String {
            match kind { Kind::Named { name } => tr(name), Kind::Plain => String::new() }
        }
        fn field(item: &Item, caption: &str) -> Option<String> {
            item.caption.map(|caption| tr(caption))
        }
        fn wrap(text: &str) -> String {
            note(text)
        }
        fn page() {
            shadowed("Not read", true);
            kept("A kept text with no Russian row");
            alt("Not read", Some("Not read either"));
            chained("Not read", true, Some("Not read either"));
            named(kind, "Not read");
            field(item, "Not read");
            wrap("A wrapped text");
            state(items.collect::<HashMap<_, _>>());
            people::mark("A child module's text with no Russian row");
            crate::people::mark("Not translated");
            let state = |words| state(words);
            state("A closure's text with no Russian row");
        }
    "#;

const CHILD_PEOPLE: &str = r"
        use crate::l10n::tr;
        pub fn mark(text: &str) -> String { tr(text) }
    ";

const ROOT_PEOPLE: &str = r"
        pub fn mark(text: &str) -> String { text.to_owned() }
    ";

const CHILD: &str = r#"
        use super::*;
        use crate::other::kept;
        struct Stage;
        impl Stage {
            fn state(&self) -> bool { true }
            fn draw(&self) {
                state("A child's text with no Russian row");
                self.caption("Share");
                Stage::caption(self, "Typed");
                kept("An imported name's text");
                people::mark("Not read");
            }
        }
    "#;

const OTHER: &str = r"
        use crate::l10n::tr;
        impl Stage {
            fn caption(&self, words: &str) -> String { tr(words) }
        }
        fn note(words: &str) -> String { tr(words) }
    ";

#[test]
fn a_helper_is_read_through_a_glob_import_and_listed_when_only_its_name_is_known() {
    let file = |path: &str, text: &str| {
        (
            "synthetic".to_owned(),
            workspace().join("crates/synthetic/src").join(path),
            without_tests(&tokens(text)),
        )
    };
    let scan = scan(&[
        file("page.rs", PARENT),
        file("page/child.rs", CHILD),
        file("other.rs", OTHER),
        file("page/people.rs", CHILD_PEOPLE),
        file("people.rs", ROOT_PEOPLE),
        file("page/child/people.rs", ROOT_PEOPLE),
    ]);
    let read: BTreeSet<&str> = scan.found.iter().map(|(_, label, _)| label.as_str()).collect();
    assert_eq!(
        read,
        BTreeSet::from([
            "A child module's text with no Russian row",
            "A child's text with no Russian row",
            "A closure's text with no Russian row",
            "A kept text with no Russian row",
            "A text after a closure's block with no Russian row",
        ]),
        "{:?}",
        scan.found
    );
    assert_eq!(
        scan.unread,
        [
            "page.rs: note(text) of an unknown helper",
            "page.rs: state(items.collect::<HashMap<_,_>>())",
            "page.rs: tr(caption)",
            "page.rs: tr(hint)",
            "page.rs: tr(name)",
            "page.rs: wrap(\"A wrapped text\") of an unknown helper",
            "page/child.rs: caption(\"Share\") of an unknown helper",
            "page/child.rs: caption(\"Typed\") of an unknown helper",
            "page/child.rs: kept(\"An imported name's text\") of an unknown helper",
        ]
        .into_iter()
        .map(|line| (format!("crates/synthetic/src/{line}"), 1))
        .chain([("crates/synthetic/src/page.rs: tr(label)".to_owned(), 2)])
        .collect::<BTreeMap<_, _>>()
    );
}
