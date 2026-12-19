use std::cell::Cell;
use std::time::Duration;
use web_time::Instant;

thread_local! {
    pub(super) static MODULE_QUERIES: Cell<u64> = const { Cell::new(0) };
    pub(super) static CODEGEN: Cell<u64> = const { Cell::new(0) };
    pub(super) static ASSEMBLIES: Cell<u64> = const { Cell::new(0) };
    pub(super) static STDLIB_BUILDS: Cell<u64> = const { Cell::new(0) };
    pub(super) static LINKS: Cell<u64> = const { Cell::new(0) };
    pub(super) static OBJECT_BYTES: Cell<u64> = const { Cell::new(0) };
    pub(super) static LINKED_BYTES: Cell<u64> = const { Cell::new(0) };
}

/// Stage attempts and successful output section sizes within a synchronous operation.
#[derive(Debug)]
pub struct PipelineMetrics {
    pub elapsed: Duration,
    pub import_parses: u64,
    pub module_queries: u64,
    pub compiler_parses: u64,
    pub lowerings: u64,
    pub codegen: u64,
    pub assemblies: u64,
    pub stdlib_builds: u64,
    pub links: u64,
    pub object_bytes: u64,
    pub linked_bytes: u64,
}

impl PipelineMetrics {
    /// Includes nested builds on the calling thread. No counters are reset.
    pub fn measure<T>(operation: impl FnOnce() -> T) -> (T, Self) {
        let imports = hll_to_ir::imports::import_parse_count();
        let (parses, lowerings) = hll_to_ir::HllCompiler::stage_counts();
        let queries = MODULE_QUERIES.get();
        let codegen = CODEGEN.get();
        let assemblies = ASSEMBLIES.get();
        let stdlib = STDLIB_BUILDS.get();
        let links = LINKS.get();
        let objects = OBJECT_BYTES.get();
        let linked = LINKED_BYTES.get();
        let start = Instant::now();
        let output = operation();
        let elapsed = start.elapsed();
        let (end_parses, end_lowerings) = hll_to_ir::HllCompiler::stage_counts();
        (
            output,
            Self {
                elapsed,
                import_parses: hll_to_ir::imports::import_parse_count().wrapping_sub(imports),
                module_queries: MODULE_QUERIES.get().wrapping_sub(queries),
                compiler_parses: end_parses.wrapping_sub(parses),
                lowerings: end_lowerings.wrapping_sub(lowerings),
                codegen: CODEGEN.get().wrapping_sub(codegen),
                assemblies: ASSEMBLIES.get().wrapping_sub(assemblies),
                stdlib_builds: STDLIB_BUILDS.get().wrapping_sub(stdlib),
                links: LINKS.get().wrapping_sub(links),
                object_bytes: OBJECT_BYTES.get().wrapping_sub(objects),
                linked_bytes: LINKED_BYTES.get().wrapping_sub(linked),
            },
        )
    }
}
