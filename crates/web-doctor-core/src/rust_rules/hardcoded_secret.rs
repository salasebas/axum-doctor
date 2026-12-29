use super::Source;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{Expr, ExprAssign, ExprStruct, Lit, Member, Pat};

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
pub fn check<M>(metadata: &RuleMetadata<M>, file: Source<'_>) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    for assignment in hardcoded_secret_assignments(file.text) {
        let line = assignment.line;
        diagnostics.push(
            metadata
                .diagnostic_builder()
                .package(file.package)
                .span(crate::SourceSpan::new(file.path, line, 1))
                .message("A hardcoded secret-like value was detected.")
                .evidence(
                    "rule",
                    format!("{} hardcoded secret-like value", metadata.id),
                )
                .evidence("identifier", assignment.identifier)
                .evidence("value_class", "credential-shaped string")
                .help(
                    "Move secrets to environment/configuration and avoid committing secret values.",
                )
                .fingerprint(format!(
                    "{}:{}:{}:{line}",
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
    identifier: String,
}

fn hardcoded_secret_assignments(text: &str) -> Vec<SecretAssignment> {
    let Ok(parsed) = syn::parse_file(text) else {
        return Vec::new();
    };

    let mut collector = SecretAssignmentCollector::default();
    collector.visit_file(&parsed);
    collector.assignments
}

#[derive(Default)]
struct SecretAssignmentCollector {
    assignments: Vec<SecretAssignment>,
}

impl SecretAssignmentCollector {
    fn collect(&mut self, identifier: &syn::Ident, value: &Expr) {
        let identifier = identifier.to_string();
        let Some(literal) = direct_string_literal(value) else {
            return;
        };
        if !secret_name_candidate(&identifier)
            || is_placeholder_secret_example(&identifier, literal)
        {
            return;
        }

        self.assignments.push(SecretAssignment {
            line: value.span().start().line.max(1),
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

    fn visit_expr_struct(&mut self, expression: &'ast ExprStruct) {
        for field in &expression.fields {
            self.collect_member(&field.member, &field.expr);
        }
        syn::visit::visit_expr_struct(self, expression);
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

fn is_placeholder_secret_example(identifier: &str, literal: &syn::LitStr) -> bool {
    [identifier, &literal.value()].iter().any(|value| {
        let lower = value.to_ascii_lowercase();
        lower.contains("example") || lower.contains("placeholder")
    })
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
