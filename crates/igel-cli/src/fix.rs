//! `igl fix`, `igl lint --fix`, `igl clippy --fix`: applies `MachineApplicable` suggestions like rustfix (whole or not
//! at all, overlaps skipped, re-checked until nothing applies).

use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

fn suggestions(
    diagnostics: &[String],
    roots: &[PathBuf],
    base: &std::path::Path,
) -> BTreeMap<PathBuf, Vec<Vec<Edit>>> {
    let mut out: BTreeMap<PathBuf, Vec<Vec<Edit>>> = BTreeMap::new();
    let mut seen: BTreeSet<(PathBuf, Vec<Edit>)> = BTreeSet::new();
    for text in diagnostics {
        let Ok(diag) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        let mut stack = vec![&diag];
        while let Some(d) = stack.pop() {
            if let Some(children) = d["children"].as_array() {
                stack.extend(children);
            }
            let spans: Vec<&Value> = d["spans"]
                .as_array()
                .map(|s| {
                    s.iter()
                        .filter(|s| s["suggested_replacement"].is_string())
                        .collect()
                })
                .unwrap_or_default();
            if spans.is_empty()
                || !spans
                    .iter()
                    .all(|s| s["suggestion_applicability"] == "MachineApplicable")
            {
                continue;
            }
            let mut file: Option<PathBuf> = None;
            let mut edits = Vec::new();
            let mut ok = true;
            for s in &spans {
                let path = base.join(s["file_name"].as_str().unwrap_or_default());
                if file.as_ref().is_some_and(|f| *f != path) {
                    ok = false;
                    break;
                }
                let (Some(start), Some(end)) = (s["byte_start"].as_u64(), s["byte_end"].as_u64())
                else {
                    ok = false;
                    break;
                };
                edits.push(Edit {
                    start: start as usize,
                    end: end as usize,
                    text: s["suggested_replacement"]
                        .as_str()
                        .unwrap_or_default()
                        .into(),
                });
                file = Some(path);
            }
            let Some(file) = file.filter(|_| ok) else {
                continue;
            };
            if !roots.iter().any(|r| file.starts_with(r)) {
                continue;
            }
            edits.sort();
            if seen.insert((file.clone(), edits.clone())) {
                out.entry(file).or_default().push(edits);
            }
        }
    }
    out
}

/// The suggestions applied so far, and those that can't be.
#[derive(Default)]
pub struct Fixes {
    applied: usize,
    /// What the last round changed, until it's known to compile.
    unproven: Vec<Changed>,
    /// How many suggestions to take at once for files where all of them together didn't compile.
    limits: BTreeMap<PathBuf, usize>,
    rejected: BTreeSet<(PathBuf, Change)>,
}

/// A suggestion: the texts it replaces and by what.
type Change = Vec<(String, String)>;

struct Changed {
    file: PathBuf,
    before: String,
    changes: Vec<Change>,
}

impl Fixes {
    pub fn applied(&self) -> usize {
        self.applied
    }

    /// Goes by what the compiler says now: takes back what broke the code, or else applies what it
    /// suggests, if it `may_apply` more. Returns whether the compiler has to look at it again.
    pub fn round(
        &mut self,
        diagnostics: &[String],
        roots: &[PathBuf],
        base: &Path,
        may_apply: bool,
    ) -> Result<bool> {
        let unproven = std::mem::take(&mut self.unproven);
        if !unproven.is_empty()
            && let Some(broken) = broken_files(diagnostics, base)
        {
            let is_known = unproven
                .iter()
                .any(|changed| broken.contains(&changed.file));
            for changed in unproven {
                if !is_known || broken.contains(&changed.file) {
                    self.take_back(changed)?;
                } else {
                    self.unproven.push(changed);
                }
            }
            return Ok(true);
        }
        if !may_apply {
            return Ok(false);
        }
        for (file, solutions) in suggestions(diagnostics, roots, base) {
            self.apply(file, solutions)?;
        }
        Ok(!self.unproven.is_empty())
    }

