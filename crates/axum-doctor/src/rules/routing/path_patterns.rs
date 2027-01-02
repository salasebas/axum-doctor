use crate::model::{PathRegistration, RegistrationTarget};
use crate::rule::RuleContext;

use crate::rules::helpers::{package, source_contains};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureSyntax {
    Colon,
    Braces,
}

impl CaptureSyntax {
    pub(super) fn of(context: &RuleContext<'_, '_>, package_name: &str) -> Option<Self> {
        let version = package(context.project, package_name)?
            .axum_version
            .as_ref()?;
        match (version.major, version.minor) {
            (0, 6 | 7) if !converts_braces(context, package_name) => Some(Self::Colon),
            (0, 8) => Some(Self::Braces),
            _ => None,
        }
    }
}

/// Before Axum 0.8, utoipa-axum rewrites `{id}` to `:id` when it registers a path.
pub(super) fn converts_braces(context: &RuleContext<'_, '_>, package_name: &str) -> bool {
    source_contains(context, package_name, "OpenApiRouter")
}

pub(super) fn has_brace_capture(path: &str) -> bool {
    path.split('/').any(|segment| {
        segment.len() > 2
            && segment.starts_with('{')
            && segment.ends_with('}')
            && !segment.starts_with("{{")
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Piece {
    Literal(char),
    Capture,
    Wildcard,
}

pub(super) type Pattern = Vec<Piece>;

/// Registrations with equal patterns match the same requests.
pub(super) fn route_pattern(path: &str, syntax: Option<CaptureSyntax>) -> Pattern {
    syntax
        .and_then(|syntax| parse(path, syntax))
        .unwrap_or_else(|| path.chars().map(Piece::Literal).collect())
}

pub(super) struct Registration<'a> {
    pub(super) source: &'a PathRegistration,
    patterns: Vec<Pattern>,
}

impl<'a> Registration<'a> {
    pub(super) fn new(source: &'a PathRegistration, syntax: CaptureSyntax) -> Option<Self> {
        let patterns = match source.target {
            RegistrationTarget::NestedService { at_root: true }
                if syntax == CaptureSyntax::Braces =>
            {
                return None;
            }
            RegistrationTarget::NestedService { at_root } => {
                let path = Some(source.path.as_str()).filter(|path| !path.is_empty());
                with_nested_paths(parse(path.unwrap_or("/"), syntax)?, at_root)
            }
            _ => vec![parse(&source.path, syntax)?],
        };
        Some(Self { source, patterns })
    }

    pub(super) fn conflicts_with(&self, other: &Self) -> bool {
        !self.merges_methods_with(other)
            && self
                .patterns
                .iter()
                .any(|left| other.patterns.iter().any(|right| conflicts(left, right)))
    }

    pub(super) fn repeats_method_of(&self, other: &Self) -> bool {
        let (RegistrationTarget::Methods(methods), RegistrationTarget::Methods(other_methods)) =
            (&self.source.target, &other.source.target)
        else {
            return false;
        };
        self.patterns == other.patterns
            && methods.iter().any(|method| other_methods.contains(method))
    }

    fn merges_methods_with(&self, other: &Self) -> bool {
        self.source.path == other.source.path
            && matches!(self.source.target, RegistrationTarget::Methods(_))
            && matches!(other.source.target, RegistrationTarget::Methods(_))
    }
}

fn with_nested_paths(prefix: Pattern, at_root: bool) -> Vec<Pattern> {
    let mut directory = prefix.clone();
    let has_slash = prefix.last() == Some(&Piece::Literal('/'));
    if !has_slash {
        directory.push(Piece::Literal('/'));
    }
    let mut children = directory.clone();
    children.push(Piece::Wildcard);
    let mut patterns = vec![prefix, children];
    if !has_slash && !at_root {
        patterns.push(directory);
    }
    patterns
}

fn conflicts(left: &[Piece], right: &[Piece]) -> bool {
    let first_difference = left.iter().zip(right).find(|(left, right)| left != right);
    match first_difference {
        Some((left, right)) => ![left, right]
            .into_iter()
            .any(|piece| matches!(piece, Piece::Literal(_))),
        None => left.len() == right.len(),
    }
}

fn parse(path: &str, syntax: CaptureSyntax) -> Option<Pattern> {
    if !path.starts_with('/') {
        return None;
    }
    match syntax {
        CaptureSyntax::Colon => parse_colons(path),
        CaptureSyntax::Braces => parse_braces(path),
    }
}

fn parse_colons(path: &str) -> Option<Pattern> {
    let mut pattern = Vec::new();
    let mut rest = path;
    while let Some(start) = rest.find([':', '*']) {
        let (literal, capture) = rest.split_at(start);
        pattern.extend(literal.chars().map(Piece::Literal));
        let end = capture.find('/').unwrap_or(capture.len());
        let (capture, after) = capture.split_at(end);
        let (marker, name) = capture.split_at(1);
        if name.is_empty() || name.contains([':', '*']) {
            return None;
        }
        if marker == ":" {
            pattern.push(Piece::Capture);
        } else if after.is_empty() && literal.ends_with('/') {
            pattern.push(Piece::Wildcard);
        } else {
            return None;
        }
        rest = after;
    }
    pattern.extend(rest.chars().map(Piece::Literal));
    Some(pattern)
}

fn parse_braces(path: &str) -> Option<Pattern> {
    let mut pattern = Vec::new();
    let mut chars = path.chars().peekable();
    while let Some(char) = chars.next() {
        match char {
            '{' | '}' if chars.next_if_eq(&char).is_some() => pattern.push(Piece::Literal(char)),
            '}' => return None,
            '{' => {
                let is_wildcard = chars.next_if_eq(&'*').is_some();
                let mut is_named = false;
                loop {
                    match chars.next()? {
                        '}' if chars.next_if_eq(&'}').is_none() => break,
                        '/' | '*' => return None,
                        _ => is_named = true,
                    }
                }
                let next = chars.peek();
                if !is_named || next.is_some_and(|next| is_wildcard || *next != '/') {
                    return None;
                }
                pattern.push(if is_wildcard {
                    Piece::Wildcard
                } else {
                    Piece::Capture
                });
            }
            _ => pattern.push(Piece::Literal(char)),
        }
    }
    Some(pattern)
}

#[cfg(test)]
mod tests {
    use super::{conflicts, parse, CaptureSyntax};

    fn conflict(syntax: CaptureSyntax, left: &str, right: &str) -> Option<bool> {
        Some(conflicts(&parse(left, syntax)?, &parse(right, syntax)?))
    }

    #[test]
    fn braces_conflict_as_in_matchit_0_8_4() {
        for (left, right, expected) in [
            ("/foo/{name}", "/foo/{names}", Some(true)),
            ("/cmd/{tool}/{sub}", "/cmd/{*path}", Some(true)),
            ("/src/{*filepath}", "/src/{file}", Some(true)),
            ("/{*bar}", "/{*zzz}", Some(true)),
            ("/x/{foo}/bar", "/x/{bar}/bar", Some(true)),
            ("/{y}/bar/baz", "/{z}/bar/bat", Some(false)),
            ("/user_{name}", "/user_{bar}", Some(true)),
            ("/user_{name}", "/user_x", Some(false)),
            ("/src/", "/src/{*filepath}", Some(false)),
            ("/{{yy", "/{yy}", Some(false)),
            ("/foo/{ba{{r}", "/foo/{x}", Some(true)),
            ("/users/:id", "/users/:name", Some(false)),
            ("/{foo}s", "/{bar}s", None),
            ("/{}", "/{id}", None),
            ("/{*a}/x", "/{id}", None),
        ] {
            let actual = conflict(CaptureSyntax::Braces, left, right);
            assert_eq!(actual, expected, "{left} {right}");
        }
    }

    #[test]
    fn colons_conflict_as_in_matchit_0_7() {
        for (left, right, expected) in [
            ("/foo/:name", "/foo/:names", Some(true)),
            ("/cmd/:tool/:sub", "/cmd/*path", Some(true)),
            ("/:y/bar", "/:z/baz", Some(false)),
            ("/users/{id}", "/users/{name}", Some(false)),
            ("/bar*rest", "/bar", None),
            ("/:a:b", "/:a", None),
        ] {
            let actual = conflict(CaptureSyntax::Colon, left, right);
            assert_eq!(actual, expected, "{left} {right}");
        }
    }
}
