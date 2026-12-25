//! Interface extraction for `import` / `export` (see `_LANG_SPECIFICATIONS.md` 6.3).
//! Pure source-to-source helpers; import-name resolution lives in the host pipeline.

use std::collections::{HashMap, HashSet};

use crate::ast::{
    ArrayLen, AssignTarget, BinaryOp, BindingField, Block, DeclNode, Expression, FieldDecl,
    FieldInit, ForIter, FormatSegment, Literal, MatchArm, Parameter, Pattern, PrimaryExpr, Program,
    ReturnType, Statement, StructDestructureField, Type, UnaryOp, Variant,
};
use crate::lexer::Lexer;
use crate::parser::Parser;

/// A resolved module-import binding. `mangled` is the link-symbol subset of `exports` that
/// resolves to `prefix__name`; the rest (const/type/...) fold and resolve to the flat name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModuleAlias {
    pub prefix: String,
    pub exports: HashSet<String>,
    pub mangled: HashSet<String>,
    pub namespaced: HashSet<String>,
    pub member_aliases: HashMap<String, String>,
    // All top-level declaration names, exported or not, so a failed member
    // lookup can distinguish a private member from a missing one.
    pub declared: HashSet<String>,
}

// `prefix__name`, or `name` verbatim when `prefix` is empty (no mangling).
fn mangled_name(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}__{name}")
    }
}

