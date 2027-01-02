use super::*;

#[test]
fn transitive_path_patch_needs_no_registry_for_an_ordinary_check() -> TestResult {
    let project = Project::new()?;
    project.patch_transitive_helper()?;
    project.append(
        "fork/Cargo.toml",
        "[dependencies]\ntokio = { version = '1', default-features = false }\n\
         extra = { version = '1', optional = true }\n[features]\nextras = ['extra']\n",
    )?;
    for member in ["alpha", "zeta"] {
        project.replace(&format!("ws/{member}/Cargo.toml"), "'0.7'", "'0.8'")?;
    }
    project.lock()?;
    let lock = project.lockfile()?;
    let resolved = project.resolved_axum_08_members(&["--offline"])?;
    assert_eq!(resolved, ["alpha", "zeta"]);

    project.disconnect()?;
    assert_eq!(axum_08_members(&project.check(&["--offline"])?)?, resolved);
    let flags = ["--locked", "--offline"];
    assert_cargo_error(&project, &project.check(&flags)?, &flags, "locked patch")?;
    assert_cargo_error(
        &project,
        &project.doctor(&["inspect", "deps", "--offline"])?,
        &["--offline"],
        "patched graph",
    )?;
    assert_eq!(project.lockfile()?, lock);
    Ok(())
}

#[test]
fn cargo_rejects_an_invalid_patch_edition() -> TestResult {
    let project = Project::new()?;
    project.patch_transitive_helper()?;
    project.replace("fork/Cargo.toml", "2021", "2025")?;
    let flags = ["--offline"];
    assert_cargo_error(&project, &project.check(&flags)?, &flags, "invalid edition")
}

