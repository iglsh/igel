//! The compiler a build uses and everything about it that can change output; [`Toolchain::identity`]
//! goes into every cache key.

use crate::cargo_config::CargoConfig;
use crate::cfgexpr::{self, Cfg};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

pub const EMBEDDED_URC_ENV: &str = "IGEL_URC";

#[derive(Debug, Clone)]
pub struct Toolchain {
    pub rustc: PathBuf,
    /// The real `rustc` in the sysroot, not a `rustup` proxy (slow, and resolves the toolchain per directory).
    pub exec: PathBuf,
    pub rustdoc: PathBuf,
    pub wrapper: Option<PathBuf>,
    pub workspace_wrapper: Option<PathBuf>,
    pub verbose_version: String,
    pub host: String,
    pub version: semver::Version,
    pub sysroot: Option<PathBuf>,
    /// rustc-runified, when it runs in place of `rustc` (`exec` is then its path).
    pub runified: Option<crate::runified::Driver>,
    /// urc, when it runs in place of `rustc`.
    pub urc: bool,
    probe_key: String,
    identity: String,
}

impl Toolchain {
    pub fn unusable_reason(&self) -> Option<String> {
        if !self.verbose_version.is_empty() {
            return None;
        }
        let configured = self.rustc.components().count() > 1;
        match Command::new(&self.rustc).arg("-vV").output() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(if configured {
                format!(
                    "the Rust compiler `{}` does not exist (set by `RUSTC` or `build.rustc`)",
                    self.rustc.display()
                )
            } else {
                "no Rust compiler found: `rustc` is not on PATH. Install Rust with \
                 rustup (https://rustup.rs), or point `RUSTC` at a compiler"
                    .to_string()
            }),
            Err(e) => Some(format!(
                "the Rust compiler `{}` cannot be started: {e}",
                self.rustc.display()
            )),
            Ok(out) if !out.status.success() => {
                let why = String::from_utf8_lossy(&out.stderr);
                let why = why.trim();
                let mut msg = format!("`{} -vV` failed", self.rustc.display());
                if !why.is_empty() {
                    msg.push_str(":\n");
                    msg.push_str(why);
                }
                if why.contains("rustup") || why.contains("toolchain") {
                    msg.push_str("\n(install a toolchain with `rustup default stable`)");
                }
                Some(msg)
            }
            Ok(_) => None,
        }
    }

    pub fn discover(cfg: &CargoConfig, project_root: &Path) -> Toolchain {
        Self::discover_with_cache(cfg, project_root, &probe_cache_path())
    }

    pub fn discover_with_cache(cfg: &CargoConfig, project_root: &Path, cache: &Path) -> Toolchain {
        let non_empty = |v: Option<std::ffi::OsString>| v.filter(|s| !s.is_empty());

        let configured: Option<PathBuf> = non_empty(std::env::var_os("RUSTC"))
            .map(PathBuf::from)
            .or_else(|| cfg.string(&["build", "rustc"]).map(PathBuf::from));
        let explicit = configured.is_some();
        let rustc: PathBuf = configured
            .or_else(|| rustup_rustc(project_root))
            .unwrap_or_else(|| PathBuf::from("rustc"));

        let probe = ProbeCache::open(cache).probe(&rustc);
        let sysroot = (!probe.sysroot.is_empty()).then(|| PathBuf::from(&probe.sysroot));
        let exec = sysroot
            .as_ref()
            .filter(|_| !explicit)
            .map(|s| s.join("bin").join(exe_name("rustc")))
            .filter(|p| p.is_file())
            .unwrap_or_else(|| rustc.clone());

        let rustdoc: PathBuf = non_empty(std::env::var_os("RUSTDOC"))
            .map(PathBuf::from)
            .or_else(|| cfg.string(&["build", "rustdoc"]).map(PathBuf::from))
            .or_else(|| {
                let dir = exec.parent().filter(|d| !d.as_os_str().is_empty())?;
                let sibling = dir.join(exe_name("rustdoc"));
                sibling.is_file().then_some(sibling)
            })
            .unwrap_or_else(|| PathBuf::from("rustdoc"));

        let wrapper = match std::env::var_os("RUSTC_WRAPPER") {
            Some(v) if v.is_empty() => None,
            Some(v) => Some(PathBuf::from(v)),
            None => cfg
                .string(&["build", "rustc-wrapper"])
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        };
        let workspace_wrapper = match std::env::var_os("RUSTC_WORKSPACE_WRAPPER") {
            Some(v) if v.is_empty() => None,
            Some(v) => Some(PathBuf::from(v)),
            None => cfg
                .string(&["build", "rustc-workspace-wrapper"])
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        };

        let verbose_version = probe.verbose_version.clone();
        let host = verbose_version
            .lines()
            .find_map(|l| l.strip_prefix("host: "))
            .unwrap_or("x86_64-unknown-linux-gnu")
            .trim()
            .to_string();
        let version = verbose_version
            .lines()
            .find_map(|l| l.strip_prefix("release: "))
            .and_then(|v| semver::Version::parse(v.trim()).ok())
            .unwrap_or_else(|| semver::Version::new(0, 0, 0));

        let mut tc = Toolchain {
            rustc,
            exec,
            rustdoc,
            wrapper,
            workspace_wrapper,
            verbose_version,
            host,
            version,
            sysroot,
            runified: None,
            urc: false,
            probe_key: probe.key.clone(),
            identity: String::new(),
        };
        tc.identity = tc.compute_identity();
        tc
    }

    pub fn identity(&self) -> &str {
        &self.identity
    }

    /// `RUSTC_WORKSPACE_WRAPPER` only affects workspace members' identities.
    pub fn identity_for(&self, workspace_member: bool) -> String {
        if workspace_member {
            self.identity.clone()
        } else {
            self.identity
                .lines()
                .filter(|l| !l.starts_with("workspace-wrapper="))
                .collect::<Vec<_>>()
                .join("\n")
        }
    }

    fn compute_identity(&self) -> String {
        let _timing = crate::timing::phase("compiler identity");
        let mut out = String::new();
        out.push_str("rustc=");
        out.push_str(&self.rustc.to_string_lossy());
        out.push('\n');
        out.push_str(&self.verbose_version);
        out.push('\n');
        // The version output doesn't identify a local dev toolchain: fingerprint `librustc_driver` too.
        out.push_str("driver=");
        out.push_str(
            &self
                .sysroot
                .as_deref()
                .map(driver_fingerprint)
                .unwrap_or_else(|| "unknown".into()),
        );
        out.push('\n');
        if let Some(d) = &self.runified {
            out.push_str(&format!("runified={} {}\n", d.version, d.digest));
        }
        if self.urc {
            out.push_str("compiler=urc\n");
            // Local compiler builds share a version string. Include the actual
            // executable so compiler fixes cannot reuse stale checked artifacts.
            let digests = crate::settings::igel_home().join("cache/compiler-digests.json");
            out.push_str(&format!(
                "urc={} {}\n",
                self.exec.display(),
                compiler_digest(&self.exec, &digests).unwrap_or_else(|_| "missing".into()),
            ));
            // Bundled std/proc_macro sources are loaded at compile time, rather
            // than embedded in the executable. Editing them must invalidate
            // native executables and remembered successful test results too.
            if let Ok(result) = self
                .rustc_command(false)
                .args(["--print", "urc-library-roots"])
                .output()
                && result.status.success()
            {
                let roots = String::from_utf8_lossy(&result.stdout);
                let mut roots: Vec<_> = roots
                    .lines()
                    .map(PathBuf::from)
                    .filter(|p| p.is_dir())
                    .collect();
                roots.sort();
                roots.dedup();
                for root in roots {
                    out.push_str(&format!(
                        "urc-library={} {}\n",
                        root.display(),
                        library_sources_digest(&root, &digests)
                    ));
                }
            }
        }
        for (label, tool) in [
            ("wrapper", &self.wrapper),
            ("workspace-wrapper", &self.workspace_wrapper),
        ] {
            match tool {
                Some(p) => out.push_str(&format!("{label}={}\n", program_fingerprint(p))),
                None => out.push_str(&format!("{label}=none\n")),
            }
        }
        out
    }

    /// `release:` of `rustc -vV`: `1.98.1`, `1.100.0-nightly`.
    pub fn release(&self) -> &str {
        self.verbose_version
            .lines()
            .find_map(|l| l.strip_prefix("release: "))
            .unwrap_or("")
            .trim()
    }

    /// Runs rustc-runified instead of `rustc` when `choice` asks for it and it is there: `RUSTC`
    /// names it, or it is installed for this exact compiler build (`$IGEL_HOME/runified/<key>/`)
    /// or shipped with the toolchain (`<sysroot>/bin/`).
    pub fn with_compiler(mut self, choice: crate::runified::Choice) -> Result<Toolchain, String> {
        use crate::runified::{self, Choice, Driver};
        if choice == Choice::URC {
            self.urc = true;
            // Host dependencies run from their own source directories. Keep
            // the workspace's resolved compiler when a dependency ships a
            // rust-toolchain.toml that would redirect a rustup proxy.
            self.rustc = self.exec.clone();
            let embedded = std::env::current_exe()
                .map_err(|e| format!("cannot locate Igel's embedded urc compiler: {e}"))?;
            self.exec = urc_executable(std::env::var_os("URC").as_deref(), &embedded)?;
            if let Some(root) = std::env::var_os("IGEL_URC_SYSROOT") {
                let root = std::fs::canonicalize(&root)
                    .map_err(|error| format!("cannot open IGEL_URC_SYSROOT: {error}"))?;
                let interface = root
                    .join("lib/rustlib")
                    .join(&self.host)
                    .join("lib/libstd.rmeta");
                if !std::fs::read_to_string(&interface)
                    .is_ok_and(|text| text.starts_with("URC_META"))
                {
                    return Err(format!(
                        "IGEL_URC_SYSROOT has no urc std interface at `{}`",
                        interface.display()
                    ));
                }
                self.sysroot = Some(root);
            }
            self.identity = self.compute_identity();
            return Ok(self);
        }
        if choice == Choice::Rustc || self.verbose_version.is_empty() {
            return Ok(self);
        }
        let key = self
            .sysroot
            .as_deref()
            .and_then(|s| runified::toolchain_key(s, self.release(), &self.host));
        let sysroot = self.sysroot.clone();
        let found = Driver::probe(&self.exec, sysroot.as_deref()).or_else(|| {
            let mut candidates = Vec::new();
            if let Some(key) = &key {
                candidates.push(runified::installed_path(key));
            }
            if let Some(sysroot) = &self.sysroot {
                candidates.push(runified::shipped_path(sysroot));
            }
            candidates
                .into_iter()
                .filter(|p| p.is_file())
                .find_map(|p| Driver::probe(&p, sysroot.as_deref()))
        });
        let wrapped = self.wrapper.is_some() || self.workspace_wrapper.is_some();
        match found {
            Some(driver) if !wrapped => {
                self.exec = driver.path.clone();
                self.runified = Some(driver);
                self.identity = self.compute_identity();
                Ok(self)
            }
            Some(_) if choice == Choice::Required => Err(
                "`build.compiler = \"runified\"` can't run under `RUSTC_WRAPPER` or \
                 `RUSTC_WORKSPACE_WRAPPER`, which would see options they don't know"
                    .into(),
            ),
            None if choice == Choice::Required => Err(format!(
                "`build.compiler = \"runified\"`, but rustc-runified is not installed for rustc {} \
                 ({}): in `rustc-runified/`, `cargo runified driver --igl` builds it for this \
                 toolchain",
                self.release(),
                key.as_deref().unwrap_or("unknown build")
            )),
            _ => Ok(self),
        }
    }

    pub fn accepts_unstable_flags(&self) -> bool {
        let release = self
            .verbose_version
            .lines()
            .find_map(|l| l.strip_prefix("release: "))
            .unwrap_or("");
        release.contains("nightly")
            || release.contains("-dev")
            || std::env::var("RUSTC_BOOTSTRAP").is_ok_and(|v| v == "1")
    }

    pub fn satisfies_msrv(&self, msrv: &str) -> bool {
        match parse_rust_version(msrv) {
            Some(min) => {
                let cur = semver::Version::new(
                    self.version.major,
                    self.version.minor,
                    self.version.patch,
                );
                cur >= min
            }
            None => true,
        }
    }

    pub fn rustc_command(&self, workspace_member: bool) -> Command {
        let mut chain: Vec<&Path> = Vec::new();
        if let Some(w) = &self.wrapper {
            chain.push(w);
        }
        if let (true, Some(w)) = (workspace_member, &self.workspace_wrapper) {
            chain.push(w);
        }
        chain.push(&self.exec);
        let mut cmd = Command::new(chain[0]);
        for extra in &chain[1..] {
            cmd.arg(extra);
        }
        if self.urc {
            cmd.env(EMBEDDED_URC_ENV, "1");
            if let Some(sysroot) = &self.sysroot {
                cmd.arg("--sysroot").arg(sysroot);
            }
        }
        if let (Some(_), Some(sysroot)) = (&self.runified, &self.sysroot) {
            crate::runified::find_libraries_in(&mut cmd, sysroot);
        }
        cmd
    }

    pub fn supports_urc_native_batch(&self) -> bool {
        self.supports_urc_capability("batch-native-v1")
    }

    pub fn supports_urc_batch(&self) -> bool {
        self.supports_urc_capability("batch-check-v1")
    }

    pub fn supports_urc_dep_info(&self) -> bool {
        static COMPLETE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *COMPLETE.get_or_init(|| self.supports_urc_capability("complete-dep-info-v1"))
    }

    /// Whether urc also compiles build scripts, procedural macros and what they depend on. Else
    /// rustc does: with older toolchains, or if `IGEL_URC_HOST` is `rustc`.
    pub fn urc_host(&self) -> bool {
        static HOST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *HOST.get_or_init(|| {
            if !self.urc
                || self.wrapper.is_some()
                || self.workspace_wrapper.is_some()
                || std::env::var("IGEL_URC_HOST").is_ok_and(|choice| choice == "rustc")
            {
                return false;
            }
            let compiler = crate::hash::blake3_bytes(self.identity.as_bytes());
            let probes = ProbeCache::open(&probe_cache_path());
            const PROBE: &str = "urc-capabilities";
            let known = probes.cfg(&compiler, PROBE).or_else(|| {
                let output = self
                    .rustc_command(false)
                    .args(["--print", PROBE])
                    .output()
                    .ok()?;
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                if output.status.success() && !text.is_empty() {
                    probes.remember_cfg(&compiler, PROBE, &text);
                }
                Some(text)
            });
            known.is_some_and(|text| text.lines().any(|line| line == "proc-macro-v1"))
        })
    }

    fn supports_urc_capability(&self, capability: &str) -> bool {
        if !self.urc || self.wrapper.is_some() || self.workspace_wrapper.is_some() {
            return false;
        }
        if let Some(current) = std::env::current_exe()
            .ok()
            .and_then(|path| path.canonicalize().ok())
            && Some(current) == self.exec.canonicalize().ok()
        {
            return true;
        }
        self.rustc_command(false)
            .args(["--print", "urc-capabilities"])
            .output()
            .is_ok_and(|output| {
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .lines()
                        .any(|line| line == capability)
            })
    }

    pub fn host_rustc_command(&self, workspace_member: bool) -> Command {
        let mut chain: Vec<&Path> = Vec::new();
        if let Some(w) = &self.wrapper {
            chain.push(w);
        }
        if let (true, Some(w)) = (workspace_member, &self.workspace_wrapper) {
            chain.push(w);
        }
        chain.push(&self.rustc);
        let mut cmd = Command::new(chain[0]);
        for extra in &chain[1..] {
            cmd.arg(extra);
        }
        cmd
    }
}

