use crate::TargetMode;
use crate::ast::{Block, DeclNode, Program, Statement};
use crate::compiler::{Diagnostic, DiagnosticLevel, HighLevelCompiler, SemanticAnalyzer};
use crate::ir::{IrProgram, IrType};
use crate::lexer::Lexer;
use crate::monomorphize::monomorphize_program;
use crate::parser::Parser;
use crate::token::Token;

// --- Public types ---

pub struct CompileConfig {
    pub target: TargetMode,
    pub strict: bool,
    pub string_prefix: Option<String>,
    pub type_prelude: Vec<(String, IrType)>,
    /// HLL source prepended to the unit before lexing (a shared definitions header). `None`
    /// falls back to the kernel ABI prelude in kernel mode, else nothing.
    pub source_prelude: Option<String>,
    /// Module aliases (`alias := import(path)`) mapped to the alias's resolved exports/prefix,
    /// supplied by the host pipeline after interface resolution. Drives the qualified rewrite.
    pub module_aliases: std::collections::HashMap<String, crate::imports::ModuleAlias>,
    /// When set, this unit's own top-level fn/global definitions (and internal references) are
    /// mangled to `prefix__name`. Set by the closure build; `None` leaves names flat.
    pub module_mangle_prefix: Option<String>,
    /// Source file name attributed to the pc-to-source line table. `None` leaves it empty.
    pub source_file: Option<String>,
}

impl Default for CompileConfig {
    fn default() -> Self {
        Self {
            target: TargetMode::Hosted,
            strict: false,
            string_prefix: None,
            type_prelude: Vec::new(),
            source_prelude: None,
            module_aliases: std::collections::HashMap::new(),
            module_mangle_prefix: None,
            source_file: None,
        }
    }
}

// The span shifts back past the prelude so it points into the user's file.
// Prelude-internal errors have no user span, so they stay plain text.
fn parser_diagnostic(err: crate::parser::ParserError, prelude_lines: u32) -> Diagnostic {
    if err.span.line > prelude_lines {
        let mut span = err.span;
        span.line -= prelude_lines;
        Diagnostic::new(DiagnosticLevel::Error, err.message).with_span(span)
    } else {
        Diagnostic::new(DiagnosticLevel::Error, err.to_string())
    }
}

pub struct HllOutput {
    pub ir: IrProgram,
    pub diagnostics: Vec<Diagnostic>,
    /// Debug-formatted token list for visualizer display.
    pub tokens_display: String,
    /// Debug-formatted AST for visualizer display.
    pub ast_display: String,
}

pub struct HllCompiler {
    config: CompileConfig,
    capture_debug: bool,
}

