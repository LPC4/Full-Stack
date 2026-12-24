//! `fsc fmt`: format HLL and assembly sources in place, or check them.

use crate::CliError;
use source_fmt::{Language, format_source};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Build output, and parser fixtures whose exact text is under test.
const SKIPPED_DIRS: &[&str] = &[
    "target",
    "out",
    "dist",
    "results",
    "node_modules",
    "fixtures",
];

pub(crate) fn run(inputs: &[String], check: bool) -> Result<ExitCode, CliError> {
    let mut files = Vec::new();
    if inputs.is_empty() {
        collect_sources(Path::new("."), &mut files)?;
    }
    for input in inputs {
        let path = PathBuf::from(input);
        if path.is_dir() {
            collect_sources(&path, &mut files)?;
        } else {
            files.push(path);
        }
    }

    let mut changed = 0usize;
    let mut failed = 0usize;
    for path in &files {
        let language = language_of(path).ok_or_else(|| {
            CliError::Usage(format!("`{}` is not a .hll or .s file", path.display()))
        })?;
        let source = fs::read_to_string(path)?;
        match format_source(language, &source) {
            Ok(formatted) if formatted == source => {}
            Ok(formatted) => {
                changed += 1;
                if check {
                    println!("would format {}", path.display());
                } else {
                    fs::write(path, formatted)?;
                    println!("formatted {}", path.display());
                }
            }
            Err(error) => {
                failed += 1;
                eprintln!("fsc: {}: {error}", path.display());
            }
        }
    }

    let verb = if check {
        "need formatting"
    } else {
        "formatted"
    };
    eprintln!("fsc: {changed} of {} files {verb}", files.len());
    let clean = failed == 0 && !(check && changed > 0);
    Ok(if clean {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn language_of(path: &Path) -> Option<Language> {
    Language::from_extension(path.extension()?.to_str()?)
}

fn collect_sources(dir: &Path, files: &mut Vec<PathBuf>) -> Result<(), CliError> {
    let mut entries: Vec<fs::DirEntry> = fs::read_dir(dir)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with('.') && !SKIPPED_DIRS.contains(&name.as_ref()) {
                collect_sources(&path, files)?;
            }
        } else if file_type.is_file() && language_of(&path).is_some() && !is_compiler_output(&path)
        {
            files.push(path);
        }
    }
    Ok(())
}

// A `.s` next to the `.hll` it was compiled from is generated, usually a golden snapshot.
fn is_compiler_output(path: &Path) -> bool {
    language_of(path) == Some(Language::Assembly) && path.with_extension("hll").exists()
}
