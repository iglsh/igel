//! `fmt`: the built-in formatter, or rustfmt.

use anyhow::{Context, Result, bail};
use colored::Colorize;
use igel_common::Edition;
use igel_fmt::config::ConfigProblem;
use igel_fmt::diff::{DiffLine, diff};
use igel_fmt::{ConfigFiles, Entry, format_files, format_text, on_large_stack};
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::args::FmtArgs;
use crate::ui;
use crate::workspace::{Workspace, find_manifest_upwards};

pub fn fmt(mut args: FmtArgs) -> Result<()> {
    if let Some(i) = args.rustfmt_args.iter().position(|a| a == "--check") {
        args.rustfmt_args.remove(i);
        args.check = true;
    }
    let use_rustfmt = args.rustfmt || !args.rustfmt_args.is_empty();
    if args.files.iter().any(|file| file == Path::new("-")) {
        if args.files.len() > 1 {
            bail!("`-` formats stdin only; other files need a call of their own");
        }
        let place = args.stdin_filepath.as_deref();
        let place = std::path::absolute(place.unwrap_or(Path::new("stdin.rs")))?;
        let edition = Editions::of(&args).get(&place)?;
        return if use_rustfmt {
            run_rustfmt(&args, vec![(None, edition)])
        } else {
            format_stdin(&place, edition, args.check)
        };
    }

    let targets = if args.files.is_empty() {
        targets_of_packages(&args)?
    } else {
        let mut editions = Editions::of(&args);
        let mut targets = Vec::new();
        for file in &args.files {
            if !file.is_file() {
                let what = if file.is_dir() {
                    "is a directory; give files, or packages with `-p`"
                } else {
                    "does not exist"
                };
                bail!("`{}` {what}", file.display());
            }
            targets.push((file.clone(), editions.get(&std::path::absolute(file)?)?));
        }
        targets
    };
    if targets.is_empty() {
        ui::warn("no local crate source found to format");
        return Ok(());
    }
    ui::action(
        if args.check { "checking" } else { "formatting" },
        ui::plural(targets.len(), "target"),
    );
    if use_rustfmt {
        let targets = targets.into_iter().map(|(path, e)| (Some(path), e));
        run_rustfmt(&args, targets.collect())
    } else {
        format_targets(targets, args.check)
    }
}

/// The roots of the crates of the selected packages.
fn targets_of_packages(args: &FmtArgs) -> Result<Vec<(PathBuf, Option<Edition>)>> {
    let ws = Workspace::load(args.manifest.manifest_path.as_deref())?;
    let mut targets = Vec::new();
    for i in ws.select(&args.package, args.workspace, &[])? {
        let member = &ws.members[i];
        let manifest = &member.manifest;
        let lib = manifest.lib.as_ref();
        let lib = lib.map(|lib| lib.path.as_deref().unwrap_or(Path::new("src/lib.rs")));
        let others = manifest
            .bin
            .iter()
            .chain(&manifest.example)
            .chain(&manifest.test)
            .chain(&manifest.bench);
        let paths = lib.into_iter().chain(others.filter_map(|t| t.path.as_deref()));
        let package = manifest.package.as_ref();
        let build_script = package.and_then(|p| p.resolve_build_script(&member.dir));
        let mut paths: Vec<PathBuf> = paths
            .map(|path| member.dir.join(path))
            .chain(build_script)
            .filter(|path| path.exists())
            .collect();
        paths.sort();
        paths.dedup();
        targets.extend(paths.into_iter().map(|path| (path, Some(member.edition))));
    }
    Ok(targets)
}

/// The editions of the packages that files belong to.
struct Editions {
    given: Option<String>,
    by_manifest: HashMap<PathBuf, Option<Edition>>,
}

impl Editions {
    fn of(args: &FmtArgs) -> Editions {
        Editions {
            given: args.edition.clone(),
            by_manifest: HashMap::new(),
        }
    }

    /// `None` for a file without a package.
    fn get(&mut self, file: &Path) -> Result<Option<Edition>> {
        if let Some(edition) = &self.given {
            return edition.parse().map(Some).map_err(anyhow::Error::msg);
        }
        let Some(manifest) = file.parent().and_then(find_manifest_upwards) else {
            return Ok(None);
        };
        if let Some(edition) = self.by_manifest.get(&manifest) {
            return Ok(*edition);
        }
        let ws = Workspace::load(Some(&manifest)).with_context(|| {
            format!(
                "failed to find the edition of {} (`--edition` sets it)",
                ui::rel(file)
            )
        })?;
        let edition = ws.current.map(|i| ws.members[i].edition);
        self.by_manifest.insert(manifest, edition);
        Ok(edition)
    }
}

fn formatter_edition(edition: Option<Edition>) -> Option<igel_fmt::config::Edition> {
    edition?.as_str().parse().ok()
}

