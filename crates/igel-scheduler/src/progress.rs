use crate::PipelineEvent;
use igel_graph::NodeId;
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use std::collections::HashSet;
use std::time::Duration;

/// Single-line build progress, showing the most recently active crates first.
pub struct BuildProgress {
    multi: MultiProgress,
    bar: ProgressBar,
    active: Vec<(NodeId, String)>,
    completed: u64,
    provisional: HashSet<NodeId>,
}

impl BuildProgress {
    pub fn new(multi: MultiProgress, total_units: u64) -> Self {
        Self::with_verb(multi, total_units, "building")
    }

    pub fn with_verb(multi: MultiProgress, total_units: u64, verb: &str) -> Self {
        let bar = multi.add(ProgressBar::new(total_units));
        bar.set_style(bar_style(bar_width()));
        bar.set_prefix(verb.to_string());
        bar.enable_steady_tick(Duration::from_millis(80));
        Self {
            multi,
            bar,
            active: Vec::new(),
            completed: 0,
            provisional: HashSet::new(),
        }
    }

    fn start(&mut self, node: NodeId, label: String) {
        self.active.retain(|(n, _)| *n != node);
        self.active.push((node, label));
        self.redraw();
    }

    fn stop(&mut self, node: NodeId) {
        self.active.retain(|(n, _)| *n != node);
        self.redraw();
    }

    fn redraw(&self) {
        let used = 2
            + self.bar.prefix().chars().count()
            + 1
            + bar_width()
            + 1
            + format!("{}/{}", self.bar.position(), self.bar.length().unwrap_or(0)).len()
            + 1;
        let room = term_width().saturating_sub(used + 1);
        let names: Vec<&str> = self.active.iter().rev().map(|(_, l)| l.as_str()).collect();
        self.bar.set_message(fit_list(&names, room));
    }

    fn update_position(&self) {
        self.bar
            .set_position(self.completed + self.provisional.len() as u64);
    }

    pub fn on_event(&mut self, event: &PipelineEvent) {
        match event {
            PipelineEvent::BuildStarted { node_id, unit } => {
                self.start(*node_id, unit.crate_id.name.clone());
            }
            PipelineEvent::BuildScriptStarted {
                node_id,
                crate_name,
            } => {
                self.start(*node_id, format!("{crate_name} (build script)"));
            }
            PipelineEvent::BuildScriptFinished { node_id, .. } => self.stop(*node_id),
            PipelineEvent::CacheHit { node_id, .. }
            | PipelineEvent::BuildFinished { node_id, .. } => {
                self.provisional.remove(node_id);
                self.completed += 1;
                self.update_position();
                self.stop(*node_id);
            }
            PipelineEvent::BuildFailed { node_id, .. } => {
                self.provisional.remove(node_id);
                self.update_position();
                self.stop(*node_id);
            }
            PipelineEvent::AllComplete { .. } => self.finish(),
            PipelineEvent::WorkspaceCheckStarted { .. } => {
                self.active.clear();
                self.bar.set_message("resolving workspace");
            }
            PipelineEvent::WorkspaceCrateProgress {
                node_id,
                crate_name,
                phase,
                finished,
            } => {
                if *finished {
                    self.provisional.insert(*node_id);
                }
                self.update_position();
                self.active.clear();
                self.start(*node_id, format!("{crate_name} ({phase})"));
            }
            _ => {}
        }
    }

    pub fn finish(&self) {
        self.bar.finish_and_clear();
        self.multi.remove(&self.bar);
    }
}

impl Drop for BuildProgress {
    fn drop(&mut self) {
        if !self.bar.is_finished() {
            self.finish();
        }
    }
}

fn term_width() -> usize {
    console::Term::stderr()
        .size_checked()
        .map(|(_, w)| w as usize)
        .unwrap_or(80)
}

pub fn bar_width() -> usize {
    (term_width().saturating_sub(40) / 2).clamp(8, 24)
}

pub fn bar_style(width: usize) -> ProgressStyle {
    ProgressStyle::default_bar()
        .template(&format!(
            "{{spinner:.179}} {{prefix:.179.bold}} {{bar:{width}.179/238}} {{pos}}/{{len}} {{wide_msg:.dim}}"
        ))
        .expect("valid template")
        .tick_chars("⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏ ")
        .progress_chars("━╾─")
}

pub fn fit_list(names: &[&str], room: usize) -> String {
    let mut out = String::new();
    for (i, name) in names.iter().enumerate() {
        let rest = names.len() - i - 1;
        let tail = if rest > 0 {
            format!(" +{rest}")
        } else {
            String::new()
        };
        let sep = if out.is_empty() { "" } else { ", " };
        let candidate = out.chars().count() + sep.len() + name.chars().count() + tail.len();
        if candidate > room {
            let shown = i;
            if shown == 0 {
                return String::new();
            }
            return format!("{out} +{}", names.len() - shown);
        }
        out.push_str(sep);
        out.push_str(name);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::fit_list;

    #[test]
    fn names_are_listed_whole_and_the_rest_counted() {
        let names = ["serde_derive", "syn", "tokio", "regex"];
        assert_eq!(fit_list(&names, 80), "serde_derive, syn, tokio, regex");
        assert_eq!(fit_list(&names, 26), "serde_derive, syn +2");
        assert_eq!(fit_list(&names, 5), "");
        assert_eq!(fit_list(&[], 10), "");
    }
}

#[cfg(test)]
mod workspace_tests {
    use super::*;

    #[test]
    fn streamed_progress_advances_once_and_commit_does_not_double_count() {
        let multi = MultiProgress::with_draw_target(indicatif::ProgressDrawTarget::hidden());
        let mut progress = BuildProgress::new(multi, 2);
        let event = PipelineEvent::WorkspaceCrateProgress {
            node_id: NodeId(0),
            crate_name: "fast_crate".into(),
            phase: "checked".into(),
            finished: true,
        };
        progress.on_event(&event);
        progress.on_event(&event);
        assert_eq!(progress.bar.position(), 1);
        assert!(progress.bar.message().contains("fast_crate"));
        progress.on_event(&PipelineEvent::BuildFinished {
            node_id: NodeId(0),
            artifacts: vec![],
            duration: Duration::ZERO,
            warnings: String::new(),
            diagnostics: vec![],
        });
        assert_eq!(progress.bar.position(), 1);
        progress.on_event(&PipelineEvent::WorkspaceCrateProgress {
            node_id: NodeId(1),
            crate_name: "executable".into(),
            phase: "building".into(),
            finished: false,
        });
        assert_eq!(progress.bar.position(), 1);
        progress.on_event(&PipelineEvent::WorkspaceCrateProgress {
            node_id: NodeId(1),
            crate_name: "executable".into(),
            phase: "compiled".into(),
            finished: true,
        });
        assert_eq!(progress.bar.position(), 2);
        progress.on_event(&PipelineEvent::BuildFailed {
            node_id: NodeId(1),
            error: "failed".into(),
            diagnostics: vec![],
        });
        assert_eq!(progress.bar.position(), 1);
    }
}