/// Remembered in `cache` for as long as no file changes: a toolchain has hundreds of megabytes.
fn library_sources_digest(root: &Path, cache: &Path) -> String {
    fn collect(dir: &Path, paths: &mut Vec<PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect(&path, paths);
                } else if path
                    .extension()
                    .is_some_and(|e| e == "rs" || e == "c" || e == "h" || e == "rmeta")
                {
                    paths.push(path);
                }
            }
        }
    }
    let mut paths = Vec::new();
    collect(root, &mut paths);
    paths.sort();
    let key = library_stamp(root, &paths);
    if let Some(digest) = key.as_ref().and_then(|key| remembered_digest(cache, key)) {
        return digest;
    }
    let mut hash = blake3::Hasher::new();
    for path in &paths {
        hash.update(
            path.strip_prefix(root)
                .unwrap_or(path)
                .as_os_str()
                .as_encoded_bytes(),
        );
        hash.update(b"\0");
        match std::fs::read(path) {
            Ok(bytes) => {
                hash.update(&(bytes.len() as u64).to_le_bytes());
                hash.update(&bytes);
            }
            Err(_) => {
                hash.update(b"unreadable\0");
            }
        }
    }
    let digest = hash.finalize().to_hex().to_string();
    if let Some(key) = key
        && library_stamp(root, &paths).as_ref() == Some(&key)
    {
        remember_digest(cache, key, &digest);
    }
    digest
}

