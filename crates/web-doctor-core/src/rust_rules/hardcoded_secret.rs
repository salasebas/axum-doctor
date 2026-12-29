use super::test_context::TestCode;
use super::Source;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprAssign, FieldValue, Lit, Member, Pat};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Hardcoded secret-like value",
        category: Category::Config,
        severity: Severity::Error,
        confidence: Confidence::Medium,
        tags: &["config", "security", "secrets"],
        explanation: "Reports hardcoded secret-like assignments without exposing literal secret values.",
        remediation: "Move secrets to environment, a secret manager, or local-only ignored configuration files.",
    }
}

#[must_use]
pub fn check<M>(
    metadata: &RuleMetadata<M>,
    file: Source<'_>,
    syntax: &syn::File,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for assignment in hardcoded_secret_assignments(syntax) {
        let (line, column) = (assignment.line, assignment.column);
        diagnostics.push(
            metadata
                .diagnostic_builder()
                .package(file.package)
                .span(crate::SourceSpan::new(file.path, line, column))
                .message("A hardcoded secret-like value was detected.")
                .evidence(
                    "rule",
                    format!("{} hardcoded secret-like value", metadata.id),
                )
                .evidence(super::IDENTIFIER, assignment.identifier)
                .evidence("value_class", "credential-shaped string")
                .help(
                    "Move secrets to environment/configuration and avoid committing secret values.",
                )
                .fingerprint(format!(
                    "{}:{}:{}:{line}:{column}",
                    metadata.id, file.package, file.path
                ))
                .build(),
        );
    }
    diagnostics
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SecretAssignment {
    line: usize,
    column: usize,
    identifier: String,
}

fn hardcoded_secret_assignments(syntax: &syn::File) -> Vec<SecretAssignment> {
    let mut collector = SecretAssignmentCollector {
        test_code: TestCode::find(syntax),
        assignments: Vec::new(),
    };
    collector.visit_file(syntax);
    collector.assignments
}

struct SecretAssignmentCollector {
    test_code: TestCode,
    assignments: Vec<SecretAssignment>,
}

impl SecretAssignmentCollector {
    fn collect(&mut self, identifier: &syn::Ident, value: &Expr) {
        let identifier = identifier.to_string();
        let Some(literal) = direct_string_literal(value) else {
            return;
        };
        if !secret_name_candidate(&identifier) || self.test_code.contains(value.span()) {
            return;
        }
        let literal_text = literal.value();
        if is_placeholder_secret_example(&identifier, &literal_text)
            || is_token_metadata(&identifier, &literal_text)
        {
            return;
        }

        let start = value.span().start();
        self.assignments.push(SecretAssignment {
            line: start.line.max(1),
            column: start.column + 1,
            identifier,
        });
    }

    fn collect_member(&mut self, member: &Member, value: &Expr) {
        if let Member::Named(identifier) = member {
            self.collect(identifier, value);
        }
    }
}

impl<'ast> Visit<'ast> for SecretAssignmentCollector {
    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        self.collect(&item.ident, &item.expr);
        syn::visit::visit_item_const(self, item);
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        self.collect(&item.ident, &item.expr);
        syn::visit::visit_item_static(self, item);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let (Pat::Ident(identifier), Some(init)) = (&local.pat, &local.init) {
            self.collect(&identifier.ident, &init.expr);
        }
        syn::visit::visit_local(self, local);
    }

    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        self.collect_member(&field.member, &field.expr);
        syn::visit::visit_field_value(self, field);
    }

    fn visit_expr_assign(&mut self, assign: &'ast ExprAssign) {
        match ungrouped_expression(&assign.left) {
            Expr::Field(field) => self.collect_member(&field.member, &assign.right),
            Expr::Path(path) => {
                if let Some(identifier) = path.path.get_ident() {
                    self.collect(identifier, &assign.right);
                }
            }
            _ => {}
        }
        syn::visit::visit_expr_assign(self, assign);
    }
}

fn direct_string_literal(expression: &Expr) -> Option<&syn::LitStr> {
    match ungrouped_expression(expression) {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(value) => Some(value),
            _ => None,
        },
        _ => None,
    }
}

fn is_placeholder_secret_example(identifier: &str, literal: &str) -> bool {
    [identifier, literal].iter().any(|value| {
        let lower = value.to_ascii_lowercase();
        lower.contains("example") || lower.contains("placeholder")
    })
}

fn is_token_metadata(identifier: &str, value: &str) -> bool {
    let name = identifier.to_ascii_lowercase();
    let role = name
        .strip_prefix("token_")
        .or_else(|| name.rsplit_once("_token_").map(|(_, role)| role));
    match role {
        Some("header" | "header_name") => value
            .to_ascii_lowercase()
            .strip_prefix("x-")
            .and_then(|name| name.strip_suffix("-token"))
            .is_some_and(|name| {
                name.split('-').all(|part| {
                    !part.is_empty()
                        && part
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                })
            }),
        Some("url") => is_http_endpoint(value),
        Some("prefix") => {
            let prefix = value.strip_suffix(['_', '-']).unwrap_or(value);
            (1..=4).contains(&prefix.len()) && prefix.bytes().all(|b| b.is_ascii_lowercase())
        }
        Some("format_error" | "error") => {
            value.split_whitespace().count() >= 3
                && value
                    .split_whitespace()
                    .any(|word| word.eq_ignore_ascii_case("token"))
        }
        _ => false,
    }
}

fn is_http_endpoint(value: &str) -> bool {
    let Some(rest) = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
    else {
        return false;
    };
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = match authority.split_once(':') {
        Some((host, port)) if port.parse::<u16>().is_ok() => host,
        Some(_) => return false,
        None => authority,
    };
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'))
}

fn secret_name_candidate(candidate: &str) -> bool {
    let segments = candidate
        .split('_')
        .filter(|segment| !segment.is_empty())
        .map(str::to_ascii_lowercase)
        .collect::<Vec<_>>();

    segments
        .iter()
        .any(|segment| matches!(segment.as_str(), "secret" | "password" | "apikey" | "token"))
        || segments
            .windows(2)
            .any(|segments| segments[0] == "api" && segments[1] == "key")
}

fn ungrouped_expression(expression: &Expr) -> &Expr {
    match expression {
        Expr::Group(group) => ungrouped_expression(&group.expr),
        Expr::Paren(paren) => ungrouped_expression(&paren.expr),
        _ => expression,
    }
}

#[cfg(test)]
mod tests {
    use super::secret_name_candidate;

    #[test]
    fn recognizes_secret_identifier_segments() {
        for identifier in [
            "JWT_SECRET",
            "API_KEY",
            "APIKEY",
            "PASSWORD",
            "ACCESS_TOKEN",
            "REFRESH_TOKEN",
            "TOKEN",
        ] {
            assert!(secret_name_candidate(identifier), "{identifier}");
        }
    }

    #[test]
    fn ignores_plural_token_namespace_segments() {
        assert!(!secret_name_candidate("JWT_REDIS_REVOKED_TOKENS_KEY"));
    }
}
