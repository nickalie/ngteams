//! Each English text that the app's sources give to `tr`, `trf`, `trc` or `plural` has a Russian row. The check
//! reads the sources: a string literal in a translated place, a string constant there, and a literal that a helper
//! function passes on to a translated place (such as `row("Follow the system language", …)`).

#![cfg(test)]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use teams_l10n::ru;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Ident(String),
    Str(String),
    Punct(char),
}

/// What a translated place takes: a text of the word tables or the `other` form of a count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    Word,
    Count,
}

/// A function's parameter that reaches a translated place, by its position (without `self`).
type Places = HashSet<(usize, Kind)>;

fn base_places() -> HashMap<String, Places> {
    let mut places: HashMap<String, Places> = HashMap::new();
    for name in ["tr", "trf", "tr_shared", "translate"] {
        places.entry(name.to_owned()).or_default().insert((0, Kind::Word));
    }
    places.entry("trc".to_owned()).or_default().insert((1, Kind::Word));
    places.entry("plural".to_owned()).or_default().insert((2, Kind::Count));
    places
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
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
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
    let mut start = open + 1;
    for at in open + 1..close {
        match &tokens[at] {
            Token::Punct('(' | '[' | '{') => depth += 1,
            Token::Punct(')' | ']' | '}') => depth -= 1,
            Token::Punct('<') if angles => depth += 1,
            Token::Punct('>') if angles && !matches!(tokens[at - 1], Token::Punct('-' | '=')) => depth -= 1,
            Token::Punct(',') if depth == 0 => {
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

/// `.as_ref()`, `.into()` and the other conversions that keep a text as it is.
fn only_conversions(rest: &[Token]) -> bool {
    rest.chunks(4).all(|chunk| {
        matches!(chunk, [Token::Punct('.'), Token::Ident(name), Token::Punct('('), Token::Punct(')')]
            if ["as_ref", "as_str", "clone", "into", "to_owned", "to_string"].contains(&name.as_str()))
    }) && rest.len().is_multiple_of(4)
}

/// The literal text an argument gives, as such or through a constant of `constants`.
fn literal(argument: &[Token], constants: &HashMap<String, String>) -> Option<String> {
    match without_borrow(argument) {
        [Token::Ident(word), Token::Punct('('), inner @ .., Token::Punct(')')] if word == "Some" => {
            literal(inner, constants)
        }
        [Token::Str(text), rest @ ..] if only_conversions(rest) => Some(text.clone()),
        [Token::Ident(name), rest @ ..] if only_conversions(rest) => constants.get(name).cloned(),
        [
            Token::Ident(kind),
            Token::Punct(':'),
            Token::Punct(':'),
            Token::Ident(_),
            Token::Punct('('),
            Token::Str(text),
            Token::Punct(')'),
        ] if kind == "SharedString" || kind == "String" => Some(text.clone()),
        _ => None,
    }
}

fn names_parameter(argument: &[Token], parameter: &str) -> bool {
    matches!(without_borrow(argument), [Token::Ident(name), rest @ ..] if name == parameter && only_conversions(rest))
}

/// The texts an argument gives: a literal text, or each arm's text of an `if` or a `match` that it is, or that a
/// `let` before it in `tokens` (the file, the call at `at`) gives its variable.
fn texts(argument: &[Token], tokens: &[Token], at: usize, constants: &HashMap<String, String>) -> Vec<String> {
    if let Some(text) = literal(argument, constants) {
        return vec![text];
    }
    match without_borrow(argument) {
        [Token::Ident(word), ..] if word == "if" || word == "match" => arm_texts(without_borrow(argument)),
        [Token::Ident(variable), rest @ ..] if only_conversions(rest) => (0..at)
            .rev()
            .take(400)
            .find(|&i| {
                matches!(&tokens[i], Token::Ident(word) if word == "let")
                    && matches!(&tokens[i + 1..], [Token::Ident(name), Token::Punct('='), ..] if name == variable)
            })
            .map(|i| {
                let end = (i..at).find(|&j| tokens[j] == Token::Punct(';')).unwrap_or(at);
                match &tokens[i + 3..end] {
                    value @ [Token::Ident(word), ..] if word == "if" || word == "match" => arm_texts(value),
                    _ => Vec::new(),
                }
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The texts that the arms of an `if` or a `match` give as their whole value.
fn arm_texts(tokens: &[Token]) -> Vec<String> {
    (1..tokens.len().saturating_sub(1))
        .filter_map(|i| match (&tokens[i - 1], &tokens[i], &tokens[i + 1]) {
            (Token::Punct('>' | '{'), Token::Str(text), Token::Punct(',' | '}')) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// A call: the function's name, the path word before it (`Self`, `super`, a module), whether it is a method, and the
/// token ranges of its arguments.
struct Call<'a> {
    name: &'a str,
    qualifier: Option<&'a str>,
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
            let qualifier = match tokens.get(at.wrapping_sub(3)..at) {
                Some([Token::Ident(word), Token::Punct(':'), Token::Punct(':')]) => Some(word.as_str()),
                _ => None,
            };
            let method = tokens[at - 1] == Token::Punct('.');
            let close = closing(tokens, at + 1);
            found.push(Call {
                name,
                qualifier,
                method,
                at,
                arguments: arguments(tokens, at + 1, close, false),
            });
        }
    }
    found
}

/// A function's parameters (without `self`) and the calls in its body.
struct Function<'a> {
    name: &'a str,
    parameters: Vec<Option<&'a str>>,
    calls: Vec<Call<'a>>,
}

fn functions(tokens: &[Token]) -> Vec<Function<'_>> {
    let mut found = Vec::new();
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
        let parameters = arguments(tokens, open, close, true)
            .into_iter()
            .filter(|parameter| {
                !parameter
                    .iter()
                    .any(|token| matches!(token, Token::Ident(word) if word == "self"))
            })
            .map(|parameter| match parameter {
                [Token::Ident(word), Token::Ident(name), Token::Punct(':'), ..] if word == "mut" => Some(name.as_str()),
                [Token::Ident(name), Token::Punct(':'), ..] => Some(name.as_str()),
                _ => None,
            })
            .collect();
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
            calls: calls(&tokens[body..end]),
        });
    }
    found
}

/// Each `const NAME: &str = "…";` of a file.
fn constants(tokens: &[Token]) -> HashMap<String, String> {
    let mut found = HashMap::new();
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
            found.insert(name.clone(), text.clone());
        }
    }
    found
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

/// Each name a file's `use` items bring in: the crate (by its directory) and module path it comes from.
fn imports(
    tokens: &[Token],
    krate: &str,
    module: &[String],
    crates: &HashSet<String>,
) -> HashMap<String, (String, Vec<String>)> {
    let mut found = HashMap::new();
    let mut at = 0;
    while at < tokens.len() {
        if tokens[at] == Token::Ident("use".to_owned()) {
            let end = (at..tokens.len())
                .find(|&i| tokens[i] == Token::Punct(';'))
                .unwrap_or(tokens.len());
            let mut paths = Vec::new();
            use_tree(&tokens[at + 1..end], &mut Vec::new(), &mut paths);
            for (path, alias) in paths {
                if let Some((source, name)) = resolve_use(&path, krate, module, crates) {
                    found.insert(alias.unwrap_or(name), source);
                }
            }
            at = end;
        }
        at += 1;
    }
    found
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
    let (name, parents) = path.split_last()?;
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

/// A source file with what the check needs of it.
struct Source<'a> {
    krate: &'a str,
    module: Vec<String>,
    place: String,
    functions: Vec<Function<'a>>,
    imports: HashMap<String, (String, Vec<String>)>,
}

/// What a call can mean: a translating function, or the definitions (by source and function index) it can name.
enum Target {
    Base(Places),
    Definitions(Vec<(usize, usize)>),
}

/// Where the definitions are: each function name of a crate, and each file by its crate and module.
struct Index<'a> {
    by_name: HashMap<(&'a str, &'a str), Vec<(usize, usize)>>,
    by_module: HashMap<(&'a str, &'a [String]), usize>,
}

impl<'a> Index<'a> {
    fn new(sources: &'a [Source<'a>]) -> Self {
        let mut by_name: HashMap<(&str, &str), Vec<(usize, usize)>> = HashMap::new();
        let mut by_module = HashMap::new();
        for (from, source) in sources.iter().enumerate() {
            by_module.insert((source.krate, source.module.as_slice()), from);
            for (index, function) in source.functions.iter().enumerate() {
                by_name
                    .entry((source.krate, function.name))
                    .or_default()
                    .push((from, index));
            }
        }
        Self { by_name, by_module }
    }

    fn in_file(&self, sources: &[Source<'_>], from: usize, name: &str) -> Option<Vec<(usize, usize)>> {
        let found: Vec<(usize, usize)> = self
            .by_name
            .get(&(sources[from].krate, name))?
            .iter()
            .copied()
            .filter(|(source, _)| *source == from)
            .collect();
        (!found.is_empty()).then_some(found)
    }

    fn in_module(
        &self,
        sources: &[Source<'_>],
        krate: &str,
        module: &[String],
        name: &str,
    ) -> Option<Vec<(usize, usize)>> {
        let from = *self.by_module.get(&(krate, module))?;
        self.in_file(sources, from, name)
    }

    /// What `call` in source `from` can mean. A definition in the call's own file, or one its `use` items or its
    /// path name, comes first; else every definition of the name in the crate.
    fn resolve(&self, call: &Call<'_>, from: usize, sources: &[Source<'_>]) -> Target {
        if let Some(places) = base_places().remove(call.name) {
            return Target::Base(places);
        }
        let source = &sources[from];
        let chosen = match call.qualifier {
            _ if call.method => self.in_file(sources, from, call.name),
            Some("Self" | "self") | None => self.in_file(sources, from, call.name).or_else(|| {
                let (krate, module) = source.imports.get(call.name)?;
                self.in_module(sources, krate, module, call.name)
            }),
            Some("super") => {
                let parent = &source.module[..source.module.len().saturating_sub(1)];
                self.in_module(sources, source.krate, parent, call.name)
            }
            Some(qualifier) => source.imports.get(qualifier).and_then(|(krate, module)| {
                let mut path = module.clone();
                path.push(qualifier.to_owned());
                self.in_module(sources, krate, &path, call.name)
            }),
        };
        Target::Definitions(chosen.unwrap_or_else(|| {
            self.by_name
                .get(&(source.krate, call.name))
                .cloned()
                .unwrap_or_default()
        }))
    }
}

/// The places common to every definition `target` can mean.
fn places_of(target: &Target, reached: &[Vec<Places>]) -> Places {
    match target {
        Target::Base(places) => places.clone(),
        Target::Definitions(definitions) => {
            let Some(((source, index), others)) = definitions.split_first() else {
                return Places::new();
            };
            let mut common = reached[*source][*index].clone();
            for (source, index) in others {
                common.retain(|place| reached[*source][*index].contains(place));
            }
            common
        }
    }
}

/// The parameters of `function` that `call` passes to its places `reached`.
fn passed_on(function: &Function<'_>, call: &Call<'_>, reached: &Places) -> Vec<(usize, Kind)> {
    reached
        .iter()
        .filter_map(|(argument, kind)| {
            let argument = call.arguments.get(*argument)?;
            let position = function
                .parameters
                .iter()
                .position(|parameter| parameter.is_some_and(|name| names_parameter(argument, name)))?;
            Some((position, *kind))
        })
        .collect()
}

/// The parameters of each function that reach a translated place, through helpers too, until no more do.
fn reached(sources: &[Source<'_>], index: &Index<'_>) -> Vec<Vec<Places>> {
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
                        .map(|call| index.resolve(call, from, sources))
                        .collect()
                })
                .collect()
        })
        .collect();
    let mut reached: Vec<Vec<Places>> = sources
        .iter()
        .map(|source| vec![Places::new(); source.functions.len()])
        .collect();
    loop {
        let mut more = false;
        for (from, source) in sources.iter().enumerate() {
            for (at, function) in source.functions.iter().enumerate() {
                let places: Vec<(usize, Kind)> = function
                    .calls
                    .iter()
                    .zip(&targets[from][at])
                    .flat_map(|(call, target)| passed_on(function, call, &places_of(target, &reached)))
                    .collect();
                for place in places {
                    more |= reached[from][at].insert(place);
                }
            }
        }
        if !more {
            return reached;
        }
    }
}