/// Changes when one of the files does. `None` if the system can't tell.
fn library_stamp(root: &Path, paths: &[PathBuf]) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mut hash = blake3::Hasher::new();
        for path in paths {
            let file = std::fs::metadata(path).ok()?;
            if file.ctime_nsec() == 0 {
                return None;
            }
            hash.update(path.as_os_str().as_encoded_bytes());
            hash.update(b"\0");
            for value in [file.dev(), file.ino(), file.len()] {
                hash.update(&value.to_le_bytes());
            }
            for value in [
                file.mtime(),
                file.mtime_nsec(),
                file.ctime(),
                file.ctime_nsec(),
            ] {
                hash.update(&value.to_le_bytes());
            }
        }
        Some(format!(
            "library-v1|{}|{}",
            root.display(),
            hash.finalize().to_hex()
        ))
    }
    #[cfg(not(unix))]
    {
        let _ = (root, paths);
        None
    }
}

pub fn parse_rust_version(s: &str) -> Option<semver::Version> {
    let mut parts = s.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some(semver::Version::new(major, minor, patch))
}

static GLOBAL: OnceLock<Toolchain> = OnceLock::new();

pub fn set_global(tc: Toolchain) {
    let _ = GLOBAL.set(tc);
}

pub fn global() -> &'static Toolchain {
    GLOBAL.get_or_init(|| {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        Toolchain::discover(&CargoConfig::load(&cwd), &cwd)
    })
}

fn rustup_rustc(dir: &Path) -> Option<PathBuf> {
    let mut cur = Some(dir);
    let mut found = false;
    while let Some(d) = cur {
        if d.join("rust-toolchain.toml").is_file() || d.join("rust-toolchain").is_file() {
            found = true;
            break;
        }
        cur = d.parent();
    }
    if !found {
        return None;
    }
    let out = Command::new("rustup")
        .args(["which", "rustc"])
        .current_dir(dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!path.is_empty()).then(|| PathBuf::from(path))
}

