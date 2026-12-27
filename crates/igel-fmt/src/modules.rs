//! The files a file declares as modules.
//!
//! The rules are those of rustfmt's `modules`, down to where it looks for a file.

use std::path::{Path, PathBuf};

use crate::attr::string_value;
use crate::source_map::SnippetProvider;
use crate::syntax::ast::{self, ItemKind, MetaItemInner, MetaItemKind, ModKind};
use crate::syntax::parser::Parser;
use crate::syntax::symbol::{Ident, kw, sym};
use crate::syntax::token::TokenKind;
use crate::utils::contains_skip;

/// Where the modules of a file are.
#[derive(Clone, Debug)]
pub(crate) struct Directory {
    pub(crate) path: PathBuf,
    /// For `name.rs` that name: its modules are in the directory `name`.
    pub(crate) relative: Option<String>,
}

impl Directory {
    /// Of a file given by the user, which can be the root of a crate or any module.
    pub(crate) fn of_entry(file: &Path) -> Directory {
        let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let is_module = file.with_extension("").is_dir();
        Directory {
            path: file.parent().unwrap_or(Path::new("")).to_path_buf(),
            relative: is_module.then(|| stem.to_string()),
        }
    }
}

#[derive(Debug)]
pub(crate) struct ModuleFile {
    pub(crate) path: PathBuf,
    pub(crate) directory: Directory,
}

#[derive(Debug)]
pub(crate) enum MissingModule {
    NotFound(PathBuf),
    Ambiguous(PathBuf, PathBuf),
}

/// What the modules of a file are and which are missing, by the line that declares them.
#[derive(Default)]
pub(crate) struct Modules {
    pub(crate) files: Vec<ModuleFile>,
    pub(crate) missing: Vec<(usize, String, MissingModule)>,
}

pub(crate) fn modules_of(
    krate: &ast::Crate,
    source: &SnippetProvider,
    directory: Directory,
) -> Modules {
    let mut resolver = Resolver {
        source,
        found: Modules::default(),
    };
    resolver.visit_items(&krate.items, &directory);
    resolver.found
}

struct Resolver<'a> {
    source: &'a SnippetProvider,
    found: Modules,
}

