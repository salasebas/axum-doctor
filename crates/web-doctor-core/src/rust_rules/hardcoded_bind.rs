use super::Source;
use crate::{Category, Confidence, Diagnostic, RuleMetadata, RuleMetadataSpec, Severity};

#[must_use]
pub const fn spec(id: &'static str) -> RuleMetadataSpec {
    RuleMetadataSpec {
        id,
        title: "Hardcoded bind address or port",
        category: Category::Runtime,
        severity: Severity::Warn,
        confidence: Confidence::High,
        tags: &["runtime", "config"],
        explanation: "Reports source-level bind addresses or ports that look hardcoded.",
        remediation: "Load bind host and port from configuration or environment instead of hardcoding deployment values.",
    }
}

#[must_use]
pub fn check<M>(metadata: &RuleMetadata<M>, file: Source<'_>) -> Vec<Diagnostic> {
    file.text
        .lines()
        .enumerate()
        .filter_map(|(index, text)| {
            let offset = [
                "TcpListener::bind(\"0.0.0.0:",
                "TcpListener::bind(\"127.0.0.1:",
                "SocketAddr::from(([0, 0, 0, 0],",
                "SocketAddr::from(([127, 0, 0, 1],",
            ]
            .into_iter()
            .flat_map(|pattern| text.match_indices(pattern))
            .filter_map(|(offset, prefix)| {
                let tail = &text[offset + prefix.len()..];
                (!is_zero_port(prefix, tail)).then_some(offset)
            })
            .min()?;
            Some((index + 1, text[..offset].chars().count() + 1, text))
        })
        .map(|(line, column, text)| {
            metadata
                .diagnostic_builder()
                .package(file.package)
                .span(crate::SourceSpan::new(file.path, line, column))
                .message("The server bind address or port appears to be hardcoded.")
                .evidence("source", text.trim())
                .help("Load bind host/port from typed configuration or environment at startup.")
                .fingerprint(format!(
                    "{}:{}:{}:{line}",
                    metadata.id, file.package, file.path
                ))
                .build()
        })
        .collect()
}

fn is_zero_port(prefix: &str, tail: &str) -> bool {
    if prefix.ends_with(':') {
        return tail
            .split_once('"')
            .is_some_and(|(port, _)| port.parse::<u16>() == Ok(0));
    }

    let Some((port, _)) = tail.split_once(')') else {
        return false;
    };
    let port = port.trim_end();
    syn::parse_str::<syn::LitInt>(port.strip_suffix(',').unwrap_or(port))
        .is_ok_and(|lit| lit.base10_digits() == "0" && matches!(lit.suffix(), "" | "u16"))
}
