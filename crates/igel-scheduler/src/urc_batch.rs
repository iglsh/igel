//! Source publication is provisional until a shared workspace check succeeds.
use crate::pipeline::PipelineEvent;
use crossbeam_channel::Sender;
use igel_cas::CasStore;
use igel_common::{CompilationUnit, CrateType};
use igel_graph::NodeId;
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Mutex,
    atomic::{AtomicU64, Ordering},
};

#[derive(Clone)]
struct SnapshotFile {
    output: PathBuf,
    input: PathBuf,
    identity: Option<(u64, u64)>,
    contents: Option<Vec<u8>>,
}
type Snapshot = Vec<SnapshotFile>;
fn identity(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(path).ok()?;
        return Some((metadata.dev(), metadata.ino()));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}
pub(crate) fn eligible(unit: &CompilationUnit) -> bool {
    unit.ext.compiler_backend.as_deref() != Some("rustc")
        && !unit.is_build_script
        && !unit.ext.for_host
        && unit.crate_type != CrateType::ProcMacro
        && (unit.check_only || unit.crate_type != CrateType::Dylib)
}

fn string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) == Some(&b'"') {
        let mut at = start + 1;
        while at < bytes.len() {
            match bytes[at] {
                b'\\' => at += 2,
                b'"' => return Some(at + 1),
                _ => at += 1,
            }
        }
        return Some(bytes.len());
    }
    if bytes.get(start) == Some(&b'r') {
        let mut quote = start + 1;
        while bytes.get(quote) == Some(&b'#') {
            quote += 1;
        }
        if bytes.get(quote) == Some(&b'"') {
            let hashes = quote - start - 1;
            let mut at = quote + 1;
            while at < bytes.len() {
                if bytes[at] == b'"'
                    && bytes
                        .get(at + 1..at + 1 + hashes)
                        .is_some_and(|tail| tail.iter().all(|b| *b == b'#'))
                {
                    return Some(at + 1 + hashes);
                }
                at += 1;
            }
            return Some(bytes.len());
        }
    }
    None
}

fn comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start..start + 2) == Some(b"//") {
        return Some(
            bytes[start..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(bytes.len(), |n| start + n + 1),
        );
    }
    if bytes.get(start..start + 2) != Some(b"/*") {
        return None;
    }
    let (mut at, mut depth) = (start + 2, 1usize);
    while at < bytes.len() && depth > 0 {
        match bytes.get(at..at + 2) {
            Some(b"/*") => {
                depth += 1;
                at += 2;
            }
            Some(b"*/") => {
                depth -= 1;
                at += 2;
            }
            _ => at += 1,
        }
    }
    Some(at)
}

