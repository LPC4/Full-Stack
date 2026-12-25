use crate::build::{BuildArtifacts, BuildExecutor, BuildManifest, BuildSource};
use crate::compilation_pipeline::{
    CompilationPipeline, CompilerDatabase, FsEntry, TargetMode, assembled_to_elf_file,
    build_fs_image,
};
use crate::runconfig::{BuildRef, RunConfig};
use crate::userspace::{self, UserProgram};
use crate::workspace::{
    EntryKind, VPath, WorkspaceFs, WorkspaceManifestDiagnostic, load_build_manifest,
    use_workspace_sources,
};
use asm_to_binary::AssembledOutput;
use asm_to_binary::assembler::link_layout::LinkLayout;
use std::collections::BTreeSet;
use std::hash::{Hash as _, Hasher};
use std::io;
use std::path::PathBuf;

pub struct SessionEngine<'a> {
    fs: &'a dyn WorkspaceFs,
    artifact_root: Option<PathBuf>,
    database: CompilerDatabase,
}

#[derive(Debug)]
pub enum SessionEngineError {
    Io(io::Error),
    Utf8(std::string::FromUtf8Error),
    Manifest(Vec<WorkspaceManifestDiagnostic>),
    Build(crate::build::BuildError),
}

impl std::fmt::Display for SessionEngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Utf8(err) => write!(f, "source is not valid UTF-8: {err}"),
            Self::Manifest(diags) => {
                let joined = diags
                    .iter()
                    .map(|d| d.message.as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                write!(f, "manifest error:\n{joined}")
            }
            Self::Build(err) => write!(f, "{err}"),
        }
    }
}

#[derive(Clone)]
pub struct BuildOutcome {
    pub config_name: String,
    pub manifest_name: String,
    pub target: TargetMode,
    pub root: String,
    pub entry: String,
    pub link_layout: LinkLayout,
    pub artifacts: BuildArtifacts,
    pub latency: Option<virtual_machine::bus::MemoryLatencyConfig>,
    pub artifact_dir: Option<PathBuf>,
}

pub struct HostedRunOutcome {
    pub build: BuildOutcome,
    pub vm: crate::session::vm::VmExecutionResult,
}

pub struct KernelBootOutcome {
    pub build: BuildOutcome,
    pub init: AssembledOutput,
    pub fs_image: Vec<u8>,
    pub fs_entries: Vec<OwnedFsEntry>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OwnedFsEntry {
    Dir { path: String },
    File { path: String, data: Vec<u8> },
}

impl<'a> SessionEngine<'a> {
    pub fn new(fs: &'a dyn WorkspaceFs) -> Self {
        Self {
            fs,
            artifact_root: None,
            database: CompilerDatabase::new(),
        }
    }

    /// Share compiled units with other builds instead of starting from an empty database.
    pub fn with_database(mut self, database: &CompilerDatabase) -> Self {
        self.database = database.clone();
        self
    }

    /// Emit build artifacts (`.ir`/`.s`/`.elf`) under `root` when building.
    pub fn with_artifact_root(mut self, root: Option<PathBuf>) -> Self {
        self.artifact_root = root;
        self
    }

    pub fn build_config(&self, config: &RunConfig) -> Result<BuildOutcome, SessionEngineError> {
        let mut manifest = self.manifest_for_config(config)?;
        let artifact_dir = self.apply_artifact_root(&mut manifest);
        let plan = BuildExecutor::plan(&manifest);
        let latency = manifest.latency;
        let pipeline =
            CompilationPipeline::from_config(crate::compilation_pipeline::PipelineConfig {
                target_mode: manifest.target,
                entry_point: manifest.entry.clone(),
                link_layout: manifest.link_layout.clone(),
                ..Default::default()
            });
        let entry = pipeline.effective_entry_point().to_owned();
        let link_layout = pipeline.effective_link_layout();
        let artifacts = BuildExecutor::build_with(&manifest, &self.database)
            .map_err(SessionEngineError::Build)?;
        Ok(BuildOutcome {
            config_name: config.name.clone(),
            manifest_name: plan.name,
            target: plan.target,
            root: plan.root,
            entry,
            link_layout,
            artifacts,
            latency,
            artifact_dir,
        })
    }