pub fn find_program(program: &Path) -> Option<PathBuf> {
    if program.components().count() > 1 || program.is_absolute() {
        return program.is_file().then(|| program.to_path_buf());
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

pub fn find_urc() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("URC") {
        let pb = PathBuf::from(p);
        if pb.is_file() {
            return Some(pb);
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let candidate = dir.join(exe_name("urc"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    find_program(Path::new("urc"))
}

fn urc_executable(explicit: Option<&std::ffi::OsStr>, embedded: &Path) -> Result<PathBuf, String> {
    if let Some(explicit) = explicit {
        let path = Path::new(explicit);
        return find_program(path)
            .ok_or_else(|| format!("URC compiler `{}` was not found", path.display()));
    }
    // Igel ships its compiler in this executable. A sibling or PATH binary can
    // belong to an older build; using it silently discards compiler fixes.
    Ok(embedded.to_path_buf())
}

pub fn program_fingerprint(program: &Path) -> String {
    match find_program(program).and_then(|p| std::fs::metadata(&p).ok().map(|m| (p, m))) {
        Some((p, m)) => format!(
            "{}|{}|{}",
            p.display(),
            m.len(),
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0)
        ),
        None => format!("{}|missing", program.display()),
    }
}

fn driver_fingerprint(sysroot: &Path) -> String {
    let mut parts = Vec::new();
    if let Ok(entries) = std::fs::read_dir(sysroot.join("lib")) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("librustc_driver")
                && let Ok(m) = e.metadata()
            {
                parts.push(format!(
                    "{name}:{}:{}",
                    m.len(),
                    m.modified()
                        .ok()
                        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or(0)
                ));
            }
        }
    }
    parts.sort();
    parts.join(",")
}

/// Keep the content digest while Unix file identity and change time are intact.
/// Unlike size+mtime, ctime also catches in-place writes that restore mtime.
/// Platforms/filesystems without a precise change time rehash on every call.
fn compiler_digest(program: &Path, cache: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(program)?;
    let metadata = file.metadata()?;
    #[cfg(unix)]
    let key = {
        use std::os::unix::fs::MetadataExt;
        (metadata.ctime_nsec() != 0).then(|| {
            format!(
                "v1|{}|{}|{}|{}|{}:{}|{}:{}",
                program.display(),
                metadata.dev(),
                metadata.ino(),
                metadata.len(),
                metadata.mtime(),
                metadata.mtime_nsec(),
                metadata.ctime(),
                metadata.ctime_nsec()
            )
        })
    };
    #[cfg(not(unix))]
    let key: Option<String> = {
        let _ = metadata;
        None
    };
    if let Some(digest) = key.as_ref().and_then(|key| remembered_digest(cache, key)) {
        return Ok(digest);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let digest = crate::hash::blake3_bytes(&bytes);
    if let Some(key) = key {
        // Only cache completed, stable reads; a concurrent rewrite must never
        // associate a partial digest with the resulting file's metadata.
        #[cfg(unix)]
        let stable = {
            use std::os::unix::fs::MetadataExt;
            let after = file.metadata()?;
            metadata.len() == after.len()
                && metadata.ctime() == after.ctime()
                && metadata.ctime_nsec() == after.ctime_nsec()
        };
        #[cfg(not(unix))]
        let stable = false;
        if stable {
            remember_digest(cache, key, &digest);
        }
    }
    Ok(digest)
}

fn load_digests(cache: &Path) -> HashMap<String, String> {
    std::fs::read(cache)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn remembered_digest(cache: &Path, key: &str) -> Option<String> {
    load_digests(cache)
        .remove(key)
        .filter(|digest| digest.len() == 64 && digest.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn remember_digest(cache: &Path, key: String, digest: &str) {
    let _guard = PROBE_LOCK.lock().unwrap();
    let mut entries = load_digests(cache);
    entries.insert(key.clone(), digest.to_owned());
    while entries.len() > 64 {
        let Some(other) = entries.keys().find(|other| **other != key).cloned() else {
            break;
        };
        entries.remove(&other);
    }
    if let Some(dir) = cache.parent()
        && let Ok(text) = serde_json::to_vec(&entries)
    {
        let _ = std::fs::create_dir_all(dir);
        let _ = crate::fsutil::write_atomic(cache, &text);
    }
}

/// Cached by path, size and mtime: starting a C compiler costs more than a no-op build.
pub fn tool_version(program: &Path) -> String {
    let fingerprint = program_fingerprint(program);
    let path = crate::settings::igel_home()
        .join("cache")
        .join("tools.json");
    let load = || -> HashMap<String, String> {
        std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    };
    if !fingerprint.ends_with("|missing")
        && let Some(v) = load().get(&fingerprint)
    {
        return v.clone();
    }
    let version = Command::new(program)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .next()
                .unwrap_or("")
                .to_string()
        })
        .unwrap_or_default();
    if !fingerprint.ends_with("|missing") {
        let _guard = PROBE_LOCK.lock().unwrap();
        let mut all = load();
        all.insert(fingerprint, version.clone());
        while all.len() > 256 {
            let Some(k) = all.keys().next().cloned() else {
                break;
            };
            all.remove(&k);
        }
        if let (Some(dir), Ok(text)) = (path.parent(), serde_json::to_string(&all)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = crate::fsutil::write_atomic(&path, text.as_bytes());
        }
    }
    version
}

fn exe_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn probe_cache_path() -> PathBuf {
    crate::settings::igel_home()
        .join("cache")
        .join("toolchains.json")
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
struct Probe {
    #[serde(skip)]
    key: String,
    verbose_version: String,
    sysroot: String,
    files: String,
    #[serde(default)]
    cfg: std::collections::BTreeMap<String, String>,
}

/// Compiler probes cached across runs, keyed by what selects the compiler and trusted only while the
/// toolchain's files are unchanged.
struct ProbeCache {
    path: PathBuf,
}

static PROBE_LOCK: Mutex<()> = Mutex::new(());

impl ProbeCache {
    fn open(path: &Path) -> Self {
        Self {
            path: path.to_path_buf(),
        }
    }

    fn load(&self) -> HashMap<String, Probe> {
        std::fs::read_to_string(&self.path)
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    fn save(&self, entries: &HashMap<String, Probe>) {
        if let (Some(dir), Ok(text)) = (self.path.parent(), serde_json::to_string(entries)) {
            let _ = std::fs::create_dir_all(dir);
            let _ = crate::fsutil::write_atomic(&self.path, text.as_bytes());
        }
    }

    fn resolution_key(rustc: &Path) -> String {
        let mut hb = crate::hash::HashBuilder::new();
        hb.update(rustc.to_string_lossy().as_bytes());
        hb.update(b"\0");
        hb.update(program_fingerprint(rustc).as_bytes());
        for var in ["RUSTUP_TOOLCHAIN", "RUSTUP_HOME", "RUSTC_BOOTSTRAP"] {
            hb.update(b"\0");
            hb.update(var.as_bytes());
            hb.update(b"=");
            if let Some(v) = std::env::var_os(var) {
                hb.update(v.to_string_lossy().as_bytes());
            }
        }
        let rustup_home = std::env::var_os("RUSTUP_HOME")
            .map(PathBuf::from)
            .or_else(|| home::home_dir().map(|h| h.join(".rustup")));
        let cwd = std::env::current_dir().ok();
        if let Some(settings) = rustup_home.map(|h| h.join("settings.toml"))
            && let Ok(text) = std::fs::read_to_string(&settings)
        {
            hb.update(b"\0settings=");
            hb.update(text.as_bytes());
            if let (Some(cwd), Ok(parsed)) = (&cwd, text.parse::<toml::Table>())
                && let Some(overrides) = parsed.get("overrides").and_then(|o| o.as_table())
                && let Some((dir, toolchain)) = overrides
                    .iter()
                    .filter(|(dir, _)| cwd.starts_with(dir.as_str()))
                    .max_by_key(|(dir, _)| dir.len())
            {
                hb.update(b"\0override=");
                hb.update(dir.as_bytes());
                hb.update(b"=");
                hb.update(toolchain.to_string().as_bytes());
            }
        }
        // Directories without an override or toolchain file share the probe.
        if let Some(cwd) = &cwd {
            for dir in cwd.ancestors() {
                let file = ["rust-toolchain.toml", "rust-toolchain"]
                    .iter()
                    .map(|n| dir.join(n))
                    .find(|f| f.is_file());
                if let Some(file) = file {
                    hb.update(b"\0toolchain-file=");
                    hb.update(file.to_string_lossy().as_bytes());
                    hb.update(b"\0");
                    hb.update(&std::fs::read(&file).unwrap_or_default());
                    break;
                }
            }
        }
        hb.finish_blake3()
    }

    fn sysroot_files(sysroot: &Path) -> String {
        let rustc = sysroot.join("bin").join(exe_name("rustc"));
        format!(
            "{}|{}",
            program_fingerprint(&rustc),
            driver_fingerprint(sysroot)
        )
    }

    fn probe(&self, rustc: &Path) -> Probe {
        let key = Self::resolution_key(rustc);
        if let Some(mut hit) = self.load().remove(&key)
            && !hit.sysroot.is_empty()
            && Self::sysroot_files(Path::new(&hit.sysroot)) == hit.files
        {
            hit.key = key;
            return hit;
        }
        let ask = |args: &[&str]| -> String {
            Command::new(rustc)
                .args(args)
                .output()
                .ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default()
        };
        let (verbose_version, sysroot, host_cfg) = std::thread::scope(|s| {
            let sysroot = s.spawn(|| ask(&["--print", "sysroot"]));
            let cfg = s.spawn(|| ask(&["--print=cfg"]));
            let vv = ask(&["-vV"]);
            (
                vv,
                sysroot.join().unwrap_or_default(),
                cfg.join().unwrap_or_default(),
            )
        });
        let mut probe = Probe {
            key: key.clone(),
            files: if sysroot.is_empty() {
                String::new()
            } else {
                Self::sysroot_files(Path::new(&sysroot))
            },
            verbose_version,
            sysroot,
            cfg: Default::default(),
        };
        if !probe.sysroot.is_empty() && !probe.verbose_version.is_empty() {
            let _guard = PROBE_LOCK.lock().unwrap();
            let mut all = self.load();
            if let Some(old) = all.get(&key)
                && old.files == probe.files
            {
                probe.cfg = old.cfg.clone();
            }
            if let Some(host) = probe
                .verbose_version
                .lines()
                .find_map(|l| l.strip_prefix("host: "))
                && !host_cfg.is_empty()
            {
                probe
                    .cfg
                    .entry(format!("{}||", host.trim()))
                    .or_insert(host_cfg);
            }
            all.insert(key, probe.clone());
            while all.len() > 64 {
                let Some(k) = all.keys().next().cloned() else {
                    break;
                };
                all.remove(&k);
            }
            self.save(&all);
        }
        probe
    }

    fn cfg(&self, key: &str, cfg_key: &str) -> Option<String> {
        if key.is_empty() {
            return None;
        }
        self.load().get(key)?.cfg.get(cfg_key).cloned()
    }

    fn remember_cfg(&self, key: &str, cfg_key: &str, text: &str) {
        if key.is_empty() {
            return;
        }
        let _guard = PROBE_LOCK.lock().unwrap();
        let mut all = self.load();
        if let Some(entry) = all.get_mut(key) {
            entry.cfg.insert(cfg_key.to_string(), text.to_string());
            self.save(&all);
        }
    }
}

#[derive(Debug, Clone)]
pub struct TargetInfo {
    pub name: String,
    pub arg: String,
    pub spec_hash: Option<String>,
    pub cfgs: Vec<Cfg>,
}

static TARGET_CACHE: OnceLock<Mutex<HashMap<String, TargetInfo>>> = OnceLock::new();

impl TargetInfo {
    pub fn query(tc: &Toolchain, target: Option<&str>, rustflags: &[String]) -> TargetInfo {
        let arg = target
            .map(str::to_string)
            .unwrap_or_else(|| tc.host.clone());
        let is_spec = arg.ends_with(".json");
        let (name, spec_hash) = if is_spec {
            (
                Path::new(&arg)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| arg.clone()),
                normalized_spec_hash(Path::new(&arg)),
            )
        } else {
            (arg.clone(), None)
        };

        // Alternate compilers can report different features from their host
        // rustc. Never reuse its cached cfg output (or an older urc build's).
        let compiler_key = if tc.urc || tc.runified.is_some() {
            crate::hash::blake3_bytes(tc.identity.as_bytes())
        } else {
            tc.probe_key.clone()
        };
        let probe_cfg_key = format!(
            "{arg}|{}|{}",
            spec_hash.as_deref().unwrap_or(""),
            rustflags.join("\x1f")
        );
        let key = format!("{compiler_key}|{probe_cfg_key}");
        let cache = TARGET_CACHE.get_or_init(Default::default);
        if let Some(hit) = cache.lock().unwrap().get(&key) {
            return hit.clone();
        }

        let run = |flags: &[String]| -> Option<String> {
            // This also supplies the embedded compiler's dispatch marker,
            // sysroot and any runtime library paths needed by the driver.
            let mut cmd = tc.rustc_command(false);
            cmd.arg("--print=cfg").arg("--target").arg(&arg).args(flags);
            let out = cmd.output().ok()?;
            out.status
                .success()
                .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        };
        let probes = ProbeCache::open(&probe_cache_path());
        let text = match probes.cfg(&compiler_key, &probe_cfg_key) {
            Some(text) => text,
            None => {
                let text = run(rustflags).or_else(|| run(&[])).unwrap_or_default();
                if !text.is_empty() {
                    probes.remember_cfg(&compiler_key, &probe_cfg_key, &text);
                }
                text
            }
        };
        let info = TargetInfo {
            name,
            arg,
            spec_hash,
            cfgs: parse_cfg_output(&text),
        };
        cache.lock().unwrap().insert(key, info.clone());
        info
    }

    pub fn matches(&self, platform: &str) -> bool {
        cfgexpr::platform_matches(platform, &self.name, &self.cfgs)
    }

    pub fn cargo_cfg_env(&self, debug_assertions: bool) -> Vec<(String, String)> {
        let mut map: std::collections::BTreeMap<String, Vec<String>> = Default::default();
        for (k, v) in &self.cfgs {
            if k == "debug_assertions" || k == "test" || k == "proc_macro" {
                continue;
            }
            let entry = map.entry(k.clone()).or_default();
            if let Some(v) = v {
                entry.push(v.clone());
            }
        }
        if debug_assertions {
            map.entry("debug_assertions".into()).or_default();
        }
        map.into_iter()
            .map(|(k, mut vs)| {
                vs.sort();
                (
                    format!(
                        "CARGO_CFG_{}",
                        k.chars()
                            .map(|c| if c.is_alphanumeric() {
                                c.to_ascii_uppercase()
                            } else {
                                '_'
                            })
                            .collect::<String>()
                    ),
                    vs.join(","),
                )
            })
            .collect()
    }
}

fn parse_cfg_output(text: &str) -> Vec<Cfg> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.is_empty() {
                return None;
            }
            match line.split_once('=') {
                Some((k, v)) => Some((
                    k.trim().to_string(),
                    Some(v.trim().trim_matches('"').to_string()),
                )),
                None => Some((line.to_string(), None)),
            }
        })
        .collect()
}

fn normalized_spec_hash(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let canonical = serde_json::to_string(&value).ok()?;
    Some(crate::hash::blake3_bytes(canonical.as_bytes()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Target,
    Host,
}

/// Cargo's rustflags precedence. Cross builds keep RUSTFLAGS for the device away from host artifacts.
pub fn rustflags(cfg: &CargoConfig, target: &TargetInfo, role: Role, cross: bool) -> Vec<String> {
    let host_in_cross = role == Role::Host && cross;
    if !host_in_cross {
        if let Ok(encoded) = std::env::var("CARGO_ENCODED_RUSTFLAGS") {
            return encoded
                .split('\x1f')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
        if let Ok(flags) = std::env::var("RUSTFLAGS") {
            return flags.split_whitespace().map(str::to_string).collect();
        }
    }
    let tables = cfg.target_tables(&target.name, &|k| target.matches(k));
    let mut from_targets: Vec<String> = Vec::new();
    let mut any = false;
    for (key, table) in &tables {
        let env_flags = (!key.starts_with("cfg("))
            .then(|| std::env::var(CargoConfig::env_name(&["target", key, "rustflags"])).ok())
            .flatten();
        if let Some(v) = env_flags {
            any = true;
            from_targets.extend(v.split_whitespace().map(str::to_string));
            continue;
        }
        match table.get("rustflags") {
            Some(toml::Value::Array(a)) => {
                any = true;
                from_targets.extend(a.iter().filter_map(|v| v.as_str().map(str::to_string)));
            }
            Some(toml::Value::String(s)) => {
                any = true;
                from_targets.extend(s.split_whitespace().map(str::to_string));
            }
            _ => {}
        }
    }
    if any {
        return from_targets;
    }
    if !host_in_cross {
        return cfg.string_list(&["build", "rustflags"]).unwrap_or_default();
    }
    Vec::new()
}

fn target_string(cfg: &CargoConfig, target: &TargetInfo, key: &str) -> Option<String> {
    for (table_key, table) in cfg.target_tables(&target.name, &|k| target.matches(k)) {
        if !table_key.starts_with("cfg(")
            && let Ok(v) = std::env::var(CargoConfig::env_name(&["target", table_key, key]))
        {
            return Some(v);
        }
        match table.get(key) {
            Some(toml::Value::String(s)) => return Some(s.clone()),
            Some(toml::Value::Array(a)) if key == "runner" => {
                return Some(
                    a.iter()
                        .filter_map(|v| v.as_str())
                        .collect::<Vec<_>>()
                        .join(" "),
                );
            }
            _ => {}
        }
    }
    std::env::var(CargoConfig::env_name(&["target", &target.name, key])).ok()
}

pub fn linker(cfg: &CargoConfig, target: &TargetInfo) -> Option<PathBuf> {
    target_string(cfg, target, "linker").map(PathBuf::from)
}

pub fn runner(cfg: &CargoConfig, target: &TargetInfo) -> Option<Vec<String>> {
    target_string(cfg, target, "runner")
        .map(|s| s.split_whitespace().map(str::to_string).collect())
        .filter(|v: &Vec<String>| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_library_edits_and_removals_change_the_identity() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("digests.json");
        let source = dir.path().join("std.rs");
        std::fs::write(&source, "pub fn value()->u32 {42}").unwrap();
        let before = library_sources_digest(dir.path(), &cache);
        std::fs::write(&source, "pub fn value()->u32 {43}").unwrap();
        let after = library_sources_digest(dir.path(), &cache);
        assert_ne!(before, after);
        std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();
        assert_eq!(after, library_sources_digest(dir.path(), &cache));
        std::fs::remove_file(source).unwrap();
        assert_ne!(after, library_sources_digest(dir.path(), &cache));
        let interface = dir.path().join("libstd.rmeta");
        std::fs::write(&interface, "URC_META\ncfg=first\n").unwrap();
        let before = library_sources_digest(dir.path(), &cache);
        std::fs::write(&interface, "URC_META\ncfg=other\n").unwrap();
        let other = library_sources_digest(dir.path(), &cache);
        assert_ne!(before, other);
        // Elsewhere nothing tells for sure that a file is still the same.
        #[cfg(unix)]
        assert!(std::fs::read_to_string(&cache).unwrap().contains(&other));
        assert_eq!(other, library_sources_digest(dir.path(), &cache));
    }

    #[test]
    fn urc_defaults_to_embedded_compiler_even_with_an_old_sibling() {
        let dir = tempfile::tempdir().unwrap();
        let embedded = dir.path().join(exe_name("igl"));
        let sibling = dir.path().join(exe_name("urc"));
        std::fs::write(&embedded, "current Igel with embedded urc").unwrap();
        std::fs::write(&sibling, "old standalone compiler").unwrap();
        assert_eq!(urc_executable(None, &embedded).unwrap(), embedded);
        assert_eq!(
            urc_executable(Some(sibling.as_os_str()), &embedded).unwrap(),
            sibling
        );
        assert!(
            urc_executable(
                Some(dir.path().join("missing-compiler").as_os_str()),
                &embedded
            )
            .is_err()
        );
    }

    #[test]
    fn rust_versions_parse_and_compare() {
        assert_eq!(
            parse_rust_version("1.85"),
            Some(semver::Version::new(1, 85, 0))
        );
        assert_eq!(
            parse_rust_version("1.85.2"),
            Some(semver::Version::new(1, 85, 2))
        );
        assert_eq!(parse_rust_version("nope"), None);
    }

    #[test]
    fn cfg_output_parses_flags_and_key_values() {
        let cfgs = parse_cfg_output(
            "debug_assertions\ntarget_os=\"linux\"\nunix\ntarget_feature=\"sse\"\ntarget_feature=\"sse2\"\n",
        );
        assert!(cfgs.contains(&("unix".into(), None)));
        assert!(cfgs.contains(&("target_os".into(), Some("linux".into()))));
        let info = TargetInfo {
            name: "x".into(),
            arg: "x".into(),
            spec_hash: None,
            cfgs,
        };
        let env: HashMap<_, _> = info.cargo_cfg_env(false).into_iter().collect();
        assert_eq!(env["CARGO_CFG_TARGET_FEATURE"], "sse,sse2");
        assert_eq!(env["CARGO_CFG_UNIX"], "");
        assert!(!env.contains_key("CARGO_CFG_DEBUG_ASSERTIONS"));
        let env: HashMap<_, _> = info.cargo_cfg_env(true).into_iter().collect();
        assert!(env.contains_key("CARGO_CFG_DEBUG_ASSERTIONS"));
        assert!(info.matches("cfg(all(unix, target_feature = \"sse2\"))"));
    }

    #[test]
    fn live_query_of_the_host_matches_the_toolchain() {
        let tc = global();
        let info = TargetInfo::query(tc, None, &[]);
        assert_eq!(info.name, tc.host);
        assert!(!info.cfgs.is_empty(), "rustc --print=cfg returned nothing");
        assert!(info.matches(&tc.host));
        assert_eq!(
            info.matches("cfg(unix)"),
            cfg!(unix),
            "host cfg disagrees with how Igel itself was built"
        );
    }

    #[cfg(unix)]
    #[test]
    fn alternate_compiler_cfg_probe_dispatches_and_has_its_own_cache() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let driver = dir.path().join("compiler");
        std::fs::write(
            &driver,
            "#!/bin/sh\nif [ \"${IGEL_URC-}\" = 1 ]; then\n  printf 'unix\\ntarget_feature=\"urc_only\"\\n'\nelse\n  printf 'unix\\ntarget_feature=\"host_only\"\\n'\nfi\n",
        )
        .unwrap();
        std::fs::set_permissions(&driver, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut tc = global().clone();
        tc.exec = driver.clone();
        tc.wrapper = None;
        tc.workspace_wrapper = None;
        tc.probe_key = driver.display().to_string();
        tc.identity = tc.compute_identity();
        let host = TargetInfo::query(&tc, None, &[]);
        assert!(host.matches("cfg(target_feature = \"host_only\")"));
        tc.urc = true;
        tc.identity = tc.compute_identity();
        let target = TargetInfo::query(&tc, None, &[]);
        assert!(target.matches("cfg(unix)"));
        assert!(target.matches("cfg(target_feature = \"urc_only\")"));
        assert!(!target.matches("cfg(target_feature = \"host_only\")"));
    }

    #[test]
    fn custom_target_specs_are_hashed_by_content_not_formatting() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.json");
        let b = dir.path().join("b.json");
        let c = dir.path().join("c.json");
        std::fs::write(&a, r#"{"llvm-target":"x","arch":"y"}"#).unwrap();
        std::fs::write(&b, "{\n  \"arch\": \"y\",\n  \"llvm-target\": \"x\"\n}").unwrap();
        std::fs::write(&c, r#"{"llvm-target":"x","arch":"z"}"#).unwrap();
        assert_eq!(normalized_spec_hash(&a), normalized_spec_hash(&b));
        assert_ne!(normalized_spec_hash(&a), normalized_spec_hash(&c));
    }

    #[test]
    fn wrapper_chain_order_matches_cargo() {
        let mut tc = global().clone();
        tc.wrapper = Some(PathBuf::from("sccache"));
        tc.workspace_wrapper = Some(PathBuf::from("clippy-driver"));
        let cmd = tc.rustc_command(true);
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(cmd.get_program().to_string_lossy(), "sccache");
        assert_eq!(args[0], "clippy-driver");
        assert_eq!(args[1], tc.exec.to_string_lossy());
        let cmd = tc.rustc_command(false);
        let args: Vec<_> = cmd
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args, [tc.exec.to_string_lossy().into_owned()]);
    }

    #[cfg(unix)]
    fn fake_rustc(dir: &Path) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let sysroot = dir.join("sysroot");
        std::fs::create_dir_all(sysroot.join("bin")).unwrap();
        std::fs::create_dir_all(sysroot.join("lib")).unwrap();
        std::fs::write(sysroot.join("lib/librustc_driver-abc.so"), "v1").unwrap();
        let count = dir.join("count");
        let rustc = sysroot.join("bin/rustc");
        std::fs::write(
            &rustc,
            format!(
                "#!/bin/sh\necho x >> {count}\ncase \"$1\" in\n\
                 -vV) printf 'rustc 1.2.3\\nhost: x86_64-unknown-linux-gnu\\nrelease: 1.2.3\\n' ;;\n\
                 --print) echo {sysroot} ;;\n\
                 --print=cfg) echo unix ;;\n\
                 esac\n",
                count = count.display(),
                sysroot = sysroot.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&rustc, std::fs::Permissions::from_mode(0o755)).unwrap();
        (rustc, count)
    }

    #[cfg(unix)]
    #[test]
    fn compiler_probes_are_remembered_until_the_toolchain_changes() {
        let dir = tempfile::tempdir().unwrap();
        let (rustc, count) = fake_rustc(dir.path());
        let cache = ProbeCache::open(&dir.path().join("probes.json"));
        let starts = || {
            std::fs::read_to_string(&count)
                .map(|t| t.lines().count())
                .unwrap_or(0)
        };
        let first = cache.probe(&rustc);
        assert_eq!(first.verbose_version.lines().last(), Some("release: 1.2.3"));
        assert!(first.sysroot.ends_with("sysroot"));
        assert_eq!(starts(), 3, "-vV, --print sysroot and the host's cfg");
        assert_eq!(
            cache
                .cfg(&first.key, "x86_64-unknown-linux-gnu||")
                .as_deref(),
            Some("unix"),
            "the host's cfg is remembered with the probe"
        );
        let again = cache.probe(&rustc);
        assert_eq!(again.verbose_version, first.verbose_version);
        assert_eq!(starts(), 3, "a second probe must not start the compiler");
        std::fs::write(
            dir.path().join("sysroot/lib/librustc_driver-abc.so"),
            "v2 is longer",
        )
        .unwrap();
        cache.probe(&rustc);
        assert_eq!(starts(), 6);
    }

    #[test]
    fn rustc_from_path_is_started_from_its_sysroot() {
        let tc = global();
        if std::env::var_os("RUSTC").is_some() {
            return;
        }
        let sysroot = tc.sysroot.as_ref().expect("the sysroot is known");
        assert_eq!(tc.exec, sysroot.join("bin").join(exe_name("rustc")));
        assert!(tc.exec.is_file());
    }

    #[test]
    fn identity_changes_with_the_wrapper() {
        let base = global().clone();
        let mut wrapped = base.clone();
        wrapped.wrapper = Some(PathBuf::from("sccache"));
        assert_ne!(base.compute_identity(), wrapped.compute_identity());
        let mut ws = base.clone();
        ws.workspace_wrapper = Some(PathBuf::from("sccache"));
        assert_ne!(
            wrapped.compute_identity(),
            ws.compute_identity(),
            "RUSTC_WRAPPER and RUSTC_WORKSPACE_WRAPPER must not share artifacts"
        );
    }

    #[test]
    fn urc_identity_tracks_content_even_with_the_same_size_and_timestamp() {
        let dir = tempfile::tempdir().unwrap();
        let compiler = dir.path().join(exe_name("urc"));
        std::fs::write(&compiler, b"compiler one").unwrap();
        let modified = std::fs::metadata(&compiler).unwrap().modified().unwrap();
        let mut tc = global().clone();
        tc.urc = true;
        tc.exec = compiler.clone();
        let before = tc.compute_identity();
        std::fs::write(&compiler, b"compiler two").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&compiler)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_ne!(before, tc.compute_identity());
        tc.urc = false;
        let rustc_identity = tc.compute_identity();
        std::fs::write(&compiler, b"compiler new").unwrap();
        assert_eq!(rustc_identity, tc.compute_identity());
    }

    #[test]
    fn compiler_digest_cache_detects_restored_mtime_and_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let compiler = dir.path().join("compiler");
        let cache = dir.path().join("digests.json");
        std::fs::write(&compiler, b"compiler one").unwrap();
        let modified = std::fs::metadata(&compiler).unwrap().modified().unwrap();
        let first = compiler_digest(&compiler, &cache).unwrap();
        assert_eq!(first, compiler_digest(&compiler, &cache).unwrap());
        std::fs::write(&compiler, b"compiler two").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&compiler)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        let second = compiler_digest(&compiler, &cache).unwrap();
        assert_ne!(first, second);
        let replacement = dir.path().join("replacement");
        std::fs::write(&replacement, b"compiler new").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&replacement)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(modified))
            .unwrap();
        std::fs::rename(replacement, &compiler).unwrap();
        let third = compiler_digest(&compiler, &cache).unwrap();
        assert_ne!(second, third);
        std::fs::write(&cache, "invalid json").unwrap();
        assert_eq!(third, compiler_digest(&compiler, &cache).unwrap());
    }

    #[test]
    fn target_flags_come_from_matching_config_tables() {
        let mut cfg = CargoConfig::empty();
        cfg.add_str(
            r#"
            [build]
            rustflags = ["-Cbuild"]
            [target.'cfg(unix)']
            rustflags = ["-Cunix"]
            [target.wasm32-unknown-unknown]
            rustflags = ["-Cwasm"]
            linker = "wasm-ld"
            "#,
            Path::new("/p"),
        )
        .unwrap();
        let info = |name: &str, unix: bool| TargetInfo {
            name: name.into(),
            arg: name.into(),
            spec_hash: None,
            cfgs: if unix {
                vec![("unix".into(), None)]
            } else {
                vec![]
            },
        };
        if std::env::var_os("RUSTFLAGS").is_some()
            || std::env::var_os("CARGO_ENCODED_RUSTFLAGS").is_some()
        {
            return;
        }
        assert_eq!(
            rustflags(
                &cfg,
                &info("x86_64-unknown-linux-gnu", true),
                Role::Target,
                false
            ),
            ["-Cunix"]
        );
        assert_eq!(
            rustflags(
                &cfg,
                &info("wasm32-unknown-unknown", false),
                Role::Target,
                true
            ),
            ["-Cwasm"]
        );
        assert_eq!(
            rustflags(&cfg, &info("riscv64-none", false), Role::Target, false),
            ["-Cbuild"]
        );
        assert!(rustflags(&cfg, &info("riscv64-none", false), Role::Host, true).is_empty());
        assert_eq!(
            linker(&cfg, &info("wasm32-unknown-unknown", false)),
            Some(PathBuf::from("wasm-ld"))
        );
    }
}
