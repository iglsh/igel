//! `igl lint`: Igel's own linter, a part of URC. Checks the workspace with it and has it lint the
//! members.

use anyhow::{Result, bail};
use colored::Colorize;
use igel_common::hash::HashBuilder;
use igel_common::{CompilationUnit, CrateSource, CrateType};
use std::path::Path;
use urc::lint::{Group, LintId};

use crate::args::LintArgs;
use crate::cmd_build::{build_with, fix_loop};
use crate::graph::{Mode, Plan};
use crate::ui;

pub fn lint(mut args: LintArgs) -> Result<()> {
    if let Some(name) = &args.explain {
        return explain(name);
    }
    if args.list {
        list();
        return Ok(());
    }
    let common = &mut args.build.common;
    if common
        .compiler
        .as_deref()
        .is_some_and(|compiler| compiler != "urc")
    {
        bail!("`igl lint` works with the urc compiler only; `igl clippy` runs clippy with rustc");
    }
    common.compiler = Some("urc".into());
    let adjust = |plan: &mut Plan| add_linter(plan, &args.args);
    if args.fix {
        return fix_loop(&args.build, &adjust, &args.vcs, "lint");
    }
    build_with(args.build, Mode::Check, |plan| {
        adjust(plan);
        Ok(())
    })
}

/// Has the workspace's packages linted. The user's flags come after those of the manifests.
fn add_linter(plan: &mut Plan, flags: &[String]) {
    let ids: Vec<_> = (plan.graph.nodes().iter())
        .filter(|node| node.unit.ext.member && node.unit.uses_urc(true))
        .map(|node| node.id)
        .collect();
    // All that's needed of the other packages is what they are, not whether they are right.
    let others: Vec<_> = (plan.graph.nodes().iter())
        .filter(|node| is_known_good(&node.unit) && node.unit.uses_urc(true))
        .map(|node| node.id)
        .collect();
    for id in others {
        plan.graph
            .node_mut(id)
            .unit
            .ext
            .rustflags
            .push("--urc-interface-only".into());
    }
    for id in ids {
        let unit = &mut plan.graph.node_mut(id).unit;
        unit.ext.rustflags.push(match settings(&unit.manifest_dir) {
            Some(settings) => format!("--urc-lint={settings}"),
            None => "--urc-lint".into(),
        });
        unit.lint_args.extend(flags.iter().cloned());
    }
}

/// A package as published, of which URC only has to make an interface.
fn is_known_good(unit: &CompilationUnit) -> bool {
    unit.check_only
        && !unit.ext.for_host
        && !unit.is_build_script
        && unit.crate_type != CrateType::ProcMacro
        && !matches!(unit.crate_id.source, CrateSource::Local)
}

/// What tells one `clippy.toml` from another.
fn settings(package: &Path) -> Option<String> {
    let text = std::fs::read(urc::lint::settings(package)?).ok()?;
    let mut hash = HashBuilder::new();
    hash.update(&text);
    let mut hash = hash.finish_blake3();
    hash.truncate(16);
    Some(hash)
}

fn explain(name: &str) -> Result<()> {
    let Some(text) = urc::lint::explain(name) else {
        bail!("no lint `{name}` here; `igl lint --list` shows those there are");
    };
    ui::out(text.trim_end());
    Ok(())
}

fn list() {
    let groups =
        Group::CLIPPY
            .into_iter()
            .chain([Group::RustcDeny, Group::RustcWarn, Group::RustcAllow]);
    for (index, group) in groups.enumerate() {
        let lints: Vec<LintId> = LintId::all()
            .filter(|id| id.lint().group == group)
            .collect();
        let supported = lints.iter().filter(|id| id.lint().supported);
        let title = match group.is_clippy() {
            true => format!("clippy::{}", group.name()),
            false => "rustc".to_owned(),
        };
        if index > 0 {
            ui::blank_line();
        }
        ui::out(format!(
            "{} ({} by default, {} of {})",
            title.bold(),
            group.default_level().name(),
            supported.clone().count(),
            lints.len()
        ));
        supported.for_each(|id| ui::out(format!("  {}", id.full_name())));
    }
}
