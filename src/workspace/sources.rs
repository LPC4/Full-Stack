use crate::build::{BuildManifest, BuildSource};
use crate::compilation_pipeline::{CompilerDatabase, bundled_module_path, bundled_module_source};
use crate::workspace::VPath;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Resolve the manifest's imports from the workspace first, then from the bundled sources.
///
/// Every reachable file is read once up front, so one build never mixes two versions of it.
pub fn use_workspace_sources(
    manifest: &mut BuildManifest,
    database: &CompilerDatabase,
    read: impl Fn(&VPath) -> Option<String>,
) {
    let BuildSource::Inline {
        source,
        source_path: Some(path),
        ..
    } = &manifest.root
    else {
        return;
    };
    let Ok(root) = VPath::parse(&path.to_string_lossy()) else {
        return;
    };
    let files = Rc::new(reachable_files(root, source.clone(), database, read));
    if manifest.module_resolver.is_none() {
        let modules = Rc::clone(&files);
        manifest.module_resolver = Some(Rc::new(move |name| {
            registry_path(name)
                .and_then(|path| modules.get(path.as_str()).cloned())
                .or_else(|| bundled_module_source(name).map(str::to_owned))
        }));
    }
    manifest.source_files = Some(Rc::new(move |path| files.get(path).cloned()));
}

// Bundled files are followed too: one may import a file the workspace overrides.
fn reachable_files(
    root: VPath,
    source: String,
    database: &CompilerDatabase,
    read: impl Fn(&VPath) -> Option<String>,
) -> HashMap<String, String> {
    let mut files = HashMap::new();
    let mut seen = HashSet::from([root.clone()]);
    let mut pending = vec![(root, source)];
    while let Some((path, source)) = pending.pop() {
        // The compiler reports syntax errors with their location.
        let Ok(module) = database.parsed_module(&source) else {
            continue;
        };
        for (_, import) in module.module_imports() {
            let target = if import.starts_with('.') || import.starts_with('/') {
                path.parent()
                    .and_then(|directory| directory.join(&import).ok())
            } else {
                registry_path(&import)
            };
            let Some(target) = target.filter(|target| seen.insert(target.clone())) else {
                continue;
            };
            if let Some(source) = read(&target) {
                files.insert(target.as_str().to_owned(), source.clone());
                pending.push((target, source));
            } else if let Some(source) = crate::userspace::source_by_path(target.as_str())
                .or_else(|| bundled_module_source(&import))
            {
                pending.push((target, source.to_owned()));
            }
        }
    }
    files
}

fn registry_path(name: &str) -> Option<VPath> {
    match bundled_module_path(name) {
        Some(path) => VPath::parse(path).ok(),
        None => VPath::parse(&format!("crates/os-runtime/{name}")).ok(),
    }
}