thread_local! {
    static PARSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static LOWERINGS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl HllCompiler {
    /// Cumulative parser and IR lowering attempts on this thread, excluding import queries.
    pub fn stage_counts() -> (u64, u64) {
        (PARSES.get(), LOWERINGS.get())
    }

    pub fn new(config: CompileConfig) -> Self {
        Self {
            config,
            capture_debug: true,
        }
    }

    pub fn without_debug_artifacts(mut self) -> Self {
        self.capture_debug = false;
        self
    }

    // Returns `source` with the effective prelude prepended, plus the line count the
    // prelude added so spans can be corrected back.
    fn with_source_prelude(&self, source: &str) -> (String, u32) {
        let prelude: &str = match &self.config.source_prelude {
            Some(p) => p.as_str(),
            None if self.config.target == TargetMode::Kernel => {
                os_runtime::module_source("kernel/core/kernel_abi.hll")
                    .expect("generated registry contains the kernel ABI")
            }
            None => "",
        };
        if prelude.is_empty() {
            (source.to_owned(), 0)
        } else {
            let added = prelude.bytes().filter(|&b| b == b'\n').count() as u32 + 1;
            (format!("{prelude}\n{source}"), added)
        }
    }

    /// Lex, parse, optionally analyse, and lower `source` to IR. `Err` covers only hard
    /// failures; warnings are surfaced through `HllOutput::diagnostics`.
    pub fn compile(&self, source: &str) -> Result<HllOutput, Vec<Diagnostic>> {
        // Prepend the shared definitions header (kernel layout, or an explicit prelude)
        // so separately-compiled TUs share one HLL definition of their common consts.
        let (prepended, prelude_lines) = self.with_source_prelude(source);
        let user_source = source;
        let source = prepended.as_str();

        // Phase 1: Lex
        let token_spans = Lexer::tokenize(source);

        // Check for lex errors before consuming the token stream.
        if let Some((Token::Error(msg), _)) = token_spans
            .iter()
            .find(|(t, _)| matches!(t, Token::Error(_)))
        {
            let tokens_display = format!("LEXER ERROR: {msg}");
            return Err(vec![
                Diagnostic::new(DiagnosticLevel::Error, format!("lexer error: {msg}"))
                    .with_note(tokens_display),
            ]);
        }

        let tokens_display = if self.capture_debug {
            format!("{token_spans:#?}")
        } else {
            String::new()
        };

        PARSES.set(PARSES.get().wrapping_add(1));
        let mut ast = Parser::new_with_spans(token_spans)
            .parse_program()
            .map_err(|e| vec![parser_diagnostic(e, prelude_lines)])?;

        // Resolve `alias.member` qualified access to flat export references before any
        // later stage sees the AST (see `imports::rewrite_qualified_access`).
        crate::imports::rewrite_qualified_access(&mut ast, &self.config.module_aliases)
            .map_err(|message| vec![Diagnostic::new(DiagnosticLevel::Error, message)])?;

        // Lambdas are already hoisted to synthesized functions; reject references
        // to enclosing locals here, where the capture wording is still possible.
        crate::lambda::check_lambda_captures(&ast)
            .map_err(|message| vec![Diagnostic::new(DiagnosticLevel::Error, message)])?;

        // Associated consts/aliases: fold `Owner<args>.Member` projections in
        // concrete code; monomorphize resolves generic bodies after substitution.
        let associated_catalog = crate::associated::collect(&mut ast)
            .map_err(|message| vec![Diagnostic::new(DiagnosticLevel::Error, message)])?;
        crate::associated::resolve_program(&mut ast, &associated_catalog, true)
            .map_err(|message| vec![Diagnostic::new(DiagnosticLevel::Error, message)])?;

        // Mangle this unit's own definitions when it is built as one module of a link closure,
        // so two modules can define the same private name without colliding at link.
        if let Some(prefix) = &self.config.module_mangle_prefix {
            // Local impl methods keep stable names. Exported methods are link symbols and
            // receive the module prefix; receiver-call resolution recognizes that suffix.
            let mut exempt = crate::imports::abi_symbols(self.config.target);
            for decl in &ast.declarations {
                if !decl.exported
                    && let DeclNode::Function { name, params, .. } = &decl.decl
                    && params.first().is_some_and(|p| p.name == "self")
                {
                    exempt.insert(name.clone());
                }
            }
            crate::imports::mangle_module(&mut ast, prefix, &exempt);
        }

        ast = monomorphize_program(&ast, &associated_catalog)
            .map_err(|message| vec![Diagnostic::new(DiagnosticLevel::Error, message)])?;

        let ast_display = if self.capture_debug {
            format!("{ast:#?}")
        } else {
            String::new()
        };

        // Phase 3: Semantic analysis (when strict mode enabled)
        if self.config.strict {
            let mut analyzer = SemanticAnalyzer::new();
            analyzer.seed_types(&self.config.type_prelude);
            analyzer.set_source_context(user_source, prelude_lines);
            if analyzer.analyze_program(&ast).is_err()
                || analyzer
                    .diagnostics()
                    .iter()
                    .any(|d| matches!(d.level, DiagnosticLevel::Error))
            {
                let errors: Vec<Diagnostic> = analyzer
                    .diagnostics()
                    .iter()
                    .filter(|d| matches!(d.level, DiagnosticLevel::Error))
                    .cloned()
                    .collect();
                return Err(errors);
            }
        }

        LOWERINGS.set(LOWERINGS.get().wrapping_add(1));
        let prefix = self.config.string_prefix.as_deref().unwrap_or("str_");
        let mut compiler = HighLevelCompiler::with_string_prefix(prefix);
        compiler.set_type_prelude(self.config.type_prelude.clone());
        // Aliases carrying the format runtime gate `alias.format_into(...)`.
        compiler.set_format_aliases(
            self.config
                .module_aliases
                .iter()
                .filter(|(_, module)| module.exports.contains("fmt_result_ok"))
                .map(|(alias, _)| alias.clone())
                .collect(),
        );
        compiler.set_source_file(self.config.source_file.as_deref().unwrap_or(""));
        compiler.set_source_line_offset(prelude_lines);
        compiler.set_source_lines(user_source);
        let ir = compiler
            .compile_program(&ast)
            .map_err(|e| vec![Diagnostic::new(DiagnosticLevel::Error, format!("{e:?}"))])?;

        let mut diagnostics = compiler.diagnostics().to_vec();

        // Hard-error on any error-level diagnostic from IR lowering.
        let ir_errors: Vec<String> = diagnostics
            .iter()
            .filter(|d| matches!(d.level, DiagnosticLevel::Error))
            .map(|d| d.message.clone())
            .collect();
        if !ir_errors.is_empty() {
            return Err(diagnostics
                .into_iter()
                .filter(|d| matches!(d.level, DiagnosticLevel::Error))
                .collect());
        }

        // Phase 5: Freestanding / kernel validation (warnings/errors from asm blocks)
        if matches!(
            self.config.target,
            TargetMode::Freestanding | TargetMode::Kernel
        ) {
            let freestanding_diags = check_freestanding_asm(&ast);
            let fs_errors: Vec<Diagnostic> = freestanding_diags
                .iter()
                .filter(|d| matches!(d.level, DiagnosticLevel::Error))
                .cloned()
                .collect();
            if !fs_errors.is_empty() {
                return Err(fs_errors);
            }
            diagnostics.extend(freestanding_diags);
        }

        Ok(HllOutput {
            ir,
            diagnostics,
            tokens_display,
            ast_display,
        })
    }
}

// --- Freestanding asm-block validator ---

// Linux RV64 userspace syscall numbers that are invalid in freestanding mode.
const LINUX_USERSPACE_SYSCALLS: &[(u64, &str)] = &[
    (17, "sys_getcwd"),
    (23, "sys_dup"),
    (29, "sys_ioctl"),
    (34, "sys_mkdirat"),
    (35, "sys_unlinkat"),
    (48, "sys_faccessat"),
    (49, "sys_chdir"),
    (56, "sys_openat"),
    (57, "sys_close"),
    (62, "sys_lseek"),
    (63, "sys_read"),
    (64, "sys_write"),
    (65, "sys_readv"),
    (66, "sys_writev"),
    (80, "sys_fstat"),
    (93, "sys_exit"),
    (94, "sys_exit_group"),
    (96, "sys_set_tid_address"),
    (160, "sys_uname"),
    (172, "sys_getpid"),
    (214, "sys_brk"),
    (222, "sys_mmap"),
    (226, "sys_mprotect"),
];

fn check_freestanding_asm(program: &Program) -> Vec<Diagnostic> {
    let mut diags: Vec<Diagnostic> = Vec::new();
    let mut has_external_main = false;

    for decl in &program.declarations {
        if let DeclNode::Function {
            name,
            is_extern,
            body,
            ..
        } = &decl.decl
        {
            if *is_extern && name == "main" {
                has_external_main = true;
            }
            if let Some(block) = body {
                check_asm_in_block(block, &mut diags);
            }
        }
    }

    if has_external_main {
        diags.push(
            Diagnostic::new(
                DiagnosticLevel::Warning,
                "`external main` declaration found in freestanding mode",
            )
            .with_note(
                "freestanding builds do not call `main`; \
                 use a custom entry point (e.g., `kmain`) instead",
            ),
        );
    }

    diags
}

fn check_asm_in_block(block: &Block, diags: &mut Vec<Diagnostic>) {
    for stmt in &block.statements {
        check_asm_in_stmt(stmt, diags);
    }
}

fn check_asm_in_stmt(stmt: &Statement, diags: &mut Vec<Diagnostic>) {
    match stmt {
        Statement::AsmBlock { ops } => {
            let lines: Vec<String> = ops
                .iter()
                .filter_map(|op| match op {
                    crate::ast::AsmOp::Raw(line) => Some(line.clone()),
                    _ => None,
                })
                .collect();
            check_asm_lines(&lines, diags);
        }
        Statement::Block(b) => check_asm_in_block(b, diags),
        Statement::If {
            then_block,
            else_branch,
            ..
        } => {
            check_asm_in_block(then_block, diags);
            if let Some(else_stmt) = else_branch {
                check_asm_in_stmt(else_stmt, diags);
            }
        }
        Statement::While { body, .. } => check_asm_in_block(body, diags),
        _ => {}
    }
}

fn check_asm_lines(lines: &[String], diags: &mut Vec<Diagnostic>) {
    let has_ecall = lines
        .iter()
        .any(|l| l.split_whitespace().next() == Some("ecall"));

    if !has_ecall {
        return;
    }

    for line in lines {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .to_lowercase()
            .strip_prefix("li")
            .and_then(|s| s.trim_start().strip_prefix("a7"))
            .and_then(|s| s.trim_start().strip_prefix(','))
        {
            let num_str = rest.trim();
            if let Ok(n) = num_str.parse::<u64>()
                && let Some(&(_, name)) = LINUX_USERSPACE_SYSCALLS.iter().find(|&&(id, _)| id == n)
            {
                diags.push(
                    Diagnostic::new(
                        DiagnosticLevel::Warning,
                        format!("asm block invokes Linux userspace syscall {n} ({name}) via ecall"),
                    )
                    .with_note(
                        "freestanding builds have no kernel servicing Linux syscalls; use MMIO \
                             or SBI firmware ecalls (extension IDs >= 0x10) instead",
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use crate::compiler::HighLevelCompiler;
    use crate::lexer::Lexer;
    use crate::parser::Parser;
    use crate::token::Token;
    use crate::{CompileConfig, Diagnostic, HllCompiler, HllOutput, TargetMode};

    fn compile_hll(source: &str) -> Result<HllOutput, Vec<Diagnostic>> {
        HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(source)
    }

    #[test]
    fn disabling_debug_artifacts_preserves_compiled_ir() {
        let source = "main: () -> i32 { return 7 }";
        let debug = HllCompiler::new(CompileConfig::default())
            .compile(source)
            .expect("compile");
        let lean = HllCompiler::new(CompileConfig::default())
            .without_debug_artifacts()
            .compile(source)
            .expect("compile");
        assert!(!debug.tokens_display.is_empty());
        assert!(!debug.ast_display.is_empty());
        assert!(lean.tokens_display.is_empty());
        assert!(lean.ast_display.is_empty());
        assert_eq!(debug.ir.to_string(), lean.ir.to_string());
    }

    fn fixture_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../programs/test/fixtures")
    }

    fn collect_hll_fixtures(root: &Path) -> Vec<PathBuf> {
        let mut fixtures = Vec::new();
        let mut stack = vec![root.to_path_buf()];

        while let Some(dir) = stack.pop() {
            let entries = fs::read_dir(&dir)
                .unwrap_or_else(|err| panic!("failed to read fixture directory {dir:?}: {err}"));

            for entry in entries {
                let entry = entry.unwrap_or_else(|err| {
                    panic!("failed to read directory entry in {dir:?}: {err}")
                });
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|ext| ext.to_str()) == Some("hll") {
                    fixtures.push(path);
                }
            }
        }

        fixtures.sort();
        fixtures
    }

    fn lex_source(source: &str) -> Vec<Token<'_>> {
        let mut lexer = Lexer::new(source);
        let mut tokens = Vec::new();

        loop {
            let token = lexer.next_token();
            let is_eof = matches!(token, Token::Eof);
            tokens.push(token);
            if is_eof {
                break;
            }
        }

        tokens
    }

    fn lex_fixture(file_name: &str) -> Vec<Token<'static>> {
        let path = fixture_root().join(file_name);
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
        let source: &'static str = Box::leak(source.into_boxed_str());
        lex_source(source)
    }

    fn parse_fixture(file_name: &str) -> Result<crate::ast::Program, String> {
        let path = fixture_root().join(file_name);
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
        let source: &'static str = Box::leak(source.into_boxed_str());

        let tokens = lex_source(source);
        let mut parser = Parser::new(tokens);
        parser.parse_program().map_err(|err| format!("{err}"))
    }

    fn contains_token<F>(tokens: &[Token<'_>], predicate: F) -> bool
    where
        F: Fn(&Token<'_>) -> bool,
    {
        tokens.iter().any(predicate)
    }

    #[test]
    fn compiles_generic_named_struct_literal() {
        // `Box<i32> { .. }` must parse the `<i32>` as generic args (not `<`/`>`
        // comparisons) and specialize the struct end to end.
        let src = "\
struct Box<T> {
    value: T
}

main: () -> i32 {
    b: Box<i32> = Box<i32> { .value = 42 }
    return b.value
}
";
        compile_hll(src).expect("generic named struct literal should compile");
    }

    #[test]
    fn inline_asm_bridges_resolve_parameters_locals_fields_globals_and_addresses() {
        let output = compile_hll(
            r#"
global: u64 = 7
struct Pair { first: u64, second: u64 }

bridge: (arg: u64) -> u64 {
    pair: Pair = Pair { .first = 1, .second = 2 }
    result: u64 = 0
    asm {
        mv a0, $arg
        mv $pair.second, a0
        la a1, $pair
        mv a2, $global
        mv $result, a0
    }
    return result
}

main: () -> i32 { return bridge(9) as i32 }
"#,
        )
        .expect("typed asm bridges should compile");
        let ir = output.ir.to_string();
        assert!(ir.contains("mv a0, $arg_ptr;"), "{ir}");
        assert!(ir.contains("mv $pair + 8, a0;"), "{ir}");
        assert!(ir.contains("la a1, $pair;"), "{ir}");
        assert!(ir.contains("mv a2, &global;"), "{ir}");
    }

    #[test]
    fn inline_asm_one_line_bridge_uses_the_shadowing_local() {
        let output = compile_hll(
            r#"
value: i64 = 3
main: () -> i32 {
    value: i64 = 9
    asm { mv $value, sp }
    return 0
}
"#,
        )
        .expect("one-line bridge should compile");
        let function = output
            .ir
            .functions
            .iter()
            .find(|function| function.name == "main")
            .unwrap();
        let place = function
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find_map(|instruction| match instruction {
                crate::ir::IrInstruction::InlineAsm { ops } => ops.iter().find_map(|op| match op {
                    crate::ir::IrAsmOp::Store { place, .. } => Some(place),
                    _ => None,
                }),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            place.local,
            Some(crate::ir::IrRegister::Named("value".to_owned()))
        );
        assert!(place.symbol.is_none());
    }

    #[test]
    fn inline_asm_bridge_rejections_are_precise() {
        let cases = [
            ("mv a0, $missing", "asm place `$missing` is not in scope"),
            ("mv $LIMIT, a0", "asm place `$LIMIT` has no storage"),
            ("mv a0, $pair", "not integer-like scalar storage"),
            ("mv a0, $pair.nope", "has no field `nope`"),
            ("mv a0, $fraction", "not integer-like scalar storage"),
            ("mv fa0, $value", "is not an integer register"),
            ("mv sp, $value", "cannot write `sp`"),
            ("add a0, $value, a1", "only valid on `mv`/`la` bridge"),
            (
                "mv $value, $value",
                "cannot move between two `$place` operands",
            ),
        ];
        for (instruction, expected) in cases {
            let source = format!(
                "const LIMIT = 4\nstruct Pair {{ field: i64 }}\nmain: () -> i32 {{\n\
                 pair: Pair = Pair {{ .field = 0 }}\nfraction: f64 = 1.0\nvalue: i64 = 0\n\
                 asm {{ {instruction} }}\nreturn 0\n}}"
            );
            let diagnostics = match compile_hll(&source) {
                Ok(_) => panic!("invalid bridge must fail"),
                Err(diagnostics) => diagnostics,
            };
            let messages = diagnostics
                .iter()
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                messages.contains(expected),
                "expected `{expected}` in:\n{messages}"
            );
        }
    }

    #[test]
    fn all_high_level_language_fixtures_lex_to_eof() {
        let fixtures = collect_hll_fixtures(&fixture_root());
        assert!(!fixtures.is_empty(), "expected at least one .hll fixture");

        for path in fixtures {
            let source = fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
            let tokens = lex_source(&source);

            assert!(
                matches!(tokens.last(), Some(Token::Eof)),
                "{path:?} did not end with EOF"
            );
            assert!(
                tokens
                    .iter()
                    .any(|token| matches!(token, Token::StatementTerminator)),
                "{path:?} did not contain any statement terminators"
            );
        }
    }

    #[test]
    fn test1_hll_lexes_comments_newlines_and_return() {
        let tokens = lex_fixture("lexer/01_comments_and_newlines.hll");

        assert!(contains_token(&tokens, |t| matches!(t, Token::Ident("x"))));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Ident("y"))));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Ident("z"))));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Return)));
        assert!(
            tokens
                .iter()
                .filter(|t| matches!(t, Token::StatementTerminator))
                .count()
                >= 4
        );
        assert!(matches!(tokens.last(), Some(Token::Eof)));
    }

    #[test]
    fn test2_hll_lexes_struct_and_pointer_syntax() {
        let tokens = lex_fixture("parser/02_structs_and_pointers.hll");

        assert!(contains_token(&tokens, |t| matches!(t, Token::Struct)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::LBrace)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Ampersand)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Defer)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::If)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Return)));
        assert!(matches!(tokens.last(), Some(Token::Eof)));
    }

    #[test]
    fn test3_hll_lexes_nested_access_and_control_flow() {
        let tokens = lex_fixture("parser/03_nested_access_and_control_flow.hll");

        assert!(contains_token(&tokens, |t| matches!(t, Token::Struct)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::While)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Break)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Or)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::And)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Not)));
        assert!(matches!(tokens.last(), Some(Token::Eof)));
    }

    #[test]
    fn test4_hll_lexes_multi_return_and_destructuring() {
        let tokens = lex_fixture("parser/04_tuple_returns.hll");

        assert!(contains_token(&tokens, |t| matches!(
            t,
            Token::Ident("divide")
        )));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Comma)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::LBrace)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::RBrace)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Colon)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::If)));
        assert!(contains_token(&tokens, |t| matches!(t, Token::Return)));
        assert!(matches!(tokens.last(), Some(Token::Eof)));
    }

    #[test]
    fn test1_hll_parser_success_and_ast_validation() {
        let program =
            parse_fixture("lexer/01_comments_and_newlines.hll").expect("failed to parse test1.hll");

        assert_eq!(
            program.declarations.len(),
            3,
            "expected 3 declarations in test1.hll"
        );
        assert_eq!(
            program.statements.len(),
            1,
            "expected 1 statement in test1.hll"
        );

        use crate::ast::*;

        match &program.declarations[0].decl {
            DeclNode::Variable { name, .. } => assert_eq!(name, "x"),
            _ => panic!("Expected VariableDecl for x"),
        }

        match &program.declarations[1].decl {
            DeclNode::Variable { name, .. } => assert_eq!(name, "y"),
            _ => panic!("Expected VariableDecl for y"),
        }

        match &program.declarations[2].decl {
            DeclNode::Variable { name, init, .. } => {
                assert_eq!(name, "z");
                assert!(init.is_some(), "z should have an initializer");
                if let Expression::Binary { op, .. } = init.as_ref().unwrap() {
                    assert_eq!(*op, BinaryOp::Add, "Expected Add operation for z");
                } else {
                    panic!("Expected Binary expression for z init");
                }
            }
            _ => panic!("Expected VariableDecl for z"),
        }

        match &program.statements[0] {
            Statement::Return(Some(expr)) => {
                if let Expression::Primary(PrimaryExpr::Identifier(id)) = expr {
                    assert_eq!(id, "z");
                } else {
                    panic!("Expected return to yield identifier 'z'");
                }
            }
            _ => panic!("Expected Return statement"),
        }
    }

    #[test]
    fn test2_hll_parser_success_and_ast_validation() {
        let program =
            parse_fixture("parser/02_structs_and_pointers.hll").expect("failed to parse test2.hll");

        assert_eq!(
            program.declarations.len(),
            2,
            "Expected 2 declarations (Node struct, main function)"
        );

        use crate::ast::*;

        match &program.declarations[0].decl {
            DeclNode::Struct { name, .. } => assert_eq!(name, "Node"),
            _ => panic!("Expected Struct Node declaration"),
        }

        match &program.declarations[1].decl {
            DeclNode::Function { name, body, .. } => {
                assert_eq!(name, "main");
                assert!(body.is_some(), "main should have a block");
                let statements = &body.as_ref().unwrap().statements;
                assert_eq!(statements.len(), 7, "Expected 7 statements in main");
            }
            _ => panic!("Expected Function main declaration"),
        }
    }

    #[test]
    fn test3_hll_parser_success_and_ast_validation() {
        let program = parse_fixture("parser/03_nested_access_and_control_flow.hll")
            .expect("failed to parse test3.hll");

        assert_eq!(
            program.declarations.len(),
            2,
            "Expected Container, stress_test"
        );

        use crate::ast::*;

        match &program.declarations[0].decl {
            DeclNode::Struct { name, .. } => assert_eq!(name, "Container"),
            _ => panic!("Expected Struct Container declaration"),
        }

        match &program.declarations[1].decl {
            DeclNode::Function { name, .. } => assert_eq!(name, "stress_test"),
            _ => panic!("Expected Function stress_test declaration"),
        }
    }

    #[test]
    fn test4_hll_parser_success_and_ast_validation() {
        let program =
            parse_fixture("parser/04_tuple_returns.hll").expect("failed to parse test4.hll");

        assert_eq!(program.declarations.len(), 2, "Expected divide, start");

        use crate::ast::*;

        match &program.declarations[0].decl {
            DeclNode::Function {
                name, return_type, ..
            } => {
                assert_eq!(name, "divide");
                assert!(
                    matches!(return_type, Some(ReturnType::Single(Type::Struct(_)))),
                    "divide should return an inline struct"
                );
            }
            _ => panic!("Expected Function divide declaration"),
        }

        match &program.declarations[1].decl {
            DeclNode::Function { name, body, .. } => {
                assert_eq!(name, "start");
                let block = body.as_ref().expect("start should have a body");
                let statements = &block.statements;
                assert_eq!(statements.len(), 2, "Expected 2 statements in start");
                assert!(matches!(
                    statements[0],
                    Statement::Expression(Expression::Assignment { .. })
                ));
                assert!(matches!(statements[1], Statement::If { .. }));
            }
            _ => panic!("Expected Function start declaration"),
        }
    }

    #[test]
    fn test5_hll_parser_reordered_and_partial_struct_destructuring() {
        let program = parse_fixture("parser/05_destructuring_order_and_partial_binding.hll")
            .expect("failed to parse test5.hll");

        assert_eq!(program.declarations.len(), 3, "Expected Pair, pair, main");

        use crate::ast::*;

        match &program.declarations[2].decl {
            DeclNode::Function { name, body, .. } => {
                assert_eq!(name, "main");
                let block = body.as_ref().expect("main should have a body");
                assert_eq!(
                    block.statements.len(),
                    3,
                    "Expected two destructures and a return"
                );

                let first_assign = match &block.statements[0] {
                    Statement::Expression(Expression::Assignment { target, .. }) => target,
                    other => panic!("expected first destructuring assignment, got {other:?}"),
                };
                match first_assign.as_ref() {
                    AssignTarget::StructDestructure(fields) => {
                        assert_eq!(fields.len(), 2);
                        assert_eq!(fields[0].name, Some("second".to_string()));
                        assert_eq!(fields[1].name, Some("first".to_string()));
                    }
                    other => panic!("unexpected first destructuring target: {other:?}"),
                }

                let second_assign = match &block.statements[1] {
                    Statement::Expression(Expression::Assignment { target, .. }) => target,
                    other => panic!("expected second destructuring assignment, got {other:?}"),
                };
                match second_assign.as_ref() {
                    AssignTarget::StructDestructure(fields) => {
                        assert_eq!(fields.len(), 1);
                        assert_eq!(fields[0].name, Some("first".to_string()));
                    }
                    other => panic!("unexpected second destructuring target: {other:?}"),
                }
            }
            _ => panic!("Expected Function main declaration"),
        }
    }

    #[test]
    fn test1_hll_compiles_to_ir_with_arithmetic() {
        let path = fixture_root().join("lexer/01_comments_and_newlines.hll");
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
        let source: &'static str = Box::leak(source.into_boxed_str());

        let tokens = lex_source(source);
        let mut parser = Parser::new(tokens);
        let program = parser.parse_program().expect("failed to parse test1.hll");

        let mut compiler = HighLevelCompiler::new();
        let ir_program = compiler
            .compile_program(&program)
            .expect("failed to compile test1.hll");

        let ir_text = format!("{ir_program}");
        println!(
            "=== test1.hll IR OUTPUT ===\n{}",
            if ir_text.is_empty() {
                "(empty - only declarations)"
            } else {
                &ir_text
            }
        );
    }

    #[test]
    fn struct_field_of_specialized_generic_struct_lowers() {
        // A non-generic struct holding a specialized generic struct must
        // lower field access through the nested specialization.
        let source = r#"
struct Vec<T> { ptr: T*, len: u64, capacity: u64 }
struct Holder { bytes: Vec<u8> }
len_of: (h: Holder*) -> u64 { return h.bytes.len }
main: () -> i32 {
    h: Holder = { .bytes = { .ptr = null, .len = 3, .capacity = 0 } }
    return len_of(&h) as i32
}
"#;
        compile_hll(source).expect("nested specialized struct field compiles");
    }

    #[test]
    fn source_line_markers_thread_from_hll_to_ir() {
        // Each body statement is on its own line; markers should carry those lines
        // (1-based, prelude-free) tagged with the configured source file.
        let source = "add: () -> i32 {\n    x: i32 = 1\n    y: i32 = 2\n    return x + y\n}\n";
        let out = HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            source_file: Some("prog.hll".to_owned()),
            ..CompileConfig::default()
        })
        .compile(source)
        .expect("compile add()");

        let marks: Vec<(String, u32)> = out
            .ir
            .functions
            .iter()
            .flat_map(|f| f.blocks.iter())
            .flat_map(|b| b.instructions.iter())
            .filter_map(|inst| match inst {
                crate::ir::IrInstruction::SourceLine { file, line } => Some((file.clone(), *line)),
                _ => None,
            })
            .collect();

        assert!(
            marks.contains(&("prog.hll".to_owned(), 2)),
            "x := 1 -> line 2: {marks:?}"
        );
        assert!(
            marks.contains(&("prog.hll".to_owned(), 3)),
            "y := 2 -> line 3: {marks:?}"
        );
        assert!(
            marks.contains(&("prog.hll".to_owned(), 4)),
            "return -> line 4: {marks:?}"
        );
    }

    #[test]
    fn lowering_diagnostics_carry_a_source_span() {
        // A duplicate struct-literal field is caught during IR lowering; the
        // diagnostic should point at the statement line and quote its text.
        let source = "\
struct Point { x: i32, y: i32 }
main: () -> i32 {
    value := Point { .x = 1, .x = 2 }
    return 0
}
";
        // strict:false so the IR-lowering check reports it, exercising the
        // lowering span path rather than the semantic analyzer's.
        let compiler = HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: false,
            source_file: Some("prog.hll".to_owned()),
            ..CompileConfig::default()
        });
        let errors = match compiler.compile(source) {
            Ok(_) => panic!("duplicate field must fail"),
            Err(errors) => errors,
        };
        let diag = errors
            .iter()
            .find(|d| d.message.contains("duplicate field `x`"))
            .expect("duplicate-field diagnostic");
        let span = diag.span.as_ref().expect("diagnostic carries a span");
        assert_eq!(span.line, 3);
        assert!(span.source_line.contains("Point { .x = 1, .x = 2 }"));
        let rendered = diag.render("prog.hll");
        assert!(rendered.contains("\n3 |"), "no source line row: {rendered}");
        assert!(rendered.contains('^'), "no caret row: {rendered}");
    }

    #[test]
    fn dead_statement_warning_carries_a_source_span() {
        // A statement after a terminator is a lowering warning; it should point
        // at the dead statement's line, not the previous one.
        let source = "\
main: () -> i32 {
    return 0
    value := 1
    return value
}
";
        let compiler = HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: false,
            source_file: Some("prog.hll".to_owned()),
            ..CompileConfig::default()
        });
        let out = compiler
            .compile(source)
            .expect("dead code is a warning, not an error");
        let diag = out
            .diagnostics
            .iter()
            .find(|d| d.message.contains("after terminator"))
            .expect("dead-statement warning");
        let span = diag.span.as_ref().expect("warning carries a span");
        assert_eq!(span.line, 3);
        assert!(span.source_line.contains("value := 1"));
    }

    #[test]
    fn semantic_diagnostics_carry_a_source_span() {
        // A duplicate binding is a semantic-analyzer error (strict mode); it now
        // points at the offending statement line, not just the message.
        let source = "\
main: () -> i32 {
    value := 1
    value := 2
    return value
}
";
        let errors = match compile_hll(source) {
            Ok(_) => panic!("duplicate binding must fail"),
            Err(errors) => errors,
        };
        let diag = errors
            .iter()
            .find(|d| d.message.contains("duplicate"))
            .expect("duplicate-binding diagnostic");
        let span = diag.span.as_ref().expect("diagnostic carries a span");
        assert_eq!(span.line, 3);
        assert!(span.source_line.contains("value := 2"));
    }

    #[test]
    fn semantic_errors_narrow_the_caret_to_the_offending_token() {
        let source = "\
main: () -> i32 {
    return bogus
}
";
        let errors = match compile_hll(source) {
            Ok(_) => panic!("undefined identifier must fail"),
            Err(errors) => errors,
        };
        let diag = errors
            .iter()
            .find(|d| d.message.contains("Undefined identifier: bogus"))
            .expect("undefined-identifier diagnostic");
        let span = diag.span.as_ref().expect("diagnostic carries a span");
        assert_eq!(span.line, 2);
        let start = span.col as usize - 1;
        assert_eq!(
            &span.source_line[start..start + span.len as usize],
            "bogus",
            "caret narrowed to the identifier, not the whole statement"
        );
    }

    #[test]
    fn test2_hll_compiles_to_ir_with_pointers_and_structs() {
        let path = fixture_root().join("parser/02_structs_and_pointers.hll");
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
        let source: &'static str = Box::leak(source.into_boxed_str());

        let tokens = lex_source(source);
        let mut parser = Parser::new(tokens);
        let program = parser.parse_program().expect("failed to parse test2.hll");

        let mut compiler = HighLevelCompiler::new();
        let ir_program = compiler
            .compile_program(&program)
            .expect("failed to compile test2.hll");

        let ir_text = format!("{ir_program}");
        assert!(
            ir_text.contains("define main("),
            "IR should contain main function"
        );
        assert!(
            ir_text.contains("*") || ir_text.contains("Node"),
            "IR should contain pointer types or struct references"
        );
        println!("=== test2.hll IR OUTPUT ===\n{ir_text}");
    }

    #[test]
    fn test3_hll_compiles_to_ir_with_control_flow() {
        let path = fixture_root().join("parser/03_nested_access_and_control_flow.hll");
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
        let source: &'static str = Box::leak(source.into_boxed_str());

        let tokens = lex_source(source);
        let mut parser = Parser::new(tokens);
        let program = parser.parse_program().expect("failed to parse test3.hll");

        let mut compiler = HighLevelCompiler::new();
        let ir_program = compiler
            .compile_program(&program)
            .expect("failed to compile test3.hll");

        let ir_text = format!("{ir_program}");
        assert!(
            ir_text.contains("define stress_test("),
            "IR should contain stress_test function"
        );
        assert!(
            ir_text.contains("jump") || ir_text.contains("branch"),
            "IR should contain control flow instructions"
        );
        println!("=== test3.hll IR OUTPUT ===\n{ir_text}");
    }

    #[test]
    fn test4_hll_compiles_to_ir_with_multiple_returns() {
        let path = fixture_root().join("parser/04_tuple_returns.hll");
        let source = fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read fixture {path:?}: {err}"));
        let source: &'static str = Box::leak(source.into_boxed_str());

        let tokens = lex_source(source);
        let mut parser = Parser::new(tokens);
        let program = parser.parse_program().expect("failed to parse test4.hll");

        let mut compiler = HighLevelCompiler::new();
        let ir_program = compiler
            .compile_program(&program)
            .expect("failed to compile test4.hll");

        let ir_text = format!("{ir_program}");
        assert!(
            ir_text.contains(" divide("),
            "IR should contain divide function"
        );
        assert!(
            ir_text.contains("define start("),
            "IR should contain start function"
        );
        println!("=== test4.hll IR OUTPUT ===\n{ir_text}");
    }

    #[test]
    fn array_index_is_a_value_place_and_addressable() {
        let output = compile_hll(
            r#"
main: () -> i32 {
    arr: i32[2] = [4, 5]
    arr[1] = 7
    first: i32* = &arr[0]
    return arr[0] + arr[1] + @first
}
"#,
        )
        .expect("indexed places should compile");

        let ir = format!("{}", output.ir);
        assert!(
            ir.contains("index i32"),
            "expected indexed address IR: {ir}"
        );
        assert!(
            ir.contains("load i32"),
            "expected indexed value load IR: {ir}"
        );
        assert!(
            ir.contains("store i32"),
            "expected indexed assignment IR: {ir}"
        );
    }

    #[test]
    fn computed_pointer_dereference_is_assignable() {
        let output = compile_hll(
            r#"
main: () -> i32 {
    arr: i32[2] = [4, 5]
    base: i32* = &arr[0]
    i := 1
    @(base + i) = 9
    return arr[1]
}
"#,
        )
        .expect("computed pointer dereference should compile");

        let ir = format!("{}", output.ir);
        assert!(
            ir.contains("store i32 9"),
            "expected store through computed pointer: {ir}"
        );
    }

    #[test]
    fn pointer_member_access_loads_the_field_value() {
        compile_hll(
            r#"
struct Point {
    x: i32
    y: i32
}

main: () -> i32 {
    point: Point* = new(Point)
    point.x = 9
    return point.x
}
"#,
        )
        .expect("pointer member auto-deref should compile");
    }

    #[test]
    fn address_of_rejects_non_place_temporaries() {
        let result = compile_hll(
            r#"
main: () -> i32 {
    ptr: i32* = &(1 + 2)
    return 0
}
"#,
        );
        let errors = match result {
            Ok(_) => panic!("taking the address of a temporary must fail"),
            Err(errors) => errors,
        };

        assert!(
            errors
                .iter()
                .any(|d| d.message.contains("address-of requires a place")),
            "unexpected diagnostics: {errors:?}"
        );
    }

    #[test]
    fn inferred_bindings_lower_with_concrete_types() {
        let output = compile_hll(
            r#"
noop: () {
    return
}

main: () -> i32 {
    number := 40
    values := [1, 2]
    pointer := &values[1]
    noop()
    return number + @pointer
}
"#,
        )
        .expect("inferred bindings should compile");

        let ir = format!("{}", output.ir);
        assert!(ir.contains("; inferred local var: number"));
        assert!(ir.contains("; inferred local var: values"));
        assert!(ir.contains("; inferred local var: pointer"));
        assert!(ir.contains("$number = stack_alloc i32"));
        assert!(ir.contains("$values = stack_alloc i32[2]"));
        assert!(ir.contains("$pointer = stack_alloc i32*"));
    }

    #[test]
    fn rejects_duplicate_inferred_binding_in_same_scope() {
        let result = compile_hll(
            r#"
main: () -> i32 {
    value := 1
    value := 2
    return value
}
"#,
        );
        let errors = match result {
            Ok(_) => panic!("duplicate inferred declarations must fail"),
            Err(errors) => errors,
        };

        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("duplicate inferred binding `value`"))
        );
    }

    #[test]
    fn infers_top_level_binding_type() {
        compile_hll(
            r#"
answer := 42

main: () -> i32 {
    return answer
}
"#,
        )
        .expect("top-level inferred bindings should compile");
    }

    #[test]
    fn infers_pointer_named_struct_array_and_generic_types() {
        let output = compile_hll(
            r#"
struct Point { x: i32 }
struct Box<T> { value: T }

main: () -> i32 {
    point_ptr := new(Point)
    point := @point_ptr
    values := [1, 2, 3]
    box_ptr := new(Box<i32>)
    point.x = values[0]
    return point.x
}
"#,
        )
        .expect("inference should preserve aggregate and generic types");

        let ir = output.ir.to_string();
        assert!(ir.contains("type Box<i32>"), "missing specialization: {ir}");
    }

    #[test]
    fn assignment_cannot_create_a_binding() {
        let result = compile_hll(
            r#"
main: () -> i32 {
    typo = 1
    return 0
}
"#,
        );
        let errors = match result {
            Ok(_) => panic!("assignment to an undeclared name must fail"),
            Err(errors) => errors,
        };
        assert!(errors.iter().any(|error| {
            error
                .message
                .contains("assignment target `typo` is not declared")
        }));
    }

    #[test]
    fn explicit_binding_requires_initializer() {
        let result = compile_hll(
            r#"
main: () -> i32 {
    value: i32
    return 0
}
"#,
        );
        let errors = match result {
            Ok(_) => panic!("uninitialized binding must fail"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("require an initializer"))
        );
    }

    #[test]
    fn type_is_restricted_to_aliases() {
        let result = compile_hll(
            r#"
type Point = { x: i32 }
main: () -> i32 { return 0 }
"#,
        );
        let errors = match result {
            Ok(_) => panic!("record declarations must use `struct`"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("`type` is only for aliases"))
        );
    }

    #[test]
    fn named_and_contextual_struct_literals_compile() {
        compile_hll(
            r#"
struct Point {
    x: i32
    y: i32
}

main: () -> i32 {
    named := Point { .y = 2, .x = 1 }
    contextual: Point = { .x = 3, .y = 4 }
    return named.x + named.y + contextual.x + contextual.y
}
"#,
        )
        .expect("canonical struct literals should compile");
    }

    #[test]
    fn named_struct_literal_reports_field_errors() {
        for (literal, expected) in [
            ("Point { .x = 1, .x = 2 }", "duplicate field `x`"),
            ("Point { .x = 1 }", "missing field `y`"),
            ("Point { .x = 1, .y = 2, .z = 3 }", "unknown field `z`"),
        ] {
            let source = format!(
                "struct Point {{ x: i32, y: i32 }}\nmain: () -> i32 {{ value := {literal}\nreturn 0\n}}"
            );
            let errors = match compile_hll(&source) {
                Ok(_) => panic!("invalid literal unexpectedly compiled: {literal}"),
                Err(errors) => errors,
            };
            assert!(
                errors.iter().any(|error| error.message.contains(expected)),
                "expected `{expected}` for `{literal}`, got {errors:?}"
            );
        }
    }

    #[test]
    fn contextual_struct_literal_zero_fills_missing_fields() {
        let output = compile_hll(
            r#"
struct Point { x: i32, y: i32 }

main: () -> i32 {
    point: Point = { .x = 7, .. }
    point = { .y = 9, .. }
    return point.x + point.y
}
"#,
        )
        .expect("contextual literals should default omitted fields to zero");
        let ir = output.ir.to_string();
        assert!(ir.contains("store i32 0"), "missing zero fill in IR: {ir}");
    }

    // A struct literal may initialize a fixed-array field; the inferred and
    // declared element types must match instead of diverging (bug 22).
    #[test]
    fn struct_literal_initializes_array_field() {
        let output = compile_hll(
            r#"
struct Bucket { items: i32[3] }

main: () -> i32 {
    bucket: Bucket = { .items = [40, 1, 1] }
    return bucket.items[0]
}
"#,
        )
        .expect("array-typed field initialization should compile");
        let _ = output.ir.to_string();
    }

    // `for ... in` accepts a non-identifier operand (a field of array type) by
    // binding it once, not only a bare name (bug 23).
    #[test]
    fn for_each_over_field_of_array_type() {
        compile_hll(
            r#"
struct Bucket { items: i32[3] }

main: () -> i32 {
    bucket: Bucket = { .items = [40, 1, 1] }
    total: i32 = 0
    for value in bucket.items {
        total = total + value
    }
    return total
}
"#,
        )
        .expect("for-in over an array-typed field should compile");
    }

    #[test]
    fn contextual_struct_literal_validates_fields() {
        for (literal, expected) in [
            ("{ .x = 1, .x = 2 }", "duplicate field `x`"),
            ("{ .z = 1 }", "unknown field `z`"),
            ("{ .x = true }", "field `x` expects `i32`"),
        ] {
            let source = format!(
                "struct Point {{ x: i32, y: i32 }}\nmain: () -> i32 {{ value: Point = {literal}\nreturn 0\n}}"
            );
            let errors = match compile_hll(&source) {
                Ok(_) => panic!("invalid contextual literal compiled: {literal}"),
                Err(errors) => errors,
            };
            assert!(
                errors.iter().any(|error| error.message.contains(expected)),
                "expected `{expected}`, got {errors:?}"
            );
        }
    }

    #[test]
    fn propagates_struct_context_through_arguments_and_returns() {
        compile_hll(
            r#"
struct Point { x: i32, y: i32 }

make_point: () -> Point {
    return { .x = 5, .. }
}

sum_point: (point: Point) -> i32 {
    return point.x + point.y
}

main: () -> i32 {
    return sum_point({ .y = 7, .. }) + sum_point(make_point())
}
"#,
        )
        .expect("argument and return types should contextualize anonymous literals");
    }

    #[test]
    fn contextual_slice_literal_constructs_fat_pointer() {
        let output = compile_hll(
            r#"
make_slice: (ptr: u8*, len: u64) -> u8[] {
    return { .ptr = ptr, .len = len }
}

main: () -> i32 {
    bytes: u8[3] = [1, 2, 3]
    view: u8[] = { .ptr = &bytes[0], .len = 3 }
    return 0
}
"#,
        )
        .expect("contextual slice literals should compile");
        let ir = output.ir.to_string();
        assert!(
            ir.contains("stack_alloc i8[]"),
            "slice allocation missing: {ir}"
        );
        assert!(
            ir.contains("store i8*"),
            "slice pointer store missing: {ir}"
        );
        assert!(ir.contains("+ 8"), "slice length store missing: {ir}");
    }

    #[test]
    fn contextual_slice_literal_validates_fields() {
        let errors = match compile_hll(
            r#"
make_slice: (ptr: u8*) -> u8[] {
    return { .data = ptr, .len = 1 }
}
"#,
        ) {
            Ok(_) => panic!("invalid slice literal unexpectedly compiled"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("unknown field `data`")),
            "expected an unknown-field diagnostic, got {errors:?}"
        );
    }

    #[test]
    fn rejects_anonymous_literal_without_context() {
        let errors = match compile_hll(
            r#"
main: () -> i32 {
    value := { .x = 1 }
    return 0
}
"#,
        ) {
            Ok(_) => panic!("anonymous literal cannot infer its own nominal type"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("cannot infer `value`"))
        );
    }

    #[test]
    fn monomorphizes_explicit_generic_function_calls() {
        let output = compile_hll(
            r#"
identity: <T>(value: T) -> T {
    return value
}

main: () -> i32 {
    return identity<i32>(42)
}
"#,
        )
        .expect("explicit generic call should compile");
        let ir = output.ir.to_string();
        assert!(ir.contains("identity__i32"), "missing specialization: {ir}");
        assert!(
            !ir.contains("identity<T>"),
            "generic template leaked to IR: {ir}"
        );
    }

    #[test]
    fn lowers_function_pointer_assignment_and_call() {
        let output = compile_hll(
            r#"
type BinaryOp = (i32, i32) -> i32

add: (a: i32, b: i32) -> i32 {
    return a + b
}

main: () -> i32 {
    op: BinaryOp = add
    return op(2, 3)
}
"#,
        )
        .expect("function pointer assignment and indirect call should compile");
        let ir = output.ir.to_string();
        assert!(
            ir.contains("function_addr add"),
            "missing function address: {ir}"
        );
        assert!(ir.contains("indirect_call"), "missing indirect call: {ir}");
    }

    #[test]
    fn lowers_name_only_destructuring_binding() {
        let output = compile_hll(
            r#"
struct Pair { quo: i32, rem: i32 }

make_pair: () -> Pair {
    return Pair { .quo = 3, .rem = 1 }
}

main: () -> i32 {
    { quo, remainder = rem } := make_pair()
    return quo + remainder - 4
}
"#,
        )
        .expect("name-only destructuring should compile");
        let ir = output.ir.to_string();
        assert!(
            ir.contains("$quo = stack_alloc i32"),
            "missing shorthand binding: {ir}"
        );
        assert!(
            ir.contains("$remainder = stack_alloc i32"),
            "missing renamed binding: {ir}"
        );
    }

    #[test]
    fn lowers_non_capturing_lambda_to_private_function() {
        let output = compile_hll(
            r#"
apply: (callback: (i32) -> i32, value: i32) -> i32 {
    return callback(value)
}

main: () -> i32 {
    callback: (i32) -> i32 = (value: i32) -> i32 { return value + 1 }
    return apply(callback, 41) - 42
}
"#,
        )
        .expect("non-capturing lambda should compile");
        let ir = output.ir.to_string();
        assert!(
            ir.contains("define __hll_lambda_0($value: i32) -> i32"),
            "missing lambda: {ir}"
        );
        assert!(
            ir.contains("function_addr __hll_lambda_0"),
            "missing lambda coercion: {ir}"
        );
    }

    #[test]
    fn rejects_lambda_capture() {
        let errors = match compile_hll(
            r#"
main: () -> i32 {
    captured: i32 = 41
    callback: (i32) -> i32 = (value: i32) -> i32 { return value + captured }
    return callback(1)
}
"#,
        ) {
            Ok(_) => panic!("capturing lambda must be rejected"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("captured")),
            "missing capture diagnostic: {errors:?}"
        );
    }

    #[test]
    fn lambda_in_generic_function_survives_specialization() {
        let output = compile_hll(
            r#"
shift: <T>(value: T) -> T {
    adjust: (i32) -> i32 = (v: i32) -> i32 { return v + 1 }
    unused: i32 = adjust(41)
    return value
}

main: () -> i32 {
    a: i32 = shift<i32>(1)
    b: i64 = shift<i64>(2 as i64)
    return a + (b as i32)
}
"#,
        )
        .expect("lambda inside a generic function should compile at every instantiation");
        let ir = output.ir.to_string();
        assert!(
            ir.contains("define __hll_lambda_0($v: i32) -> i32"),
            "missing lambda: {ir}"
        );
        // Both specializations reference the one synthesized function.
        assert_eq!(
            ir.matches("define __hll_lambda_0").count(),
            1,
            "lambda must be defined exactly once: {ir}"
        );
    }

    #[test]
    fn rejects_lambda_recursion_through_its_binding() {
        let errors = match compile_hll(
            r#"
main: () -> i32 {
    f: (i32) -> i32 = (v: i32) -> i32 { return f(v) }
    return f(1)
}
"#,
        ) {
            Ok(_) => panic!("lambda recursion through its binding must be rejected"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("captures `f`")),
            "missing recursion diagnostic: {errors:?}"
        );
    }

    #[test]
    fn rejects_legacy_fn_lambda_spelling() {
        let errors = match compile_hll(
            r#"
main: () -> i32 {
    callback: (i32) -> i32 = fn(value: i32) -> i32 { return value }
    return callback(0)
}
"#,
        ) {
            Ok(_) => panic!("legacy fn lambda syntax must be rejected"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| error.message.contains("lambda expressions omit `fn`"))
        );
    }

    #[test]
    fn rejects_wrong_generic_function_arity() {
        let errors = match compile_hll(
            r#"
identity: <T>(value: T) -> T {
    return value
}

main: () -> i32 {
    return identity<i32, i64>(42)
}
"#,
        ) {
            Ok(_) => panic!("wrong generic arity must fail"),
            Err(errors) => errors,
        };
        assert!(
            errors
                .iter()
                .any(|error| { error.message.contains("expects 1 type arguments, got 2") })
        );
    }

    // Regression: a vtable method taking a pointer to a multi-field struct must
    // round-trip through the structural type string despite the `->` arrow.
    #[test]
    fn manual_vtable_dispatches_through_second_method_field() {
        compile_hll(
            r#"
struct Shape { width: i32, height: i32 }
type ShapeMethod = (Shape*) -> i32
struct ShapeVTable { area: ShapeMethod, perimeter: ShapeMethod }
struct ShapeObj { data: Shape*, vtable: ShapeVTable* }

rect_area: (s: Shape*) -> i32 { return s.width * s.height }
rect_perimeter: (s: Shape*) -> i32 { return 2 * (s.width + s.height) }

shape_area: (o: ShapeObj*) -> i32 { return o.vtable.area(o.data) }
shape_perimeter: (o: ShapeObj*) -> i32 { return o.vtable.perimeter(o.data) }

main: () -> i32 { return 0 }
"#,
        )
        .expect("vtable with a second method field should compile");
    }
}

