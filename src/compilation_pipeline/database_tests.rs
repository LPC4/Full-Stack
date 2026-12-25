use super::{CompilerDatabase, PipelineMetrics, TargetMode};
use crate::build::{BuildExecutor, BuildManifest, BuildSource};
use std::rc::Rc;

const ROOT: &str = r#"dep := import("dep")
main: () -> i32 { return dep.value() }"#;

fn manifest(root: &str, dep: &str) -> BuildManifest {
    let mut manifest = BuildManifest::hosted("root", "");
    manifest.root = BuildSource::inline_with_path("root", root, "root.hll");
    let dep = dep.to_owned();
    manifest.module_resolver = Some(Rc::new(move |name| (name == "dep").then(|| dep.clone())));
    manifest
}

fn elf(manifest: &BuildManifest, database: &CompilerDatabase) -> (Vec<u8>, PipelineMetrics) {
    let (built, metrics) =
        PipelineMetrics::measure(|| BuildExecutor::build_with(manifest, database));
    let base = BuildExecutor::pipeline_for(manifest).effective_load_base();
    (built.expect("build").linked.to_elf(base), metrics)
}

fn assert_recompiles(database: &CompilerDatabase, manifest: &BuildManifest, units: u64) {
    let (warm, metrics) = elf(manifest, database);
    let (clean, _) = elf(manifest, &CompilerDatabase::new());
    assert_eq!(warm, clean, "a warm build must match a clean one");
    assert_eq!(
        (metrics.lowerings, metrics.codegen, metrics.assemblies),
        (units, units, units)
    );
    assert_eq!(metrics.stdlib_builds, 0);
}

#[test]
fn a_source_is_parsed_for_imports_once() {
    let database = CompilerDatabase::new();
    let first = manifest(ROOT, "export value: () -> i32 { return 7 }");
    let (_, metrics) = elf(&first, &database);
    assert_eq!(metrics.import_parses - stdlib_parses(), 2);
    let edited = manifest(ROOT, "export value: () -> i32 { return 8 }");
    let (_, metrics) = elf(&edited, &database);
    assert_eq!(metrics.import_parses, 1);
}

fn stdlib_parses() -> u64 {
    PipelineMetrics::measure(|| CompilerDatabase::new().stdlib_objects(TargetMode::Hosted))
        .1
        .import_parses
}

#[test]
fn an_edit_recompiles_only_the_units_whose_inputs_changed() {
    let database = CompilerDatabase::new();
    let seven = "export value: () -> i32 { return 7 }";
    elf(&manifest(ROOT, seven), &database);

    assert_recompiles(&database, &manifest(ROOT, seven), 0);
    // A private body leaves the importer's view of the module unchanged.
    let eight = "export value: () -> i32 { return 8 }";
    assert_recompiles(&database, &manifest(ROOT, eight), 1);
    let widened = "export value: () -> i32 { return 8 }\nexport other: () -> i32 { return 1 }";
    assert_recompiles(&database, &manifest(ROOT, widened), 2);
    let edited = ROOT.replace("dep.value()", "dep.value() + 1");
    assert_recompiles(&database, &manifest(&edited, widened), 1);
    assert_recompiles(&database, &manifest(ROOT, seven), 0);

    // Generic bodies are part of the interface, so importers specialize the new one.
    let generic_root = ROOT.replace("dep.value()", "dep.pick<i32>(3)");
    let generic = "export pick: <T>(x: T) -> T { return x }";
    elf(&manifest(&generic_root, generic), &database);
    let changed = "export pick: <T>(x: T) -> T { y: T = x\n return y }";
    let (_, metrics) = elf(&manifest(&generic_root, changed), &database);
    assert!(
        metrics.lowerings >= 1,
        "the importer holds the generic body"
    );
}

#[test]
fn profiles_do_not_share_units() {
    let database = CompilerDatabase::new();
    let dep = "export value: () -> i32 { return 7 }";
    let base = manifest(ROOT, dep);
    elf(&base, &database);

    let mut strict = base.clone();
    strict.run_semantic_analysis = true;
    assert_recompiles(&database, &strict, 2);
    let mut prefixed = base.clone();
    prefixed.string_prefix = Some("_other_".to_owned());
    assert_recompiles(&database, &prefixed, 2);
    let mut moved = base;
    moved.root = BuildSource::inline_with_path("root", ROOT, "elsewhere/root.hll");
    assert_recompiles(&database, &moved, 1);
}

#[test]
fn run_reuses_the_preview_and_failures_are_not_kept() {
    let database = CompilerDatabase::new();
    let good = manifest(ROOT, "export value: () -> i32 { return 7 }");
    let first = BuildExecutor::preview(&good, &database);
    let (_, metrics) = elf(&good, &database);
    assert_eq!((metrics.lowerings, metrics.links), (0, 1));
    let (again, metrics) = PipelineMetrics::measure(|| BuildExecutor::preview(&good, &database));
    assert_eq!(metrics.lowerings, 0);
    assert_eq!(
        first.ir.expect("first ir").display,
        again.ir.expect("cached ir").display
    );

    // Run keeps no display stages, so the first preview after it recompiles the root only.
    let ran = CompilerDatabase::new();
    elf(&good, &ran);
    let (preview, metrics) = PipelineMetrics::measure(|| BuildExecutor::preview(&good, &ran));
    assert_eq!(metrics.lowerings, 1);
    assert!(preview.asm.is_some() && preview.binary.is_some());

    let units = database.stats().units;
    let broken = manifest("main: () -> i32 { return missing }", "");
    for _ in 0..2 {
        assert!(BuildExecutor::preview(&broken, &database).has_errors());
    }
    assert_eq!(database.stats().units, units);
}

#[test]
fn eviction_keeps_the_budget_and_correct_output() {
    let database = CompilerDatabase::with_budget(1);
    let source = manifest(ROOT, "export value: () -> i32 { return 7 }");
    elf(&source, &database);
    let stats = database.stats();
    assert!(stats.evictions > 0);
    assert_eq!((stats.units, stats.retained_bytes), (0, 0));
    assert_recompiles(&database, &source, 2);
}

#[test]
fn builds_that_write_artifacts_compile_every_unit() {
    let database = CompilerDatabase::new();
    let mut source = manifest(ROOT, "export value: () -> i32 { return 7 }");
    elf(&source, &database);
    let out = std::env::temp_dir().join(format!("full_stack_db_{}", std::process::id()));
    source.write_artifacts = true;
    source.artifact_root = Some(out.clone());
    let (_, metrics) = elf(&source, &database);
    assert_eq!(metrics.lowerings, 2);
    for file in ["ir/root.ir", "asm/root.s", "obj/root.o", "ir/dep.ir"] {
        assert!(out.join(file).exists(), "{file}");
    }
    std::fs::remove_dir_all(out).expect("remove test artifacts");
}

#[test]
fn stdlib_is_compiled_once_per_target() {
    let database = CompilerDatabase::new();
    let ((), metrics) = PipelineMetrics::measure(|| {
        for mode in [TargetMode::Hosted, TargetMode::Kernel, TargetMode::Hosted] {
            database.stdlib_objects(mode).expect("stdlib");
        }
    });
    assert_eq!(metrics.stdlib_builds, 2);
}
