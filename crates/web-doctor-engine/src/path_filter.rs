use std::path::{Path, PathBuf};

use camino::Utf8Path;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::config::{DoctorConfig, IncludeBase};
use crate::model::PackageInfo;
use crate::{DoctorError, DoctorResult};

pub(crate) struct PathFilter {
    include: Gitignore,
    include_dirs: Vec<PathBuf>,
    exclude: Gitignore,
}

impl PathFilter {
    pub(crate) fn for_package(
        package: &PackageInfo,
        config: &DoctorConfig,
        include_base: IncludeBase,
    ) -> DoctorResult<Self> {
        let include_root = match include_base {
            IncludeBase::Package => &package.package_root,
            IncludeBase::Workspace => &config.origin.workspace_root,
        };
        Self::new(
            include_root,
            &config.origin.workspace_root,
            &config.paths.include,
            &config.paths.exclude,
        )
    }

    fn new(
        include_root: &Utf8Path,
        workspace_root: &Utf8Path,
        include: &[String],
        exclude: &[String],
    ) -> DoctorResult<Self> {
        Ok(Self {
            include: build_matcher(include_root, include, "include")?,
            include_dirs: include
                .iter()
                .map(|glob| literal_dir_prefix(glob))
                .collect(),
            exclude: build_matcher(workspace_root, exclude, "exclude")?,
        })
    }

    pub(crate) fn should_scan(&self, path: &Utf8Path) -> bool {
        self.include.matched(path, false).is_ignore()
            && !self.exclude.matched(path, false).is_ignore()
    }

    pub(crate) fn may_scan_below(&self, dir: &Path) -> bool {
        let Ok(dir) = dir.strip_prefix(self.include.path()) else {
            return true;
        };
        self.include_dirs
            .iter()
            .any(|include_dir| dir.starts_with(include_dir) || include_dir.starts_with(dir))
    }
}

fn literal_dir_prefix(glob: &str) -> PathBuf {
    let dir = glob.rsplit_once('/').map_or("", |(dir, _)| dir);
    let is_literal = |name: &&str| !name.contains(['*', '?', '[', '{', '\\']);
    dir.split('/').take_while(is_literal).collect()
}

fn build_matcher(root: &Utf8Path, patterns: &[String], kind: &str) -> DoctorResult<Gitignore> {
    let mut builder = GitignoreBuilder::new(root.as_std_path());
    for pattern in patterns {
        builder
            .add_line(None, pattern)
            .map_err(|source| DoctorError::Config {
                message: format!("invalid {kind} path glob `{pattern}`"),
                source: Some(source.to_string()),
            })?;
    }
    builder.build().map_err(|source| DoctorError::Config {
        message: format!("failed to build {kind} path matcher"),
        source: Some(source.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::*;

    #[test]
    fn includes_before_excludes() -> Result<(), Box<dyn std::error::Error>> {
        let filter = PathFilter::new(
            Utf8Path::new("/workspace"),
            Utf8Path::new("/workspace"),
            &["src/**/*.rs".to_string()],
            &["src/generated/**".to_string()],
        )?;

        assert!(filter.should_scan(Utf8Path::new("/workspace/src/lib.rs")));
        assert!(!filter.should_scan(Utf8Path::new("/workspace/tests/lib.rs")));
        assert!(!filter.should_scan(Utf8Path::new("/workspace/src/generated/secret.rs")));
        Ok(())
    }

    #[test]
    fn excludes_do_not_match_by_substring() -> Result<(), Box<dyn std::error::Error>> {
        let filter = PathFilter::new(
            Utf8Path::new("/workspace"),
            Utf8Path::new("/workspace"),
            &["src/**/*.rs".to_string()],
            &["generated/**".to_string()],
        )?;

        assert!(filter.should_scan(Utf8Path::new("/workspace/src/generated_token.rs")));
        assert!(!filter.should_scan(Utf8Path::new("/workspace/generated/secret.rs")));
        Ok(())
    }

    #[test]
    fn keeps_only_directories_on_the_way_to_or_below_an_include(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let filter = PathFilter::new(
            Utf8Path::new("/workspace"),
            Utf8Path::new("/workspace"),
            &["src/**/*.rs".to_string(), "crates/api/*/*.rs".to_string()],
            &[],
        )?;

        let is_kept = |dir: &str| filter.may_scan_below(&Path::new("/workspace").join(dir));
        for dir in [
            "",
            "src",
            "src/a/b",
            "crates",
            "crates/api",
            "crates/api/a",
            "/elsewhere",
        ] {
            assert!(is_kept(dir), "{dir}");
        }
        for dir in ["target", "src2", "a/src", "crates/web", "crates/api2"] {
            assert!(!is_kept(dir), "{dir}");
        }
        Ok(())
    }

    #[test]
    fn every_directory_above_a_scanned_file_is_kept() -> Result<(), Box<dyn std::error::Error>> {
        const GLOBS: [&str; 19] = [
            "src/**/*.rs",
            "/src/**",
            "src/a/*.rs",
            "src/a.rs",
            "src/a.rs  ",
            "/a.rs",
            "a.rs",
            "*.rs",
            "**",
            "**/a.rs",
            "**/src/**/*.rs",
            "*/a/*.rs",
            "a/*/src/*.rs",
            "s?c/*.rs",
            "[as]/*.rs",
            "{a,src}/*.rs",
            "a/{a/src,src}/*.rs",
            "\\src/*.rs",
            "a/\\src/*.rs",
        ];

        let mut dirs = vec![Utf8PathBuf::from("/w")];
        let mut deepest = dirs.clone();
        for _ in 0..3 {
            deepest = deepest
                .iter()
                .flat_map(|dir| ["a", "src"].map(|name| dir.join(name)))
                .collect();
            dirs.extend_from_slice(&deepest);
        }

        for glob in GLOBS {
            let filter = PathFilter::new("/w".into(), "/w".into(), &[glob.to_string()], &[])?;
            let mut scanned = 0;
            for file in dirs.iter().map(|dir| dir.join("a.rs")) {
                if filter.should_scan(&file) {
                    scanned += 1;
                    for dir in file.ancestors().skip(1) {
                        assert!(
                            filter.may_scan_below(dir.as_std_path()),
                            "{glob:?} scans {file} but skips {dir}"
                        );
                    }
                }
            }
            assert!(scanned > 0, "{glob:?} scans no file");
        }
        Ok(())
    }
}