#[cfg(test)]
mod impl_methods {
    use crate::{CompileConfig, HllCompiler, TargetMode};

    // `impl Type { m: (self: Type*, ...) }` desugars to `Type_m`; `recv.m(args)`
    // dispatches statically, including a method calling another method via `self`.
    #[test]
    fn impl_method_call_compiles() {
        let src = r#"
struct Rect { width: i32, height: i32 }
impl Rect {
    area: (self: Rect*) -> i32 { return self.width * self.height }
    scale: (self: Rect*, k: i32) -> i32 { return self.area() * k }
}
main: () -> i32 {
    r: Rect = Rect { .width = 6, .height = 7 }
    if r.area() != 42 { return 1 }
    if r.scale(2) != 84 { return 2 }
    return 0
}
"#;
        let r = HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(src);
        if let Err(e) = r {
            panic!("compile failed: {e:?}");
        }
    }

    // A method call on a generic aggregate specializes the desugared `Box_get`
    // from the receiver type instead of failing to resolve (bug 21).
    #[test]
    fn generic_impl_method_call_compiles() {
        let src = r#"
struct Box<T> { value: T }
impl Box<T> {
    get: (self: Box<T>*) -> T { return self.value }
}
main: () -> i32 {
    holder: Box<i32> = { .value = 42 }
    return holder.get()
}
"#;
        let r = HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(src);
        if let Err(e) = r {
            panic!("compile failed: {e:?}");
        }
    }

