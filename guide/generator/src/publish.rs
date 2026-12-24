use std::path::{Path, PathBuf};

const OWNED: [&str; 6] = [
    "guide",
    "_source",
    "index.html",
    "sw.js",
    "favicon.ico",
    "apple-touch-icon.png",
];

pub struct StagedSite {
    pub root: PathBuf,
}

impl StagedSite {
    pub fn new(output: &Path) -> Result<Self, String> {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_nanos();
        let root = output.join(format!(".guide-build-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&root)
            .map_err(|error| format!("create staging directory: {error}"))?;
        Ok(Self { root })
    }

    pub fn publish(&self, output: &Path) -> Result<(), String> {
        for name in OWNED {
            if !self.root.join(name).exists() {
                return Err(format!("staged site is missing {name}"));
            }
        }
        let mut backed_up = Vec::new();
        let mut installed = Vec::new();
        let result = (|| -> std::io::Result<()> {
            for name in OWNED {
                match std::fs::symlink_metadata(output.join(name)) {
                    Ok(_) => {
                        std::fs::rename(output.join(name), self.root.join(format!("old-{name}")))?;
                        backed_up.push(name);
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            for name in OWNED {
                std::fs::rename(self.root.join(name), output.join(name))?;
                installed.push(name);
            }
            Ok(())
        })();
        if let Err(error) = result {
            for name in installed.into_iter().rev() {
                std::fs::rename(output.join(name), self.root.join(name)).map_err(|restore| {
                    format!(
                        "publish failed: {error}; rollback failed: {restore}; backup: {}",
                        self.root.display()
                    )
                })?;
            }
            for name in backed_up.into_iter().rev() {
                std::fs::rename(self.root.join(format!("old-{name}")), output.join(name)).map_err(
                    |restore| {
                        format!(
                            "publish failed: {error}; rollback failed: {restore}; backup: {}",
                            self.root.display()
                        )
                    },
                )?;
            }
            return Err(format!("publish failed: {error}"));
        }
        std::fs::remove_dir_all(&self.root)
            .map_err(|error| format!("site published but staging cleanup failed: {error}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_build_preserves_last_good_site_and_complete_build_replaces_it() {
        let parent = std::env::temp_dir().join(format!("guide-staged-test-{}", std::process::id()));
        let stage = StagedSite::new(&parent).expect("stage");
        for name in ["guide", "_source"] {
            std::fs::create_dir_all(parent.join(name)).expect("old directory");
            std::fs::write(parent.join(name).join("index"), "old").expect("old file");
        }
        assert!(stage.publish(&parent).is_err());
        assert_eq!(
            std::fs::read_to_string(parent.join("guide/index")).expect("old site"),
            "old"
        );
        for name in ["guide", "_source"] {
            std::fs::create_dir_all(stage.root.join(name)).expect("new directory");
            std::fs::write(stage.root.join(name).join("index"), "new").expect("new file");
        }
        for name in ["index.html", "sw.js", "favicon.ico", "apple-touch-icon.png"] {
            std::fs::write(stage.root.join(name), "icon").expect("icon");
        }
        stage.publish(&parent).expect("publish");
        assert_eq!(
            std::fs::read_to_string(parent.join("guide/index")).expect("new site"),
            "new"
        );
        assert_eq!(
            std::fs::read_to_string(parent.join("_source/index")).expect("new sources"),
            "new"
        );
        std::fs::remove_dir_all(parent).expect("cleanup");
    }
}