#[test]
fn cargo_removes_an_unused_patch_from_the_lock() -> TestResult {
    let project = Project::new()?;
    project.patch_transitive_helper()?;
    project.write_crate("other", "other", "1.0.0")?;
    let other = "other = { path = '../other' }\n";
    project.append("ws/Cargo.toml", other)?;
    project.lock()?;
    assert!(project.lockfile()?.contains("[[patch.unused]]"));
    project.replace("ws/Cargo.toml", other, "")?;
    let output = project.check(&["--offline"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!project.lockfile()?.contains("[[patch.unused]]"));
    Ok(())
}

#[test]
fn cargo_rejects_unresolvable_optional_dependencies_enabled_by_patch_features() -> TestResult {
    let cases = [
        ("'network'", "dep:tokio"),
        ("'network'", "tokio"),
        ("'network'", "tokio/rt"),
        ("", "dep:tokio"),
        ("", "tokio/rt"),
    ];
    check_cases(
        &cases,
        |(default, activation)| format!("default = [{default}], remote = ['{activation}']"),
        |(default, activation), name| {
            let project = Project::new()?;
            project.patch_transitive_helper()?;
            if default.is_empty() {
                project.replace(
                    "vendor/axum-0.7.9/Cargo.toml",
                    "version = '1', optional",
                    "version = '1', features = ['remote'], optional",
                )?;
            }
            project.append(
                "fork/Cargo.toml",
                &format!(
                    "[dependencies]\ntokio = {{ version = '=987.0.1', optional = true }}\n\
                     [features]\ndefault = [{default}]\nnetwork = ['remote']\nremote = ['{activation}']\n"
                ),
            )?;
            let flags = ["--offline"];
            assert_cargo_error(&project, &project.check(&flags)?, &flags, name)
        },
    )
}

#[test]
fn cargo_resolves_unsupported_transitive_patches() -> TestResult {
    assert_resolved_by_cargo(&[
        case("changed patch version", NONE, |p| {
            p.patch_transitive_helper()?;
            p.replace("fork/Cargo.toml", "1.0.1", "1.0.2")
        }),
        case("new axum requirement in a patch", None, |p| {
            p.patch_transitive_helper()?;
            p.append("fork/Cargo.toml", "[dependencies]\naxum = '=0.8.8'\n")
        }),
        case("new dependency in a patch", NONE, |p| {
            p.patch_transitive_helper()?;
            p.append("fork/Cargo.toml", "[dependencies]\ntokio = '1'\n")
        }),
        case("changed requirement in a patch", None, |p| {
            p.patch_transitive_helper()?;
            p.append("fork/Cargo.toml", "[dependencies]\ntokio = '1'\n")?;
            p.lock()?;
            p.replace("fork/Cargo.toml", "tokio = '1'", "tokio = '=1.99.0'")
        }),
        case("wrong patch package", None, |p| {
            p.patch_transitive_helper()?;
            p.replace("fork/Cargo.toml", "'helper'", "'other'")
        }),
        case("missing patch manifest", None, |p| {
            p.patch_transitive_helper()?;
            Ok(fs::remove_file(p.path("fork/Cargo.toml"))?)
        }),
        case("renamed patch", NONE, |p| {
            p.patch_transitive_helper()?;
            p.replace(
                "ws/Cargo.toml",
                "helper = {",
                "alias = { package = 'helper',",
            )
        }),
        case("patch with a version requirement", NONE, |p| {
            p.patch_transitive_helper()?;
            p.replace("ws/Cargo.toml", "helper = {", "helper = { version = '1',")
        }),
        case("patch used by a member under an alias", NONE, |p| {
            p.patch_transitive_helper()?;
            p.append(
                "ws/alpha/Cargo.toml",
                "other = { package = 'helper', version = '1' }\n",
            )?;
            p.lock()
        }),
        case("unreferenced local patch", NONE, |p| {
            p.patch_transitive_helper()?;
            p.replace("ws/Cargo.lock", " \"helper\",\n", "")
        }),
        case("ambiguous patch name", NONE, |p| {
            p.patch_transitive_helper()?;
            p.append(
                "ws/Cargo.lock",
                "\n[[package]]\nname = 'helper'\nversion = '1.0.0'\n\
             source = 'registry+https://github.com/rust-lang/crates.io-index'\n",
            )
        }),
        case("unrelated local package beside patch", NONE, |p| {
            p.patch_transitive_helper()?;
            p.append(
                "ws/Cargo.lock",
                "\n[[package]]\nname = 'extra'\nversion = '1.0.0'\n",
            )
        }),
        case("no patch library", None, |p| {
            p.patch_transitive_helper()?;
            Ok(fs::remove_file(p.path("fork/src/lib.rs"))?)
        }),
        case("disabled patch library", None, |p| {
            p.patch_transitive_helper()?;
            p.append("fork/Cargo.toml", "autolib = false\n")
        }),
        case("unknown dependency in patch features", None, |p| {
            p.patch_transitive_helper()?;
            p.append("fork/Cargo.toml", "[features]\ndefault = ['dep:missing']\n")
        }),
        case("malformed patch features", None, |p| {
            p.patch_transitive_helper()?;
            p.append("fork/Cargo.toml", "[features]\ndefault = 'invalid'\n")
        }),
    ])
}

#[test]
fn cargo_rejects_invalid_dependency_feature_references() -> TestResult {
    let fork = Project::new()?;
    fork.patch_transitive_helper()?;
    fork.append("fork/Cargo.toml", "[dependencies]\ntokio = '1'\n")?;
    fork.lock()?;
    let lock = fork.lockfile()?;
    let cases = [
        (true, "default = ['tokio']\nother = ['dep:tokio']"),
        (false, "other = ['dep:tokio']"),
        (false, "other = ['tokio']"),
        (false, "other = ['tokio?/rt']"),
    ];
    check_cases(
        &cases,
        |(_, features)| features.to_string(),
        |(optional, features), name| {
            let project = Project::new()?;
            project.patch_transitive_helper()?;
            project.write("ws/Cargo.lock", &lock)?;
            project.append(
                "fork/Cargo.toml",
                &format!(
                    "[dependencies]\n\
                     tokio = {{ version = '1', optional = {optional} }}\n[features]\n{features}\n"
                ),
            )?;
            let flags = ["--offline"];
            assert_cargo_error(&project, &project.check(&flags)?, &flags, name)
        },
    )
}