    #[test]
    fn callable_field_and_method_collision_is_ambiguous() {
        let source = r#"
struct Service { run: (i32) -> i32 }
impl Service { run: (self: Service*, value: i32) -> i32 { return value } }
identity: (value: i32) -> i32 { return value }
main: () -> i32 {
    service: Service = Service { .run = identity }
    return service.run(1)
}
"#;
        let result = HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(source);
        let errors = match result {
            Ok(_) => panic!("ambiguous member call must be rejected"),
            Err(errors) => errors,
        };
        assert!(
            errors.iter().any(|error| error
                .message
                .contains("ambiguous member call `Service.run`")),
            "unexpected diagnostics: {errors:?}"
        );
    }
}

#[cfg(test)]
mod interfaces {
    use crate::{CompileConfig, Diagnostic, HllCompiler, HllOutput, TargetMode};

    fn compile(source: &str) -> Result<HllOutput, Vec<Diagnostic>> {
        HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(source)
    }

    fn expect_error_containing(source: &str, needle: &str) {
        let errors = match compile(source) {
            Ok(_) => panic!("expected a compile error mentioning {needle:?}"),
            Err(errors) => errors,
        };
        assert!(
            errors.iter().any(|e| e.message.contains(needle)),
            "no error mentions {needle:?}: {errors:?}"
        );
    }

