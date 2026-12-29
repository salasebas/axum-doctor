use camino::Utf8Path;
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::{DoctorError, DoctorResult};

pub(crate) struct PathFilter {
    include: Gitignore,
    exclude: Gitignore,
}

impl PathFilter {
    pub(crate) fn new(
        include_root: &Utf8Path,
        workspace_root: &Utf8Path,
        include: &[String],
        exclude: &[String],
    ) -> DoctorResult<Self> {
        Ok(Self {
            include: build_matcher(include_root, include, "include")?,
            exclude: build_matcher(workspace_root, exclude, "exclude")?,
        })
    }

    pub(crate) fn should_scan(&self, path: &Utf8Path) -> bool {
        self.include.matched(path, false).is_ignore()
            && !self.exclude.matched(path, false).is_ignore()
    }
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
}