impl Resolver<'_> {
    fn visit_items(&mut self, items: &[Box<ast::Item>], directory: &Directory) {
        for item in items {
            match &item.kind {
                ItemKind::MacCall(mac) => {
                    let items = if mac.path.segments.first().is_some_and(is_named("cfg_if")) {
                        cfg_if_modules(mac)
                    } else if mac.path.segments.last().is_some_and(is_named("cfg_select")) {
                        cfg_select_modules(mac)
                    } else {
                        None
                    };
                    self.visit_items(&items.unwrap_or_default(), directory);
                }
                ItemKind::Mod(..) if contains_skip(&item.attrs) => {}
                ItemKind::Mod(_, name, ModKind::Loaded(items, ..)) => {
                    let directory = self.inline_directory(*name, &item.attrs, directory);
                    self.visit_items(items, &directory);
                }
                ItemKind::Mod(_, name, ModKind::Unloaded) => {
                    self.find_file(item, *name, directory);
                }
                _ => {}
            }
        }
    }

    fn inline_directory(
        &self,
        name: Ident,
        attrs: &[ast::Attribute],
        outer: &Directory,
    ) -> Directory {
        let mut path = outer.path.clone();
        if let Some(value) = self.path_attribute(attrs) {
            path.push(value);
        } else {
            if let Some(relative) = &outer.relative {
                path.push(relative);
                // As for files, `a/b` can also mean just `b`.
                if path.exists() && !path.join(name.as_str()).exists() {
                    return Directory {
                        path,
                        relative: None,
                    };
                }
            }
            path.push(name.as_str());
        }
        Directory {
            path,
            relative: None,
        }
    }

    fn find_file(&mut self, item: &ast::Item, name: Ident, directory: &Directory) {
        if let Some(value) = self.path_attribute(&item.attrs) {
            let path = directory.path.join(value);
            if path.is_file() {
                self.add(path, None);
            } else {
                self.miss(item, name, MissingModule::NotFound(path));
            }
            return;
        }

        let mut conditional = Vec::new();
        for meta in item.attrs.iter().filter_map(ast::Attribute::meta) {
            self.conditional_paths(&meta, &mut conditional);
        }
        conditional.retain(|path| directory.path.join(path).is_file());
        let has_conditional = !conditional.is_empty();
        for path in conditional {
            self.add(directory.path.join(path), None);
        }

        let name_text = name.as_str();
        let relative = directory.relative.as_deref();
        let found = match find_module(&directory.path, relative, name_text) {
            Err(MissingModule::NotFound(path)) if relative.is_some() => {
                find_module(&directory.path, None, name_text)
                    .map_err(|_| MissingModule::NotFound(path))
            }
            found => found,
        };
        match found {
            Ok((path, relative)) => self.add(path, relative),
            Err(_) if has_conditional => {}
            Err(MissingModule::NotFound(_)) if has_custom_attributes(&item.attrs) => {}
            Err(missing) => self.miss(item, name, missing),
        }
    }

    fn add(&mut self, path: PathBuf, relative: Option<String>) {
        let directory = Directory {
            path: path.parent().unwrap_or(Path::new("")).to_path_buf(),
            relative,
        };
        self.found.files.push(ModuleFile { path, directory });
    }

    fn miss(&mut self, item: &ast::Item, name: Ident, missing: MissingModule) {
        let line = self.source.line_of_byte_pos(item.span.lo());
        let name = name.as_str().to_string();
        self.found.missing.push((line, name, missing));
    }

    /// `#[path = ".."]`
    fn path_attribute(&self, attrs: &[ast::Attribute]) -> Option<String> {
        let mut paths = attrs.iter().filter(|a| a.has_name(sym::path));
        paths.find_map(|a| self.value_of(&a.meta()?))
    }

    fn value_of(&self, meta: &ast::MetaItem) -> Option<String> {
        let value = string_value(self.source.span_to_snippet(meta.value()?.span)?)?;
        Some(if cfg!(windows) {
            value.replace('/', "\\")
        } else {
            value
        })
    }

    /// Every `path = ".."` of `#[cfg_attr(.., path = "..")]`.
    fn conditional_paths(&self, meta: &ast::MetaItem, paths: &mut Vec<String>) {
        match &meta.kind {
            MetaItemKind::Word => {}
            MetaItemKind::NameValue(_) if meta.has_name(sym::path) => {
                paths.extend(self.value_of(meta));
            }
            MetaItemKind::NameValue(_) => {}
            MetaItemKind::List(items) => {
                for inner in items.iter().filter_map(MetaItemInner::meta_item) {
                    self.conditional_paths(inner, paths);
                }
            }
        }
    }
}

/// The file of a module, and the name its own modules are under.
fn find_module(
    directory: &Path,
    relative: Option<&str>,
    name: &str,
) -> Result<(PathBuf, Option<String>), MissingModule> {
    let directory = relative.map_or(directory.to_path_buf(), |r| directory.join(r));
    let as_file = directory.join(format!("{name}.rs"));
    let as_directory = directory.join(name).join("mod.rs");
    match (as_file.is_file(), as_directory.is_file()) {
        (true, false) => Ok((as_file, Some(name.to_string()))),
        (false, true) => Ok((as_directory, None)),
        (false, false) => Err(MissingModule::NotFound(as_file)),
        (true, true) => Err(MissingModule::Ambiguous(as_file, as_directory)),
    }
}

fn is_named(name: &str) -> impl Fn(&ast::PathSegment) -> bool {
    move |segment| segment.ident.as_str() == name
}

/// The `mod`s in `cfg_if! { if #[cfg(..)] { .. } else { .. } }`.
fn cfg_if_modules(mac: &ast::MacCall) -> Option<Vec<Box<ast::Item>>> {
    let mut parser = Parser::of_stream(&mac.args.tokens);
    let mut modules = Vec::new();
    let mut is_condition = true;
    while parser.token.kind != TokenKind::Eof {
        if is_condition {
            if !parser.eat_keyword(kw::If) || !parser.check(TokenKind::Pound) {
                return None;
            }
            parser.parse_outer_attributes().ok()?;
        }
        items_in_braces(&mut parser, &mut modules)?;
        if parser.token.kind == TokenKind::Eof {
            break;
        }
        if !parser.eat_keyword(kw::Else) {
            return None;
        }
        is_condition = parser.token.is_keyword(kw::If);
    }
    Some(modules)
}