    // A bound satisfied by an `impl` block: the generic specializes and the
    // method call on the bounded parameter resolves statically.
    #[test]
    fn bound_satisfied_by_impl_method_compiles() {
        compile(
            r#"
interface HasArea {
    area: (self: Self*) -> i32
}
struct Rect { width: i32, height: i32 }
impl Rect {
    area: (self: Rect*) -> i32 { return self.width * self.height }
}
largest_area: <T: HasArea>(a: T*, b: T*) -> i32 {
    x := a.area()
    y := b.area()
    if x > y { return x }
    return y
}
main: () -> i32 {
    r1: Rect = Rect { .width = 6, .height = 7 }
    r2: Rect = Rect { .width = 5, .height = 5 }
    return largest_area<Rect>(&r1, &r2)
}
"#,
        )
        .expect("a satisfied bound should compile");
    }

    // A hand-written free function `Type_method` satisfies a bound the same way
    // a desugared `impl` method does.
    #[test]
    fn bound_satisfied_by_free_function_compiles() {
        compile(
            r#"
interface Sized2 {
    size: (self: Self*) -> i32
}
struct Blob { bytes: i32 }
Blob_size: (self: Blob*) -> i32 { return self.bytes }
measure: <T: Sized2>(v: T*) -> i32 { return v.size() }
main: () -> i32 {
    b: Blob = Blob { .bytes = 42 }
    return measure<Blob>(&b)
}
"#,
        )
        .expect("a free-function implementation should satisfy the bound");
    }