    fn take_back(&mut self, changed: Changed) -> Result<()> {
        write_atomic(&changed.file, &changed.before)?;
        self.applied -= changed.changes.len();
        if let [change] = changed.changes.as_slice() {
            self.limits.remove(&changed.file);
            crate::ui::warn(format!(
                "a suggestion for {} doesn't compile, leaving it out",
                display(&changed.file)
            ));
            self.rejected.insert((changed.file, change.clone()));
        } else {
            self.limits.insert(changed.file, changed.changes.len() / 2);
        }
        Ok(())
    }

    fn apply(&mut self, file: PathBuf, mut solutions: Vec<Vec<Edit>>) -> Result<()> {
        let before = std::fs::read_to_string(&file)
            .with_context(|| format!("cannot read {}", file.display()))?;
        let limit = self.limits.get(&file).copied().unwrap_or(usize::MAX);
        solutions.sort_by_key(|s| s.first().map(|e| e.start).unwrap_or(0));
        let mut taken: Vec<(usize, usize)> = Vec::new();
        let mut edits: Vec<Edit> = Vec::new();
        let mut changes = Vec::new();
        for solution in solutions {
            if changes.len() == limit {
                break;
            }
            let overlaps = solution.iter().any(|e| {
                taken
                    .iter()
                    .any(|&(s, t)| e.start < t && s < e.end || (e.start == e.end && e.start == s))
            });
            if overlaps
                || solution
                    .iter()
                    .any(|e| e.end > before.len() || e.start > e.end)
            {
                continue;
            }
            let replaced =
                |e: &Edit| Some((before.get(e.start..e.end)?.to_owned(), e.text.clone()));
            let Some(change) = solution.iter().map(replaced).collect::<Option<Change>>() else {
                bail!(
                    "a suggestion for {} does not fall on characters",
                    file.display()
                );
            };
            if self.rejected.contains(&(file.clone(), change.clone())) {
                continue;
            }
            taken.extend(solution.iter().map(|e| (e.start, e.end)));
            edits.extend(solution);
            changes.push(change);
        }
        if edits.is_empty() {
            return Ok(());
        }
        edits.sort();
        let mut result = before.clone();
        for e in edits.iter().rev() {
            result.replace_range(e.start..e.end, &e.text);
        }
        write_atomic(&file, &result)?;
        crate::ui::action("fixed", display(&file));
        self.applied += changes.len();
        self.unproven.push(Changed {
            file,
            before,
            changes,
        });
        Ok(())
    }
}

/// The files with errors, if the code doesn't compile. Lints that are denied don't count.
fn broken_files(diagnostics: &[String], base: &Path) -> Option<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    let mut is_broken = false;
    for text in diagnostics {
        let Ok(diag) = serde_json::from_str::<Value>(text) else {
            continue;
        };
        let is_lint = diag["code"]["code"].as_str().is_some_and(|code| {
            !(code.starts_with('E') && code[1..].chars().all(|c| c.is_ascii_digit()))
        });
        let spans = diag["spans"].as_array().map_or(&[][..], Vec::as_slice);
        if diag["level"] != "error" || is_lint || spans.is_empty() {
            continue;
        }
        is_broken = true;
        files.extend(
            (spans.iter())
                .filter(|span| span["is_primary"] != false)
                .filter_map(|span| Some(base.join(span["file_name"].as_str()?))),
        );
    }
    is_broken.then_some(files)
}

