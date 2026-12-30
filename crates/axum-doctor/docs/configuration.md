# Configuration

Both CLIs and the Rust API use the first matching config file.

1. `--config <path>`
2. `<workspace_root>/web-doctor.toml`
3. `<workspace_root>/.web-doctor.toml`
4. `<workspace_root>/axum-doctor.toml`
5. `<workspace_root>/.axum-doctor.toml`

`cargo web-doctor init` creates `web-doctor.toml` in a new workspace.
`cargo axum-doctor init` creates `axum-doctor.toml`. If a config already exists,
both commands require `--yes` to overwrite it.

`WEB_DOCTOR_PROFILE`, `WEB_DOCTOR_FAIL_ON`, `WEB_DOCTOR_FORMAT`, and
`WEB_DOCTOR_INCLUDE_LOW_CONFIDENCE` override file values. For each setting,
the corresponding `AXUM_DOCTOR_*` variable remains a fallback. Explicit CLI
flags take precedence.

No global user config is loaded in the MVP, so CI is reproducible.

```toml
version = 1
profile = "prod"
fail_on = "error"
respect_gitignore = true
include_low_confidence = false

[project]
app_type = "public_api"
runtime = "container"
behind_proxy = true
uses_browser_clients = false

[detect]
public_paths = ["/health", "/ready", "/metrics", "/login", "/signup"]
health_paths = ["/health", "/healthz"]
readiness_paths = ["/ready", "/readyz"]

[paths]
exclude = ["target/**", ".git/**", "node_modules/**", "generated/**", ".migrated/**"]

[output]
format = "human"
show_confidence = true
show_rule_docs = true

[baseline]
file = "axum-doctor-baseline.json"
enabled = false

[rules]
AXD3005 = "error"
AXD1003 = "off"

[rules.AXD9001]
enabled = true
confidence = "high"
```