    #[test]
    fn missing_method_fails_bound() {
        expect_error_containing(
            r#"
interface HasArea {
    area: (self: Self*) -> i32
}
struct Point { x: i32, y: i32 }
largest: <T: HasArea>(a: T*) -> i32 { return a.area() }
main: () -> i32 {
    p: Point = Point { .x = 1, .y = 2 }
    return largest<Point>(&p)
}
"#,
            "does not implement interface `HasArea`",
        );
    }

    #[test]
    fn mismatched_signature_fails_bound() {
        expect_error_containing(
            r#"
interface HasArea {
    area: (self: Self*) -> i32
}
struct Rect { width: i32, height: i32 }
impl Rect {
    area: (self: Rect*, scale: i32) -> i32 { return self.width * self.height * scale }
}
largest: <T: HasArea>(a: T*) -> i32 { return 0 }
main: () -> i32 {
    r: Rect = Rect { .width = 1, .height = 2 }
    return largest<Rect>(&r)
}
"#,
            "mismatched signature",
        );
    }

    // The typo is caught at the declaration even when nothing instantiates it.
    #[test]
    fn unknown_interface_in_bound_fails_eagerly() {
        expect_error_containing(
            r#"
struct Rect { width: i32 }
largest: <T: NoSuchInterface>(a: T*) -> i32 { return 0 }
main: () -> i32 { return 0 }
"#,
            "unknown interface",
        );
    }

