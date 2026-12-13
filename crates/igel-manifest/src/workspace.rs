use crate::dependency::DependencySpec;
use crate::error::ManifestError;
use glob::glob;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WorkspacePackage {
    pub version: Option<semver::Version>,
    pub edition: Option<String>,
    pub authors: Option<Vec<String>>,
    pub description: Option<String>,
    pub license: Option<String>,
    pub repository: Option<String>,
    pub rust_version: Option<String>,
    pub homepage: Option<String>,
    pub documentation: Option<String>,
    pub readme: Option<String>,
    pub license_file: Option<String>,
    #[serde(flatten)]
    pub extra: HashMap<String, toml::Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WorkspaceManifest {
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub exclude: Vec<String>,
    #[serde(default)]
    pub default_members: Vec<String>,
    pub resolver: Option<String>,
    pub package: Option<WorkspacePackage>,
    #[serde(default)]
    pub dependencies: HashMap<String, DependencySpec>,
    #[serde(default)]
    pub lints: Option<toml::Value>,
    #[serde(default)]
    pub metadata: Option<toml::Value>,
}

/// The workspace a package belongs to: an explicit `package.workspace`, else the nearest parent listing it.
pub fn find_enclosing_workspace(
    dir: &Path,
    manifest: &crate::Manifest,
) -> Option<(PathBuf, WorkspaceManifest)> {
    let load = |root: &Path| -> Option<WorkspaceManifest> {
        crate::Manifest::from_path(&igel_common::manifest_file::manifest_in(root))
            .ok()
            .and_then(|m| m.workspace)
    };
    if let Some(explicit) = manifest.package.as_ref().and_then(|p| p.workspace.as_ref()) {
        let root = igel_common::fsutil::canonicalize(dir.join(explicit)).ok()?;
        return load(&root).map(|w| (root, w));
    }
    if let Some(ws) = &manifest.workspace {
        return Some((dir.to_path_buf(), ws.clone()));
    }
    let mut cur = dir.parent()?.to_path_buf();
    let dir_canon = igel_common::fsutil::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    loop {
        if igel_common::manifest_file::has_manifest(&cur)
            && let Some(ws) = load(&cur)
        {
            let matches_directory = |paths: Vec<PathBuf>| {
                paths.iter().any(|path| {
                    igel_common::fsutil::canonicalize(path).unwrap_or_else(|_| path.clone())
                        == dir_canon
                })
            };
            let excluded = ws.excluded_paths(&cur).iter().any(|path| {
                let exclusion =
                    igel_common::fsutil::canonicalize(path).unwrap_or_else(|_| path.clone());
                dir_canon.starts_with(exclusion)
            });
            if !excluded
                && (matches_directory(ws.expand(&cur, &ws.members).unwrap_or_default())
                    || matches_directory(ws.resolve_members(&cur).unwrap_or_default()))
            {
                return Some((cur, ws));
            }
        }
        if !cur.pop() {
            return None;
        }
    }
}

impl WorkspaceManifest {
    pub fn resolve_members(&self, root: &Path) -> Result<Vec<PathBuf>, ManifestError> {
        let mut members = self.expand(root, &self.members)?;
        let canonical = |path: &Path| {
            igel_common::fsutil::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
        };
        let canonical_root = canonical(root);
        let excluded: Vec<_> = self
            .excluded_paths(root)
            .iter()
            .map(|path| canonical(path))
            .collect();
        let mut seen: HashSet<_> = members.iter().map(|path| canonical(path)).collect();
        if Self::package_at(root).is_some_and(|manifest| manifest.package.is_some())
            && seen.insert(canonical_root.clone())
        {
            members.push(root.to_path_buf());
        }
        let mut index = 0;
        while index < members.len() {
            let member = &members[index];
            index += 1;
            let Some(manifest) = Self::package_at(member) else {
                continue;
            };
            let paths: Vec<_> = manifest
                .dependencies
                .values()
                .filter_map(|dep| crate::effective_spec(dep, member, root, Some(self)).path)
                .collect();
            for path in paths {
                let path = canonical(&path);
                if !path.starts_with(&canonical_root)
                    || excluded.iter().any(|excluded| path.starts_with(excluded))
                    || seen.contains(&path)
                {
                    continue;
                }
                let Some(manifest) = Self::package_at(&path) else {
                    continue;
                };
                let Some(package) = manifest.package else {
                    continue;
                };
                if manifest.workspace.is_some()
                    || package
                        .workspace
                        .as_ref()
                        .is_some_and(|explicit| canonical(&path.join(explicit)) != canonical_root)
                {
                    continue;
                }
                seen.insert(path.clone());
                members.push(path);
            }
        }
        members.sort();
        Ok(members)
    }

    fn package_at(dir: &Path) -> Option<crate::Manifest> {
        crate::Manifest::from_path(&igel_common::manifest_file::manifest_in(dir)).ok()
    }

    pub fn resolve_default_members(&self, root: &Path) -> Result<Vec<PathBuf>, ManifestError> {
        self.expand(root, &self.default_members)
    }

    fn excluded_paths(&self, root: &Path) -> Vec<PathBuf> {
        self.exclude
            .iter()
            .flat_map(|pattern| {
                glob(&root.join(pattern).to_string_lossy())
                    .into_iter()
                    .flatten()
                    .flatten()
            })
            .collect()
    }

    fn expand(&self, root: &Path, patterns: &[String]) -> Result<Vec<PathBuf>, ManifestError> {
        let excluded = self.excluded_paths(root);

        let mut paths = Vec::new();
        for pattern in patterns {
            // A plain path: `glob` would stat every directory from the root down to it.
            if !pattern.contains(['*', '?', '[']) {
                let path: PathBuf = root.join(pattern).components().collect();
                if igel_common::manifest_file::has_manifest(&path)
                    && !excluded.iter().any(|excluded| path.starts_with(excluded))
                {
                    paths.push(path);
                }
                continue;
            }
            let full_pattern = root.join(pattern).to_string_lossy().to_string();
            for entry in glob(&full_pattern)? {
                match entry {
                    Ok(path) => {
                        if igel_common::manifest_file::has_manifest(&path)
                            && !excluded.iter().any(|excluded| path.starts_with(excluded))
                        {
                            paths.push(path);
                        }
                    }
                    Err(e) => return Err(ManifestError::Parse(e.to_string())),
                }
            }
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_workspace() {
        let toml_str = r#"
        members = ["crates/*"]
        
        [package]
        version = "1.0.0"
        
        [dependencies]
        serde = "1.0"
        "#;

        let ws: WorkspaceManifest = toml::from_str(toml_str).unwrap();
        assert_eq!(ws.members, vec!["crates/*"]);
        assert_eq!(ws.package.unwrap().version.unwrap().to_string(), "1.0.0");
        assert!(ws.dependencies.contains_key("serde"));
    }

    #[test]
    fn path_dependencies_inside_the_workspace_inherit_membership() {
        let dir = tempfile::tempdir().unwrap();
        let root = igel_common::fsutil::canonicalize(dir.path()).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = ['app']\nexclude = ['vendor']\n[workspace.package]\nedition = '2024'",
        ).unwrap();
        for (name, deps) in [
            ("app", "helper = { path = '../helper' }"),
            ("helper", "shim = { path = '../shim' }"),
            ("shim", "excluded = { path = '../vendor/excluded' }"),
            ("vendor/excluded", ""),
        ] {
            let path = root.join(name);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                path.join("Cargo.toml"),
                format!(
                    "[package]\nname = '{}'\nedition.workspace = true\n[dependencies]\n{deps}",
                    name.rsplit('/').next().unwrap()
                ),
            )
            .unwrap();
        }
        let workspace = crate::Manifest::from_path(&root.join("Cargo.toml"))
            .unwrap()
            .workspace
            .unwrap();
        assert_eq!(
            workspace.resolve_members(&root).unwrap(),
            [root.join("app"), root.join("helper"), root.join("shim")],
        );
        let shim = root.join("shim");
        let manifest = crate::Manifest::from_path(&shim.join("Cargo.toml")).unwrap();
        let (owner, workspace) = find_enclosing_workspace(&shim, &manifest).unwrap();
        assert_eq!(owner, root);
        assert_eq!(
            manifest.package.unwrap().edition_in(Some(&workspace)),
            "2024"
        );
    }

    #[test]
    fn test_members_are_sorted_and_respect_exclude() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["zeta", "alpha", "skipme", "notapackage"] {
            std::fs::create_dir_all(dir.path().join("crates").join(name)).unwrap();
            if name != "notapackage" {
                std::fs::write(dir.path().join("crates").join(name).join("Cargo.toml"), "")
                    .unwrap();
            }
        }
        let ws = WorkspaceManifest {
            members: vec!["crates/*".into()],
            exclude: vec!["crates/skipme".into()],
            ..Default::default()
        };
        let members = ws.resolve_members(dir.path()).unwrap();
        let names: Vec<_> = members
            .iter()
            .map(|p| p.file_name().unwrap().to_str().unwrap().to_string())
            .collect();
        assert_eq!(names, ["alpha", "zeta"]);

        let listed = WorkspaceManifest {
            members: vec![
                "./crates/alpha/".into(),
                "crates/zeta".into(),
                "crates/skipme".into(),
                "crates/notapackage".into(),
                "crates/missing".into(),
            ],
            exclude: vec!["crates/skipme".into()],
            ..Default::default()
        };
        assert_eq!(listed.resolve_members(dir.path()).unwrap(), members);
    }
}