fn attribute_parts(source: &str) -> Vec<&str> {
    let bytes = source.as_bytes();
    let (mut at, mut start, mut depth) = (0, 0, 0usize);
    let mut parts = Vec::new();
    while at < bytes.len() {
        if let Some(end) = string_end(bytes, at).or_else(|| comment_end(bytes, at)) {
            at = end;
            continue;
        }
        match bytes[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(source[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(source[start..].trim());
    parts
}

fn root_has_no_core(source: &str, features: &[String], rustflags: &[String]) -> bool {
    use igel_common::cfgexpr::CfgExpr;
    // Build scripts may supply other cfgs, so unknown predicates stay unknown.
    // A disabled Cargo feature, however, makes its cfg_attr inactive. In
    // particular libc's rustc-dep-of-std branch is not an ordinary no_core crate.
    fn evaluate(expr: &CfgExpr, features: &[String], overridden: bool) -> Option<bool> {
        match expr {
            CfgExpr::KeyValue(name, value) if name == "feature" => {
                if features.contains(value) {
                    Some(true)
                } else if overridden {
                    None
                } else {
                    Some(false)
                }
            }
            CfgExpr::Not(expr) => evaluate(expr, features, overridden).map(|v| !v),
            CfgExpr::All(exprs) | CfgExpr::Any(exprs) => {
                let all = matches!(expr, CfgExpr::All(_));
                let mut unknown = false;
                for expr in exprs {
                    match evaluate(expr, features, overridden) {
                        Some(v) if v != all => return Some(v),
                        None => unknown = true,
                        _ => {}
                    }
                }
                (!unknown).then_some(all)
            }
            _ => None,
        }
    }
    fn no_core(attribute: &str, features: &[String], overridden: bool) -> bool {
        let mut clean = String::new();
        let (mut at, mut start) = (0, 0);
        while at < attribute.len() {
            if let Some(end) = string_end(attribute.as_bytes(), at) {
                at = end;
                continue;
            }
            if let Some(end) = comment_end(attribute.as_bytes(), at) {
                clean.push_str(&attribute[start..at]);
                clean.push(' ');
                at = end;
                start = at;
                continue;
            }
            at += 1;
        }
        clean.push_str(&attribute[start..]);
        let attribute = clean.trim();
        if attribute == "no_core" {
            return true;
        }
        let Some(args) = attribute
            .strip_prefix("cfg_attr")
            .and_then(|s| s.trim().strip_prefix('('))
            .and_then(|s| s.strip_suffix(')'))
        else {
            return false;
        };
        let parts = attribute_parts(args);
        let Some(condition) = parts.first() else {
            return false;
        };
        let active = CfgExpr::parse(condition)
            .ok()
            .and_then(|expr| evaluate(&expr, features, overridden));
        active != Some(false)
            && parts
                .iter()
                .skip(1)
                .any(|part| no_core(part, features, overridden))
    }
    let overridden = rustflags
        .windows(2)
        .any(|args| args[0] == "--cfg" && args[1].trim_start().starts_with("feature"))
        || rustflags.iter().any(|arg| {
            arg.strip_prefix("--cfg=")
                .is_some_and(|s| s.trim_start().starts_with("feature"))
        });
    let source = source.trim_start_matches('\u{feff}');
    let bytes = source.as_bytes();
    let mut at = if source.starts_with("#!") && !source.starts_with("#![") {
        source.find('\n').map_or(source.len(), |end| end + 1)
    } else {
        0
    };
    // Only crate-header attributes count. A no_core example in a string,
    // comment, test or function body must not disable the complete workspace.
    loop {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if let Some(end) = comment_end(bytes, at) {
            at = end;
            continue;
        }
        if bytes.get(at..at + 3) != Some(b"#![") {
            return false;
        }
        let start = at + 3;
        at = start;
        let mut depth = 1usize;
        while at < bytes.len() {
            if let Some(end) = string_end(bytes, at).or_else(|| comment_end(bytes, at)) {
                at = end;
                continue;
            }
            match bytes[at] {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            at += 1;
        }
        if at == bytes.len() {
            return true;
        }
        if no_core(&source[start..at], features, overridden) {
            return true;
        }
        at += 1;
    }
}

pub(crate) fn compatible(graph: &igel_graph::BuildGraph, topo: &[NodeId]) -> bool {
    let mut targets = HashSet::new();
    for &id in topo {
        let unit = &graph.node(id).unit;
        if eligible(unit) {
            let source = unit
                .source_root
                .canonicalize()
                .unwrap_or_else(|_| unit.source_root.clone());
            // Separate no_core roots can define independent language-item
            // universes. Keep their established per-crate compilation path.
            if !unit.check_only
                && std::fs::read_to_string(&source).is_ok_and(|source| {
                    root_has_no_core(&source, &unit.features, &unit.ext.rustflags)
                })
            {
                if igel_common::timing::enabled() {
                    eprintln!(
                        "  [timing] urc batch disabled: no_core in {} ({})",
                        unit.crate_id.name,
                        source.display()
                    );
                }
                return false;
            }
            targets.insert(unit.target.as_ref().map(|target| target.0.as_str()));
        } else if unit.ext.compiler_backend.as_deref() != Some("rustc")
            && !unit.is_build_script
            && !unit.ext.for_host
            && unit.crate_type != CrateType::ProcMacro
        {
            if igel_common::timing::enabled() {
                eprintln!(
                    "  [timing] urc batch disabled: target {:?} for {}",
                    unit.crate_type, unit.crate_id.name
                );
            }
            return false;
        }
    }
    if targets.len() > 1 && igel_common::timing::enabled() {
        eprintln!("  [timing] urc batch disabled: mixed targets {targets:?}");
    }
    targets.len() <= 1
}
struct Published {
    node: NodeId,
    lock: PathBuf,
    completion: PipelineEvent,
}
struct Store {
    node: NodeId,
    cas: CasStore,
    key: String,
    name: String,
    version: String,
    artifacts: Vec<PathBuf>,
    dependencies: BTreeMap<String, String>,
}
pub(crate) struct State {
    directory: PathBuf,
    pub native: bool,
    snapshots: Mutex<HashMap<NodeId, Snapshot>>,
    published: Mutex<Vec<Published>>,
    stores: Mutex<Vec<Store>>,
}
impl State {
    pub fn new(target: &Path, native: bool) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = target.join(".urc-inputs").join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&directory)?;
        Ok(Self {
            directory,
            native,
            snapshots: Mutex::new(HashMap::new()),
            published: Mutex::new(Vec::new()),
            stores: Mutex::new(Vec::new()),
        })
    }
    /// Copy while the unit lock is held. The checker reads this private snapshot,
    /// so other Igel processes can publish their own outputs without holding up
    /// this build or replacing an interface under the checker.
    pub fn capture(
        &self,
        node: NodeId,
        artifacts: &[PathBuf],
        cached: bool,
    ) -> std::io::Result<()> {
        let directory = self.directory.join(node.0.to_string());
        if !cached {
            std::fs::create_dir_all(&directory)?;
        }
        let mut files = Vec::new();
        for artifact in artifacts {
            if cached
                && !artifact
                    .extension()
                    .is_some_and(|extension| extension == "rmeta")
            {
                continue;
            }
            let snapshot = directory.join(artifact.file_name().unwrap());
            if cached {
                // Source interfaces are small. Retain their bytes under the
                // unit lock, but avoid creating/deleting a directory and file
                // for every cache hit on a no-op build. Materialize only if a
                // later shared compilation actually needs this interface.
                files.push(SnapshotFile {
                    output: artifact.clone(),
                    input: snapshot,
                    identity: None,
                    contents: Some(std::fs::read(artifact)?),
                });
                continue;
            }
            // A restored CAS file is read-only. If dependency verification
            // rejected it and we recompiled the unit, replace the snapshot
            // atomically rather than trying to truncate that read-only copy.
            let temporary = snapshot.with_extension("snapshot-tmp");
            std::fs::copy(artifact, &temporary)?;
            std::fs::rename(temporary, &snapshot)?;
            files.push(SnapshotFile {
                output: artifact.clone(),
                input: snapshot,
                identity: identity(artifact),
                contents: None,
            });
        }
        self.snapshots.lock().unwrap().insert(node, files);
        Ok(())
    }
    pub fn interface(&self, node: NodeId) -> std::io::Result<Option<PathBuf>> {
        let mut snapshots = self.snapshots.lock().unwrap();
        let Some(file) = snapshots.get_mut(&node).and_then(|files| {
            files.iter_mut().find(|file| {
                file.input
                    .extension()
                    .is_some_and(|extension| extension == "rmeta")
            })
        }) else {
            return Ok(None);
        };
        if let Some(contents) = &file.contents {
            std::fs::create_dir_all(file.input.parent().unwrap())?;
            std::fs::write(&file.input, contents)?;
            file.contents = None;
        }
        Ok(Some(file.input.clone()))
    }
    pub fn staging(&self) -> PathBuf {
        self.directory.join("native")
    }
    pub fn results(&self) -> PathBuf {
        self.directory.join("native-results.json")
    }

    pub fn read_inputs(
        &self,
    ) -> std::io::Result<
        Vec<(
            NodeId,
            crate::inputs::ReadRecord,
            crate::inputs::DeclaredInputs,
        )>,
    > {
        let records: serde_json::Value = serde_json::from_slice(&std::fs::read(self.results())?)
            .map_err(std::io::Error::other)?;
        let records = records
            .as_array()
            .ok_or_else(|| std::io::Error::other("missing workspace results"))?;
        let snapshots = self.snapshots.lock().unwrap();
        let mut inputs = Vec::new();
        for record in records
            .iter()
            .filter(|record| record.get("reads").is_some())
        {
            let interface: PathBuf = serde_json::from_value(record["interface"].clone())
                .map_err(std::io::Error::other)?;
            let node = snapshots
                .iter()
                .find(|(_, files)| files.iter().any(|file| file.input == interface))
                .map(|(node, _)| *node)
                .ok_or_else(|| std::io::Error::other("source inputs have no producer"))?;
            let files =
                serde_json::from_value(record["reads"].clone()).map_err(std::io::Error::other)?;
            let env =
                serde_json::from_value(record["env"].clone()).map_err(std::io::Error::other)?;
            inputs.push((
                node,
                crate::inputs::ReadRecord { files },
                crate::inputs::DeclaredInputs {
                    env,
                    ..Default::default()
                },
            ));
        }
        Ok(inputs)
    }

    pub fn rekey(&self, node: NodeId, key: &str) {
        if let Some(store) = self
            .stores
            .lock()
            .unwrap()
            .iter_mut()
            .find(|store| store.node == node)
        {
            for suffix in ["warnings", "diagnostics"] {
                if let Some(value) = store
                    .cas
                    .get_value::<serde_json::Value>(&format!("{}-{suffix}", store.key))
                {
                    let _ = store.cas.put_value(&format!("{key}-{suffix}"), &value);
                }
            }
            store.key = key.to_owned();
        }
    }

    /// Native artifacts stay private until the shared frontend and every link
    /// succeeded. Attach them to the same transaction as provisional interfaces.
    pub fn finish_native(&self) -> std::io::Result<Vec<(NodeId, Vec<PathBuf>)>> {
        if !self.native {
            return Ok(Vec::new());
        }
        let records: serde_json::Value = serde_json::from_slice(&std::fs::read(self.results())?)
            .map_err(std::io::Error::other)?;
        let records = records
            .as_array()
            .ok_or_else(|| std::io::Error::other("missing native result array"))?;
        let mut snapshots = self.snapshots.lock().unwrap();
        let mut published = self.published.lock().unwrap();
        let mut stores = self.stores.lock().unwrap();
        let mut completed = Vec::new();
        for record in records
            .iter()
            .filter(|record| record.get("files").is_some())
        {
            let interface = record["interface"]
                .as_str()
                .ok_or_else(|| std::io::Error::other("missing native interface"))?;
            let node = snapshots
                .iter()
                .find(|(_, files)| files.iter().any(|file| file.input == Path::new(interface)))
                .map(|(node, _)| *node)
                .ok_or_else(|| std::io::Error::other("native result has no producer"))?;
            let files = record["files"]
                .as_array()
                .ok_or_else(|| std::io::Error::other("missing native files"))?;
            let mut outputs = Vec::new();
            for file in files {
                let input = PathBuf::from(
                    file["input"]
                        .as_str()
                        .ok_or_else(|| std::io::Error::other("missing staged input"))?,
                );
                let output = PathBuf::from(
                    file["output"]
                        .as_str()
                        .ok_or_else(|| std::io::Error::other("missing native output"))?,
                );
                if !input.starts_with(self.staging()) || !input.is_file() {
                    return Err(std::io::Error::other(
                        "native artifact is missing from staging",
                    ));
                }
                let snapshot = snapshots.get_mut(&node).unwrap();
                if let Some(existing) = snapshot.iter_mut().find(|entry| entry.output == output) {
                    existing.input = input;
                } else {
                    snapshot.push(SnapshotFile {
                        input,
                        output: output.clone(),
                        identity: None,
                        contents: None,
                    });
                }
                outputs.push(output);
            }
            if let Some(unit) = published.iter_mut().find(|unit| unit.node == node)
                && let PipelineEvent::BuildFinished { artifacts, .. } = &mut unit.completion
            {
                for output in &outputs {
                    if !artifacts.contains(output) {
                        artifacts.push(output.clone());
                    }
                }
            }
            if let Some(store) = stores.iter_mut().find(|store| store.node == node) {
                for output in &outputs {
                    if !store.artifacts.contains(output) {
                        store.artifacts.push(output.clone());
                    }
                }
            }
            completed.push((node, outputs));
        }
        Ok(completed)
    }

    pub fn published(&self, node: NodeId, completion: PipelineEvent, lock: PathBuf) {
        self.published.lock().unwrap().push(Published {
            node,
            completion,
            lock,
        });
    }
    pub fn nodes(&self) -> HashSet<NodeId> {
        self.published
            .lock()
            .unwrap()
            .iter()
            .map(|unit| unit.node)
            .collect()
    }
    pub fn defer_store(
        &self,
        node: NodeId,
        cas: CasStore,
        key: String,
        name: String,
        version: String,
        artifacts: Vec<PathBuf>,
        dependencies: BTreeMap<String, String>,
    ) {
        self.stores.lock().unwrap().push(Store {
            node,
            cas,
            key,
            name,
            version,
            artifacts,
            dependencies,
        });
    }
    pub fn commit(
        &self,
        nodes: &HashSet<NodeId>,
        events: &Sender<PipelineEvent>,
    ) -> std::io::Result<()> {
        let mut all = self.published.lock().unwrap();
        let (selected, remaining): (Vec<_>, Vec<_>) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|unit| nodes.contains(&unit.node));
        *all = remaining;
        drop(all);
        let mut all = self.stores.lock().unwrap();
        let (stores, remaining): (Vec<_>, Vec<_>) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|store| nodes.contains(&store.node));
        *all = remaining;
        drop(all);
        let stores: HashMap<_, _> = stores
            .into_iter()
            .map(|store| (store.node, store))
            .collect();
        let completions = selected
            .into_par_iter()
            .map(|unit| -> std::io::Result<PipelineEvent> {
                let (_lock, _) = igel_common::fsutil::FileLock::exclusive(&unit.lock);
                let snapshot = self
                    .snapshots
                    .lock()
                    .unwrap()
                    .get(&unit.node)
                    .cloned()
                    .unwrap_or_default();
                snapshot
                    .iter()
                    .try_for_each(|file| -> std::io::Result<()> {
                        let temporary = file
                            .output
                            .with_extension(format!("validated-{}", std::process::id()));
                        std::fs::copy(&file.input, &temporary)?;
                        std::fs::rename(temporary, &file.output)
                    })?;
                if let Some(store) = stores.get(&unit.node) {
                    let _ = store.cas.put_unit(
                        &store.key,
                        &store.name,
                        &store.version,
                        &store.artifacts,
                        &igel_cas::store::PutOptions {
                            adopt: true,
                            compiled_against: store.dependencies.clone(),
                            replace_stale: true,
                        },
                    );
                }
                Ok(unit.completion)
            })
            .collect::<std::io::Result<Vec<_>>>()?;
        for completion in completions {
            let _ = events.send(completion);
        }
        Ok(())
    }
    pub fn discard(&self) {
        self.stores.lock().unwrap().clear();
        // Provisional public files are removed only if they still match our
        // snapshot; another build may already have published a different result.
        for unit in std::mem::take(&mut *self.published.lock().unwrap()) {
            let (_lock, _) = igel_common::fsutil::FileLock::exclusive(&unit.lock);
            if let Some(files) = self.snapshots.lock().unwrap().get(&unit.node) {
                for file in files {
                    if file.identity.is_some() && identity(&file.output) == file.identity {
                        let _ = std::fs::remove_file(&file.output);
                    }
                }
            }
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_core_eligibility_follows_header_and_cargo_features() {
        let source = "#![cfg_attr(feature=\"rustc-dep-of-std\", feature(link_cfg,no_core))]\n#![cfg_attr(feature=\"rustc-dep-of-std\", no_core)]\npub fn value(){}";
        assert!(!root_has_no_core(source, &[], &[]));
        assert!(root_has_no_core(source, &["rustc-dep-of-std".into()], &[]));
        assert!(root_has_no_core(
            "#![cfg_attr(custom_build_script_cfg,no_core)]",
            &[],
            &[]
        ));
        assert!(!root_has_no_core("#![feature(no_core)]", &[], &[]));
        assert!(!root_has_no_core(
            "// #![no_core]\nfn main(){let _=\"#![no_core]\";}",
            &[],
            &[]
        ));
        assert!(root_has_no_core(
            "/* outer /* inner */ end */\n#![ /*comment*/ no_core]",
            &[],
            &[]
        ));
        assert!(!root_has_no_core(
            "#![doc=r###\"a \" ] #![no_core] example\"###]\nfn main(){}",
            &[],
            &[]
        ));
        assert!(!root_has_no_core(
            "#![cfg_attr(all(feature=\"off\",unknown),no_core)]",
            &[],
            &[]
        ));
        assert!(root_has_no_core(
            "#![cfg_attr(any(feature=\"off\",unknown),no_core)]",
            &[],
            &[]
        ));
        assert!(root_has_no_core(
            "#![cfg_attr(not(feature=\"off\"),cfg_attr(all(), no_core))]",
            &[],
            &[]
        ));
        assert!(root_has_no_core(
            "#!/usr/bin/env urc\n#![no_core]",
            &[],
            &[]
        ));
        assert!(root_has_no_core(
            source,
            &[],
            &["--cfg".into(), "feature=\"rustc-dep-of-std\"".into()]
        ));
    }
    #[test]
    fn cached_interfaces_are_immutable_without_eager_filesystem_snapshots() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("libsource.rmeta");
        std::fs::write(&source, b"original interface").unwrap();
        let state = State::new(directory.path(), false).unwrap();
        let node = NodeId(7);
        state
            .capture(node, std::slice::from_ref(&source), true)
            .unwrap();
        assert!(
            !state.directory.join("7").exists(),
            "cache hit created a disk snapshot"
        );
        std::fs::write(&source, b"a concurrent producer's interface").unwrap();
        let snapshot = state.interface(node).unwrap().unwrap();
        assert_eq!(std::fs::read(&snapshot).unwrap(), b"original interface");
        // A rejected cache hit can be replaced by this build's fresh output.
        state
            .capture(node, std::slice::from_ref(&source), false)
            .unwrap();
        let rebuilt = state.interface(node).unwrap().unwrap();
        assert_eq!(
            std::fs::read(rebuilt).unwrap(),
            b"a concurrent producer's interface"
        );
    }
}