    #[test]
    fn primitive_type_cannot_satisfy_bound() {
        expect_error_containing(
            r#"
interface HasArea {
    area: (self: Self*) -> i32
}
first: <T: HasArea>(a: T*) -> i32 { return 0 }
main: () -> i32 {
    n: i32 = 1
    return first<i32>(&n)
}
"#,
            "only named struct types have methods",
        );
    }

    #[test]
    fn bound_on_struct_generic_is_checked_at_instantiation() {
        expect_error_containing(
            r#"
interface HasArea {
    area: (self: Self*) -> i32
}
struct Wrapper<T: HasArea> { inner: T }
struct Point { x: i32 }
main: () -> i32 {
    wrapped: Wrapper<Point> = Wrapper<Point> { .inner = Point { .x = 1 } }
    return wrapped.inner.x
}
"#,
            "does not implement interface `HasArea`",
        );
    }

    #[test]
    fn bounds_on_struct_enum_and_alias_accept_conforming_types() {
        compile(
            r#"
interface HasArea { area: (self: Self*) -> i32 }
struct Rect { width: i32, height: i32 }
impl Rect { area: (self: Rect*) -> i32 { return self.width * self.height } }
struct Holder<T: HasArea> { value: T }
enum Maybe<T: HasArea> { Value(T), Missing }
type Pointer<T: HasArea> = T*
use_all: (holder: Holder<Rect>, maybe: Maybe<Rect>, pointer: Pointer<Rect>) -> i32 {
    return 0
}
main: () -> i32 { return 0 }
"#,
        )
        .expect("all declaration kinds should accept a conforming argument");
    }

    #[test]
    fn enum_and_alias_bounds_reject_nonconforming_types() {
        for source in [
            r#"
interface HasArea { area: (self: Self*) -> i32 }
struct Point { x: i32 }
enum Maybe<T: HasArea> { Value(T), Missing }
consume: (value: Maybe<Point>) -> i32 { return 0 }
"#,
            r#"
interface HasArea { area: (self: Self*) -> i32 }
struct Point { x: i32 }
type Pointer<T: HasArea> = T*
consume: (value: Pointer<Point>) -> i32 { return 0 }
"#,
        ] {
            expect_error_containing(source, "does not implement interface `HasArea`");
        }
    }

    #[test]
    fn alias_expansion_checks_nested_declaration_bounds() {
        expect_error_containing(
            r#"
interface First { first: (self: Self*) -> i32 }
interface Second { second: (self: Self*) -> i32 }
struct Partial { value: i32 }
impl Partial { first: (self: Partial*) -> i32 { return self.value } }
struct Inner<T: Second> { value: T }
type Alias<T: First> = Inner<T>
consume: (value: Alias<Partial>) -> i32 { return 0 }
"#,
            "does not implement interface `Second`",
        );
    }

    #[test]
    fn alias_cycles_are_reported_separately_from_bounds() {
        expect_error_containing(
            r#"
interface First { first: (self: Self*) -> i32 }
type Left<T: First> = Right<T>
type Right<T: First> = Left<T>
"#,
            "type alias cycle",
        );
    }

    #[test]
    fn associated_const_and_alias_resolve_in_concrete_code() {
        let output = compile(
            r#"
struct Config { value: i32 }
impl Config {
    const MAX = 40
    const TOTAL = MAX + 2
    type Pair = i32[2]
}
main: () -> i32 {
    buf: Config.Pair = [Config.MAX, Config.TOTAL]
    return buf[1]
}
"#,
        )
        .expect("associated projections should compile");
        let ir = output.ir.to_string();
        // Projections inline the initializer; `MAX` appears as its literal and
        // `TOTAL` as `(40) + 2` folded or explicit.
        assert!(ir.contains("40"), "const not inlined: {ir}");
        assert!(
            ir.contains("stack_alloc i32[2]"),
            "alias not substituted: {ir}"
        );
    }

    #[test]
    fn generic_owner_projections_substitute_owner_arguments() {
        let output = compile(
            r#"
struct Matrix<T> { cell: T }
impl Matrix<T> {
    const LANES = 4
    type Row = T[4]
}
main: () -> i32 {
    row: Matrix<i32>.Row = [1, 2, 3, 38]
    return row[3] + Matrix<i32>.LANES
}
"#,
        )
        .expect("generic owner projections should compile");
        let ir = output.ir.to_string();
        assert!(
            ir.contains("stack_alloc i32[4]"),
            "alias not substituted: {ir}"
        );
    }

    #[test]
    fn associated_const_resolves_inside_generic_functions() {
        compile(
            r#"
struct Matrix<T> { cell: T }
impl Matrix<T> { const LANES = 4 }
lanes_of: <T>(unused: T) -> i32 { return Matrix<T>.LANES }
main: () -> i32 { return lanes_of<i32>(0) }
"#,
        )
        .expect("projection with a generic owner argument should fold after specialization");
    }

    #[test]
    fn associated_item_misuse_is_diagnosed() {
        for (source, expected) in [
            (
                r#"
struct Config { value: i32 }
impl Config { const MAX = 8 }
main: () -> i32 {
    buf: Config.MAX = [0]
    return 0
}
"#,
                "is an associated constant, not a type",
            ),
            (
                r#"
struct Config { value: i32 }
impl Config { type Pair = i32[2] }
main: () -> i32 { return Config.Pair }
"#,
                "is an associated type, not a constant",
            ),
            (
                r#"
struct Config { value: i32 }
impl Config { const NAME = "text" }
main: () -> i32 { return Config.NAME }
"#,
                "compile-time scalar expression",
            ),
            (
                r#"
struct Config { value: i32 }
impl Config {
    const A = B
    const B = A
}
main: () -> i32 { return Config.A }
"#,
                "defined in terms of itself",
            ),
            (
                r#"
struct Config { value: i32 }
impl Config {
    const MAX = 1
    const MAX = 2
}
main: () -> i32 { return Config.MAX }
"#,
                "duplicate associated item `Config.MAX`",
            ),
            (
                r#"
struct Config { value: i32 }
export impl Config { const MAX = 8 }
main: () -> i32 { return Config.MAX }
"#,
                "cannot be exported",
            ),
        ] {
            expect_error_containing(source, expected);
        }
    }

