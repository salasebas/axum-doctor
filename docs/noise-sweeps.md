# Manual Noise Sweeps

## Purpose

A noise sweep runs `axum-doctor` against real public Axum repositories and
asks whether each diagnostic is useful. It is a human review of default-rule
quality, not a compilation check or an automated release gate.

## Corpus

Use this minimum 0.1.0 corpus:

- `tokio-rs/axum`
- `launchbadge/realworld-axum-sqlx`
- `sheroz/axum-rest-api-sample`
- `JoeyMckenzie/realworld-rust-axum-sqlx`
- `Riktastic/Axium`

The fallback repositories are:

- `tanakh/axum-yew-shuttle-realworld-example-app`
- `jeremychone-channel/rust-axum-course`

An analyzable manifest from a fallback repository replaces an unavailable
minimum-corpus repository. Separately, `tokio-rs/axum`'s `examples/todos`
manifest is an additional application-style example, not a replacement for one
of the five repositories. Record the selected manifests in the sanitized
summary.

## Artifacts

Clone repositories outside the axum-doctor checkout, for example under
`${TMPDIR:-/tmp}/axum-doctor-noise-sweep/repos`, so Cargo does not associate
their manifests with the axum-doctor workspace. Keep raw reports and triage
sidecars under the ignored `.tmp/axum-doctor-noise-sweep/` directory.

Committed documentation may contain only sanitized summaries and
fixture-derived lessons. Do not commit cloned repositories, raw reports, or
triage sidecars.

## Run

For each selected repository, write its report to the ignored artifact path:

```bash
repo_root="${TMPDIR:-/tmp}/axum-doctor-noise-sweep/repos"
cargo run -p axum-doctor --bin cargo-axum-doctor -- check \
  --manifest-path "$repo_root/<slug>/Cargo.toml" \
  --profile prod \
  --format json \
  --fail-on off \
  --output .tmp/axum-doctor-noise-sweep/reports/<slug>.json
```

Classify every diagnostic as one of:

- `true_positive`
- `false_positive`
- `technically_true_but_noisy`

## Decisions

False positives require detection fixes and strict fixtures. A diagnostic that
is technically true but noisy should be lowered, made configurable,
documented, or split only when the sweep justifies the change. True positives
should remain enabled.

Every code calibration from a sweep must add a strict fixture with
`allow_extra_diagnostics: false`, unless the maintainer records why a fixture
is impossible.

## Sensitive Findings

Never copy secret values into reports, triage, fixtures, or committed
documentation. Refer only to the file, line, and credential type. When a real
secret is found, recommend that its owner rotate it.