Some rules are off by default. [Rules](rules.md#configure-a-rule) lists them and
explains how `enabled`, `severity` and `confidence` interact.

Use the exact route paths in `health_paths`, `readiness_paths`, and
`public_paths`. For example, `/login` does not cover `/login/`.
A trailing `*` in `public_paths` matches any path with the given prefix.

`auth_extractors` and `auth_middleware` list exact Rust names, without a path.
[AXD9001](rules/AXD9001.md) shows the defaults and how names match.

Profiles currently tune default exit strictness:

- `dev`: local development defaults
- `ci`: fails on warnings by default
- `prod`: production API defaults
- `public-api`: production-like public API
- `internal-api`: production-like internal API
- `saas`: production-like SaaS API

Precedence is defaults, config file, environment, then CLI flags. `profile`
selects the profile, and `fail_on` is derived from that profile only when no
explicit gate is set in the config file, `AXUM_DOCTOR_FAIL_ON`, or `--fail-on`.
For example, `profile = "ci"` defaults to `fail_on = "warn"`, but
`profile = "ci"` with `fail_on = "error"` keeps the explicit error threshold.
`--profile` can change the effective profile, but it does not erase an explicit
config or environment failure gate unless `--fail-on` is also supplied.

`max_warnings` is an optional numeric exit gate. When set, the check exits
non-zero only when the number of warning diagnostics is greater than the
configured value. Exactly the configured number of warnings is allowed. The
`--max-warnings` CLI flag overrides the configured value for one run.

## Validation

Config files are validated before source scanning starts. Unsupported schema
versions, unknown top-level fields, unknown nested section fields, and unknown
rule IDs fail as configuration errors with exit code 2. Error messages include
the config path and the specific field or rule ID, but they do not print the
full TOML source. Entries in `auth_extractors` and `auth_middleware` must be
Rust identifiers.

Only `version = 1` is supported. Missing fields use documented defaults, but
typoed fields are rejected instead of being ignored.

`[extensions]` is reserved for future integrations and is rejected for now.
Package override tables such as `[packages.<name>]` are also rejected until
package-specific semantics are implemented.

Use `cargo axum-doctor rules` to list active IDs. Both Cargo commands accept
valid overrides for [retired IDs](rules.md#retired-ids) in either form.
They warn on stderr and ignore the override, even with `enabled = true`.
Unknown IDs still cause a configuration error with exit code 2.

## Inspecting Effective Config

Use `inspect config` to print the resolved effective config without raw source
text:

```bash
cargo axum-doctor inspect config
cargo axum-doctor inspect config --manifest-path crates/api/Cargo.toml
cargo axum-doctor inspect config --config ./ci/axum-doctor.toml --profile ci
```

The output includes the origin path, workspace and config roots, effective
profile, failure threshold, low-confidence setting, warning cap, path filters,
resolved baseline path, and rule override values.

## Path Resolution

Relative `--config` paths are resolved from the current process directory before
the config file is loaded. Auto-discovered config files are loaded from the
workspace root.

Omit `paths.include` to scan `src/**/*.rs` relative to each selected Cargo
package. For example, a package at `server/core` includes `server/core/src/lib.rs`.
The parent scan skips nested workspace members even if a glob matches their files.

Explicit `paths.include` and `paths.exclude` patterns use gitignore syntax and
match workspace-relative UTF-8 paths. An explicit include list replaces the
default. For example, `include = ["src/**/*.rs"]` selects only the workspace
root's `src/` tree and `include = []` selects no files. Excludes take precedence,
so `generated/**` skips `generated/secret.rs` without skipping `src/generated_secret.rs`.

`inspect config` shows the base for include patterns as `paths.include_base`.
Its value is `package` for the default and `workspace` for an explicit list.

Default ignore handling still comes from `ignore::WalkBuilder` when
`respect_gitignore = true`; the configured include/exclude patterns select files
from what the walker yields.

The walker also skips directories that no include pattern can reach, judged by
the directories before the pattern's first wildcard. By default it enters only
`src/`. A pattern without such a directory, such as `**/*.rs`, `main.rs` or
`/build.rs`, makes it visit every directory. An unreadable directory fails the
scan unless the walker skips it.

File paths declared inside config, such as `[baseline].file`, resolve relative
to the directory containing the loaded config file. If no config file is loaded,
config-declared file paths resolve relative to the workspace root.

Baseline CLI file overrides are workspace-relative when they are not absolute.
For example, `--baseline axum-doctor-baseline.json` resolves to
`<workspace_root>/axum-doctor-baseline.json` even when the command is run from a
subdirectory.

## Cargo Metadata Policy

`axum-doctor` discovers packages by running `cargo metadata --no-deps`, which
does not access the network. It then reads the Axum version of each package from
`Cargo.lock`. The scanner does not run project code, build scripts,
`cargo check`, or `cargo clippy`.

It runs the full `cargo metadata` command, which may use configured registries,
download crates and update `Cargo.lock`, in these cases:

- `Cargo.lock` is missing, unreadable or not in format version 3 or 4.
- The packages in the workspace or their dependencies differ from `Cargo.lock`.
  This covers names, version requirements, paths and sources.
- The workspace uses `[replace]`, `[patch]` or local packages outside the
  workspace, except for the transitive path patches described below.
- A package has a dependency that several of its locked versions satisfy, or
  declares one locked version under two names.
- A package takes `axum` from a path, a Git repository or another registry than
  crates.io.
- A package makes `axum` optional. The lockfile still answers when another
  workspace package requires that package with a feature that lists `dep:axum`.
- Cargo's configuration uses `include`, `patch`, `paths` or
  `resolver.lockfile-path`, or `CARGO_RESOLVER_LOCKFILE_PATH` is set.
- You run `inspect deps`. It reports the resolved graph, which can be smaller
  than `Cargo.lock`.

The scanner can read the lockfile with a `[patch.crates-io]` entry such as
`helper = { path = "vendor/helper" }`. Each patch must specify only a path and
apply to a transitive dependency. Patches to `axum`, workspace members or their
direct dependencies always require Cargo. The patched manifest's name and version
must match the only locked package with that name. That package must be local
and a nonlocal package must list it as a dependency.

The scanner only handles simple library patches with a `src/lib.rs` target.
Cargo resolves other layouts, unsupported manifest fields and patches with
`[[patch.unused]]` entries in the lockfile. The patch's regular dependencies
must come from crates.io and match the locked versions. A dependency on
`axum`, a rename, or a build or target-specific dependency requires Cargo.

An optional dependency can be absent from the patch's lock entry. The scanner
asks Cargo to resolve it if the patch's default features enable it, even
indirectly, or if any feature forwards `name/feature` to that dependency.
Cargo also handles patches that use `dep:name` or `name?/feature`, or that
give a feature and a dependency the same name.

With `--locked`, Cargo verifies the whole lockfile. When none of these cases
applies, the scanner first runs `cargo metadata --locked --offline`, which works
when the crates are already in the Cargo cache. If it fails, the scanner runs
`cargo update --workspace --locked`, which compares the lockfile with the
registry index. It does not download crates or change the lockfile. If that also
fails, the scanner runs the full `cargo metadata --locked`, so an outdated
lockfile fails with Cargo's own error.

`Cargo.lock` does not record which features external crates select. For example,
an external crate can enable a patch's optional dependency through an implicit
feature outside the default set. Changes to those features or to the features
a workspace member requests from an external crate can leave the lock outdated.
Use `--locked` to have Cargo reject an outdated lock or a missing feature.

Scan commands accept:

- `--locked`: pass `--locked` to Cargo so `Cargo.lock` must be up to date and
  cannot change.
- `--offline`: pass `--offline` to Cargo so it cannot access the network.

Normal `check` invocations do not force either flag because early projects and
fresh local clones often need Cargo's default resolver behavior. The `ci`
subcommand enables `--locked` by default. Use `--offline` in CI only after the
Cargo cache is populated.
