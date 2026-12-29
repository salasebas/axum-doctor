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

Before adding a rule, write down the problem in concrete operational terms:

- what production failure or maintenance risk the rule is meant to prevent
- which Axum, Tower, Cargo, or deployment behavior makes the check valid
- which common project shapes should not be reported
- what evidence the scanner can collect without building or running user code

Research runtime behavior before encoding a heuristic. Prefer facts from Cargo
metadata, parsed Rust syntax, route topology, and structured scanner indexes.
Use raw source scanning only when the rule mode allows file scanning and the
pattern cannot be represented with existing facts.

Every new rule should have:

- one fixture that triggers it and records the expected diagnostic in
  `expected-diagnostics.json`
- one fixture that does not trigger it, usually with
  `"allow_extra_diagnostics": false`
- a positive fixture expectation so the built-in rule inventory guard stays
  complete
- a focused test when the logic is not trivial
- metadata next to the owning rule implementation or category-local registry:
  id, title, category, default severity, default confidence, whether the rule is
  on by default, tags, docs location, explanation, and remediation
- a local docs page under `docs/rules/<RULE_ID>.md`, or an explicit missing-docs
  reason when local docs are intentionally absent

Choose one `RuleExecutionMode` for the rule:

- `Workspace` for package/workspace facts and suppressions
- `WorkspaceFileScan` for non-Rust workspace files such as Dockerfiles
- `DependencyGraph` for resolved dependency facts
- `DiagnosticPipeline` for diagnostics created by post-processing rather than a
  runnable rule check, such as stale suppression reporting
- `SourceFileScan` for Rust source-file pattern checks
- `RouteIndex` for route facts
- `RouteTree` for router topology facts such as layering order
- `HandlerBody` for handler/function-body checks

If a rule needs facts outside its mode, improve the scanner fact layer instead
of reaching into unrelated raw data.

Prefer source and Cargo metadata evidence over broad text guesses. If a rule is
mostly opinion, default to `info` or `warn` and `medium` or `low` confidence.
Rules that detect secret-like material must emit structured, non-sensitive
facts such as the rule id, safe identifier name, and value class instead of
source excerpts, literal values, or credential prefixes.

Fixture expectations should stay narrow: rule id, severity, stable file suffix,
stable line, and an optional message substring. Do not snapshot the full report
unless the report schema itself is under test.

Call `.opt_in()` on the rule definition when findings are often intentional or
depend on facts the analyzer cannot see. Add the rule to `OFF_BY_DEFAULT` in
`tests/fixtures.rs` and to the list in `docs/rules.md`.

Before raising severity or confidence, or shipping a broad default rule that
could be opinion-heavy, run a real-repo noise sweep. Convert confirmed
false-positive or noisy shapes into strict fixtures while keeping fixture
expectations narrow.

Run the fixture matrix while developing a rule:

```bash
cargo test -p axum-doctor --test fixtures --all-features
```

Run the full rule metadata invariants before sending a rule change:

```bash
cargo test -p axum-doctor --all-features built_in_rule_metadata_is_complete
```

When changing metadata for an existing rule, update the structured catalog
characterization in `src/rules.rs` intentionally. `src/rules/registry.rs` should
only compose local registries and pipeline metadata; it should not own rule
prose or point executable rules at no-op checks.
