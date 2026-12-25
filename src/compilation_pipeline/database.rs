use super::{
    AssembledOutput, CompilationError, CompilationPipeline, OptOptions, PipelineResult,
    ResolvedModules, TargetMode,
};
use hll_to_ir::imports::ParsedModule;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

// Rough heap size of a syntax tree relative to its source text.
const TREE_BYTES_PER_SOURCE_BYTE: usize = 16;
const DEFAULT_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Compiled objects shared between builds. Clones are handles to one database.
///
/// A unit is keyed by every input of its compilation, imported interfaces included, so an edit
/// can only miss: nothing has to be invalidated.
#[derive(Clone, Default)]
pub struct CompilerDatabase(Rc<RefCell<Store>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DatabaseStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub units: usize,
    pub retained_bytes: usize,
}

struct Store {
    units: HashMap<Rc<UnitKey>, Unit>,
    modules: HashMap<Rc<str>, Module>,
    stdlib: Vec<(TargetMode, Vec<(String, AssembledOutput)>)>,
    budget_bytes: usize,
    clock: u64,
    stats: DatabaseStats,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            units: HashMap::new(),
            modules: HashMap::new(),
            stdlib: Vec::new(),
            budget_bytes: DEFAULT_BUDGET_BYTES,
            clock: 0,
            stats: DatabaseStats::default(),
        }
    }
}

struct Unit {
    object: AssembledOutput,
    stages: Option<PipelineResult>,
    bytes: usize,
    last_used: u64,
}

struct Module {
    parsed: Rc<ParsedModule>,
    bytes: usize,
    last_used: u64,
}

// Compared in full, so a hash collision cannot return another unit's object.
#[derive(PartialEq, Eq)]
pub(super) struct UnitKey {
    pub source: String,
    pub source_file: Option<String>,
    pub modules: ResolvedModules,
    pub mangle_prefix: Option<String>,
    pub string_prefix: Option<String>,
    pub entry: String,
    pub target: TargetMode,
    pub strict: bool,
    pub peephole: bool,
    pub register_allocation: bool,
    pub omit_frame_pointer: bool,
    pub optimize: OptOptions,
}

impl Hash for UnitKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.source.hash(state);
        self.source_file.hash(state);
        self.modules.prelude.hash(state);
        self.mangle_prefix.hash(state);
    }
}

impl UnitKey {
    fn bytes(&self) -> usize {
        self.source.len() + self.modules.prelude.as_ref().map_or(0, String::len)
    }
}

impl CompilerDatabase {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evicts the least recently used units once the retained size passes `bytes`.
    pub fn with_budget(bytes: usize) -> Self {
        let database = Self::default();
        database.0.borrow_mut().budget_bytes = bytes;
        database
    }

    pub fn stats(&self) -> DatabaseStats {
        let store = self.0.borrow();
        DatabaseStats {
            units: store.units.len(),
            ..store.stats
        }
    }

    /// The standard library for `mode`, compiled on first use.
    pub fn stdlib_objects(
        &self,
        mode: TargetMode,
    ) -> Result<Vec<(String, AssembledOutput)>, CompilationError> {
        if let Some((_, objects)) = self.0.borrow().stdlib.iter().find(|(m, _)| *m == mode) {
            return Ok(objects.clone());
        }
        let objects = CompilationPipeline::compile_stdlib_objects(mode)?;
        self.0.borrow_mut().stdlib.push((mode, objects.clone()));
        Ok(objects)
    }

    // Shared by every importer and by closure discovery; a syntax error is reported, not kept.
    pub(crate) fn parsed_module(&self, source: &str) -> Result<Rc<ParsedModule>, String> {
        let store = &mut *self.0.borrow_mut();
        store.clock += 1;
        if let Some(module) = store.modules.get_mut(source) {
            module.last_used = store.clock;
            return Ok(Rc::clone(&module.parsed));
        }
        let parsed = Rc::new(ParsedModule::parse(source)?);
        let bytes = source.len() * (1 + TREE_BYTES_PER_SOURCE_BYTE);
        store.stats.retained_bytes += bytes;
        store.modules.insert(
            source.into(),
            Module {
                parsed: Rc::clone(&parsed),
                bytes,
                last_used: store.clock,
            },
        );
        store.evict();
        Ok(parsed)
    }

    // A unit compiled without display stages cannot serve a request that needs them.
    pub(super) fn find(
        &self,
        key: &UnitKey,
        stages: Option<&mut PipelineResult>,
    ) -> Option<AssembledOutput> {
        let store = &mut *self.0.borrow_mut();
        store.clock += 1;
        let found = store
            .units
            .get_mut(key)
            .filter(|unit| stages.is_none() || unit.stages.is_some());
        let Some(unit) = found else {
            store.stats.misses += 1;
            return None;
        };
        store.stats.hits += 1;
        unit.last_used = store.clock;
        if let (Some(display), Some(cached)) = (stages, &unit.stages) {
            display.clone_from(cached);
        }
        Some(unit.object.clone())
    }

    pub(super) fn insert(
        &self,
        key: UnitKey,
        object: AssembledOutput,
        stages: Option<PipelineResult>,
    ) {
        let store = &mut *self.0.borrow_mut();
        let bytes = key.bytes()
            + object.total_bytes()
            + stages.as_ref().map_or(0, PipelineResult::display_bytes);
        let unit = Unit {
            object,
            stages,
            bytes,
            last_used: store.clock,
        };
        store.stats.retained_bytes += bytes;
        if let Some(replaced) = store.units.insert(Rc::new(key), unit) {
            store.stats.retained_bytes -= replaced.bytes;
        }
        store.evict();
    }
}

impl Store {
    fn evict(&mut self) {
        while self.stats.retained_bytes > self.budget_bytes {
            let unit = self
                .units
                .iter()
                .min_by_key(|(_, unit)| unit.last_used)
                .map(|(key, unit)| (Rc::clone(key), unit.last_used));
            let module = self
                .modules
                .iter()
                .min_by_key(|(_, module)| module.last_used)
                .map(|(source, module)| (Rc::clone(source), module.last_used));
            let freed = match (unit, module) {
                (Some((key, unit_used)), module)
                    if module.as_ref().is_none_or(|(_, used)| unit_used <= *used) =>
                {
                    self.units.remove(&key).map(|unit| unit.bytes)
                }
                (_, Some((source, _))) => self.modules.remove(&source).map(|module| module.bytes),
                _ => None,
            };
            let Some(bytes) = freed else {
                return;
            };
            self.stats.retained_bytes -= bytes;
            self.stats.evictions += 1;
        }
    }
}
