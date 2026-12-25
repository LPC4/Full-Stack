//! Static site generator for the Full-Stack Guide.

#![allow(
    clippy::print_stdout,
    reason = "CLI binary reports what it built on stdout"
)]
#![allow(clippy::print_stderr, reason = "CLI binary reports failures on stderr")]

mod code;
mod config;
mod freshness;
mod include;
mod page;
mod publish;
mod render;
mod repository;
mod sandbox;
mod serve;
mod split;

use config::Config;
use split::{Level, Page};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

// The header, palette and faces the Guide has in common with the IDE.
const SHARED_THEME_FILES: [&str; 7] = [
    "theme/github-dark.css",
    "theme/header.css",
    "assets/fonts/IBMPlexSans-Regular.woff2",
    "assets/fonts/IBMPlexSans-Italic.woff2",
    "assets/fonts/IBMPlexSans-SemiBold.woff2",
    "assets/fonts/IBMPlexMono-Regular.woff2",
    "assets/fonts/IBMPlexMono-SemiBold.woff2",
];

const USAGE: &str = "usage: full_stack_guide <build|serve> [--root DIR] [--out DIR] [--port N]\n\
                     \x20      [--no-sandbox] [--rebuild-sandbox] [--include-worktree]";

struct Args {
    root: PathBuf,
    out: PathBuf,
    serve: bool,
    port: u16,
    sandbox: bool,
    rebuild_sandbox: bool,
    include_worktree: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut root = PathBuf::from(".");
    let mut out = None;
    let mut serve = false;
    let mut port = 8000;
    let mut sandbox = true;
    let mut rebuild_sandbox = false;
    let mut include_worktree = false;
    let mut argv = std::env::args().skip(1);

    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "build" => {}
            "serve" => serve = true,
            "--root" => root = argv.next().ok_or("--root needs a path")?.into(),
            "--out" => out = Some(PathBuf::from(argv.next().ok_or("--out needs a path")?)),
            "--port" => {
                let value = argv.next().ok_or("--port needs a number")?;
                port = value
                    .parse()
                    .map_err(|e| format!("bad port `{value}`: {e}"))?;
            }
            "--no-sandbox" => sandbox = false,
            "--rebuild-sandbox" => rebuild_sandbox = true,
            "--include-worktree" => include_worktree = true,
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let out = out.unwrap_or_else(|| root.join("out"));
    Ok(Args {
        root,
        out,
        serve,
        port,
        sandbox,
        rebuild_sandbox,
        include_worktree,
    })
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<usize> {
    if !from.is_dir() {
        return Ok(0);
    }
    std::fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        let target = to.join(entry.file_name());
        if source.is_dir() {
            copied += copy_dir(&source, &target)?;
        } else {
            std::fs::copy(&source, &target)?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn copy_figures(from: &Path, to: &Path) -> std::io::Result<usize> {
    std::fs::create_dir_all(to)?;
    let mut copied = 0;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let source = entry.path();
        if source.is_file()
            && matches!(
                source.extension().and_then(|ext| ext.to_str()),
                Some("svg" | "png")
            )
        {
            std::fs::copy(&source, to.join(entry.file_name()))?;
            copied += 1;
        }
    }
    Ok(copied)
}

fn publish_theme(root: &Path, out: &Path) -> Result<usize, String> {
    let copied =
        copy_dir(&root.join("theme"), out).map_err(|e| format!("cannot copy theme: {e}"))?;
    for shared in SHARED_THEME_FILES {
        let source = root.join("..").join(shared);
        let name = source.file_name().unwrap_or_default();
        std::fs::copy(&source, out.join(name))
            .map_err(|e| format!("cannot copy {}: {e}", source.display()))?;
    }
    Ok(copied + SHARED_THEME_FILES.len())
}

// The Guide and the IDE are siblings; the root only forwards to one of them.
fn publish_root(output: &Path) -> Result<(), String> {
    for (name, body) in [
        ("index.html", include_str!("site/index.html")),
        ("sw.js", include_str!("site/sw.js")),
    ] {
        std::fs::write(output.join(name), body).map_err(|e| format!("cannot write {name}: {e}"))?;
    }
    Ok(())
}

fn publish_icons(repo_root: &Path, output: &Path) -> Result<(), String> {
    let app_icon = repo_root.join("assets/icon/icon.png");
    for name in ["favicon.ico", "apple-touch-icon.png"] {
        std::fs::copy(&app_icon, output.join(name))
            .map_err(|e| format!("cannot publish {name}: {e}"))?;
    }
    Ok(())
}

// Records resolved slugs so URL churn shows up in review rather than silently.
fn write_summary(root: &Path, pages: &[Page]) -> std::io::Result<()> {
    let mut out = String::from("# Generated by `full_stack_guide build`. Do not edit.\n\n");
    for page in pages {
        let kind = match page.level {
            Level::Index => "index",
            Level::Chapter => "chapter",
            Level::Section => "section",
        };
        out.push_str(&format!(
            "[[page]]\nkind = \"{kind}\"\nslug = \"{}\"\ntitle = \"{}\"\n\n",
            page.route.slug(),
            page.title.replace('"', "\\\"")
        ));
    }
    std::fs::write(root.join("src/SUMMARY.toml"), out)
}

fn build_preview_ide(repo_root: &Path, site: &Path) -> Result<(), String> {
    let output = &site.join("ide");
    let marker = output.join(".full-stack-guide-preview.stamp");
    let bundle = output.join("full_stack_bg.wasm");
    let sources = [
        repo_root.join("src"),
        repo_root.join("crates"),
        repo_root.join("programs"),
        repo_root.join("assets"),
        repo_root.join("theme"),
        repo_root.join(".cargo/config.toml"),
        repo_root.join("build.rs"),
        repo_root.join("Cargo.lock"),
        repo_root.join("Cargo.toml"),
        repo_root.join("index.html"),
        repo_root.join("rust-toolchain"),
        repo_root.join("Trunk.toml"),
    ];
    if output.join("index.html").is_file()
        && output.join("full_stack.js").is_file()
        && !freshness::is_stale(&marker, &bundle, &sources)
    {
        println!("browser IDE unchanged; reusing the existing Trunk build");
        return Ok(());
    }

    println!("building browser IDE with Trunk...");
    let status = Command::new("trunk")
        .args(["build", "--release", "--public-url", "/ide/", "--dist"])
        .arg(output)
        .current_dir(repo_root)
        .status()
        .map_err(|e| format!("cannot run Trunk for the preview IDE: {e}"))?;
    if !status.success() {
        return Err(format!("Trunk failed to build the preview IDE ({status})"));
    }
    freshness::mark(&marker).map_err(|e| format!("cannot record the preview IDE build: {e}"))?;
    Ok(())
}

fn prepare_output(args: &Args, repo_root: &Path) -> Result<PathBuf, String> {
    let output = if args.out.is_absolute() {
        args.out.clone()
    } else {
        std::env::current_dir()
            .map_err(|e| format!("cannot resolve output directory: {e}"))?
            .join(&args.out)
    };
    if args.serve {
        build_preview_ide(repo_root, &output)?;
    }
    Ok(output)
}

fn load_pages(root: &Path, repo_root: &Path, config: &Config) -> Result<Vec<Page>, String> {
    let mut authored_parts = Vec::new();
    for part in &config.parts {
        let source = root.join(&part.source);
        let markdown = std::fs::read_to_string(&source)
            .map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        let markdown = include::expand(&markdown, repo_root)
            .map_err(|e| format!("cannot expand {}: {e}", source.display()))?;
        authored_parts.push((part.title.as_str(), markdown));
    }
    Ok(split::split_parts(
        authored_parts
            .iter()
            .map(|(title, markdown)| (*title, markdown.as_str())),
    ))
}

fn run() -> Result<(), String> {
    let args = parse_args()?;
    let root = &args.root;
    let config = Config::load(&root.join("guide.toml"))?;
    let figures = root.join("figures");
    let absolute_root = root
        .canonicalize()
        .map_err(|e| format!("cannot resolve Guide root {}: {e}", root.display()))?;
    let repo_root = absolute_root
        .parent()
        .ok_or_else(|| format!("Guide root {} has no repository parent", root.display()))?;
    let output = prepare_output(&args, repo_root)?;
    let no_toolchain = if args.sandbox {
        matches!(
            sandbox::ensure(root, args.rebuild_sandbox)?,
            sandbox::Outcome::NoToolchain
        )
    } else {
        false
    };

    let pages = load_pages(root, repo_root, &config)?;
    if pages.is_empty() {
        return Err("no pages were produced".into());
    }
    write_summary(root, &pages).map_err(|e| format!("cannot write SUMMARY.toml: {e}"))?;
    let catalog = repository::Catalog::discover(repo_root, args.include_worktree)?;

    let staging = publish::StagedSite::new(&output)?;
    let guide_out = staging.root.join("guide");
    let source_out = staging.root.join("_source");

    let mut missing_figures = Vec::new();
    let chapters = render::illustrated_chapters(&pages);
    if !chapters.is_empty() {
        for name in ["stack_sheet.svg", "stack_sheet_active.svg"] {
            check_figure(name, &figures, &mut missing_figures);
        }
    }
    let mut lessons = std::collections::BTreeMap::new();
    for (index, current) in pages.iter().enumerate() {
        let chapter_map = render::chapter_map(&chapters, current);
        let context = render::Context {
            chapter_map: chapter_map.as_deref(),
            path_to_guide_root: &current.route.path_to_guide_root(),
            path_to_site_root: &current.route.path_to_site_root(),
            page: &lesson_path(&current.route.slug()),
            figures: &figures,
            repository: &catalog,
            repository_url: config.repo_url.as_deref(),
        };
        let rendered = render::render(&current.body, &context)
            .map_err(|e| format!("{}: {e}", current.route.canonical_url()))?;
        let html = page::build(&config, &pages, index, &rendered);
        for link in rendered.ide_links {
            lessons.entry(link.file).or_insert(link.lesson);
        }

        let target = guide_out.join(current.route.output_path());
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        std::fs::write(&target, html)
            .map_err(|e| format!("cannot write {}: {e}", target.display()))?;

        collect_missing_figures(&current.body, &figures, &mut missing_figures);
    }

    write_lesson_index(&guide_out, &lessons)?;
    let theme = publish_theme(root, &guide_out.join("theme"))?;
    // Absent when wasm-pack is unavailable or the sandbox was skipped, which is fine.
    let sandbox_files = copy_dir(&root.join("wasm/pkg"), &guide_out.join("sandbox"))
        .map_err(|e| format!("cannot copy sandbox: {e}"))?;
    let figure_files = copy_figures(&figures, &guide_out.join("figures"))
        .map_err(|e| format!("cannot copy figures: {e}"))?;
    let source_files = catalog.publish(&source_out)?;
    publish_root(&staging.root)?;
    publish_icons(repo_root, &staging.root)?;

    if !missing_figures.is_empty() {
        missing_figures.sort();
        missing_figures.dedup();
        return Err(format!(
            "referenced figures are missing from {}: {}",
            figures.display(),
            missing_figures.join(", ")
        ));
    }

    staging.publish(&output)?;
    let sections = pages.iter().filter(|p| p.level == Level::Section).count();
    println!(
        "{} pages ({sections} sections), {theme} theme files, {figure_files} figures, \
         {sandbox_files} sandbox files, {source_files} repository files -> {}",
        pages.len(),
        output.join("guide").display()
    );
    if sandbox_files == 0 {
        let why = if no_toolchain {
            "wasm-pack is not on PATH; `cargo install wasm-pack` to enable Run buttons"
        } else {
            "no sandbox bundle; Run buttons will be inert"
        };
        println!("note: {why}");
    }

    if args.serve {
        serve::serve(&output, args.port)?;
    }
    Ok(())
}

// guide.js reads this to turn `guide/?file=` into the lesson that opens the file.
fn write_lesson_index(
    guide_out: &Path,
    lessons: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let index = serde_json::to_string(lessons)
        .map_err(|e| format!("cannot encode the lesson index: {e}"))?;
    std::fs::write(guide_out.join("lessons.json"), index)
        .map_err(|e| format!("cannot write lessons.json: {e}"))
}

// A page's address below the Guide root; the root itself is empty.
fn lesson_path(slug: &str) -> String {
    if slug.is_empty() {
        String::new()
    } else {
        format!("{slug}/")
    }
}

// A broken figure reference should fail the build, not ship a broken image.
fn collect_missing_figures(markdown: &str, figures: &Path, missing: &mut Vec<String>) {
    for (path, _) in render::images(markdown) {
        if let Some(name) = path.strip_prefix("figures/") {
            check_figure(name, figures, missing);
        }
    }
}

fn check_figure(name: &str, figures: &Path, missing: &mut Vec<String>) {
    if !figures.join(name).is_file() {
        missing.push(name.to_owned());
    }
    if let Some(stem) = name.strip_suffix(".svg") {
        let dark = format!("{stem}.dark.svg");
        if !figures.join(&dark).is_file() {
            missing.push(dark);
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("full_stack_guide: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publishing_copies_images_and_requires_complete_referenced_pairs() {
        let root = std::env::temp_dir().join(format!("guide-publish-{}", std::process::id()));
        let source = root.join("figures");
        let output = root.join("published");
        std::fs::create_dir_all(source.join("source")).expect("fixture");
        for name in [
            "diagram.svg",
            "logo.png",
            "figures.toml",
            "source/diagram.tex",
        ] {
            std::fs::write(source.join(name), "fixture").expect("write");
        }
        assert_eq!(copy_figures(&source, &output).expect("publish"), 2);
        assert!(!output.join("source").exists());
        assert!(!output.join("figures.toml").exists());
        let mut missing = Vec::new();
        collect_missing_figures("![diagram](figures/diagram.svg)", &source, &mut missing);
        assert_eq!(missing, ["diagram.dark.svg"]);
        std::fs::write(source.join("diagram.dark.svg"), "fixture").expect("dark");
        missing.clear();
        collect_missing_figures(
            "![diagram](figures/diagram.svg)\n![identity](figures/logo.png)",
            &source,
            &mut missing,
        );
        assert!(missing.is_empty());
        std::fs::remove_dir_all(root).expect("cleanup");
    }
}