fn write_atomic(path: &Path, content: &str) -> Result<()> {
    let tmp = path.with_extension("igel-fix-tmp");
    std::fs::write(&tmp, content).with_context(|| format!("cannot write {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("cannot write {}", path.display()))?;
    Ok(())
}

fn display(path: &Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|cwd| path.strip_prefix(cwd).ok().map(|p| p.display().to_string()))
        .unwrap_or_else(|| path.display().to_string())
}

pub fn check_vcs(
    root: &Path,
    allow_dirty: bool,
    allow_staged: bool,
    allow_no_vcs: bool,
) -> Result<()> {
    let out = std::process::Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(root)
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else {
        if allow_no_vcs {
            return Ok(());
        }
        bail!(
            "no VCS found for this package and `igl fix` can overwrite local code \
             (pass --allow-no-vcs to proceed anyway)"
        );
    };
    if allow_dirty {
        return Ok(());
    }
    let dirty: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| {
            let staged_only = l.as_bytes().get(1) == Some(&b' ');
            !(allow_staged && staged_only)
        })
        .map(|l| format!("  * {}", &l[3.min(l.len())..]))
        .collect();
    if dirty.is_empty() {
        return Ok(());
    }
    bail!(
        "the working directory of this package has uncommitted changes, and `igl fix` can \
         overwrite them:\n{}\ncommit or stash them first, or pass --allow-dirty",
        dirty.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(diagnostics: &[String], roots: &[PathBuf], base: &Path) -> Result<usize> {
        let mut fixes = Fixes::default();
        fixes.round(diagnostics, roots, base, true)?;
        Ok(fixes.applied())
    }

    fn diag(file: &str, spans: &[(usize, usize, &str)], applicability: &str) -> String {
        let spans: Vec<Value> = spans
            .iter()
            .map(|(s, e, t)| {
                serde_json::json!({
                    "file_name": file,
                    "byte_start": s,
                    "byte_end": e,
                    "suggested_replacement": t,
                    "suggestion_applicability": applicability,
                })
            })
            .collect();
        serde_json::json!({
            "message": "unused",
            "spans": [],
            "children": [{ "message": "remove it", "spans": spans, "children": [] }],
        })
        .to_string()
    }

    #[test]
    fn applies_whole_machine_applicable_suggestions_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lib.rs");
        std::fs::write(&file, "use a;\nuse b;\nfn f() {}\n").unwrap();
        let f = file.to_str().unwrap();
        let diags = vec![
            diag(f, &[(0, 7, "")], "MachineApplicable"),
            diag(f, &[(0, 7, "")], "MachineApplicable"),
            diag(f, &[(7, 14, "")], "MaybeIncorrect"),
            diag(f, &[(17, 18, "g"), (19, 19, "x: u8")], "MachineApplicable"),
        ];
        let n = apply(&diags, &[dir.path().to_path_buf()], dir.path()).unwrap();
        assert_eq!(n, 2);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "use b;\nfn g(x: u8) {}\n"
        );
    }

    #[test]
    fn never_touches_files_outside_the_given_roots() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dep.rs");
        std::fs::write(&file, "use a;\n").unwrap();
        let diags = vec![diag(
            file.to_str().unwrap(),
            &[(0, 7, "")],
            "MachineApplicable",
        )];
        let n = apply(
            &diags,
            &[PathBuf::from("/somewhere/else")],
            std::path::Path::new("/"),
        )
        .unwrap();
        assert_eq!(n, 0);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "use a;\n");
    }

    #[test]
    fn takes_back_what_does_not_compile() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lib.rs");
        std::fs::write(&file, "one two three").unwrap();
        let f = file.to_str().unwrap();
        let roots = [dir.path().to_path_buf()];
        let mut fixes = Fixes::default();
        // The compiler accepts anything but `2`.
        for round in 0.. {
            assert!(round < 10);
            let text = std::fs::read_to_string(&file).unwrap();
            let mut diags: Vec<String> = [("one", "1"), ("two", "2"), ("three", "3")]
                .iter()
                .filter_map(|(old, new)| {
                    let at = text.find(old)?;
                    Some(diag(f, &[(at, at + old.len(), new)], "MachineApplicable"))
                })
                .collect();
            if text.contains('2') {
                let span = serde_json::json!({ "file_name": f, "is_primary": true });
                let code = serde_json::json!({ "code": "E0308" });
                let error = serde_json::json!({ "level": "error", "code": code, "spans": [span] });
                diags.push(error.to_string());
            }
            if !fixes.round(&diags, &roots, dir.path(), true).unwrap() {
                break;
            }
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1 two 3");
        assert_eq!(fixes.applied(), 2);
    }

    #[test]
    fn overlapping_suggestions_apply_the_first_only() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x.rs");
        std::fs::write(&file, "abcdef").unwrap();
        let f = file.to_str().unwrap();
        let diags = vec![
            diag(f, &[(0, 3, "X")], "MachineApplicable"),
            diag(f, &[(2, 4, "Y")], "MachineApplicable"),
        ];
        assert_eq!(
            apply(&diags, &[dir.path().to_path_buf()], dir.path()).unwrap(),
            1
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "Xdef");
    }
}