    // A manifest that pins its own artifact root wins over an engine override.
    fn apply_artifact_root(&self, manifest: &mut BuildManifest) -> Option<PathBuf> {
        if let Some(existing) = &manifest.artifact_root {
            return manifest.write_artifacts.then(|| existing.clone());
        }
        let root = self.artifact_root.clone()?;
        manifest.artifact_root = Some(root.clone());
        manifest.write_artifacts = true;
        Some(root)
    }

    pub fn run_hosted_config(
        &self,
        config: &RunConfig,
        max_steps: u64,
    ) -> Result<HostedRunOutcome, SessionEngineError> {
        let build = self.build_config(config)?;
        let result = run_hosted_artifact(&build.artifacts, build.latency, max_steps.max(1));
        Ok(HostedRunOutcome { build, vm: result })
    }

    pub fn boot_kernel_config(
        &self,
        config: &RunConfig,
    ) -> Result<KernelBootOutcome, SessionEngineError> {
        let build = self.build_config(config)?;
        let init = compile_user_program("shell", &self.database)?;
        let fs_entries = self.kernel_fs_entries(config)?;
        let fs_image = build_owned_fs_image(&fs_entries);
        Ok(KernelBootOutcome {
            build,
            init,
            fs_image,
            fs_entries,
        })
    }

    fn kernel_fs_entries(
        &self,
        config: &RunConfig,
    ) -> Result<Vec<OwnedFsEntry>, SessionEngineError> {
        let mut entries = Vec::new();
        let mut dirs = BTreeSet::new();
        for program in userspace::PROGRAMS {
            add_catalog_install(program, &self.database, &mut entries, &mut dirs)?;
        }
        for mount in &config.fs.mounts {
            collect_mount_entries(self.fs, &mount.host, &mount.guest, &mut entries, &mut dirs)?;
        }
        let mut out = dirs
            .into_iter()
            .map(|path| OwnedFsEntry::Dir { path })
            .collect::<Vec<_>>();
        entries.sort_by(|a, b| a.path().cmp(b.path()));
        out.extend(entries);
        Ok(out)
    }

    fn manifest_for_config(&self, config: &RunConfig) -> Result<BuildManifest, SessionEngineError> {
        let mut manifest = match &config.build {
            BuildRef::Manifest(path) => {
                load_build_manifest(self.fs, path).map_err(SessionEngineError::Manifest)?
            }
            BuildRef::SourceWithDefaults { root, target } => {
                let source = read_text(self.fs, root)?;
                let name = root
                    .file_name()
                    .unwrap_or("program")
                    .trim_end_matches(".hll")
                    .trim_end_matches(".s")
                    .to_owned();
                let mut manifest = match target {
                    TargetMode::Kernel => BuildManifest::kernel(name.clone(), ""),
                    TargetMode::Hosted | TargetMode::Freestanding => {
                        BuildManifest::hosted(name.clone(), "")
                    }
                };
                manifest.target = *target;
                manifest.root = BuildSource::inline_with_path(name, source, root.as_str());
                if crate::build::is_asm_path(root.as_str()) {
                    manifest.apply_asm_root_defaults();
                }
                manifest
            }
        };
        use_workspace_sources(&mut manifest, &self.database, |path| {
            read_text(self.fs, path).ok()
        });
        Ok(manifest)
    }
}

impl OwnedFsEntry {
    fn path(&self) -> &str {
        match self {
            Self::Dir { path } | Self::File { path, .. } => path,
        }
    }
}

/// Returns no fingerprint when build inputs cannot be read or resolved safely.
pub fn config_source_fingerprint(fs: &dyn WorkspaceFs, config: &RunConfig) -> Option<u64> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut seen = BTreeSet::new();
    match &config.build {
        BuildRef::Manifest(path) => {
            let source = read_text(fs, path).ok()?;
            path.hash(&mut hasher);
            source.hash(&mut hasher);
            let manifest = crate::build::decode_build_manifest(&source).ok()?;
            let parent = path.parent()?;
            hash_source(
                fs,
                &parent.join(&manifest.root).ok()?,
                manifest.target,
                &mut seen,
                &mut hasher,
            )
            .ok()?;
            if let Some(prelude) = manifest.source_prelude {
                hash_source(
                    fs,
                    &parent.join(&prelude).ok()?,
                    manifest.target,
                    &mut seen,
                    &mut hasher,
                )
                .ok()?;
            }
        }
        BuildRef::SourceWithDefaults { root, target } => {
            hash_source(fs, root, *target, &mut seen, &mut hasher).ok()?;
        }
    }
    for mount in &config.fs.mounts {
        hash_tree(fs, &mount.host, &mut hasher).ok()?;
    }
    Some(hasher.finish())
}

