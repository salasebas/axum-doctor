#![cfg(feature = "rust-rules")]
#![expect(
    clippy::disallowed_methods,
    reason = "each test parses its own source text"
)]

use camino::Utf8Path;
use web_doctor_core::rust_rules::{remote_call_in_transaction, Source};
use web_doctor_core::RuleMetadata;

fn source(text: &str) -> Source<'_> {
    Source {
        package: "server",
        path: Utf8Path::new("src/main.rs"),
        text,
    }
}

#[test]
fn remote_calls_count_only_while_the_transaction_is_open() -> syn::Result<()> {
    let spec = remote_call_in_transaction::spec("DB2");
    let rule = RuleMetadata::built_in(spec, (), "https://example.org/server");
    for (case, body, expected) in [
        (
            "open",
            "client.get(url).send().await?; tx.commit().await?;",
            1,
        ),
        ("helper", "notify(url).await?; tx.commit().await?;", 1),
        (
            "after commit",
            "tx.commit().await?; client.get(url).send().await?;",
            0,
        ),
        (
            "awaited after commit",
            "let request = client.get(url).send(); tx.commit().await?; request.await?;",
            0,
        ),
        (
            "bound and awaited while open",
            "let request = client.get(url).send(); request.await?; tx.commit().await?;",
            1,
        ),
        (
            "renamed future",
            "let request = reqwest::get(url); let request = request.map_ok(read); tokio::time::timeout(limit, request).await?; tx.commit().await?;",
            1,
        ),
        (
            "joined futures",
            "let (a, b) = tokio::join!(client.get(url).send(), reqwest::get(url)); tx.commit().await?;",
            2,
        ),
        (
            "future of an inner scope",
            "let request = ready(); { let request = client.get(url).send(); } request.await?; tx.commit().await?;",
            0,
        ),
        (
            "never awaited",
            "tokio::spawn(client.get(url).send()); tx.commit().await?;",
            0,
        ),
        (
            "blocking client",
            "let reply = client.get(url).send()?; mailer.send(&mail).unwrap(); tx.commit().await?;",
            2,
        ),
        (
            "blocking result inspected",
            "if let Err(error) = mailer.send(&mail) { log(error); } tx.commit().await?;",
            1,
        ),
        ("after drop", "drop(tx); client.get(url).send().await?;", 0),
        ("channel", "events.send(url).await?; tx.commit().await?;", 0),
        (
            "spawned",
            "tokio::spawn(async move { client.get(url).send().await }); tx.commit().await?;",
            0,
        ),
        (
            "commit in a loop",
            "loop { tx.commit().await?; break; } client.get(url).send().await?;",
            0,
        ),
        ("passed on", "drop(tx); let saved = store(pool.begin().await?).await?; client.get(url).send().await?;", 0),
        (
            "closed on one path",
            "if url.is_empty() { tx.rollback().await?; } client.get(url).send().await?;",
            0,
        ),
    ] {
        let text = format!(
            "async fn save(pool: &PgPool, url: &str) -> Result<()> {{ let mut tx = pool.begin().await?; {body} Ok(()) }}"
        );
        let findings = remote_call_in_transaction::check(
            &rule,
            source(&text),
            &syn::parse_file(&text)?,
            |call| matches!(call.func.as_ref(), syn::Expr::Path(path) if path.path.is_ident("notify")),
        );
        assert_eq!(findings.len(), expected, "{case}");
    }
    Ok(())
}

#[test]
fn a_future_that_doubles_on_every_line_is_counted_once() -> syn::Result<()> {
    let rule = RuleMetadata::built_in(
        remote_call_in_transaction::spec("DB2"),
        (),
        "https://example.org/server",
    );
    let text = format!(
        "async fn save() {{ let mut tx = pool.begin().await?; let f = reqwest::get(url); {} f.await; }}",
        "let f = join(f.clone(), f);".repeat(60)
    );
    let syntax = syn::parse_file(&text)?;
    let findings = remote_call_in_transaction::check(&rule, source(&text), &syntax, |_| false);
    assert_eq!(findings.len(), 1);
    Ok(())
}
