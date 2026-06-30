# Writing Rules

Rules are deterministic functions over `RuleContext`:

```rust
fn check_example(context: &RuleContext<'_>, metadata: &RuleMetadata) -> Vec<Diagnostic>
```

Rules should:

- avoid side effects
- avoid executing project code
- emit diagnostics only with concrete evidence
- include remediation help
- set confidence honestly
- produce stable fingerprints
- be configurable through rule severity/confidence overrides

Every new rule should have:

- one fixture that triggers it and records the expected diagnostic in
  `expected-diagnostics.json`
- one fixture that does not trigger it, usually with
  `"allow_extra_diagnostics": false`
- a focused test when the logic is not trivial
- docs when the remediation needs nuance

Prefer source and Cargo metadata evidence over broad text guesses. If a rule is
mostly opinion, default to `info` or `warn` and `medium` or `low` confidence.
Rules that detect secret-like material must emit structured, non-sensitive
facts such as the rule id, safe identifier name, and value class instead of
source excerpts, literal values, or credential prefixes.

Fixture expectations should stay narrow: rule id, severity, stable file suffix,
stable line, and an optional message substring. Do not snapshot the full report
unless the report schema itself is under test.

Run the fixture matrix while developing a rule:

```bash
cargo test -p axum-doctor --test fixtures --all-features
```