fn hash_source(
    fs: &dyn WorkspaceFs,
    path: &VPath,
    target: TargetMode,
    seen: &mut BTreeSet<VPath>,
    hasher: &mut impl Hasher,
) -> io::Result<()> {
    if !seen.insert(path.clone()) {
        return Ok(());
    }
    let bytes = match fs.read_file(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let key = path
                .as_str()
                .strip_prefix("crates/os-runtime/")
                .ok_or(error)?;
            hll_to_ir::stdlib::get_stdlib_modules_for_mode(target)
                .into_iter()
                .find_map(|(name, source)| (name == key.trim_end_matches(".hll")).then_some(source))
                .or_else(|| crate::compilation_pipeline::bundled_module_source(key))
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::NotFound, format!("missing import {key}"))
                })?
                .as_bytes()
                .to_vec()
        }
        Err(error) => return Err(error),
    };
    path.hash(hasher);
    bytes.hash(hasher);
    if path.as_str().ends_with(".s") {
        return Ok(());
    }
    let source = std::str::from_utf8(&bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    let imports = hll_to_ir::imports::collect_module_imports(source)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    for (_, import) in imports {
        let candidate = if import.starts_with('.') || import.starts_with('/') {
            path.parent().unwrap_or_else(VPath::root).join(&import)
        } else {
            VPath::parse(&format!("crates/os-runtime/{import}"))
        }
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        hash_source(fs, &candidate, target, seen, hasher)?;
    }
    Ok(())
}

fn hash_tree(fs: &dyn WorkspaceFs, path: &VPath, hasher: &mut impl Hasher) -> io::Result<()> {
    path.hash(hasher);
    match fs.metadata(path)?.kind {
        EntryKind::File => fs.read_file(path)?.hash(hasher),
        EntryKind::Dir => {
            let mut entries = fs.read_dir(path)?;
            entries.sort_by(|a, b| a.path.cmp(&b.path));
            for entry in entries {
                hash_tree(fs, &entry.path, hasher)?;
            }
        }
    }
    Ok(())
}

fn compile_user_program(
    name: &str,
    database: &CompilerDatabase,
) -> Result<AssembledOutput, SessionEngineError> {
    let program = userspace::program(name).ok_or_else(|| {
        SessionEngineError::Build(crate::build::BuildError::Manifest(format!(
            "bundled user program `{name}` not found"
        )))
    })?;
    BuildExecutor::build_with(&BuildManifest::from_user_program(program), database)
        .map(|artifacts| artifacts.linked)
        .map_err(SessionEngineError::Build)
}

fn add_catalog_install(
    program: &UserProgram,
    database: &CompilerDatabase,
    entries: &mut Vec<OwnedFsEntry>,
    dirs: &mut BTreeSet<String>,
) -> Result<(), SessionEngineError> {
    let Some(path) = program.install_path else {
        return Ok(());
    };
    add_parent_dirs(path, dirs);
    let data = if program.is_compiled() {
        assembled_to_elf_file(&compile_user_program(program.name, database)?)
    } else {
        program.source.as_bytes().to_vec()
    };
    entries.push(OwnedFsEntry::File {
        path: normalize_guest_path(path),
        data,
    });
    Ok(())
}

