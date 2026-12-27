//! Formats files and the modules they declare, in parallel.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::config::{Config, ConfigProblem, Edition};
use crate::formatting::{FormatError, ParsedFile, format_parsed, parse_text};
use crate::modules::{Directory, MissingModule, ModuleFile, modules_of};
use crate::skip::SkipContext;
use crate::utils::contains_skip;

/// Layout is recursive, as code is.
const STACK_SIZE: usize = 256 << 20;

/// A file to format together with its modules.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Entry {
    pub path: PathBuf,
    /// That of the package; without one, the edition in `rustfmt.toml` or 2015.
    pub edition: Option<Edition>,
}

/// What happened to a file.
#[derive(Debug)]
pub struct FileReport {
    pub path: PathBuf,
    /// The text before and after if formatting changes it.
    pub change: Option<(String, String)>,
    pub errors: Vec<FileError>,
    /// With their lines.
    pub warnings: Vec<(usize, String)>,
}

#[derive(Debug)]
pub enum FileError {
    Read(std::io::Error),
    Write(std::io::Error),
    Format(FormatError),
    /// A module without a file, or with two of them. The line is that of its declaration.
    Module {
        line: usize,
        message: String,
    },
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileError::Read(e) => write!(f, " cannot be read: {e}"),
            FileError::Write(e) => write!(f, " cannot be written: {e}"),
            FileError::Format(e @ FormatError::Syntax { .. }) => write!(f, ":{e}"),
            FileError::Format(e) => write!(f, " {e}"),
            FileError::Module { line, message } => write!(f, ":{line}: {message}"),
        }
    }
}

impl std::error::Error for FileError {}

#[derive(Debug, Default)]
pub struct Report {
    /// Files that change or have something to say about, by path.
    pub files: Vec<FileReport>,
    /// Number of files looked at.
    pub total: usize,
    pub config_problems: Vec<(PathBuf, ConfigProblem)>,
}

impl Report {
    pub fn has_errors(&self) -> bool {
        self.files.iter().any(|file| !file.errors.is_empty()) || has_error(&self.config_problems)
    }
}

fn has_error(problems: &[(PathBuf, ConfigProblem)]) -> bool {
    let mut problems = problems.iter().map(|(_, problem)| problem);
    problems.any(|problem| matches!(problem, ConfigProblem::Error(_)))
}

/// Finds and reads `rustfmt.toml`s, each once.
#[derive(Default)]
pub struct ConfigFiles {
    /// The file that applies to a directory.
    by_directory: HashMap<PathBuf, Option<PathBuf>>,
    read: HashMap<(Option<PathBuf>, Option<Edition>), Arc<Config>>,
    pub problems: Vec<(PathBuf, ConfigProblem)>,
}

impl ConfigFiles {
    /// The configuration for files in `directory`.
    pub fn for_directory(&mut self, directory: &Path, edition: Option<Edition>) -> Arc<Config> {
        let file = self.find(directory);
        if let Some(config) = self.read.get(&(file.clone(), edition)) {
            return config.clone();
        }
        let config = match &file {
            None => Config::new(edition.unwrap_or_default()),
            Some(path) => {
                let (config, problems) = match std::fs::read_to_string(path) {
                    Ok(text) => Config::from_toml(&text, edition, false),
                    Err(e) => (
                        Config::new(edition.unwrap_or_default()),
                        vec![ConfigProblem::Error(format!("cannot be read: {e}"))],
                    ),
                };
                for problem in problems {
                    let problem = (path.clone(), problem);
                    // Once, also if read for several editions.
                    if !self.problems.contains(&problem) {
                        self.problems.push(problem);
                    }
                }
                config
            }
        };
        let config = Arc::new(config);
        self.read.insert((file, edition), config.clone());
        config
    }

    pub fn has_errors(&self) -> bool {
        has_error(&self.problems)
    }

    /// In the directory or the nearest one above it, or else in the user's own.
    fn find(&mut self, directory: &Path) -> Option<PathBuf> {
        if let Some(found) = self.by_directory.get(directory) {
            return found.clone();
        }
        let found = config_file_in(directory).or_else(|| match directory.parent() {
            Some(parent) => self.find(parent),
            None => user_config_file(),
        });
        self.by_directory
            .insert(directory.to_path_buf(), found.clone());
        found
    }
}

fn config_file_in(directory: &Path) -> Option<PathBuf> {
    [".rustfmt.toml", "rustfmt.toml"]
        .map(|name| directory.join(name))
        .into_iter()
        .find(|path| path.is_file())
}

fn user_config_file() -> Option<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let home = std::env::home_dir();
    let config_directory = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        home.as_ref()
            .map(|home| home.join("Library/Application Support"))
    } else {
        let absolute = var("XDG_CONFIG_HOME").filter(|path| path.is_absolute());
        absolute.or_else(|| Some(home.as_ref()?.join(".config")))
    };
    let of_home = home.as_deref().and_then(config_file_in);
    of_home.or_else(|| config_file_in(&config_directory?.join("rustfmt")))
}

/// Runs `f` with a stack for deeply nested code.
pub fn on_large_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK_SIZE);
        let result = thread.spawn_scoped(scope, f).map(|thread| thread.join());
        match result {
            Ok(Ok(value)) => value,
            Ok(Err(panic)) => std::panic::resume_unwind(panic),
            Err(e) => panic!("cannot start a thread: {e}"),
        }
    })
}

