# Add an Axum rule

Describe the failure, the runtime behavior that causes it and a similar case
that should pass. Identify evidence the scanner can collect without building
or running the project.

Check the [rule catalog](rules.md) and `docs/rules/` for the IDs in use.
`AXD0007` belongs to unused suppressions. Reserve unassigned IDs starting at
`AXD7004` for config validation.

## Choose the evidence

A check takes `&RuleContext<'_, '_>` and `&RuleMetadata` and returns `Vec<Diagnostic>`.
Keep it deterministic and free of side effects. Choose one `RuleExecutionMode`.

| Evidence | Mode |
| --- | --- |
| Cargo metadata, workspace facts or suppressions | `Workspace` |
| Rust source patterns | `SourceFileScan` |
| Registered routes | `RouteIndex` |
| Router topology and layer order | `RouteTree` |
| Handler or function bodies | `HandlerBody` |
| Diagnostics emitted during post-processing | `DiagnosticPipeline` |

Prefer parsed syntax and indexed facts. Extend the scanner if a fact is missing.
Use raw text only in `SourceFileScan` when structured facts cannot express the
pattern. Give each finding a stable fingerprint and a concrete fix. For secrets,
report only safe identifiers and value classes. Omit excerpts, values and prefixes.

## Diagnostic wording

Describe the general trigger in `explanation` and the specific finding in
`message`. Put the fix in `remediation` and reuse it for `help` when it applies.
If coverage is uncertain, tell the reader what to verify.

## Rule page template

Use [AXD2003](rules/AXD2003.md) as an example.

```markdown
# <ID> - <Catalog title>

## What it checks

State the trigger and any limits that change how to interpret the finding.
For opt-in rules, show how to enable the check.

## How to fix

Give the smallest correct change. Include an example when order or syntax matters.

## Fixtures

- [scenario](../../fixtures/scenario/)
```

Link to a failing case and, when useful, a similar case that passes.
Consider a table when comparing outcomes.

## Register and test the rule

1. Define metadata and the check in the owning category. Set severity and
   confidence to match the evidence and respect configuration overrides.
   `src/rules/registry.rs` combines registries. For a rule that applies to every
   framework, put the check in `rust_rules` of `web-doctor-core` and register it in
   `src/shared_rules.rs` of
   [web-doctor-engine](https://github.com/salasebas/web-doctor/tree/main/crates/web-doctor-engine).
2. Add `docs/rules/<ID>.md` or record why local docs are unavailable. Update
   `expected_rule_catalog()` and `built_in_rule_modes_match_expected_ids()` in `src/rules.rs`.
3. Choose when the rule runs. Rules run in every profile unless you call one of
   these methods. Add the rule to the matching table in [Rules](rules.md).

   | Method | Use it when |
   | --- | --- |
   | `.before_release()` | The pattern is normal during development but should not ship. |
   | `.opt_in()` | The pattern is often intentional or depends on unseen policy. |

   For `.opt_in()`, also update `OFF_BY_DEFAULT` in
   `tests/integration/fixtures.rs`.
4. Add [fixtures](https://github.com/salasebas/web-doctor/tree/main/crates/axum-doctor/fixtures)
   for the failure and a valid case. Add focused tests for complex logic.

Run the fixture and catalog checks from the workspace root.

```sh
cargo test -p axum-doctor --all-features --test integration fixtures::
cargo test -p axum-doctor --all-features --lib built_in_rule_
```

[Review findings on real projects](noise-sweeps.md) before introducing a broad
default check or raising severity or confidence.
