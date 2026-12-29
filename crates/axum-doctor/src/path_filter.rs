use camino::{Utf8Path, Utf8PathBuf};
use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::{DoctorError, DoctorResult};

pub(crate) struct PathFilter {
    workspace_root: Utf8PathBuf,
    include: Gitignore,
    exclude: Gitignore,
}

impl PathFilter {
    pub(crate) fn new(
        workspace_root: &Utf8Path,
        include: &[String],
        exclude: &[String],
    ) -> DoctorResult<Self> {
        Ok(Self {
            workspace_root: workspace_root.to_path_buf(),
            include: build_matcher(workspace_root, include, "include")?,
            exclude: build_matcher(workspace_root, exclude, "exclude")?,
        })
    }

    pub(crate) fn should_scan(&self, path: &Utf8Path) -> bool {
        let relative_path = self.workspace_relative(path);
        if !self
            .include
            .matched(relative_path.as_std_path(), false)
            .is_ignore()
        {
            return false;
        }
        !self
            .exclude
            .matched(relative_path.as_std_path(), false)
            .is_ignore()
    }

    fn workspace_relative<'a>(&self, path: &'a Utf8Path) -> &'a Utf8Path {
        path.strip_prefix(&self.workspace_root).unwrap_or(path)
    }
}

fn build_matcher(
    workspace_root: &Utf8Path,
    patterns: &[String],
    kind: &str,
) -> DoctorResult<Gitignore> {
    let mut builder = GitignoreBuilder::new(workspace_root.as_std_path());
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
            &["src/**/*.rs".to_string()],
            &["generated/**".to_string()],
        )?;

        assert!(filter.should_scan(Utf8Path::new("/workspace/src/generated_token.rs")));
        assert!(!filter.should_scan(Utf8Path::new("/workspace/generated/secret.rs")));
        Ok(())
    }
}