fn format_targets(targets: Vec<(PathBuf, Option<Edition>)>, check: bool) -> Result<()> {
    let entries: Vec<Entry> = targets
        .into_iter()
        .map(|(path, edition)| Entry {
            path,
            edition: formatter_edition(edition),
        })
        .collect();
    let report = format_files(&entries, !check);
    show_config_problems(&report.config_problems);
    let mut changed = 0;
    let mut failed = 0;
    for file in &report.files {
        let path = ui::rel(&file.path);
        for (line, warning) in &file.warnings {
            ui::warn(format!("{path}:{line}: {warning}"));
        }
        for error in &file.errors {
            ui::error(format!("{path}{error}"));
        }
        failed += usize::from(!file.errors.is_empty());
        if let Some((old, new)) = &file.change {
            changed += 1;
            if check {
                show_diff(&path, old, new);
            }
        }
    }
    let files = |n| ui::plural(n, "file");
    if failed > 0 {
        bail!("{} could not be formatted", files(failed));
    }
    if report.has_errors() {
        bail!("nothing was formatted");
    }
    if check && changed > 0 {
        let verb = if changed == 1 { "is" } else { "are" };
        bail!(
            "{} {verb} not formatted (run `igl fmt` to fix)",
            files(changed)
        );
    }
    ui::summary(if check {
        format!("formatting OK ({})", files(report.total))
    } else {
        format!("formatted {changed} of {}", files(report.total))
    });
    Ok(())
}

fn format_stdin(place: &Path, edition: Option<Edition>, check: bool) -> Result<()> {
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .context("failed to read stdin")?;
    let mut configs = ConfigFiles::default();
    let directory = place.parent().unwrap_or(place);
    let config = configs.for_directory(directory, formatter_edition(edition));
    show_config_problems(&configs.problems);
    if configs.has_errors() {
        bail!("nothing was formatted");
    }
    let formatted = if config.disable_all_formatting() {
        text.clone()
    } else {
        match on_large_stack(|| format_text(&text, &config)) {
            Ok(formatted) => {
                for (line, warning) in &formatted.warnings {
                    ui::warn(format!("<stdin>:{line}: {warning}"));
                }
                formatted.text
            }
            Err(e) => bail!("<stdin>:{e}"),
        }
    };
    if !check {
        ui::emit(ui::Stream::Out, &formatted);
    } else if formatted != text {
        show_diff("<stdin>", &text, &formatted);
        bail!("stdin is not formatted");
    }
    Ok(())
}

fn show_config_problems(problems: &[(PathBuf, ConfigProblem)]) {
    for (path, problem) in problems {
        let message = format!("{}: {problem}", ui::rel(path));
        match problem {
            ConfigProblem::Ignored(_) => ui::warn(message),
            ConfigProblem::Error(_) => ui::error(message),
        }
    }
}

fn show_diff(path: &str, old: &str, new: &str) {
    let mut text = String::new();
    let hunks = diff(old, new);
    for hunk in &hunks {
        text.push_str(&format!("Diff in {path}:{}:\n", hunk.line));
        for line in &hunk.lines {
            let plain = line.to_string();
            // Visible, as it can be the only difference.
            let plain = plain.replace('\r', "\u{240d}");
            let colored = match line {
                DiffLine::Same(_) => plain.normal(),
                DiffLine::Removed(_) => plain.red(),
                DiffLine::Added(_) => plain.green(),
            };
            text.push_str(&format!("{colored}\n"));
        }
    }
    if hunks.is_empty() {
        text = format!("Diff in {path}: the newline at the end\n");
    }
    ui::emit(ui::Stream::Out, &text);
}

/// Runs rustfmt once per edition; without a path it formats stdin.
fn run_rustfmt(args: &FmtArgs, targets: Vec<(Option<PathBuf>, Option<Edition>)>) -> Result<()> {
    let is_stdin = targets.iter().any(|(path, _)| path.is_none());
    let mut by_edition: BTreeMap<Option<&str>, Vec<PathBuf>> = BTreeMap::new();
    for (path, edition) in targets {
        let paths = by_edition.entry(edition.map(|e| e.as_str())).or_default();
        paths.extend(path);
    }
    let rustfmt = std::env::var_os("RUSTFMT").map_or(PathBuf::from("rustfmt"), PathBuf::from);
    let mut needs_formatting = false;
    for (edition, paths) in by_edition {
        let mut cmd = std::process::Command::new(&rustfmt);
        if let Some(edition) = edition {
            cmd.arg("--edition").arg(edition);
        }
        if args.check {
            cmd.arg("--check");
        }
        cmd.args(&args.rustfmt_args);
        cmd.args(&paths);
        let status = cmd.status().with_context(|| {
            format!(
                "failed to run `{}` — install it with `rustup component add rustfmt`",
                rustfmt.display()
            )
        })?;
        if !status.success() {
            if !args.check {
                bail!("rustfmt exited with an error");
            }
            needs_formatting = true;
        }
    }
    if needs_formatting {
        bail!("some files are not formatted (run `igl fmt` to fix)");
    }
    if !is_stdin {
        ui::summary(if args.check { "formatting OK" } else { "formatted" });
    }
    Ok(())
}
