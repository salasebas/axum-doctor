#![cfg(feature = "rust-rules")]
#![expect(
    clippy::disallowed_methods,
    reason = "each test parses its own source text"
)]

use camino::Utf8Path;
use syn::spanned::Spanned;
use web_doctor_core::rust_rules::{dbg_macro, debug_prints, Source};
use web_doctor_core::{Diagnostic, RuleMetadata, RuleMetadataSpec};

fn metadata(spec: RuleMetadataSpec) -> RuleMetadata<()> {
    RuleMetadata::built_in(spec, (), "https://example.org/server")
}

fn source(text: &str) -> Source<'_> {
    Source {
        package: "server",
        path: Utf8Path::new("src/main.rs"),
        text,
    }
}

fn quoted_lines(findings: &[Diagnostic]) -> Vec<(usize, usize, &str)> {
    findings
        .iter()
        .filter_map(|finding| {
            let span = finding.span.as_ref()?;
            let quoted = finding.evidence.first()?;
            Some((span.line, span.column, quoted.value.as_str()))
        })
        .collect()
}

#[test]
fn each_dbg_call_quotes_its_own_line() -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(dbg_macro::spec("DBG"));
    let text = "fn size(\r\n\
                \x20   a: [u8; dbg!(1)],\r\n\
                )\r\n\
                where\r\n\
                \x20   [u8; dbg!(2)]: Sized,\r\n\
                {\r\n\
                \r\n\
                \x20   café(\"ñ\", dbg!(3)); dbg!(4);\t\r\n\
                }\r\n\
                #[cfg(test)]\r\n\
                fn check() { dbg!(5); }\r\n\
                fn last() { dbg!(6); }";
    let findings = dbg_macro::check(&rule, source(text), &syn::parse_file(text)?);
    assert_eq!(
        quoted_lines(&findings),
        [
            (5, 10, "[u8; dbg!(2)]: Sized,"),
            (2, 13, "a: [u8; dbg!(1)],"),
            (8, 15, "café(\"ñ\", dbg!(3)); dbg!(4);"),
            (8, 25, "café(\"ñ\", dbg!(3)); dbg!(4);"),
            (12, 13, "fn last() { dbg!(6); }"),
        ]
    );
    Ok(())
}

#[test]
fn prints_outside_server_code_do_not_shift_quoted_lines() -> Result<(), Box<dyn std::error::Error>>
{
    let rule = metadata(debug_prints::spec("PRINT"));
    let text = "fn cli() {\n    println!(\"cli\");\n}\n\
                fn serve() {\n    println!(\"up\");\n\n    eprintln!(\"ready\");\n}";
    let syntax = syn::parse_file(text)?;
    let server = syntax.items[1].span();
    let findings = debug_prints::check(
        &rule,
        source(text),
        &syntax,
        &[server.start()..server.end()],
    );
    assert_eq!(
        quoted_lines(&findings),
        [(5, 5, "println!(\"up\");"), (7, 5, "eprintln!(\"ready\");")]
    );
    Ok(())
}

#[test]
fn calls_past_the_end_of_the_text_quote_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let rule = metadata(dbg_macro::spec("DBG"));
    let syntax = syn::parse_file("fn a() { dbg!(1); }\nfn b() { dbg!(2); }")?;
    let findings = dbg_macro::check(&rule, source("fn a() { dbg!(1); }"), &syntax);
    assert_eq!(
        quoted_lines(&findings),
        [(1, 10, "fn a() { dbg!(1); }"), (2, 10, "")]
    );
    Ok(())
}