thread_local! {
    static IMPORT_PARSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Cumulative import-query parse attempts on this thread, including invalid source.
pub fn import_parse_count() -> u64 {
    IMPORT_PARSES.get()
}

fn parse_module(source: &str) -> Result<Program, String> {
    IMPORT_PARSES.set(import_parse_count().wrapping_add(1));
    let token_spans = Lexer::tokenize(source);
    if let Some((crate::token::Token::Error(msg), _)) = token_spans
        .iter()
        .find(|(t, _)| matches!(t, crate::token::Token::Error(_)))
    {
        return Err(format!("lexer error: {msg}"));
    }
    Parser::new_with_spans(token_spans)
        .parse_program()
        .map_err(|e| e.to_string())
}

/// A parsed source unit for import queries. Immutable, so one parse can serve many builds.
pub struct ParsedModule {
    program: Program,
    interface_imports: std::cell::OnceCell<Result<Vec<(String, String)>, String>>,
}

impl ParsedModule {
    pub fn parse(source: &str) -> Result<Self, String> {
        Ok(Self {
            program: parse_module(source)?,
            interface_imports: std::cell::OnceCell::new(),
        })
    }

    pub fn defines_code(&self) -> bool {
        self.program.declarations.iter().any(|d| {
            matches!(
                &d.decl,
                DeclNode::Function {
                    body: Some(_),
                    is_extern: false,
                    ..
                } | DeclNode::Variable {
                    is_extern: false,
                    ..
                } | DeclNode::InferredVariable { .. }
            )
        })
    }

    pub fn module_imports(&self) -> Vec<(String, String)> {
        self.program
            .declarations
            .iter()
            .filter_map(|d| match &d.decl {
                DeclNode::ModuleImport { alias, path } => Some((alias.clone(), path.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn exports(&self) -> HashSet<String> {
        self.program
            .declarations
            .iter()
            .filter(|d| d.exported)
            .filter_map(|d| decl_name(&d.decl).map(str::to_owned))
            .collect()
    }

    pub fn exported_link_symbols(&self) -> HashSet<String> {
        self.program
            .declarations
            .iter()
            .filter(|d| d.exported)
            .filter_map(|d| match &d.decl {
                DeclNode::Function {
                    name,
                    generics,
                    is_extern: false,
                    ..
                } if generics.is_empty() => Some(name.clone()),
                DeclNode::Variable {
                    name,
                    is_extern: false,
                    ..
                } => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn exported_interfaces(&self) -> HashSet<String> {
        self.program
            .declarations
            .iter()
            .filter(|decl| decl.exported)
            .filter_map(|decl| match &decl.decl {
                DeclNode::Interface { name, .. } => Some(name.clone()),
                DeclNode::Function {
                    name,
                    generics,
                    is_extern: false,
                    ..
                } if !generics.is_empty() => Some(name.clone()),
                _ => None,
            })
            .collect()
    }

    pub fn declaration_names(&self) -> HashSet<String> {
        self.program
            .declarations
            .iter()
            .filter_map(|d| decl_name(&d.decl).map(str::to_owned))
            .collect()
    }

    pub fn interface_imports(&self) -> Result<Vec<(String, String)>, String> {
        self.interface_imports
            .get_or_init(|| self.find_interface_imports())
            .clone()
    }

    fn find_interface_imports(&self) -> Result<Vec<(String, String)>, String> {
        let interfaces = validated_interfaces(&self.program)?;
        let interface =
            render_interface(&self.program, "", &interfaces, crate::TargetMode::Hosted)?;
        Ok(self
            .module_imports()
            .into_iter()
            .filter(|(alias, _)| interface.contains(&format!("{alias}.")))
            .collect())
    }

    pub fn interface(
        &self,
        prefix: &str,
        aliases: &HashMap<String, ModuleAlias>,
        target: crate::TargetMode,
    ) -> Result<String, String> {
        let interfaces = validated_interfaces(&self.program)?;
        let mut program = self.program.clone();
        rewrite_qualified_access(&mut program, aliases)?;
        render_interface(&program, prefix, &interfaces, target)
    }
}

/// The qualified module bindings a unit declares, as `(alias, path)` in source order
/// (its `alias := import("path")` / `const alias = import("path")` decls).
pub fn collect_module_imports(source: &str) -> Result<Vec<(String, String)>, String> {
    Ok(ParsedModule::parse(source)?.module_imports())
}

/// Imports referenced by the exported interface, including generic bodies and qualified types.
pub fn collect_interface_imports(source: &str) -> Result<Vec<(String, String)>, String> {
    ParsedModule::parse(source)?.interface_imports()
}

/// The names a module exports (its `export`ed declarations), for qualified-access
/// visibility checks. Re-exported `external` declarations still count as exports.
pub fn collect_exports(source: &str) -> Result<HashSet<String>, String> {
    Ok(ParsedModule::parse(source)?.exports())
}

/// Flat entry symbols shared by definitions and imported interfaces for this target.
pub fn abi_symbols(target: crate::TargetMode) -> HashSet<String> {
    let mut symbols: HashSet<String> = ["_start", "main"].into_iter().map(str::to_owned).collect();
    if target == crate::TargetMode::Kernel {
        symbols.extend(
            ["_s_trap_host", "kmain", "trap_handler"]
                .into_iter()
                .map(str::to_owned),
        );
    }
    symbols
}

/// Function bodies in source order, paired with their export visibility.
pub fn collect_function_definitions(source: &str) -> Result<Vec<(String, bool)>, String> {
    Ok(parse_module(source)?
        .declarations
        .into_iter()
        .filter_map(|declaration| match declaration.decl {
            DeclNode::Function {
                name,
                body: Some(_),
                ..
            } => Some((name, declaration.exported)),
            _ => None,
        })
        .collect())
}

/// The exported names that become link symbols (non-extern, non-generic functions and
/// non-extern globals), i.e. the exports a closure build mangles to `prefix__name`.
pub fn collect_exported_link_symbols(source: &str) -> Result<HashSet<String>, String> {
    Ok(ParsedModule::parse(source)?.exported_link_symbols())
}

/// Exported names prefixed by a closure build without becoming link symbols:
/// interfaces, and generic functions the importer specializes into its own object.
pub fn collect_exported_interfaces(source: &str) -> Result<HashSet<String>, String> {
    Ok(ParsedModule::parse(source)?.exported_interfaces())
}

/// Whether a module defines code to assemble (a function body or non-extern global). Header-only
/// modules (only consts/types, e.g. `layout`) produce no object and are skipped by the closure.
pub fn defines_code(source: &str) -> Result<bool, String> {
    Ok(ParsedModule::parse(source)?.defines_code())
}

/// The top-level declaration names in a module, including module-import aliases.
pub fn collect_declaration_names(source: &str) -> Result<HashSet<String>, String> {
    Ok(ParsedModule::parse(source)?.declaration_names())
}

// The declared name of a declaration, if it has one.
fn decl_name(decl: &DeclNode) -> Option<&str> {
    match decl {
        DeclNode::Variable { name, .. }
        | DeclNode::InferredVariable { name, .. }
        | DeclNode::Function { name, .. }
        | DeclNode::Type { name, .. }
        | DeclNode::Struct { name, .. }
        | DeclNode::Enum { name, .. }
        | DeclNode::Const { name, .. }
        | DeclNode::Interface { name, .. }
        | DeclNode::ModuleImport { alias: name, .. } => Some(name),
        // Associated items live in their owner's namespace, not the module's.
        DeclNode::AssociatedItems { .. } => None,
    }
}

// --- Bare-reference collection (cross-module qualified-access enforcement) ---

/// Every bare identifier and unqualified call name in `source` (qualified `alias.member` and
/// inline `asm` surface no member name); intersect with a module's link symbols to flag 6.3 leaks.
pub fn collect_bare_references(source: &str) -> Result<HashSet<String>, String> {
    let program = parse_module(source)?;
    let mut refs = HashSet::new();
    for decl in &program.declarations {
        match &decl.decl {
            DeclNode::Function {
                body: Some(body), ..
            } => collect_block_refs(body, &mut refs),
            DeclNode::Variable {
                init: Some(init), ..
            } => collect_expr_refs(init, &mut refs),
            DeclNode::InferredVariable { init, .. } | DeclNode::Const { init, .. } => {
                collect_expr_refs(init, &mut refs);
            }
            _ => {}
        }
    }
    for stmt in &program.statements {
        collect_stmt_refs(stmt, &mut refs);
    }
    Ok(refs)
}

pub(crate) fn collect_block_refs(block: &Block, refs: &mut HashSet<String>) {
    for stmt in &block.statements {
        collect_stmt_refs(stmt, refs);
    }
}

fn collect_stmt_refs(stmt: &Statement, refs: &mut HashSet<String>) {
    match stmt {
        Statement::Expression(expr) | Statement::Defer(expr) => collect_expr_refs(expr, refs),
        Statement::Block(block) => collect_block_refs(block, refs),
        Statement::If {
            cond,
            then_block,
            else_branch,
        } => {
            collect_expr_refs(cond, refs);
            collect_block_refs(then_block, refs);
            if let Some(else_stmt) = else_branch {
                collect_stmt_refs(else_stmt, refs);
            }
        }
        Statement::While { cond, body } => {
            collect_expr_refs(cond, refs);
            collect_block_refs(body, refs);
        }
        Statement::For { iter, body, .. } => {
            match iter {
                ForIter::Range { start, end, .. } => {
                    collect_expr_refs(start, refs);
                    collect_expr_refs(end, refs);
                }
                ForIter::Each(expr) => collect_expr_refs(expr, refs),
            }
            collect_block_refs(body, refs);
        }
        Statement::Return(Some(expr)) => collect_expr_refs(expr, refs),
        Statement::VariableDecl { init, .. } => {
            if let Some(init) = init {
                collect_expr_refs(init, refs);
            }
        }
        Statement::InferredVariableDecl { init, .. }
        | Statement::DestructureBinding { init, .. } => collect_expr_refs(init, refs),
        Statement::Return(None)
        | Statement::AsmBlock { .. }
        | Statement::Break
        | Statement::Continue => {}
    }
}

fn collect_expr_refs(expr: &Expression, refs: &mut HashSet<String>) {
    match expr {
        Expression::Assignment { target, rvalue } => {
            collect_assign_target_refs(target, refs);
            collect_expr_refs(rvalue, refs);
        }
        Expression::Binary { left, right, .. } => {
            collect_expr_refs(left, refs);
            collect_expr_refs(right, refs);
        }
        Expression::Unary { expr, .. } | Expression::Try(expr) | Expression::Cast { expr, .. } => {
            collect_expr_refs(expr, refs);
        }
        Expression::Match { scrutinee, arms } => {
            collect_expr_refs(scrutinee, refs);
            for arm in arms {
                collect_block_refs(&arm.body, refs);
                if let Some(value) = &arm.value {
                    collect_expr_refs(value, refs);
                }
            }
        }
        Expression::Primary(primary) => collect_primary_refs(primary, refs),
    }
}

fn collect_primary_refs(primary: &PrimaryExpr, refs: &mut HashSet<String>) {
    match primary {
        PrimaryExpr::Identifier(name) => {
            refs.insert(name.clone());
        }
        // The owner names a type, not a link symbol; no bare reference here.
        PrimaryExpr::AssociatedConst { .. } => {}
        PrimaryExpr::FunctionCall {
            name, arguments, ..
        } => {
            refs.insert(name.clone());
            for arg in arguments {
                collect_expr_refs(arg, refs);
            }
        }
        PrimaryExpr::Grouped(inner) => collect_expr_refs(inner, refs),
        PrimaryExpr::New { args, .. } => {
            for arg in args {
                collect_expr_refs(arg, refs);
            }
        }
        PrimaryExpr::CallExpr { callee, arguments } => {
            collect_expr_refs(callee, refs);
            for arg in arguments {
                collect_expr_refs(arg, refs);
            }
        }
        PrimaryExpr::ArrayLiteral(elements) => {
            for element in elements {
                collect_expr_refs(element, refs);
            }
        }
        PrimaryExpr::StructLiteral { fields, .. } => {
            for field in fields {
                collect_expr_refs(&field.expr, refs);
            }
        }
        PrimaryExpr::NamedStructLiteral { fields, .. } => {
            for field in fields {
                collect_expr_refs(&field.expr, refs);
            }
        }
        // The member of a qualified access is a field, not an identifier node, so only the
        // base (the import alias) is recursed into here.
        PrimaryExpr::FieldAccess { expr, .. } => collect_expr_refs(expr, refs),
        PrimaryExpr::FormatInto { dest, segments, .. } => {
            collect_expr_refs(dest, refs);
            for segment in segments {
                if let crate::ast::FormatSegment::Hole(expr) = segment {
                    collect_expr_refs(expr, refs);
                }
            }
        }
        PrimaryExpr::ArrayIndex { expr, index } => {
            collect_expr_refs(expr, refs);
            collect_expr_refs(index, refs);
        }
        PrimaryExpr::Slice {
            expr, start, end, ..
        } => {
            collect_expr_refs(expr, refs);
            if let Some(start) = start {
                collect_expr_refs(start, refs);
            }
            if let Some(end) = end {
                collect_expr_refs(end, refs);
            }
        }
        PrimaryExpr::Literal(_) => {}
    }
}

fn collect_assign_target_refs(target: &AssignTarget, refs: &mut HashSet<String>) {
    match target {
        AssignTarget::Identifier(name) => {
            refs.insert(name.clone());
        }
        AssignTarget::Dereference(inner) => collect_expr_refs(inner, refs),
        AssignTarget::FieldAccess { expr: inner, .. } => {
            collect_assign_target_refs(inner, refs);
        }
        AssignTarget::ArrayIndex { expr, index } => {
            collect_assign_target_refs(expr, refs);
            collect_expr_refs(index, refs);
        }
        AssignTarget::StructDestructure(_) => {}
    }
}

// --- Qualified-access rewrite (see `_LANG_SPECIFICATIONS.md` 6.3) ---

/// Rewrite `alias.member` / `alias.member(args)` to the flat export reference, validating each
/// member against `aliases` (alias -> exported names). See `_LANG_SPECIFICATIONS.md` 6.3.
pub fn rewrite_qualified_access(
    program: &mut Program,
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    if aliases.is_empty() {
        return Ok(());
    }
    for decl in &mut program.declarations {
        match &mut decl.decl {
            DeclNode::Function {
                bounds,
                params,
                return_type,
                body,
                ..
            } => {
                rewrite_bounds(bounds, aliases)?;
                for param in params {
                    rewrite_type(&mut param.ty, aliases)?;
                }
                if let Some(ReturnType::Single(ty)) = return_type {
                    rewrite_type(ty, aliases)?;
                }
                if let Some(body) = body {
                    rewrite_block(body, aliases)?;
                }
            }
            DeclNode::Variable { ty, init, .. } => {
                rewrite_type(ty, aliases)?;
                if let Some(init) = init {
                    rewrite_expr(init, aliases)?;
                }
            }
            DeclNode::InferredVariable { init, .. } | DeclNode::Const { init, .. } => {
                rewrite_expr(init, aliases)?;
            }
            DeclNode::Type { bounds, ty, .. } => {
                rewrite_bounds(bounds, aliases)?;
                rewrite_type(ty, aliases)?;
            }
            DeclNode::Struct { bounds, fields, .. } => {
                rewrite_bounds(bounds, aliases)?;
                rewrite_fields(fields, aliases)?;
            }
            DeclNode::Enum {
                bounds, variants, ..
            } => {
                rewrite_bounds(bounds, aliases)?;
                for variant in variants {
                    for payload in &mut variant.payload {
                        rewrite_type(payload, aliases)?;
                    }
                }
            }
            DeclNode::AssociatedItems {
                consts,
                aliases: type_aliases,
                ..
            } => {
                for (_, init) in consts {
                    rewrite_expr(init, aliases)?;
                }
                for (_, ty) in type_aliases {
                    rewrite_type(ty, aliases)?;
                }
            }
            DeclNode::ModuleImport { .. } | DeclNode::Interface { .. } => {}
        }
    }
    for stmt in &mut program.statements {
        rewrite_stmt(stmt, aliases)?;
    }
    Ok(())
}

fn rewrite_bounds(
    bounds: &mut [(String, crate::ast::Path)],
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    for (_, interface) in bounds {
        if interface.segments.len() >= 2 && aliases.contains_key(&interface.segments[0]) {
            let resolved = resolve_member(aliases, &interface.segments[0], &interface.segments[1])?;
            let mut segments = vec![resolved];
            segments.extend(interface.segments.iter().skip(2).cloned());
            *interface = crate::ast::Path::from_segments(segments);
        }
    }
    Ok(())
}

fn rewrite_type(ty: &mut Type, aliases: &HashMap<String, ModuleAlias>) -> Result<(), String> {
    match ty {
        Type::Primitive(_) => {}
        Type::Pointer(inner) | Type::Slice(inner) => {
            rewrite_type(inner, aliases)?;
        }
        // An array length may name an imported constant.
        Type::Array(len, inner) => {
            if let ArrayLen::Const(expr) = len {
                rewrite_expr(expr, aliases)?;
            }
            rewrite_type(inner, aliases)?;
        }
        Type::Function {
            params,
            return_type,
        } => {
            for param in params {
                rewrite_type(param, aliases)?;
            }
            if let Some(return_type) = return_type {
                rewrite_type(return_type, aliases)?;
            }
        }
        Type::Struct(fields) => rewrite_fields(fields, aliases)?,
        Type::DynamicReference(path) => {
            if path.segments.len() >= 2 && aliases.contains_key(&path.segments[0]) {
                let resolved = resolve_member(aliases, &path.segments[0], &path.segments[1])?;
                let mut segments = vec![resolved];
                segments.extend(path.segments.iter().skip(2).cloned());
                *path = crate::ast::Path::from_segments(segments);
            }
        }
        Type::Named { name, args } => {
            if name.segments.len() >= 2 && aliases.contains_key(&name.segments[0]) {
                let resolved = resolve_member(aliases, &name.segments[0], &name.segments[1])?;
                let mut segments = vec![resolved];
                segments.extend(name.segments.iter().skip(2).cloned());
                *name = crate::ast::Path::from_segments(segments);
            }
            for arg in args {
                rewrite_type(arg, aliases)?;
            }
        }
        Type::Associated {
            owner, owner_args, ..
        } => {
            if let Some((base, member)) = owner.split_once('.')
                && aliases.contains_key(base)
            {
                *owner = resolve_member(aliases, base, member)?;
            }
            for arg in owner_args {
                rewrite_type(arg, aliases)?;
            }
        }
    }
    Ok(())
}

fn rewrite_fields(
    fields: &mut [FieldDecl],
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    for field in fields {
        rewrite_type(&mut field.ty, aliases)?;
        if let Some(init) = &mut field.init {
            rewrite_expr(init, aliases)?;
        }
    }
    Ok(())
}

fn rewrite_destructure_fields(
    fields: &mut [StructDestructureField],
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    for field in fields {
        if let Some(ty) = &mut field.ty {
            rewrite_type(ty, aliases)?;
        }
    }
    Ok(())
}

fn resolve_member(
    aliases: &HashMap<String, ModuleAlias>,
    base: &str,
    field: &str,
) -> Result<String, String> {
    match aliases.get(base) {
        Some(alias) => {
            let export = alias
                .member_aliases
                .get(field)
                .map(String::as_str)
                .unwrap_or(field);
            if alias.exports.contains(export) {
                if alias.mangled.contains(export) || alias.namespaced.contains(export) {
                    Ok(mangled_name(&alias.prefix, export))
                } else {
                    Ok(export.to_owned())
                }
            } else if alias.declared.contains(export) {
                Err(format!(
                    "member `{field}` of module `{base}` is private; add `export` to its declaration"
                ))
            } else {
                Err(format!("module `{base}` has no exported member `{field}`"))
            }
        }
        None => unreachable!("resolve_member called for a non-alias base"),
    }
}

// If `callee` is `alias.field` (a module-qualified path), return `(alias, field)`.
fn qualified_path(callee: &Expression) -> Option<(String, String)> {
    if let Expression::Primary(PrimaryExpr::FieldAccess { expr, field }) = callee
        && let Expression::Primary(PrimaryExpr::Identifier(base)) = expr.as_ref()
    {
        return Some((base.clone(), field.clone()));
    }
    None
}

fn rewrite_expr(
    expr: &mut Expression,
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    // Replace a qualified call or field access at this node, then recurse into the
    // (possibly rewritten) children.
    let replacement = match expr {
        Expression::Primary(PrimaryExpr::CallExpr { callee, arguments }) => {
            match qualified_path(callee) {
                Some((base, field)) if aliases.contains_key(&base) => {
                    let name = resolve_member(aliases, &base, &field)?;
                    Some(Expression::Primary(PrimaryExpr::FunctionCall {
                        name,
                        type_arguments: Vec::new(),
                        arguments: std::mem::take(arguments),
                    }))
                }
                _ => None,
            }
        }
        Expression::Primary(PrimaryExpr::FieldAccess { expr: inner, field }) => {
            match inner.as_ref() {
                Expression::Primary(PrimaryExpr::Identifier(base))
                    if aliases.contains_key(base) =>
                {
                    let name = resolve_member(aliases, base, field)?;
                    Some(Expression::Primary(PrimaryExpr::Identifier(name)))
                }
                _ => None,
            }
        }
        _ => None,
    };
    if let Some(rewritten) = replacement {
        *expr = rewritten;
    }

    rewrite_expr_children(expr, aliases)
}

fn rewrite_expr_children(
    expr: &mut Expression,
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    match expr {
        Expression::Assignment { target, rvalue } => {
            rewrite_assign_target(target, aliases)?;
            rewrite_expr(rvalue, aliases)?;
        }
        Expression::Binary { left, right, .. } => {
            rewrite_expr(left, aliases)?;
            rewrite_expr(right, aliases)?;
        }
        Expression::Unary { expr, .. } | Expression::Try(expr) => {
            rewrite_expr(expr, aliases)?;
        }
        Expression::Cast { expr, target_ty } => {
            rewrite_expr(expr, aliases)?;
            rewrite_type(target_ty, aliases)?;
        }
        Expression::Match { scrutinee, arms } => {
            rewrite_expr(scrutinee, aliases)?;
            for arm in arms {
                rewrite_block(&mut arm.body, aliases)?;
                if let Some(value) = &mut arm.value {
                    rewrite_expr(value, aliases)?;
                }
            }
        }
        Expression::Primary(primary) => rewrite_primary_children(primary, aliases)?,
    }
    Ok(())
}

fn rewrite_primary_children(
    primary: &mut PrimaryExpr,
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    match primary {
        PrimaryExpr::Grouped(inner) => rewrite_expr(inner, aliases)?,
        // A qualified generic call parses as a dotted name (see the parser);
        // resolve it here like any other member reference.
        PrimaryExpr::FunctionCall {
            name,
            type_arguments,
            arguments,
        } => {
            if let Some((base, member)) = name.split_once('.')
                && aliases.contains_key(base)
            {
                *name = resolve_member(aliases, base, member)?;
            }
            for ty in type_arguments {
                rewrite_type(ty, aliases)?;
            }
            for arg in arguments {
                rewrite_expr(arg, aliases)?;
            }
        }
        PrimaryExpr::AssociatedConst {
            owner, owner_args, ..
        } => {
            if let Some((base, member)) = owner.split_once('.')
                && aliases.contains_key(base)
            {
                *owner = resolve_member(aliases, base, member)?;
            }
            for ty in owner_args {
                rewrite_type(ty, aliases)?;
            }
        }
        PrimaryExpr::New { ty, args } => {
            rewrite_type(ty, aliases)?;
            for arg in args {
                rewrite_expr(arg, aliases)?;
            }
        }
        PrimaryExpr::CallExpr { callee, arguments } => {
            rewrite_expr(callee, aliases)?;
            for arg in arguments {
                rewrite_expr(arg, aliases)?;
            }
        }
        PrimaryExpr::ArrayLiteral(elements) => {
            for element in elements {
                rewrite_expr(element, aliases)?;
            }
        }
        PrimaryExpr::StructLiteral { fields, .. } => {
            for field in fields {
                rewrite_expr(&mut field.expr, aliases)?;
            }
        }
        PrimaryExpr::NamedStructLiteral { fields, .. } => {
            for field in fields {
                rewrite_expr(&mut field.expr, aliases)?;
            }
        }
        PrimaryExpr::FieldAccess { expr, .. } => rewrite_expr(expr, aliases)?,
        // The alias stays as written; lowering validates it against the module
        // alias table, so only the destination and hole expressions rewrite.
        PrimaryExpr::FormatInto { dest, segments, .. } => {
            rewrite_expr(dest, aliases)?;
            for segment in segments {
                if let crate::ast::FormatSegment::Hole(expr) = segment {
                    rewrite_expr(expr, aliases)?;
                }
            }
        }
        PrimaryExpr::ArrayIndex { expr, index } => {
            rewrite_expr(expr, aliases)?;
            rewrite_expr(index, aliases)?;
        }
        PrimaryExpr::Slice {
            expr, start, end, ..
        } => {
            rewrite_expr(expr, aliases)?;
            if let Some(start) = start {
                rewrite_expr(start, aliases)?;
            }
            if let Some(end) = end {
                rewrite_expr(end, aliases)?;
            }
        }
        PrimaryExpr::Identifier(_) | PrimaryExpr::Literal(_) => {}
    }
    Ok(())
}

// Rewrite a write to an exported global (`alias.global = ...`) to the flat target; unknown
// members fall through to downstream resolution and nested index expressions are recursed.
fn rewrite_assign_target(
    target: &mut AssignTarget,
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    if let AssignTarget::FieldAccess { expr, field } = target
        && let AssignTarget::Identifier(base) = expr.as_ref()
        && let Some(alias) = aliases.get(base)
    {
        let export = alias
            .member_aliases
            .get(field)
            .map(String::as_str)
            .unwrap_or(field);
        if alias.exports.contains(export) {
            let resolved = if alias.mangled.contains(export) {
                mangled_name(&alias.prefix, export)
            } else {
                export.to_owned()
            };
            *target = AssignTarget::Identifier(resolved);
            return Ok(());
        }
    }
    match target {
        AssignTarget::Dereference(inner) => rewrite_expr(inner, aliases)?,
        AssignTarget::FieldAccess { expr: inner, .. } => {
            rewrite_assign_target(inner, aliases)?;
        }
        AssignTarget::ArrayIndex { expr, index } => {
            rewrite_assign_target(expr, aliases)?;
            rewrite_expr(index, aliases)?;
        }
        AssignTarget::StructDestructure(fields) => rewrite_destructure_fields(fields, aliases)?,
        AssignTarget::Identifier(_) => {}
    }
    Ok(())
}

fn rewrite_stmt(
    stmt: &mut Statement,
    aliases: &HashMap<String, ModuleAlias>,
) -> Result<(), String> {
    match stmt {
        Statement::Expression(expr) | Statement::Defer(expr) => rewrite_expr(expr, aliases)?,
        Statement::Block(block) => rewrite_block(block, aliases)?,
        Statement::If {
            cond,
            then_block,
            else_branch,
        } => {
            rewrite_expr(cond, aliases)?;
            rewrite_block(then_block, aliases)?;
            if let Some(else_stmt) = else_branch {
                rewrite_stmt(else_stmt, aliases)?;
            }
        }
        Statement::While { cond, body } => {
            rewrite_expr(cond, aliases)?;
            rewrite_block(body, aliases)?;
        }
        Statement::For { iter, body, .. } => {
            match iter {
                ForIter::Range { start, end, .. } => {
                    rewrite_expr(start, aliases)?;
                    rewrite_expr(end, aliases)?;
                }
                ForIter::Each(expr) => rewrite_expr(expr, aliases)?,
            }
            rewrite_block(body, aliases)?;
        }
        Statement::Return(Some(expr)) => rewrite_expr(expr, aliases)?,
        Statement::VariableDecl { ty, init, .. } => {
            rewrite_type(ty, aliases)?;
            if let Some(init) = init {
                rewrite_expr(init, aliases)?;
            }
        }
        Statement::InferredVariableDecl { init, .. }
        | Statement::DestructureBinding { init, .. } => rewrite_expr(init, aliases)?,
        Statement::AsmBlock { ops } => {
            for op in ops {
                let place = match op {
                    crate::ast::AsmOp::Load { place, .. }
                    | crate::ast::AsmOp::Store { place, .. }
                    | crate::ast::AsmOp::Addr { place, .. } => place,
                    crate::ast::AsmOp::Raw(_) => continue,
                };
                if !aliases.contains_key(&place.base) {
                    continue;
                }
                let Some(member) = place.fields.first().cloned() else {
                    return Err(format!(
                        "module `{}` is not storage; name an exported global",
                        place.base
                    ));
                };
                place.base = resolve_member(aliases, &place.base, &member)?;
                place.fields.remove(0);
            }
        }
        Statement::Return(None) | Statement::Break | Statement::Continue => {}
    }
    Ok(())
}

fn rewrite_block(block: &mut Block, aliases: &HashMap<String, ModuleAlias>) -> Result<(), String> {
    for stmt in &mut block.statements {
        rewrite_stmt(stmt, aliases)?;
    }
    Ok(())
}

// --- Per-module symbol mangling (see `_LANG_SPECIFICATIONS.md` 6.3) ---

/// Rename a module's own top-level fn/global names (and internal refs) to `prefix__name`.
/// `external` decls, `exempt` names (entry points), types, and consts keep their name.
pub fn mangle_module(program: &mut Program, prefix: &str, exempt: &HashSet<String>) {
    if prefix.is_empty() {
        return;
    }
    let mut targets: HashSet<String> = HashSet::new();
    for decl in &program.declarations {
        match &decl.decl {
            DeclNode::Function {
                name,
                is_extern: false,
                ..
            }
            | DeclNode::Variable {
                name,
                is_extern: false,
                ..
            }
            | DeclNode::InferredVariable { name, .. } => {
                targets.insert(name.clone());
            }
            _ => {}
        }
    }
    for name in exempt {
        targets.remove(name);
    }
    if targets.is_empty() {
        return;
    }
    mangle_with_targets(program, prefix, targets, &HashSet::new());
}

// Rename `targets` (definitions and unshadowed references) to `prefix__name`, returning
// the `rejected` names the walk saw as live references.
fn mangle_with_targets(
    program: &mut Program,
    prefix: &str,
    targets: HashSet<String>,
    rejected: &HashSet<String>,
) -> Vec<String> {
    let mut mangler = Mangler {
        prefix,
        targets,
        rejected,
        seen_rejected: Vec::new(),
        scopes: Vec::new(),
    };
    mangler.run(program);
    mangler.seen_rejected
}

// Walks an AST renaming references to a module's mangled top-level symbols, honoring local
// bindings (params, locals, loop and match bindings) that shadow a top-level name.
struct Mangler<'a> {
    prefix: &'a str,
    targets: HashSet<String>,
    // Names that must not be referenced at all; each live reference is recorded.
    rejected: &'a HashSet<String>,
    seen_rejected: Vec<String>,
    scopes: Vec<HashSet<String>>,
}

impl Mangler<'_> {
    fn run(&mut self, program: &mut Program) {
        for decl in &mut program.declarations {
            match &mut decl.decl {
                DeclNode::Function {
                    name,
                    params,
                    body,
                    is_extern: false,
                    ..
                } => {
                    self.rename_def(name);
                    self.scopes
                        .push(params.iter().map(|p| p.name.clone()).collect());
                    if let Some(body) = body {
                        self.block(body);
                    }
                    self.scopes.pop();
                }
                DeclNode::Variable {
                    name,
                    init,
                    is_extern: false,
                    ..
                } => {
                    self.rename_def(name);
                    if let Some(init) = init {
                        self.expr(init);
                    }
                }
                DeclNode::InferredVariable { name, init } => {
                    self.rename_def(name);
                    self.expr(init);
                }
                DeclNode::Const { init, .. } => self.expr(init),
                _ => {}
            }
        }
        self.scopes.push(HashSet::new());
        for stmt in &mut program.statements {
            self.stmt(stmt);
        }
        self.scopes.pop();
    }

    fn rename_def(&self, name: &mut String) {
        if !self.prefix.is_empty() && self.targets.contains(name) {
            *name = format!("{}__{}", self.prefix, name);
        }
    }

    fn mangle_ref(&mut self, name: &mut String) {
        if self.scopes.iter().any(|s| s.contains(name)) {
            return;
        }
        // A qualified generic call carries its module in a dotted name.
        let base = name.split_once('.').map_or(name.as_str(), |(base, _)| base);
        if self.rejected.contains(base) {
            self.seen_rejected.push(base.to_owned());
            return;
        }
        if !self.prefix.is_empty() && self.targets.contains(name) {
            *name = format!("{}__{}", self.prefix, name);
        }
    }

    fn bind(&mut self, name: &str) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_owned());
        }
    }

    fn block(&mut self, block: &mut Block) {
        self.scopes.push(HashSet::new());
        for stmt in &mut block.statements {
            self.stmt(stmt);
        }
        self.scopes.pop();
    }

    fn stmt(&mut self, stmt: &mut Statement) {
        match stmt {
            Statement::Expression(expr) | Statement::Defer(expr) => self.expr(expr),
            Statement::Block(block) => self.block(block),
            Statement::If {
                cond,
                then_block,
                else_branch,
            } => {
                self.expr(cond);
                self.block(then_block);
                if let Some(else_stmt) = else_branch {
                    self.stmt(else_stmt);
                }
            }
            Statement::While { cond, body } => {
                self.expr(cond);
                self.block(body);
            }
            Statement::For { var, iter, body } => {
                match iter {
                    ForIter::Range { start, end, .. } => {
                        self.expr(start);
                        self.expr(end);
                    }
                    ForIter::Each(expr) => self.expr(expr),
                }
                self.scopes.push(HashSet::new());
                self.bind(var);
                for stmt in &mut body.statements {
                    self.stmt(stmt);
                }
                self.scopes.pop();
            }
            Statement::Return(Some(expr)) => self.expr(expr),
            Statement::VariableDecl { name, init, .. } => {
                if let Some(init) = init {
                    self.expr(init);
                }
                self.bind(name);
            }
            Statement::InferredVariableDecl { name, init } => {
                self.expr(init);
                self.bind(name);
            }
            Statement::DestructureBinding { fields, init } => {
                self.expr(init);
                for field in fields {
                    self.bind(&field.binding);
                }
            }
            Statement::Return(None) | Statement::Break | Statement::Continue => {}
            Statement::AsmBlock { ops } => {
                for op in ops {
                    if let crate::ast::AsmOp::Raw(_) = op {
                        continue;
                    }
                    // `$place` bases are HLL identifiers: rename them like any
                    // other reference so mangled modules resolve consistently.
                    let place = match op {
                        crate::ast::AsmOp::Load { place, .. }
                        | crate::ast::AsmOp::Store { place, .. }
                        | crate::ast::AsmOp::Addr { place, .. } => place,
                        crate::ast::AsmOp::Raw(_) => unreachable!(),
                    };
                    self.mangle_ref(&mut place.base);
                }
            }
        }
    }

    fn expr(&mut self, expr: &mut Expression) {
        match expr {
            Expression::Assignment { target, rvalue } => {
                self.assign_target(target);
                self.expr(rvalue);
            }
            Expression::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            Expression::Unary { expr, .. } | Expression::Try(expr) => self.expr(expr),
            Expression::Cast { expr, .. } => self.expr(expr),
            Expression::Match { scrutinee, arms } => {
                self.expr(scrutinee);
                for arm in arms {
                    self.scopes.push(pattern_bindings(&arm.pattern));
                    self.block(&mut arm.body);
                    if let Some(value) = &mut arm.value {
                        self.expr(value);
                    }
                    self.scopes.pop();
                }
            }
            Expression::Primary(primary) => self.primary(primary),
        }
    }

    fn primary(&mut self, primary: &mut PrimaryExpr) {
        match primary {
            PrimaryExpr::Identifier(name) => self.mangle_ref(name),
            // Owner and arguments are type names, never link symbols.
            PrimaryExpr::AssociatedConst { .. } => {}
            PrimaryExpr::FunctionCall {
                name, arguments, ..
            } => {
                self.mangle_ref(name);
                for arg in arguments {
                    self.expr(arg);
                }
            }
            PrimaryExpr::CallExpr { callee, arguments } => {
                self.expr(callee);
                for arg in arguments {
                    self.expr(arg);
                }
            }
            PrimaryExpr::Grouped(inner) => self.expr(inner),
            PrimaryExpr::New { args, .. } => {
                for arg in args {
                    self.expr(arg);
                }
            }
            PrimaryExpr::ArrayLiteral(elements) => {
                for element in elements {
                    self.expr(element);
                }
            }
            PrimaryExpr::StructLiteral { fields, .. } => {
                for field in fields {
                    self.expr(&mut field.expr);
                }
            }
            PrimaryExpr::NamedStructLiteral { fields, .. } => {
                for field in fields {
                    self.expr(&mut field.expr);
                }
            }
            PrimaryExpr::FieldAccess { expr, .. } => self.expr(expr),
            PrimaryExpr::FormatInto { dest, segments, .. } => {
                self.expr(dest);
                for segment in segments {
                    if let FormatSegment::Hole(expr) = segment {
                        self.expr(expr);
                    }
                }
            }
            PrimaryExpr::ArrayIndex { expr, index } => {
                self.expr(expr);
                self.expr(index);
            }
            PrimaryExpr::Slice {
                expr, start, end, ..
            } => {
                self.expr(expr);
                if let Some(start) = start {
                    self.expr(start);
                }
                if let Some(end) = end {
                    self.expr(end);
                }
            }
            PrimaryExpr::Literal(_) => {}
        }
    }

    fn assign_target(&mut self, target: &mut AssignTarget) {
        match target {
            AssignTarget::Identifier(name) => self.mangle_ref(name),
            AssignTarget::Dereference(inner) => self.expr(inner),
            AssignTarget::FieldAccess { expr: inner, .. } => self.assign_target(inner),
            AssignTarget::ArrayIndex { expr, index } => {
                self.assign_target(expr);
                self.expr(index);
            }
            AssignTarget::StructDestructure(_) => {}
        }
    }
}

// The names a match pattern binds in its arm (catch-all binding or variant payload slots).
fn pattern_bindings(pattern: &crate::ast::Pattern) -> HashSet<String> {
    use crate::ast::Pattern;
    match pattern {
        Pattern::Binding(name) => HashSet::from([name.clone()]),
        Pattern::Variant { bindings, .. } => {
            bindings.iter().filter(|b| *b != "_").cloned().collect()
        }
        Pattern::Wildcard | Pattern::Literal(_) => HashSet::new(),
    }
}

/// Render `source`'s exported interface as HLL suitable for prepending to an importer:
/// `type`/`const`/`struct`/`enum` verbatim, `fn`/global as `external`, the rest omitted.
pub fn extract_interface(source: &str) -> Result<String, String> {
    extract_interface_prefixed(source, "")
}

// Mangle exported link symbols while leaving source-level types and constants scoped normally.
fn extract_interface_prefixed(source: &str, prefix: &str) -> Result<String, String> {
    extract_interface_prefixed_with_aliases(
        source,
        prefix,
        &HashMap::new(),
        crate::TargetMode::Hosted,
    )
}

/// As [`extract_interface_prefixed`], with the module's direct imports resolved in its own scope.
pub fn extract_interface_prefixed_with_aliases(
    source: &str,
    prefix: &str,
    aliases: &HashMap<String, ModuleAlias>,
    target: crate::TargetMode,
) -> Result<String, String> {
    ParsedModule::parse(source)?.interface(prefix, aliases, target)
}

fn validated_interfaces(program: &Program) -> Result<HashSet<String>, String> {
    let exported_interfaces = program
        .declarations
        .iter()
        .filter(|decl| decl.exported)
        .filter_map(|decl| match &decl.decl {
            DeclNode::Interface { name, .. } => Some(name.clone()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    validate_exported_bounds(program, &exported_interfaces)?;
    Ok(exported_interfaces)
}

fn render_interface(
    program: &Program,
    prefix: &str,
    exported_interfaces: &HashSet<String>,
    target: crate::TargetMode,
) -> Result<String, String> {
    let exempt = abi_symbols(target);
    let (mut exported_symbols, private_symbols) = module_symbol_sets(program);
    exported_symbols.retain(|name| !exempt.contains(name));
    let mut out = String::new();
    for decl in &program.declarations {
        if !decl.exported {
            continue;
        }
        let node = match &decl.decl {
            DeclNode::Function { generics, .. } if !generics.is_empty() => {
                prepare_generic_export(&decl.decl, prefix, &exported_symbols, &private_symbols)?
            }
            other => other.clone(),
        };
        let symbol_prefix = match &node {
            DeclNode::Function { name, .. } | DeclNode::Variable { name, .. }
                if exempt.contains(name) =>
            {
                ""
            }
            _ => prefix,
        };
        if let Some(rendered) = render_export(&node, symbol_prefix, exported_interfaces)? {
            out.push_str(&rendered);
            out.push('\n');
        }
    }
    Ok(out)
}

fn validate_exported_bounds(
    program: &Program,
    exported_interfaces: &HashSet<String>,
) -> Result<(), String> {
    for decl in program.declarations.iter().filter(|decl| decl.exported) {
        let bounds = declaration_bounds(&decl.decl);
        if let Some((_, private)) = bounds.iter().find(|(_, interface)| {
            interface.segments.len() == 1
                && !exported_interfaces.contains(interface.segments[0].as_str())
        }) {
            return Err(format!(
                "exported declaration exposes private interface `{private}` in its bounds"
            ));
        }
    }
    Ok(())
}

// A module's exported fn/global names, and private names an importer cannot resolve.
// Direct imports have already resolved within this module's interface scope.
fn module_symbol_sets(program: &Program) -> (HashSet<String>, HashSet<String>) {
    let mut exported = HashSet::new();
    let mut unreachable_names = HashSet::new();
    for decl in &program.declarations {
        let name = match &decl.decl {
            DeclNode::ModuleImport { .. } => continue,
            DeclNode::Function {
                name,
                is_extern: false,
                ..
            }
            | DeclNode::Variable {
                name,
                is_extern: false,
                ..
            }
            | DeclNode::InferredVariable { name, .. } => name,
            _ => continue,
        };
        if decl.exported {
            exported.insert(name.clone());
        } else {
            unreachable_names.insert(name.clone());
        }
    }
    (exported, unreachable_names)
}

// An exported generic function travels to the importer with qualified imports intact.
fn prepare_generic_export(
    decl: &DeclNode,
    prefix: &str,
    exported: &HashSet<String>,
    unreachable_names: &HashSet<String>,
) -> Result<DeclNode, String> {
    let DeclNode::Function { name, body, .. } = decl else {
        unreachable!("only functions reach the generic export path");
    };
    let name = name.clone();
    if body.is_none() {
        return Err(format!(
            "exported generic function `{name}` must have a body"
        ));
    }
    let mut carrier = Program {
        declarations: vec![crate::ast::Declaration {
            decl: decl.clone(),
            exported: true,
        }],
        statements: Vec::new(),
    };
    let rejected = mangle_with_targets(&mut carrier, prefix, exported.clone(), unreachable_names);
    if let Some(reference) = rejected.first() {
        return Err(format!(
            "exported generic function `{name}` references `{reference}`, which an importer \
             cannot resolve; only this module's own exports may appear in a generic body"
        ));
    }
    let mut node = carrier.declarations.remove(0).decl;
    // The definition name is mangled along with the other exports; render_export
    // applies the prefix itself, so restore it here.
    if let DeclNode::Function { name: def, .. } = &mut node {
        *def = name;
    }
    Ok(node)
}

// Render one exported declaration as an interface line, or `None` if it contributes
// nothing an importer can use (e.g. a generic function, which cannot be `external`).
fn render_export(
    decl: &DeclNode,
    prefix: &str,
    exported_interfaces: &HashSet<String>,
) -> Result<Option<String>, String> {
    let rendered = match decl {
        DeclNode::Type {
            name,
            generics,
            bounds,
            ty,
        } => {
            format!(
                "type {}{} = {}",
                name,
                render_generics(generics, bounds, prefix, exported_interfaces),
                render_type(ty)?
            )
        }
        DeclNode::Struct {
            name,
            generics,
            bounds,
            fields,
        } => {
            format!(
                "struct {}{} {{ {} }}",
                name,
                render_generics(generics, bounds, prefix, exported_interfaces),
                render_fields(fields)?
            )
        }
        DeclNode::Enum {
            name,
            generics,
            bounds,
            variants,
        } => {
            format!(
                "enum {}{} {{ {} }}",
                name,
                render_generics(generics, bounds, prefix, exported_interfaces),
                render_variants(variants)?
            )
        }
        DeclNode::Const { name, init } => {
            format!("const {} = {}", name, render_expr(init)?)
        }
        DeclNode::Function {
            name,
            generics,
            bounds,
            params,
            return_type,
            body,
            ..
        } => {
            if !generics.is_empty() {
                let body = body.as_ref().ok_or_else(|| {
                    format!("exported generic function `{name}` must have a body")
                })?;
                format!(
                    "{}: {}({}){} {}",
                    mangled_name(prefix, name),
                    render_generics(generics, bounds, prefix, exported_interfaces),
                    render_params(params)?,
                    render_return(return_type.as_ref())?,
                    render_block(body, 0)?,
                )
            } else {
                format!(
                    "external {}: ({}){} ; @import-interface",
                    mangled_name(prefix, name),
                    render_params(params)?,
                    render_return(return_type.as_ref())?
                )
            }
        }
        // An exported global becomes an `external` reference; an inferred global has no
        // written type, so it cannot be expressed as a header and is skipped.
        DeclNode::Variable {
            name,
            ty,
            is_extern,
            ..
        } => {
            // The module's own re-exported `external` is already a link reference, not a
            // definition; do not duplicate it into the importer.
            if *is_extern {
                return Ok(None);
            }
            format!(
                "external {}: {}",
                mangled_name(prefix, name),
                render_type(ty)?
            )
        }
        DeclNode::Interface { name, methods } => {
            let methods = methods
                .iter()
                .map(|method| {
                    Ok(format!(
                        "{}: ({}){}",
                        method.name,
                        render_params(&method.params)?,
                        render_return(method.return_type.as_ref())?
                    ))
                })
                .collect::<Result<Vec<_>, String>>()?;
            // Methods are newline-separated: the interface grammar has no comma
            // separator, and a generic return type may itself contain commas.
            format!(
                "interface {} {{\n{}\n}}",
                mangled_name(prefix, name),
                methods.join("\n")
            )
        }
        // Associated items cannot be exported; the parser enforces it.
        DeclNode::InferredVariable { .. }
        | DeclNode::ModuleImport { .. }
        | DeclNode::AssociatedItems { .. } => return Ok(None),
    };
    Ok(Some(rendered))
}

fn declaration_bounds(decl: &DeclNode) -> &[(String, crate::ast::Path)] {
    match decl {
        DeclNode::Function { bounds, .. }
        | DeclNode::Type { bounds, .. }
        | DeclNode::Struct { bounds, .. }
        | DeclNode::Enum { bounds, .. } => bounds,
        _ => &[],
    }
}

fn render_generics(
    generics: &[String],
    bounds: &[(String, crate::ast::Path)],
    prefix: &str,
    exported_interfaces: &HashSet<String>,
) -> String {
    if generics.is_empty() {
        String::new()
    } else {
        let rendered = generics
            .iter()
            .map(|generic| {
                let interfaces = bounds
                    .iter()
                    .filter(|(param, _)| param == generic)
                    .map(|(_, interface)| {
                        if interface.segments.len() == 1
                            && exported_interfaces.contains(interface.segments[0].as_str())
                        {
                            mangled_name(prefix, interface)
                        } else {
                            interface.to_string()
                        }
                    })
                    .collect::<Vec<_>>();
                if interfaces.is_empty() {
                    generic.clone()
                } else {
                    format!("{generic}: {}", interfaces.join(" + "))
                }
            })
            .collect::<Vec<_>>();
        format!("<{}>", rendered.join(", "))
    }
}

fn render_fields(fields: &[FieldDecl]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(fields.len());
    for field in fields {
        let mut part = format!("{}: {}", field.name, render_type(&field.ty)?);
        if let Some(init) = &field.init {
            part.push_str(&format!(" = {}", render_expr(init)?));
        }
        parts.push(part);
    }
    Ok(parts.join(", "))
}

fn render_variants(variants: &[Variant]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(variants.len());
    for variant in variants {
        if variant.payload.is_empty() {
            parts.push(variant.name.clone());
        } else {
            let payload = variant
                .payload
                .iter()
                .map(render_type)
                .collect::<Result<Vec<_>, _>>()?;
            parts.push(format!("{}({})", variant.name, payload.join(", ")));
        }
    }
    Ok(parts.join(", "))
}

fn render_params(params: &[Parameter]) -> Result<String, String> {
    let mut parts = Vec::with_capacity(params.len());
    for param in params {
        parts.push(format!("{}: {}", param.name, render_type(&param.ty)?));
    }
    Ok(parts.join(", "))
}

fn render_return(ret: Option<&ReturnType>) -> Result<String, String> {
    match ret {
        None => Ok(String::new()),
        Some(ReturnType::Single(ty)) => Ok(format!(" -> {}", render_type(ty)?)),
    }
}

fn render_block(block: &Block, depth: usize) -> Result<String, String> {
    let indent = "    ".repeat(depth);
    let child_indent = "    ".repeat(depth + 1);
    let mut out = String::from("{\n");
    for statement in &block.statements {
        out.push_str(&child_indent);
        out.push_str(&render_statement(statement, depth + 1)?);
        out.push('\n');
    }
    out.push_str(&indent);
    out.push('}');
    Ok(out)
}

fn render_statement(statement: &Statement, depth: usize) -> Result<String, String> {
    Ok(match statement {
        Statement::Expression(expr) => render_expr(expr)?,
        Statement::Block(block) => render_block(block, depth)?,
        Statement::If {
            cond,
            then_block,
            else_branch,
        } => {
            let mut rendered = format!(
                "if {} {}",
                render_expr(cond)?,
                render_block(then_block, depth)?
            );
            if let Some(else_branch) = else_branch {
                rendered.push_str(" else ");
                rendered.push_str(&render_statement(else_branch, depth)?);
            }
            rendered
        }
        Statement::While { cond, body } => {
            format!(
                "while {} {}",
                render_expr(cond)?,
                render_block(body, depth)?
            )
        }
        Statement::For { var, iter, body } => {
            let iter = match iter {
                ForIter::Range {
                    start,
                    end,
                    inclusive,
                } => format!(
                    "{}{}{}",
                    render_expr(start)?,
                    if *inclusive { "..=" } else { ".." },
                    render_expr(end)?
                ),
                ForIter::Each(expr) => render_expr(expr)?,
            };
            format!("for {var} in {iter} {}", render_block(body, depth)?)
        }
        Statement::Return(value) => match value {
            Some(value) => format!("return {}", render_expr(value)?),
            None => "return".to_owned(),
        },
        Statement::Defer(expr) => format!("defer {}", render_expr(expr)?),
        Statement::AsmBlock { ops } => {
            let mut rendered = String::from("asm {\n");
            for op in ops {
                rendered.push_str("    ");
                match op {
                    crate::ast::AsmOp::Raw(line) => rendered.push_str(line),
                    crate::ast::AsmOp::Load { reg, place } => {
                        rendered.push_str(&format!("mv {reg}, {}", place.render()));
                    }
                    crate::ast::AsmOp::Store { place, reg } => {
                        rendered.push_str(&format!("mv {}, {reg}", place.render()));
                    }
                    crate::ast::AsmOp::Addr { reg, place } => {
                        rendered.push_str(&format!("la {reg}, {}", place.render()));
                    }
                }
                rendered.push('\n');
            }
            rendered.push('}');
            rendered
        }
        Statement::Break => "break".to_owned(),
        Statement::Continue => "continue".to_owned(),
        Statement::VariableDecl { name, ty, init } => {
            format!(
                "{name}: {} = {}",
                render_type(ty)?,
                render_expr(init.as_ref().ok_or_else(|| {
                    format!("generic body binding `{name}` has no initializer")
                })?)?
            )
        }
        Statement::InferredVariableDecl { name, init } => {
            format!("{name} := {}", render_expr(init)?)
        }
        Statement::DestructureBinding { fields, init } => format!(
            "{{ {} }} := {}",
            render_binding_fields(fields),
            render_expr(init)?
        ),
    })
}

fn render_binding_fields(fields: &[BindingField]) -> String {
    fields
        .iter()
        .map(|field| {
            if field.source == field.binding {
                field.source.clone()
            } else {
                format!("{} = {}", field.binding, field.source)
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn render_type(ty: &Type) -> Result<String, String> {
    Ok(match ty {
        Type::Primitive(name) => name.clone(),
        Type::Pointer(inner) => format!("{}*", render_type(inner)?),
        Type::Array(size, inner) => format!("{}[{}]", render_type(inner)?, render_array_len(size)?),
        Type::Slice(inner) => format!("{}[]", render_type(inner)?),
        Type::Function {
            params,
            return_type,
        } => {
            let params = params
                .iter()
                .map(render_type)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ");
            if let Some(return_type) = return_type {
                format!("({params}) -> {}", render_type(return_type)?)
            } else {
                format!("({params})")
            }
        }
        Type::Named { name, args } => {
            if args.is_empty() {
                name.to_string()
            } else {
                let args = args
                    .iter()
                    .map(render_type)
                    .collect::<Result<Vec<_>, _>>()?;
                format!("{}<{}>", name, args.join(", "))
            }
        }
        Type::Struct(fields) => format!("{{ {} }}", render_fields(fields)?),
        Type::DynamicReference(path) => format!("dyn {path}"),
        // Importers cannot see the owner's private items, so a projection has
        // no meaning in an exported signature.
        Type::Associated { .. } => {
            return Err("associated type aliases cannot appear in exported signatures".to_owned());
        }
    })
}

// An exported array length: a literal, or the constant expression written for it.
// An importer folds the expression against the interface's own exported constants.
fn render_array_len(len: &ArrayLen) -> Result<String, String> {
    match len {
        ArrayLen::Fixed(value) => Ok(value.to_string()),
        ArrayLen::Const(expr) => render_expr(expr),
    }
}

// Render expressions used by exported constants and generic function bodies.
fn render_expr(expr: &Expression) -> Result<String, String> {
    Ok(match expr {
        Expression::Binary { op, left, right } => {
            format!(
                "{} {} {}",
                render_expr(left)?,
                binary_op(op),
                render_expr(right)?
            )
        }
        Expression::Unary { op, expr } => format!("{}{}", unary_op(op), render_expr(expr)?),
        Expression::Cast { target_ty, expr } => {
            format!("{} as {}", render_expr(expr)?, render_type(target_ty)?)
        }
        Expression::Primary(primary) => render_primary(primary)?,
        Expression::Assignment { target, rvalue } => {
            format!(
                "{} = {}",
                render_assign_target(target)?,
                render_expr(rvalue)?
            )
        }
        Expression::Match { scrutinee, arms } => render_match(scrutinee, arms)?,
        Expression::Try(inner) => format!("{}?", render_expr(inner)?),
    })
}

fn render_primary(primary: &PrimaryExpr) -> Result<String, String> {
    Ok(match primary {
        PrimaryExpr::Identifier(name) => name.clone(),
        PrimaryExpr::Literal(lit) => render_literal(lit),
        PrimaryExpr::Grouped(inner) => format!("({})", render_expr(inner)?),
        PrimaryExpr::FunctionCall {
            name,
            type_arguments,
            arguments,
        } => {
            let types = if type_arguments.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}>",
                    type_arguments
                        .iter()
                        .map(render_type)
                        .collect::<Result<Vec<_>, _>>()?
                        .join(", ")
                )
            };
            format!("{name}{types}({})", render_arguments(arguments)?)
        }
        PrimaryExpr::CallExpr { callee, arguments } => {
            format!("{}({})", render_expr(callee)?, render_arguments(arguments)?)
        }
        PrimaryExpr::ArrayLiteral(values) => {
            format!("[{}]", render_arguments(values)?)
        }
        PrimaryExpr::StructLiteral { fields, rest } => render_struct_fields(None, fields, *rest)?,
        PrimaryExpr::NamedStructLiteral {
            name,
            type_args,
            fields,
            rest,
        } => {
            let rendered_name = if type_args.is_empty() {
                name.clone()
            } else {
                let args = type_args
                    .iter()
                    .map(render_type)
                    .collect::<Result<Vec<_>, String>>()?
                    .join(", ");
                format!("{name}<{args}>")
            };
            render_struct_fields(Some(&rendered_name), fields, *rest)?
        }
        PrimaryExpr::FieldAccess { expr, field } => {
            format!("{}.{}", render_expr(expr)?, field)
        }
        PrimaryExpr::FormatInto {
            alias,
            dest,
            segments,
        } => {
            let mut template = String::new();
            for segment in segments {
                match segment {
                    FormatSegment::Literal(text) => {
                        for c in text.chars() {
                            match c {
                                '{' => template.push_str("{{"),
                                '}' => template.push_str("}}"),
                                '\\' => template.push_str("\\\\"),
                                '"' => template.push_str("\\\""),
                                '\n' => template.push_str("\\n"),
                                '\t' => template.push_str("\\t"),
                                '\r' => template.push_str("\\r"),
                                other => template.push(other),
                            }
                        }
                    }
                    FormatSegment::Hole(expr) => {
                        template.push('{');
                        template.push_str(&render_expr(expr)?);
                        template.push('}');
                    }
                }
            }
            format!(
                "{}.format_into({}, \"{}\")",
                alias,
                render_expr(dest)?,
                template
            )
        }
        PrimaryExpr::ArrayIndex { expr, index } => {
            format!("{}[{}]", render_expr(expr)?, render_expr(index)?)
        }
        PrimaryExpr::Slice {
            expr,
            start,
            end,
            inclusive,
        } => format!(
            "{}[{}{}{}]",
            render_expr(expr)?,
            start
                .as_deref()
                .map(render_expr)
                .transpose()?
                .unwrap_or_default(),
            if *inclusive { "..=" } else { ".." },
            end.as_deref()
                .map(render_expr)
                .transpose()?
                .unwrap_or_default()
        ),
        PrimaryExpr::New { ty, args } => {
            let mut values = vec![render_type(ty)?];
            values.extend(
                args.iter()
                    .map(render_expr)
                    .collect::<Result<Vec<_>, _>>()?,
            );
            format!("new({})", values.join(", "))
        }
        PrimaryExpr::AssociatedConst {
            owner,
            owner_args,
            member,
        } => {
            let args = if owner_args.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}>",
                    owner_args
                        .iter()
                        .map(render_type)
                        .collect::<Result<Vec<_>, _>>()?
                        .join(", ")
                )
            };
            format!("{owner}{args}.{member}")
        }
    })
}

fn render_arguments(arguments: &[Expression]) -> Result<String, String> {
    Ok(arguments
        .iter()
        .map(render_expr)
        .collect::<Result<Vec<_>, _>>()?
        .join(", "))
}

fn render_struct_fields(
    name: Option<&str>,
    fields: &[FieldInit],
    rest: bool,
) -> Result<String, String> {
    let mut fields = fields
        .iter()
        .map(|field| {
            let annotation = field
                .ty
                .as_ref()
                .map(render_type)
                .transpose()?
                .map(|ty| format!(": {ty}"))
                .unwrap_or_default();
            Ok(format!(
                ".{}{} = {}",
                field.name,
                annotation,
                render_expr(&field.expr)?
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if rest {
        fields.push("..".to_owned());
    }
    let fields = fields.join(", ");
    Ok(match name {
        Some(name) => format!("{name} {{ {fields} }}"),
        None => format!("{{ {fields} }}"),
    })
}

fn render_assign_target(target: &AssignTarget) -> Result<String, String> {
    Ok(match target {
        AssignTarget::Identifier(name) => name.clone(),
        AssignTarget::Dereference(inner) => format!("@{}", render_expr(inner)?),
        AssignTarget::FieldAccess { expr, field } => {
            format!("{}.{}", render_assign_target(expr)?, field)
        }
        AssignTarget::ArrayIndex { expr, index } => {
            format!("{}[{}]", render_assign_target(expr)?, render_expr(index)?)
        }
        AssignTarget::StructDestructure(fields) => {
            let fields = fields
                .iter()
                .map(render_destructure_field)
                .collect::<Result<Vec<_>, _>>()?;
            format!("{{ {} }}", fields.join(", "))
        }
    })
}

fn render_destructure_field(field: &StructDestructureField) -> Result<String, String> {
    match (&field.name, &field.ty) {
        (None, _) => Ok("_".to_owned()),
        (Some(name), None) => Ok(name.clone()),
        (Some(name), Some(ty)) => Ok(format!("{name}: {}", render_type(ty)?)),
    }
}

fn render_match(scrutinee: &Expression, arms: &[MatchArm]) -> Result<String, String> {
    let mut out = format!("match {} {{\n", render_expr(scrutinee)?);
    for arm in arms {
        out.push_str("    ");
        out.push_str(&render_pattern(&arm.pattern));
        out.push_str(" -> ");
        if let Some(value) = &arm.value {
            out.push_str(&render_expr(value)?);
        } else {
            out.push_str(&render_block(&arm.body, 1)?);
        }
        out.push('\n');
    }
    out.push('}');
    Ok(out)
}

fn render_pattern(pattern: &Pattern) -> String {
    match pattern {
        Pattern::Wildcard => "_".to_owned(),
        Pattern::Binding(name) => name.clone(),
        Pattern::Variant {
            enum_name,
            variant,
            bindings,
        } => {
            let owner = enum_name
                .as_ref()
                .map(|name| format!("{name}."))
                .unwrap_or_default();
            if bindings.is_empty() {
                format!("{owner}{variant}")
            } else {
                format!("{owner}{variant}({})", bindings.join(", "))
            }
        }
        Pattern::Literal(literal) => render_literal(literal),
    }
}

fn render_literal(lit: &Literal) -> String {
    match lit {
        Literal::Integer(value) => value.to_string(),
        Literal::HexInteger(value) => format!("0x{value:x}"),
        Literal::BinInteger(value) => format!("0b{value:b}"),
        Literal::Float(value) => format!("{value:?}"),
        Literal::Boolean(value) => value.to_string(),
        Literal::Null => "null".to_owned(),
        Literal::String(value) => format!("{value:?}"),
    }
}

fn binary_op(op: &BinaryOp) -> &'static str {
    match op {
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Mod => "%",
        BinaryOp::Shl => "<<",
        BinaryOp::Shr => ">>",
        BinaryOp::Eq => "==",
        BinaryOp::Neq => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Lte => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::Gte => ">=",
        BinaryOp::And => "&&",
        BinaryOp::Or => "||",
        BinaryOp::BitwiseAnd => "&",
        BinaryOp::BitwiseXor => "^",
        BinaryOp::BitwiseOr => "|",
    }
}

fn unary_op(op: &UnaryOp) -> &'static str {
    match op {
        UnaryOp::Negate => "-",
        UnaryOp::Not => "!",
        UnaryOp::BitNot => "~",
        UnaryOp::AddressOf => "&",
        UnaryOp::Dereference => "@",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn function_definitions_keep_source_order_and_visibility() {
        let source = "external imported: ()\nexport api: () { helper() }\nhelper: () {}";
        assert_eq!(
            collect_function_definitions(source).unwrap(),
            vec![("api".to_owned(), true), ("helper".to_owned(), false)]
        );
        assert!(collect_function_definitions("export broken: (").is_err());
    }

    fn aliases(entries: &[(&str, &[&str])]) -> HashMap<String, ModuleAlias> {
        prefixed_aliases(entries.iter().map(|(a, e)| ("", *a, *e)))
    }

    fn prefixed_aliases<'a>(
        entries: impl IntoIterator<Item = (&'a str, &'a str, &'a [&'a str])>,
    ) -> HashMap<String, ModuleAlias> {
        entries
            .into_iter()
            .map(|(prefix, alias, exports)| {
                let exports: HashSet<String> = exports.iter().map(|e| (*e).to_owned()).collect();
                (
                    alias.to_owned(),
                    ModuleAlias {
                        prefix: prefix.to_owned(),
                        mangled: exports.clone(),
                        namespaced: HashSet::new(),
                        member_aliases: HashMap::new(),
                        declared: exports.clone(),
                        exports,
                    },
                )
            })
            .collect()
    }

    #[test]
    fn collects_module_imports_and_exports() {
        let source = r#"
math := import("./math.hll")
const http = import("http")
export const ZERO = 0
export add: (a: i32, b: i32) -> i32 { return a + b }
secret: i32 = 7
"#;
        assert_eq!(
            collect_module_imports(source).unwrap(),
            vec![
                ("math".to_owned(), "./math.hll".to_owned()),
                ("http".to_owned(), "http".to_owned()),
            ]
        );
        let exports = collect_exports(source).unwrap();
        assert!(exports.contains("ZERO"));
        assert!(exports.contains("add"));
        assert!(!exports.contains("secret"));
        // The importer's own module bindings are not exports.
        assert!(!exports.contains("math"));

        let names = collect_declaration_names(source).unwrap();
        assert!(names.contains("math"));
        assert!(names.contains("http"));
        assert!(names.contains("ZERO"));
        assert!(names.contains("add"));
        assert!(names.contains("secret"));
    }

    #[test]
    fn rewrites_qualified_call_and_const() {
        let mut program = parse_module(
            r#"
math := import("./math.hll")
main: () -> i32 {
    return math.add(math.ZERO, 2)
}
"#,
        )
        .unwrap();
        rewrite_qualified_access(&mut program, &aliases(&[("math", &["add", "ZERO"])])).unwrap();

        let DeclNode::Function {
            body: Some(body), ..
        } = &program.declarations[1].decl
        else {
            panic!("expected main function");
        };
        let Statement::Return(Some(Expression::Primary(PrimaryExpr::FunctionCall {
            name,
            arguments,
            ..
        }))) = &body.statements[0]
        else {
            panic!("qualified call should rewrite to a flat FunctionCall");
        };
        assert_eq!(name, "add");
        assert!(matches!(
            &arguments[0],
            Expression::Primary(PrimaryExpr::Identifier(n)) if n == "ZERO"
        ));
    }

    #[test]
    fn rewrites_inline_asm_imported_global_and_keeps_field_chain() {
        let mut program = parse_module(
            r#"
state := import("state")
main: () -> i32 {
    asm { mv a0, $state.cursor.ptr }
    return 0
}
"#,
        )
        .unwrap();
        rewrite_qualified_access(
            &mut program,
            &prefixed_aliases([("state", "state", &["cursor"][..])]),
        )
        .unwrap();

        let DeclNode::Function {
            body: Some(body), ..
        } = &program.declarations[1].decl
        else {
            panic!("expected main function");
        };
        let Statement::AsmBlock { ops } = &body.statements[0] else {
            panic!("expected asm block");
        };
        let crate::ast::AsmOp::Load { place, .. } = &ops[0] else {
            panic!("expected asm load");
        };
        assert_eq!(place.base, "state__cursor");
        assert_eq!(place.fields, ["ptr"]);
    }

    #[test]
    fn rejects_private_imported_global_in_inline_asm() {
        let mut program = parse_module(
            r#"
state := import("state")
main: () -> i32 {
    asm { mv a0, $state.secret }
    return 0
}
"#,
        )
        .unwrap();
        let mut map = aliases(&[("state", &["visible"])]);
        map.get_mut("state")
            .unwrap()
            .declared
            .insert("secret".to_owned());
        let error = rewrite_qualified_access(&mut program, &map).unwrap_err();
        assert!(error.contains("member `secret` of module `state` is private"));
    }

    #[test]
    fn rewrites_short_qualified_member_aliases() {
        let mut program = parse_module(
            r#"
klog := import("klog")
main: () {
    klog.ok("boot".ptr)
}
"#,
        )
        .unwrap();
        let mut map = HashMap::new();
        map.insert(
            "klog".to_owned(),
            ModuleAlias {
                prefix: String::new(),
                exports: HashSet::from(["klog_ok".to_owned()]),
                mangled: HashSet::new(),
                namespaced: HashSet::new(),
                member_aliases: HashMap::from([("ok".to_owned(), "klog_ok".to_owned())]),
                declared: HashSet::from(["klog_ok".to_owned()]),
            },
        );
        rewrite_qualified_access(&mut program, &map).unwrap();

        let DeclNode::Function {
            body: Some(body), ..
        } = &program.declarations[1].decl
        else {
            panic!("expected main function");
        };
        let Statement::Expression(Expression::Primary(PrimaryExpr::FunctionCall { name, .. })) =
            &body.statements[0]
        else {
            panic!("short qualified call should rewrite to a flat FunctionCall");
        };
        assert_eq!(name, "klog_ok");
    }

    #[test]
    fn rejects_unknown_qualified_member() {
        let mut program = parse_module(
            r#"
math := import("./math.hll")
main: () -> i32 {
    return math.nope(1)
}
"#,
        )
        .unwrap();
        let err = rewrite_qualified_access(&mut program, &aliases(&[("math", &["add"])]))
            .expect_err("unknown member must fail");
        assert!(
            err.contains("module `math`") && err.contains("nope"),
            "{err}"
        );
    }

    #[test]
    fn qualified_access_resolves_to_mangled_export_names() {
        let mut program = parse_module(
            r#"
m := import("vmm")
main: () -> i32 {
    return m.map_page(m.PAGES)
}
"#,
        )
        .unwrap();
        rewrite_qualified_access(
            &mut program,
            &prefixed_aliases([("vmm", "m", &["map_page", "PAGES"][..])]),
        )
        .unwrap();

        let DeclNode::Function {
            body: Some(body), ..
        } = &program.declarations[1].decl
        else {
            panic!("expected main");
        };
        let Statement::Return(Some(Expression::Primary(PrimaryExpr::FunctionCall {
            name,
            arguments,
            ..
        }))) = &body.statements[0]
        else {
            panic!("expected a function call");
        };
        assert_eq!(name, "vmm__map_page");
        assert!(matches!(
            &arguments[0],
            Expression::Primary(PrimaryExpr::Identifier(n)) if n == "vmm__PAGES"
        ));
    }

    #[test]
    fn mangle_module_renames_defs_and_internal_refs() {
        let mut program = parse_module(
            r#"
external puts: (s: u8*) -> i32
count: i64 = 0
helper: () -> i64 { return count }
api: () -> i64 {
    helper()
    puts(null)
    count = count + 1
    return count
}
main: () -> i32 { return 0 }
"#,
        )
        .unwrap();
        let exempt = HashSet::from(["main".to_owned()]);
        mangle_module(&mut program, "vmm", &exempt);

        let names: Vec<&str> = program
            .declarations
            .iter()
            .filter_map(|d| decl_name(&d.decl))
            .collect();
        assert!(names.contains(&"vmm__count"));
        assert!(names.contains(&"vmm__helper"));
        assert!(names.contains(&"vmm__api"));
        // Entry point and hand-written external keep their ABI names.
        assert!(names.contains(&"main"));
        assert!(names.contains(&"puts"));

        let DeclNode::Function {
            body: Some(body), ..
        } = &program
            .declarations
            .iter()
            .find(|d| decl_name(&d.decl) == Some("vmm__api"))
            .unwrap()
            .decl
        else {
            panic!("expected api");
        };
        // Internal call to a mangled fn is rewritten; the external call is not.
        let Statement::Expression(Expression::Primary(PrimaryExpr::FunctionCall {
            name: call0,
            ..
        })) = &body.statements[0]
        else {
            panic!("expected helper() call");
        };
        assert_eq!(call0, "vmm__helper");
        let Statement::Expression(Expression::Primary(PrimaryExpr::FunctionCall {
            name: call1,
            ..
        })) = &body.statements[1]
        else {
            panic!("expected puts() call");
        };
        assert_eq!(call1, "puts");
    }

    #[test]
    fn mangle_module_skips_shadowing_local() {
        let mut program = parse_module(
            r#"
count: i64 = 5
f: () -> i64 {
    count := 9
    return count
}
"#,
        )
        .unwrap();
        mangle_module(&mut program, "m", &HashSet::new());

        let DeclNode::Function {
            body: Some(body), ..
        } = &program.declarations[1].decl
        else {
            panic!("expected f");
        };
        // The local `count` shadows the global, so the return must not be mangled.
        let Statement::Return(Some(Expression::Primary(PrimaryExpr::Identifier(name)))) =
            &body.statements[1]
        else {
            panic!("expected return of identifier");
        };
        assert_eq!(name, "count");
    }

    #[test]
    fn extract_interface_prefixed_mangles_only_link_symbols() {
        let source = r#"
export const TF_BYTES = 288
export struct Reloc { sym: u8[16], off: i64, kind: i64 }
export write_object: () -> u64 { return 0 }
export count: i64 = 0
"#;
        let interface = extract_interface_prefixed(source, "as").unwrap();
        // Functions and globals are mangled; types and consts fold unmangled.
        assert!(interface.contains("external as__write_object: () -> u64"));
        assert!(interface.contains("external as__count: i64"));
        assert!(interface.contains("const TF_BYTES = 288"));
        assert!(interface.contains("struct Reloc {"));
    }

    #[test]
    fn exported_interfaces_and_bounded_declarations_share_the_internal_prefix() {
        let source = r#"
export interface Measurable { area: (self: Self*) -> i32 }
export struct Holder<T: Measurable> { value: T }
"#;
        let interface = extract_interface_prefixed(source, "geometry").unwrap();
        assert!(
            interface.contains("interface geometry__Measurable"),
            "{interface}"
        );
        assert!(
            interface.contains("struct Holder<T: geometry__Measurable>"),
            "{interface}"
        );
        parse_module(&interface).expect("extracted interface must parse again");
    }

    #[test]
    fn exported_bound_cannot_leak_a_private_interface() {
        let source = r#"
interface Private { inspect: (self: Self*) -> i32 }
export struct Holder<T: Private> { value: T }
"#;
        let error = extract_interface_prefixed(source, "provider")
            .expect_err("private interface leakage must be rejected");
        assert!(error.contains("private interface `Private`"), "{error}");
    }

    #[test]
    fn extracts_only_exported_declarations() {
        let source = r#"
export type Word = u64
export const TF_BYTES = 288
export struct Reloc { sym: u8[16], off: i64, kind: i64 }
export write_object: () -> u64 { return 0 }
export count: i64 = 0
helper: () -> i32 { return 1 }
secret: i64 = 7
external puts: (s: u8*) -> i32
"#;
        let interface = extract_interface(source).unwrap();
        assert!(interface.contains("type Word = u64"));
        assert!(interface.contains("const TF_BYTES = 288"));
        assert!(interface.contains("struct Reloc { sym: u8[16], off: i64, kind: i64 }"));
        // Exported function and global become `external` signatures (no body).
        assert!(interface.contains("external write_object: () -> u64"));
        assert!(interface.contains("external count: i64"));
        // Private declarations and re-declared externs are omitted.
        assert!(!interface.contains("helper"));
        assert!(!interface.contains("secret"));
        assert!(!interface.contains("puts"));
        // No function body leaks into the interface.
        assert!(!interface.contains("return"));
    }

    #[test]
    fn renders_pointer_and_named_generic_types() {
        let source = r#"
export labels: Label* = null
export head: Box<i32>* = null
export resize: (n: u64, items: Reloc[]) -> Reloc* { return null }
"#;
        let interface = extract_interface(source).unwrap();
        assert!(interface.contains("external labels: Label*"), "{interface}");
        assert!(
            interface.contains("external head: Box<i32>*"),
            "{interface}"
        );
        assert!(
            interface.contains("external resize: (n: u64, items: Reloc[]) -> Reloc*"),
            "{interface}"
        );
    }

    #[test]
    fn exported_signatures_retain_qualified_imported_types() {
        let source = r#"
layout := import("layout")
export handle: (frame: layout.TrapFrame*) -> layout.SysAction { return 0 as layout.SysAction }
"#;
        let interface = extract_interface(source).unwrap();
        assert!(
            interface.contains("external handle: (frame: layout.TrapFrame*) -> layout.SysAction"),
            "{interface}"
        );
    }

    #[test]
    fn exports_generic_function_body_for_importer_specialization() {
        let source = r#"
export identity: <T>(value: T) -> T { return value }
"#;
        let interface = extract_interface(source).unwrap();
        assert_eq!(
            interface,
            "identity: <T>(value: T) -> T {\n    return value\n}\n"
        );
        parse_module(&interface).expect("generic interface should parse");
    }

    #[test]
    fn prefixed_generic_interface_specializes_in_importer() {
        let source = "export identity: <T>(value: T) -> T { return value }";
        let interface = extract_interface_prefixed(source, "math").unwrap();
        let importer =
            format!("{interface}\nmain: () -> i32 {{ return math__identity<i32>(42) - 42 }}");
        crate::HllCompiler::new(crate::CompileConfig {
            strict: true,
            ..crate::CompileConfig::default()
        })
        .compile(&importer)
        .expect("importer should specialize exported generic body");
    }

    #[test]
    fn extracted_interface_parses_again() {
        // The interface is itself valid HLL, so prepending it to an importer lexes
        // and parses cleanly.
        let source = r#"
export struct Reloc { sym: u8[16], off: i64, kind: i64 }
export const TF_BYTES = 288
export write_object: () -> u64 { return 0 }
export out: u8* = null
"#;
        let interface = extract_interface(source).unwrap();
        let program = parse_module(&interface).expect("interface should parse");
        assert_eq!(program.declarations.len(), 4);
    }
}