/// The English texts the workspace's sources translate: each with its kind and where it stands.
fn translated() -> Vec<(Kind, String, String)> {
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

/// The English texts that `files` (crate, path under `crates/<crate>/src`, tokens) translate.
fn scan(files: &[(String, PathBuf, Vec<Token>)]) -> Vec<(Kind, String, String)> {
    let crates_dir = workspace().join("crates");
    let crates: HashSet<String> = files.iter().map(|(krate, _, _)| krate.clone()).collect();
    let sources: Vec<Source<'_>> = files
        .iter()
        .map(|(krate, path, tokens)| {
            let module = module_of(&crates_dir.join(krate).join("src"), path);
            Source {
                krate,
                imports: imports(tokens, krate, &module, &crates),
                module,
                place: path.strip_prefix(workspace()).unwrap_or(path).display().to_string(),
                functions: functions(tokens),
            }
        })
        .collect();
    let index = Index::new(&sources);
    let reached = reached(&sources, &index);
    let mut constants_by_crate: HashMap<&str, HashMap<String, String>> = HashMap::new();
    for (krate, _, tokens) in files {
        constants_by_crate.entry(krate).or_default().extend(constants(tokens));
    }
    let mut found = Vec::new();
    for (from, ((_, _, tokens), source)) in files.iter().zip(&sources).enumerate() {
        let constants = &constants_by_crate[source.krate];
        for call in calls(tokens) {
            for (index, kind) in places_of(&index.resolve(&call, from, &sources), &reached) {
                let Some(argument) = call.arguments.get(index) else {
                    continue;
                };
                let context = (call.name == "trc")
                    .then(|| call.arguments.first().and_then(|argument| literal(argument, constants)))
                    .flatten();
                for text in texts(argument, tokens, call.at, constants) {
                    let label = context
                        .as_ref()
                        .map_or(text.clone(), |context| format!("{context}\u{1f}{text}"));
                    found.push((kind, label, format!("{} ({})", source.place, call.name)));
                }
            }
        }
    }
    found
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
        Kind::Word => match label.split_once('\u{1f}') {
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
    let found = translated();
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

/// A text with no letters outside its `{n}` places and its `%` directives, which no language changes.
fn no_words(label: &str) -> bool {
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
    let found = translated();
    assert!(
        found
            .iter()
            .any(|(_, label, place)| label == "Follow the system language" && place.contains("settings_view")),
        "the scan misses the settings rows' labels"
    );
}

#[test]
fn a_text_without_a_russian_row_is_found_also_through_a_helper_and_a_constant() {
    let source = r#"
        use crate::l10n::tr;
        const NOTE: &str = "A note with no Russian row";
        fn row(label: &str, note: Option<&str>) -> String {
            format!("{}{}", tr(label), note.map(|note| tr(note)).unwrap_or_default())
        }
        fn label(text: &str) -> String {
            row(text, None)
        }
        fn page() {
            row("Settings", Some(NOTE));
            label("A label with no Russian row");
            tr(if wide { "Chat" } else { "A branch with no Russian row" });
        }
        #[cfg(test)]
        mod tests {
            fn shown() { tr("Test words are not looked up"); }
        }
    "#;
    let path = workspace().join("crates/synthetic/src/page.rs");
    let found = scan(&[("synthetic".to_owned(), path, without_tests(&tokens(source)))]);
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
            "A note with no Russian row"
        ]),
        "{found:?}"
    );
    assert!(found.iter().any(|(_, label, _)| label == "Settings"));
}