fn collect_mount_entries(
    fs: &dyn WorkspaceFs,
    host: &VPath,
    guest: &str,
    entries: &mut Vec<OwnedFsEntry>,
    dirs: &mut BTreeSet<String>,
) -> Result<(), SessionEngineError> {
    let guest = normalize_guest_path(guest);
    add_parent_dirs(&guest, dirs);
    match fs.metadata(host).map_err(SessionEngineError::Io)?.kind {
        EntryKind::Dir => {
            dirs.insert(guest.clone());
            for child in fs.read_dir(host).map_err(SessionEngineError::Io)? {
                let child_guest = join_guest_path(&guest, &child.name);
                collect_mount_entries(fs, &child.path, &child_guest, entries, dirs)?;
            }
        }
        EntryKind::File => {
            let data = fs.read_file(host).map_err(SessionEngineError::Io)?;
            entries.push(OwnedFsEntry::File { path: guest, data });
        }
    }
    Ok(())
}

fn build_owned_fs_image(entries: &[OwnedFsEntry]) -> Vec<u8> {
    let borrowed = entries
        .iter()
        .map(|entry| match entry {
            OwnedFsEntry::Dir { path } => FsEntry::Dir { path },
            OwnedFsEntry::File { path, data } => FsEntry::File { path, data },
        })
        .collect::<Vec<_>>();
    build_fs_image(&borrowed)
}

fn add_parent_dirs(path: &str, dirs: &mut BTreeSet<String>) {
    let path = normalize_guest_path(path);
    let mut cursor = 0usize;
    while let Some(offset) = path[cursor + 1..].find('/') {
        let end = cursor + 1 + offset;
        dirs.insert(path[..end].to_owned());
        cursor = end;
    }
}

fn normalize_guest_path(path: &str) -> String {
    let trimmed = path.trim().replace('\\', "/");
    if trimmed.starts_with('/') {
        trimmed
    } else {
        format!("/{trimmed}")
    }
}

fn join_guest_path(parent: &str, name: &str) -> String {
    if parent == "/" {
        format!("/{name}")
    } else {
        format!("{parent}/{name}")
    }
}

fn run_hosted_artifact(
    artifacts: &BuildArtifacts,
    memory_latency: Option<virtual_machine::bus::MemoryLatencyConfig>,
    max_steps: u64,
) -> crate::session::vm::VmExecutionResult {
    use asm_to_binary::assembler::link_layout::LinkLayout;
    use virtual_machine::virtual_machine::{RunOutcome, VirtualMachine};

    let elf = artifacts
        .linked
        .to_elf_with_entry(LinkLayout::hosted().load_base, "_start");
    let mut vm = match VirtualMachine::from_elf(&elf) {
        Ok(vm) => vm,
        Err(err) => {
            return crate::session::vm::VmExecutionResult {
                uart_output: format!("ELF load failed: {err}"),
                exit_code: None,
                fault: Some(err.to_string()),
                steps: 0,
                max_steps_reached: false,
                registers: None,
            };
        }
    };
    if let Some(config) = memory_latency {
        vm.set_memory_latency_config(config);
    }
    let result = vm.run(max_steps);
    let mut x = [0u64; 32];
    for (r, slot) in x.iter_mut().enumerate() {
        *slot = vm.peek_reg(r);
    }
    let registers = Some(crate::session::vm::RegisterSnapshot {
        pc: vm.peek_pc(),
        x,
    });
    let (exit_code, max_steps_reached, fault) = match result.termination {
        RunOutcome::Halted(code) => (Some(code as i32), false, None),
        RunOutcome::TimedOut => (None, true, None),
        RunOutcome::Fault(error) => (None, false, Some(error.to_string())),
    };
    crate::session::vm::VmExecutionResult {
        uart_output: result.uart_output,
        exit_code,
        fault,
        steps: result.steps,
        max_steps_reached,
        registers,
    }
}