/// The `mod`s in `cfg_select! { unix => { .. } _ => { .. } }`.
fn cfg_select_modules(mac: &ast::MacCall) -> Option<Vec<Box<ast::Item>>> {
    let mut parser = Parser::of_stream(&mac.args.tokens);
    let mut modules = Vec::new();
    while parser.token.kind != TokenKind::Eof {
        while !parser.eat(TokenKind::FatArrow) {
            if parser.token.kind == TokenKind::Eof {
                return None;
            }
            parser.bump();
        }
        items_in_braces(&mut parser, &mut modules)?;
    }
    Some(modules)
}

fn items_in_braces(parser: &mut Parser, modules: &mut Vec<Box<ast::Item>>) -> Option<()> {
    if !parser.eat(TokenKind::OpenBrace) {
        return None;
    }
    while !parser.eat(TokenKind::CloseBrace) {
        let item = parser.parse_item().ok()??;
        if matches!(item.kind, ItemKind::Mod(..)) {
            modules.push(Box::new(item));
        }
    }
    Some(())
}

/// Whether there is an attribute that the compiler does not know: a macro which may provide the
/// module.
fn has_custom_attributes(attrs: &[ast::Attribute]) -> bool {
    attrs.iter().filter_map(ast::Attribute::name).any(|name| {
        let name = name.as_str();
        !name.starts_with("rustc_") && !BUILTIN_ATTRIBUTES.contains(&name)
    })
}

const BUILTIN_ATTRIBUTES: &[&str] = &[
    "allow",
    "allow_internal_unsafe",
    "allow_internal_unstable",
    "automatically_derived",
    "cfg",
    "cfg_attr",
    "cfg_target_has_atomic",
    "cfg_target_has_reliable_f16_f128",
    "cfg_target_has_reliable_f16b",
    "cfi_encoding",
    "cold",
    "collapse_debuginfo",
    "compiler_builtins",
    "const_continue",
    "coroutine",
    "coverage",
    "crate_name",
    "crate_type",
    "custom_mir",
    "debugger_visualizer",
    "default_lib_allocator",
    "deny",
    "deprecated",
    "doc",
    "expect",
    "export_name",
    "export_stable",
    "feature",
    "ffi_const",
    "ffi_pure",
    "forbid",
    "force_target_feature",
    "fundamental",
    "ignore",
    "inline",
    "instruction_set",
    "instrument_fn",
    "lang",
    "link",
    "link_name",
    "link_ordinal",
    "link_section",
    "linkage",
    "loop_match",
    "macro_escape",
    "macro_export",
    "macro_use",
    "marker",
    "may_dangle",
    "move_size_limit",
    "must_not_suspend",
    "must_use",
    "naked",
    "needs_allocator",
    "needs_panic_runtime",
    "no_builtins",
    "no_core",
    "no_implicit_prelude",
    "no_link",
    "no_main",
    "no_mangle",
    "no_std",
    "non_exhaustive",
    "optimize",
    "panic_handler",
    "panic_runtime",
    "patchable_function_entry",
    "path",
    "pattern_complexity_limit",
    "pin_v2",
    "prelude_import",
    "proc_macro",
    "proc_macro_attribute",
    "proc_macro_derive",
    "profiler_runtime",
    "recursion_limit",
    "reexport_test_harness_main",
    "register_attribute_tool",
    "register_lint_tool",
    "register_tool",
    "repr",
    "sanitize",
    "should_panic",
    "stable",
    "target_feature",
    "target_has_atomic_load_store",
    "target_has_reliable_f128",
    "target_has_reliable_f128_math",
    "target_has_reliable_f16",
    "target_has_reliable_f16_math",
    "target_has_reliable_f16b",
    "test_runner",
    "thread_local",
    "track_caller",
    "type_length_limit",
    "unstable",
    "unstable_feature_bound",
    "unstable_removed",
    "used",
    "warn",
    "windows_subsystem",
];