    #[test]
    fn nested_bounded_declarations_wait_for_concrete_arguments() {
        compile(
            r#"
interface HasArea { area: (self: Self*) -> i32 }
struct Rect { width: i32, height: i32 }
impl Rect { area: (self: Rect*) -> i32 { return self.width * self.height } }
struct Inner<T: HasArea> { value: T }
struct Outer<T: HasArea> { inner: Inner<T> }
main: () -> i32 {
    value: Outer<Rect> = { .inner = { .value = Rect { .width = 6, .height = 7 } } }
    return 0
}
"#,
        )
        .expect("unresolved parameters in nested declarations must not be checked eagerly");
    }

    #[test]
    fn aggregate_bound_checks_types_introduced_by_generic_specialization() {
        expect_error_containing(
            r#"
interface HasArea { area: (self: Self*) -> i32 }
struct Point { x: i32 }
struct Holder<T: HasArea> { value: T }
consume: <T>(value: Holder<T>*) -> i32 { return 0 }
main: () -> i32 {
    point: Point = Point { .x = 1 }
    holder: Holder<Point> = Holder<Point> { .value = point }
    return consume<Point>(&holder)
}
"#,
            "does not implement interface `HasArea`",
        );
    }

    #[test]
    fn interface_method_requires_self_pointer_receiver() {
        expect_error_containing(
            r#"
interface Broken {
    area: (v: i32) -> i32
}
main: () -> i32 { return 0 }
"#,
            "must be `self: Self*`",
        );
    }
}

#[cfg(test)]
mod systems_literals_and_assert {
    use crate::{CompileConfig, Diagnostic, HllCompiler, HllOutput, TargetMode};

    fn compile(source: &str) -> Result<HllOutput, Vec<Diagnostic>> {
        HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(source)
    }

    fn expect_error_containing(source: &str, needle: &str) {
        let errors = match compile(source) {
            Ok(_) => panic!("expected a compile error mentioning {needle:?}"),
            Err(errors) => errors,
        };
        assert!(
            errors.iter().any(|e| e.message.contains(needle)),
            "no error mentions {needle:?}: {errors:?}"
        );
    }

    #[test]
    fn binary_literals_and_separators_fold_to_their_value() {
        let output = compile(
            r#"
const MASK = 0b0000_1111
main: () -> i32 {
    return (0b1010_1010 & MASK) + 1_000
}
"#,
        )
        .expect("radix literals should compile");
        let ir = output.ir.to_string();
        assert!(ir.contains("15"), "folded mask missing: {ir}");
        assert!(ir.contains("1000"), "separated literal missing: {ir}");
    }

    #[test]
    fn bitwise_not_lowers_to_the_complement() {
        let output = compile(
            r#"
main: () -> i32 {
    flags: i32 = 0b0000_1111
    return flags & ~0b0000_0011
}
"#,
        )
        .expect("`~` should compile");
        assert!(
            output.ir.to_string().contains("bitnot"),
            "expected a bitnot instruction: {}",
            output.ir
        );
    }

    #[test]
    fn assert_traps_with_its_own_diagnostic_code() {
        let output = compile(
            r#"
main: () -> i32 {
    x: i32 = 2
    assert(x == 2)
    return 0
}
"#,
        )
        .expect("assert should compile");
        let ir = output.ir.to_string();
        assert!(ir.contains("trap 101"), "expected an assert trap: {ir}");
        assert!(
            !ir.contains("call assert"),
            "assert must not be a call: {ir}"
        );
    }

    #[test]
    fn assert_rejects_bad_arity_and_non_bool_conditions() {
        expect_error_containing(
            "main: () -> i32 { assert() \n return 0 }",
            "expects exactly one argument",
        );
        expect_error_containing(
            "main: () -> i32 { assert(7) \n return 0 }",
            "expects a bool condition",
        );
    }

    #[test]
    fn a_declared_assert_function_keeps_its_own_meaning() {
        let output = compile(
            r#"
assert: (ok: bool) -> i32 { return 0 }
main: () -> i32 {
    return assert(true)
}
"#,
        )
        .expect("a user-declared assert should still compile");
        assert!(
            output.ir.to_string().contains("call assert"),
            "user assert should be called: {}",
            output.ir
        );
    }
}

#[cfg(test)]
mod dyn_interfaces {
    use crate::{CompileConfig, Diagnostic, HllCompiler, HllOutput, TargetMode};

    fn compile(source: &str) -> Result<HllOutput, Vec<Diagnostic>> {
        HllCompiler::new(CompileConfig {
            target: TargetMode::Hosted,
            strict: true,
            ..CompileConfig::default()
        })
        .compile(source)
    }

    fn expect_error_containing(source: &str, needle: &str) {
        let errors = match compile(source) {
            Ok(_) => panic!("expected a compile error mentioning {needle:?}"),
            Err(errors) => errors,
        };
        assert!(
            errors.iter().any(|e| e.message.contains(needle)),
            "no error mentions {needle:?}: {errors:?}"
        );
    }

    // `dyn I` works as a local, array element, and pointer parameter; the
    // conversion packs, and method calls dispatch through the wide pointer.
    #[test]
    fn dyn_pack_and_dispatch_compile() {
        compile(
            r#"
interface Measurable {
    area: (self: Self*) -> i32
}
struct Rect { width: i32, height: i32 }
impl Rect {
    area: (self: Rect*) -> i32 { return self.width * self.height }
}
total: (shapes: dyn Measurable*, count: i32) -> i32 {
    sum := 0
    for i in 0..count {
        sum += shapes[i].area()
    }
    return sum
}
main: () -> i32 {
    r: Rect = Rect { .width = 6, .height = 7 }
    d: dyn Measurable = (&r) as dyn Measurable
    if d.area() != 42 { return 1 }
    arr: dyn Measurable[2] = [(&r) as dyn Measurable, (&r) as dyn Measurable]
    return total(&arr[0], 2) - 84
}
"#,
        )
        .expect("dyn pack and dispatch should compile");
    }

    #[test]
    fn dyn_conversion_requires_pointer_operand() {
        expect_error_containing(
            r#"
interface Measurable {
    area: (self: Self*) -> i32
}
struct Rect { width: i32 }
impl Rect {
    area: (self: Rect*) -> i32 { return self.width }
}
main: () -> i32 {
    r: Rect = Rect { .width = 1 }
    d: dyn Measurable = r as dyn Measurable
    return 0
}
"#,
            "requires a pointer operand",
        );
    }

    #[test]
    fn dyn_conversion_checks_implementation() {
        expect_error_containing(
            r#"
interface Measurable {
    area: (self: Self*) -> i32
}
struct Plain { value: i32 }
main: () -> i32 {
    p: Plain = Plain { .value = 1 }
    d: dyn Measurable = (&p) as dyn Measurable
    return 0
}
"#,
            "does not implement interface `Measurable`",
        );
    }

    #[test]
    fn dyn_rejects_self_outside_receiver() {
        expect_error_containing(
            r#"
interface Cloneable {
    duplicate: (self: Self*) -> Self*
}
struct Rect { width: i32 }
impl Rect {
    duplicate: (self: Rect*) -> Rect* { return self }
}
main: () -> i32 {
    r: Rect = Rect { .width = 1 }
    d: dyn Cloneable = (&r) as dyn Cloneable
    return 0
}
"#,
            "mentions `Self` outside the receiver",
        );
    }

    #[test]
    fn compile_time_layout_reflection_uses_lowering_layout() {
        let output = compile(
            r#"
struct Padded { byte: u8, word: u64 }
main: () -> u64 {
    return size_of<u8>() + align_of<u8>()
        + size_of<u64*>() + align_of<u64*>()
        + size_of<u16[3]>() + align_of<u16[3]>()
        + size_of<u8[]>() + align_of<u8[]>()
        + size_of<Padded>() + align_of<Padded>()
}
"#,
        )
        .expect("layout reflection should compile");

        let ir = output.ir.to_string();
        for expected in ["1", "2", "6", "8", "16"] {
            assert!(
                ir.contains(expected),
                "missing folded layout value {expected}: {ir}"
            );
        }
        assert!(!ir.contains("call size_of"));
        assert!(!ir.contains("call align_of"));
    }

    #[test]
    fn layout_reflection_substitutes_generic_type_arguments() {
        compile(
            r#"
layout: <T>() -> u64 { return size_of<T>() + align_of<T>() }
main: () -> u64 { return layout<u32>() - 8 }
"#,
        )
        .expect("generic layout reflection should compile");
    }

    #[test]
    fn layout_reflection_rejects_invalid_invocations() {
        expect_error_containing(
            "main: () -> u64 { return size_of() }",
            "expects exactly one type argument",
        );
        expect_error_containing(
            "main: () -> u64 { return align_of<u64>(1) }",
            "accepts no value arguments",
        );
    }
}