fn read_text(fs: &dyn WorkspaceFs, path: &VPath) -> Result<String, SessionEngineError> {
    let bytes = fs.read_file(path).map_err(SessionEngineError::Io)?;
    String::from_utf8(bytes).map_err(SessionEngineError::Utf8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compilation_pipeline::PipelineMetrics;
    use crate::runconfig::{RunConfig, RunConfigStore};
    use crate::session::{LiveMachine, MachineState};
    use crate::workspace::{MemoryFs, VPath, sample_workspace};
    use std::time::Duration;

    #[test]
    fn workspace_kernel_modules_shadow_bundled_sources() {
        let mut fs = MemoryFs::new();
        fs.write_text(
            &VPath::parse("crates/os-runtime/kernel/mm/physical_pages.hll").expect("path"),
            "; workspace copy",
        )
        .expect("write module");

        let root = VPath::parse("main.hll").expect("root");
        // Reaches the overridden module only through a bundled one.
        fs.write_text(&root, "spaces := import(\"kernel/mm/address_space.hll\")")
            .expect("write root");
        let mut config = RunConfig::hosted("probe", root.clone());
        config.build = BuildRef::SourceWithDefaults {
            root,
            target: TargetMode::Kernel,
        };
        let manifest = SessionEngine::new(&fs)
            .manifest_for_config(&config)
            .expect("manifest");
        let resolver = manifest.module_resolver.expect("resolver");
        assert_eq!(
            resolver("kernel/mm/physical_pages.hll").as_deref(),
            Some("; workspace copy")
        );
        // Names without a workspace copy still resolve from the bundled sources.
        assert!(resolver("kernel/sched/scheduler.hll").is_some());
        assert!(resolver("no_such_module").is_none());
    }

    #[test]
    fn builds_hosted_run_config_from_workspace_manifest() {
        let mut fs = MemoryFs::new();
        fs.write_text(
            &VPath::parse("demo/demo.build").expect("path"),
            "name = \"demo\"\ntarget = \"hosted\"\nroot = \"demo.hll\"\nstdlib = \"none\"\n",
        )
        .expect("write manifest");
        fs.write_text(
            &VPath::parse("demo/demo.hll").expect("path"),
            "main: () -> i32 { return 0 }",
        )
        .expect("write source");
        let config = RunConfig::hosted("Demo", VPath::parse("demo/demo.build").expect("path"));

        let outcome = SessionEngine::new(&fs)
            .build_config(&config)
            .expect("build config");
        assert_eq!(outcome.config_name, "Demo");
        assert_eq!(outcome.manifest_name, "demo");
        assert_eq!(outcome.artifact_dir, None);
        assert!(outcome.artifacts.linked.has_symbol("main"));
    }

    #[test]
    fn runs_hosted_run_config_in_vm() {
        let mut fs = MemoryFs::new();
        fs.write_text(
            &VPath::parse("demo/demo.build").expect("path"),
            "name = \"demo\"\ntarget = \"hosted\"\nroot = \"demo.hll\"\nstdlib = \"hosted\"\n",
        )
        .expect("write manifest");
        fs.write_text(
            &VPath::parse("demo/demo.hll").expect("path"),
            "main: () -> i32 { return 7 }",
        )
        .expect("write source");
        let config = RunConfig::hosted("Demo", VPath::parse("demo/demo.build").expect("path"));

        let outcome = SessionEngine::new(&fs)
            .run_hosted_config(&config, 20_000)
            .expect("run config");
        assert_eq!(outcome.vm.exit_code, Some(7));
        assert_eq!(outcome.vm.fault, None);
        assert!(!outcome.vm.max_steps_reached);
    }

    #[test]
    fn build_writes_ir_asm_elf_to_artifact_root() {
        let out = std::env::temp_dir().join(format!(
            "full_stack_engine_out_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        let mut fs = MemoryFs::new();
        fs.write_text(
            &VPath::parse("demo/demo.build").expect("path"),
            "name = \"demo\"\ntarget = \"hosted\"\nroot = \"demo.hll\"\nstdlib = \"none\"\n",
        )
        .expect("write manifest");
        fs.write_text(
            &VPath::parse("demo/demo.hll").expect("path"),
            "main: () -> i32 { return 0 }",
        )
        .expect("write source");
        let config = RunConfig::hosted("Demo", VPath::parse("demo/demo.build").expect("path"));

        let outcome = SessionEngine::new(&fs)
            .with_artifact_root(Some(out.clone()))
            .build_config(&config)
            .expect("build config");

        assert_eq!(outcome.artifact_dir.as_deref(), Some(out.as_path()));
        assert!(out.join("ir/demo.ir").is_file(), "IR artifact written");
        assert!(out.join("asm/demo.s").is_file(), "ASM artifact written");
        assert!(
            out.join("elf/total_demo.elf").is_file(),
            "ELF artifact written"
        );

        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn fingerprint_tracks_external_root_prelude_and_transitive_imports() {
        let mut fs = MemoryFs::new();
        let manifest = VPath::parse("app/main.build").expect("path");
        fs.write_text(
            &manifest,
            "root=../shared/main.hll\nsource_prelude=../shared/prelude.hll\n",
        )
        .expect("manifest");
        fs.write_text(
            &VPath::parse("shared/main.hll").expect("path"),
            "helper := import(\"./helper.hll\")\nmain: () -> i32 { return 0 }",
        )
        .expect("root");
        fs.write_text(
            &VPath::parse("shared/prelude.hll").expect("path"),
            "const N = 1",
        )
        .expect("prelude");
        let helper = VPath::parse("shared/helper.hll").expect("path");
        fs.write_text(&helper, "export const VALUE = 1")
            .expect("helper");
        let config = RunConfig::hosted("probe", manifest);
        let before = config_source_fingerprint(&fs, &config).expect("fingerprint");
        fs.write_text(&helper, "export const VALUE = 2")
            .expect("edit");
        assert_ne!(Some(before), config_source_fingerprint(&fs, &config));
        let mut previous = config_source_fingerprint(&fs, &config).expect("edited fingerprint");
        for (path, source) in [
            ("shared/prelude.hll", "const N = 2"),
            (
                "shared/main.hll",
                "helper := import(\"./helper.hll\")\nmain: () -> i32 { return 1 }",
            ),
        ] {
            fs.write_text(&VPath::parse(path).expect("path"), source)
                .expect("edit input");
            let next = config_source_fingerprint(&fs, &config).expect("fingerprint");
            assert_ne!(previous, next, "{path}");
            previous = next;
        }
        fs.remove(&helper).expect("remove");
        assert_eq!(None, config_source_fingerprint(&fs, &config));
    }

    #[test]
    fn fingerprint_tracks_workspace_overrides_of_bundled_transitive_imports() {
        let mut fs = MemoryFs::new();
        let root = VPath::parse("main.hll").expect("root");
        fs.write_text(
            &root,
            "spaces := import(\"kernel/mm/address_space.hll\")\nmain: () -> i32 { return 0 }",
        )
        .expect("source");
        let mut config = RunConfig::hosted("probe", root.clone());
        config.build = BuildRef::SourceWithDefaults {
            root,
            target: TargetMode::Kernel,
        };
        let before = config_source_fingerprint(&fs, &config).expect("fingerprint");
        fs.write_text(
            &VPath::parse("crates/os-runtime/kernel/core/kernel_config.hll").expect("override"),
            "export const VALUE = 2",
        )
        .expect("write override");
        assert_ne!(Some(before), config_source_fingerprint(&fs, &config));
    }

    #[test]
    fn fingerprint_tracks_build_and_mount_sources_only() {
        let mut fs = MemoryFs::new();
        fs.write_text(
            &VPath::parse("demo/demo.build").expect("path"),
            "name = \"demo\"\ntarget = \"hosted\"\nroot = \"demo.hll\"\nstdlib = \"none\"\n",
        )
        .expect("write manifest");
        fs.write_text(
            &VPath::parse("demo/demo.hll").expect("path"),
            "main: () -> i32 { return 0 }",
        )
        .expect("write source");
        fs.write_text(&VPath::parse("data/config.txt").expect("path"), "v1")
            .expect("write mounted file");
        let mut config = RunConfig::hosted("Demo", VPath::parse("demo/demo.build").expect("path"));
        config.fs.mounts.push(crate::runconfig::FsMount {
            host: VPath::parse("data").expect("path"),
            guest: "/data".to_owned(),
        });

        let baseline = config_source_fingerprint(&fs, &config);
        assert_eq!(
            baseline,
            config_source_fingerprint(&fs, &config),
            "fingerprint is stable"
        );

        fs.write_text(&VPath::parse("demo/out/asm/demo.s").expect("path"), "asm")
            .expect("write artifact");
        fs.write_text(
            &VPath::parse("demo/.fullstack/run.toml").expect("path"),
            "x",
        )
        .expect("write run config");
        assert_eq!(
            baseline,
            config_source_fingerprint(&fs, &config),
            "out/ and dot entries are invisible"
        );

        fs.write_text(
            &VPath::parse("demo/demo.hll").expect("path"),
            "main: () -> i32 { return 1 }",
        )
        .expect("edit source");
        let edited = config_source_fingerprint(&fs, &config);
        assert_ne!(baseline, edited, "source edits change the fingerprint");

        fs.write_text(&VPath::parse("data/config.txt").expect("path"), "v2")
            .expect("edit mounted file");
        assert_ne!(
            edited,
            config_source_fingerprint(&fs, &config),
            "mounted file edits change the fingerprint"
        );
    }

    #[test]
    fn kernel_boot_builds_fs_from_catalog_and_mounts() {
        let fs = sample_workspace().expect("sample workspace");
        let store = RunConfigStore::load(&fs).expect("run config store");
        let config = store
            .configs
            .iter()
            .find(|config| config.kind == crate::runconfig::RunKind::KernelBoot)
            .expect("kernel config");

        let entries = SessionEngine::new(&fs)
            .kernel_fs_entries(config)
            .expect("fs entries");
        assert!(
            entries.iter().any(|entry| entry.path() == "/bin/as.elf"),
            "compiled bundled tools are installed under /bin"
        );
        assert!(
            entries
                .iter()
                .any(|entry| entry.path() == "/home/demo/hello/user_hello.hll"),
            "workspace mounts are copied into the boot FS"
        );
    }

    #[test]
    fn builds_use_the_workspace_copy_of_an_imported_file() {
        // Both a new file and one that shadows a bundled program.
        for (dir, dep) in [("programs/demo", "dep"), ("programs/user/lib", "text")] {
            let mut fs = MemoryFs::new();
            let root = VPath::parse(&format!("{dir}/main.hll")).expect("root");
            let import = VPath::parse(&format!("{dir}/{dep}.hll")).expect("import");
            fs.write_text(
                &root,
                &format!(
                    "dep := import(\"./{dep}.hll\")\nmain: () -> i32 {{ return dep.value() }}"
                ),
            )
            .expect("root source");
            let mut config = RunConfig::hosted("probe", root.clone());
            config.build = BuildRef::SourceWithDefaults {
                root,
                target: TargetMode::Hosted,
            };
            for code in [7, 9] {
                fs.write_text(
                    &import,
                    &format!("export value: () -> i32 {{ return {code} }}"),
                )
                .expect("import source");
                let run = SessionEngine::new(&fs)
                    .run_hosted_config(&config, 1_000_000)
                    .expect("run");
                assert_eq!(run.vm.exit_code, Some(code), "{dir}");
            }
        }
    }

    #[test]
    fn kernel_config_boots_shell_through_live_machine() {
        let fs = sample_workspace().expect("sample workspace");
        let store = RunConfigStore::load(&fs).expect("run config store");
        let config = store
            .configs
            .iter()
            .find(|config| config.kind == crate::runconfig::RunKind::KernelBoot)
            .expect("kernel config");

        let engine = SessionEngine::new(&fs);
        let (boot, cold) = PipelineMetrics::measure(|| engine.boot_kernel_config(config));
        let boot = boot.expect("boot kernel config");
        assert_eq!(cold.stdlib_builds, 2, "one kernel and one hosted stdlib");
        let (again, warm) = PipelineMetrics::measure(|| engine.boot_kernel_config(config));
        assert_eq!((warm.lowerings, warm.stdlib_builds), (0, 0));
        assert!(again.expect("warm kernel config").fs_image == boot.fs_image);
        let mut live = LiveMachine::new_kernel(
            &boot.build.artifacts,
            Some(&boot.init),
            Some(&boot.fs_image),
            "",
        )
        .expect("live kernel");

        for _ in 0..1_000 {
            live.drive(100_000, Duration::from_secs(5));
            if live
                .uart_log
                .contains("HLL shell ready. type 'help' for commands.")
            {
                return;
            }
            assert!(
                matches!(live.state, MachineState::Running | MachineState::Paused),
                "kernel session ended unexpectedly: {:?}\n{}",
                live.state,
                live.uart_log
            );
        }
        panic!("shell banner did not appear; uart={}", live.uart_log);
    }
}
