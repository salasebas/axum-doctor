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

- one fixture that triggers it
- one fixture that does not trigger it
- a focused test when the logic is not trivial
- docs when the remediation needs nuance

Prefer source and Cargo metadata evidence over broad text guesses. If a rule is
mostly opinion, default to `info` or `warn` and `medium` or `low` confidence.