/// Formats the entries and their modules, and writes what changes if `write`. Nothing happens if
/// there is an error in a configuration file.
pub fn format_files(entries: &[Entry], write: bool) -> Report {
    let mut configs = ConfigFiles::default();
    // A file that belongs to several crates is formatted as part of the first one. With another
    // configuration the crates come one after the other, so that it is always the same one.
    let mut groups: Vec<(Arc<Config>, Vec<PathBuf>)> = Vec::new();
    for entry in entries {
        let path = canonical(&entry.path);
        let directory = path.parent().unwrap_or(Path::new("/"));
        let config = configs.for_directory(directory, entry.edition);
        match groups.iter_mut().find(|(c, _)| Arc::ptr_eq(c, &config)) {
            Some((_, paths)) => paths.push(path),
            None => groups.push((config, vec![path])),
        }
    }

    if configs.has_errors() {
        return Report {
            config_problems: configs.problems,
            ..Report::default()
        };
    }

    let run = Run {
        write,
        seen: Mutex::default(),
        reports: Mutex::default(),
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .stack_size(STACK_SIZE)
        .thread_name(|i| format!("fmt-{i}"))
        .build();
    let format_groups = || {
        for (config, paths) in &groups {
            rayon::scope(|scope| {
                let paths: BTreeSet<&PathBuf> = paths.iter().collect();
                for path in paths {
                    run.spawn_entry(scope, path.clone(), config);
                }
            });
        }
    };
    match pool {
        Ok(pool) => pool.install(format_groups),
        // No threads to be had: as deep as the stack of this one goes.
        Err(_) => format_groups(),
    }

    let mut files = run.reports.into_inner().unwrap_or_else(PoisonError::into_inner);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Report {
        files,
        total: run
            .seen
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner)
            .len(),
        config_problems: configs.problems,
    }
}

/// `std::fs::canonicalize` without the verbatim prefix on Windows, which is only for show here.
fn canonical(path: &Path) -> PathBuf {
    let Ok(canonical) = path.canonicalize() else {
        return path.to_path_buf();
    };
    match canonical.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(plain) if !plain.starts_with("UNC") => PathBuf::from(plain),
        _ => canonical,
    }
}

struct Run {
    write: bool,
    seen: Mutex<HashSet<PathBuf>>,
    reports: Mutex<Vec<FileReport>>,
}

impl Run {
    fn is_new(&self, path: &Path) -> bool {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        seen.insert(path.to_path_buf())
    }

    fn spawn_entry<'a>(
        &'a self,
        scope: &rayon::Scope<'a>,
        path: PathBuf,
        config: &'a Arc<Config>,
    ) {
        scope.spawn(move |scope| {
            let directory = Directory::of_entry(&path);
            self.format(scope, ModuleFile { path, directory }, config, None);
        });
    }

    /// `skip` is what the root of the crate says; `None` for the root itself.
    fn format<'a>(
        &'a self,
        scope: &rayon::Scope<'a>,
        file: ModuleFile,
        config: &'a Arc<Config>,
        skip: Option<Arc<SkipContext>>,
    ) {
        if !self.is_new(&file.path) {
            return;
        }
        let mut report = FileReport {
            path: file.path,
            change: None,
            errors: Vec::new(),
            warnings: Vec::new(),
        };
        if let Err(e) = self.format_file(scope, &mut report, file.directory, config, skip) {
            report.errors.push(e);
        }
        if report.change.is_some() || !report.errors.is_empty() || !report.warnings.is_empty() {
            let mut reports = self.reports.lock().unwrap_or_else(PoisonError::into_inner);
            reports.push(report);
        }
    }

    fn format_file<'a>(
        &'a self,
        scope: &rayon::Scope<'a>,
        report: &mut FileReport,
        directory: Directory,
        config: &'a Arc<Config>,
        skip: Option<Arc<SkipContext>>,
    ) -> Result<(), FileError> {
        if config.disable_all_formatting() {
            return Ok(());
        }
        let text = std::fs::read_to_string(&report.path).map_err(FileError::Read)?;
        let parsed = parse_text(&text, config).map_err(FileError::Format)?;
        let is_skipped = contains_skip(&parsed.krate.attrs);
        let is_root = skip.is_none();
        let skip = skip.unwrap_or_else(|| {
            let mut skip = SkipContext::default();
            skip.update_with_attrs(&parsed.krate.attrs);
            Arc::new(skip)
        });
        // A skipped module takes its own modules with it, a skipped root does not.
        if is_root || !is_skipped {
            self.spawn_modules(scope, report, &parsed, directory, config, &skip);
        }
        if is_skipped {
            return Ok(());
        }

        let formatted = format_parsed(&text, &parsed, config, &skip).map_err(FileError::Format)?;
        report.warnings = formatted
            .warnings
            .iter()
            .map(|(line, warning)| (*line, warning.to_string()))
            .collect();
        if formatted.text != text {
            if self.write {
                std::fs::write(&report.path, &formatted.text).map_err(FileError::Write)?;
            }
            report.change = Some((text, formatted.text));
        }
        Ok(())
    }

    fn spawn_modules<'a>(
        &'a self,
        scope: &rayon::Scope<'a>,
        report: &mut FileReport,
        parsed: &ParsedFile,
        directory: Directory,
        config: &'a Arc<Config>,
        skip: &Arc<SkipContext>,
    ) {
        let modules = modules_of(&parsed.krate, &parsed.source, directory);
        for mut module in modules.files {
            let skip = skip.clone();
            // `#[path = "../x.rs"]` names a file in a second way.
            module.path = canonical(&module.path);
            scope.spawn(move |scope| self.format(scope, module, config, Some(skip)));
        }
        for (line, name, missing) in modules.missing {
            let message = match missing {
                MissingModule::NotFound(path) => {
                    format!("module `{name}` has no file {}", path.display())
                }
                MissingModule::Ambiguous(file, directory) => format!(
                    "module `{name}` has two files, {} and {}",
                    file.display(),
                    directory.display()
                ),
            };
            report.errors.push(FileError::Module { line, message });
        }
    }
}
