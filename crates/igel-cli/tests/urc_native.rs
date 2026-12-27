//! Native compiler + embedded linker integration, with a private test cache.
#![cfg(all(
    target_os = "macos",
    any(target_arch = "aarch64", target_arch = "x86_64")
))]
use std::process::Command;

#[path = "../../../urc/tests/support/terminal.rs"]
mod terminal;

#[test]
fn urc_read_sets_skip_notes_but_rebuild_modules_includes_and_environment() {
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for member in ["helper", "app"] {
            std::fs::create_dir_all(root.join(member).join("src")).unwrap();
        }
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=[\"helper\",\"app\"]\nresolver=\"2\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("helper/Cargo.toml"),
            "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("app/Cargo.toml"), "[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
        std::fs::write(root.join("helper/src/lib.rs"), "mod nested; pub fn value()->u32 {nested::value()} pub fn text()->&'static str {include_str!(\"message.txt\")} pub fn tag()->&'static str {env!(\"READ_SET_TAG\")}\n").unwrap();
        std::fs::write(
            root.join("helper/src/nested.rs"),
            "pub fn value()->u32 {41}\n",
        )
        .unwrap();
        std::fs::write(root.join("helper/src/message.txt"), "first").unwrap();
        std::fs::write(
            root.join("app/src/main.rs"),
            "fn main(){println!(\"{} {} {}\",helper::value(),helper::text(),helper::tag());}\n",
        )
        .unwrap();
        let build = |tag: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_igl"))
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .env("READ_SET_TAG", tag)
                .args(["build", "--compiler", "urc", "--offline"])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "batch={batch}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stderr).into_owned()
        };
        let run = |expected: &str| {
            let output = Command::new(root.join(".igel/target/debug/app"))
                .output()
                .unwrap();
            assert!(output.status.success());
            assert_eq!(
                String::from_utf8_lossy(&output.stdout),
                expected,
                "batch={batch}"
            );
        };
        build("alpha");
        run("41 first alpha\n");
        assert!(build("alpha").contains("0 compiled"));
        std::fs::write(root.join("helper/NOTES.md"), "unread notes\n").unwrap();
        assert!(
            build("alpha").contains("0 compiled"),
            "notes invalidated compilation, batch={batch}"
        );
        std::fs::write(
            root.join("helper/src/nested.rs"),
            "pub fn value()->u32 {42}\n",
        )
        .unwrap();
        assert!(!build("alpha").contains("0 compiled"));
        run("42 first alpha\n");
        std::fs::write(root.join("helper/src/message.txt"), "second").unwrap();
        assert!(!build("alpha").contains("0 compiled"));
        run("42 second alpha\n");
        assert!(!build("beta").contains("0 compiled"));
        run("42 second beta\n");
        assert!(build("beta").contains("0 compiled"));
        // Discovering another include in an already-known module must refresh
        // its read set, even though the root source did not change.
        std::fs::write(
            root.join("helper/src/nested.rs"),
            "pub fn value()->u32 {include!(\"value.rs\")}\n",
        )
        .unwrap();
        std::fs::write(root.join("helper/src/value.rs"), "43\n").unwrap();
        build("beta");
        run("43 second beta\n");
        std::fs::write(root.join("helper/src/value.rs"), "44\n").unwrap();
        build("beta");
        run("44 second beta\n");
    }
}

#[test]
fn platform_dependencies_reach_target_and_host_compilation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for package in ["app", "platform"] {
        std::fs::create_dir_all(root.join(package).join("src")).unwrap();
    }
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"app\",\"platform\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("platform/Cargo.toml"),
        "[package]\nname=\"platform\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("platform/src/lib.rs"),
        "pub fn value()->u32 {42}\n",
    )
    .unwrap();
    std::fs::write(
        root.join("platform/rust-toolchain.toml"),
        "[toolchain]\nchannel = \"igel-test-dependency-toolchain\"\n",
    )
    .unwrap();
    // Target and host copies must both expose the correct compiler to probes.
    std::fs::write(
        root.join("platform/build.rs"),
        r#"fn main(){
        let out=std::process::Command::new(std::env::var_os("RUSTC").unwrap())
            .arg("--version").output().unwrap();
        assert!(out.status.success());
        assert!(String::from_utf8(out.stdout).unwrap().starts_with("rustc "));
    }"#,
    )
    .unwrap();
    std::fs::write(root.join("app/Cargo.toml"), "[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[target.'cfg(unix)'.dependencies]\nplatform={path=\"../platform\"}\n[target.'cfg(unix)'.build-dependencies]\nplatform={path=\"../platform\"}\n").unwrap();
    std::fs::write(root.join("app/build.rs"), "fn main(){assert_eq!(platform::value(),42);assert_eq!(std::env::var(\"CARGO_CFG_UNIX\").unwrap(),\"\");println!(\"cargo:rustc-env=PLATFORM_PROBE=passed\");}\n").unwrap();
    std::fs::write(root.join("app/src/main.rs"), "fn main(){assert_eq!(platform::value(),42);assert_eq!(env!(\"PLATFORM_PROBE\"),\"passed\");println!(\"platform dependency passed\");}\n").unwrap();
    for operation in ["check", "build", "build"] {
        let output = Command::new(env!("CARGO_BIN_EXE_igl"))
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .env_remove("RUSTUP_TOOLCHAIN")
            .args([operation, "-p", "app", "--compiler", "urc", "--offline"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if operation == "check" {
            continue;
        }
        let output = Command::new(root.join(".igel/target/debug/app"))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"platform dependency passed\n");
    }
}

#[test]
fn a_copy_of_a_package_knows_where_it_is() {
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        for copy in ["first", "second"] {
            let root = dir.path().join(copy);
            std::fs::create_dir_all(root.join("src")).unwrap();
            let manifest = "[package]\nname=\"app\"\nversion=\"0.1.0\"\nedition=\"2021\"\n";
            std::fs::write(root.join("Cargo.toml"), manifest).unwrap();
            let lib = "pub fn dir()->&'static str {env!(\"CARGO_MANIFEST_DIR\")}\n";
            std::fs::write(root.join("src/lib.rs"), lib).unwrap();
            let main = "fn main(){println!(\"in={}\",app::dir());}\n";
            std::fs::write(root.join("src/main.rs"), main).unwrap();
            let output = Command::new(env!("CARGO_BIN_EXE_igl"))
                .current_dir(&root)
                .env("IGEL_HOME", dir.path().join("home"))
                .env("IGEL_URC_BATCH", batch)
                .args(["run", "--compiler", "urc", "--offline"])
                .output()
                .unwrap();
            let stdout = String::from_utf8_lossy(&output.stdout);
            assert!(
                stdout.contains(&format!("{copy}\n")),
                "batch={batch}: {stdout}{}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
}

#[test]
fn urc_builds_and_runs_a_native_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for member in ["helper", "app"] {
        std::fs::create_dir_all(root.join(member).join("src")).unwrap();
    }
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"helper\",\"app\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/Cargo.toml"),
        "[package]\nname=\"native-helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn identity<T:Copy>(value:T)->T {value}\n",
    )
    .unwrap();
    std::fs::write(root.join("app/Cargo.toml"),"[package]\nname=\"native-app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nnative-helper={path=\"../helper\"}\n").unwrap();
    std::fs::write(
        root.join("app/src/main.rs"),
        r#"
        fn main() {
            if native_helper::identity(42_u64)!=42 {std::process::exit(7);}
            let wide = native_helper::identity(u128::MAX - 123);
            if wide / 97 * 97 + wide % 97 != wide {std::process::exit(8);}
            if std::time::Duration::from_secs(7).as_nanos() != 7_000_000_000 {std::process::exit(9);}
            let seconds = native_helper::identity(-61.25_f64);
            if seconds % 60.0 != -1.25 || seconds.max(0.0) != 0.0 {std::process::exit(10);}
            let seconds32 = native_helper::identity(61.25_f32);
            if seconds32 % 60.0 != 1.25 || seconds32.min(1.0) != 1.0 {std::process::exit(11);}
            if native_helper::identity(0x0123456789abcdef_u64).swap_bytes() != 0xefcdab8967452301 {std::process::exit(12);}
            if native_helper::identity(144.0_f64).sqrt() != 12.0 || native_helper::identity(2.0_f32).powi(-3) != 0.125 {std::process::exit(13);}
            if core::any::type_name::<u64>() != "u64" {std::process::exit(14);}
            println!("urc native workspace {}",native_helper::identity(42_u64));
        }
    "#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_igl"))
        .current_dir(root)
        .env("IGEL_HOME", root.join("home"))
        .args(["build", "--compiler", "urc", "--offline"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = Command::new(root.join(".igel/target/debug/native-app"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", output.status);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "urc native workspace 42\n"
    );
}

#[test]
fn urc_compiler_processes_receive_the_scheduler_thread_budget() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for package in ["helper", "consumer"] {
        std::fs::create_dir_all(root.join(package).join("src")).unwrap();
    }
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"helper\",\"consumer\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/Cargo.toml"),
        "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn identity<T>(x:T)->T {x}\n",
    )
    .unwrap();
    std::fs::write(root.join("consumer/Cargo.toml"), "[package]\nname=\"consumer\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
    std::fs::write(
        root.join("consumer/src/lib.rs"),
        "pub fn value()->u32 {helper::identity(42)}\n",
    )
    .unwrap();
    let shim = root.join("compiler");
    std::fs::write(
        &shim,
        r#"#!/bin/sh
for arg in "$@"; do
    case "$arg" in
        *.rs) printf '%s\n' "${RAYON_NUM_THREADS-unset}" >> "$URC_BUDGET_LOG"; break ;;
    esac
done
unset IGEL_URC
exec "$URC_EMBEDDED" __urc "$@"
"#,
    )
    .unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (setting, expected) in [("\"off\"", "1"), ("4", "4")] {
        std::fs::write(
            root.join("Igel.toml"),
            format!("[build]\nfrontend-threads={setting}\n"),
        )
        .unwrap();
        let log = root.join(format!("budget-{expected}.log"));
        let output = Command::new(env!("CARGO_BIN_EXE_igl"))
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .env("URC", &shim)
            .env("URC_EMBEDDED", env!("CARGO_BIN_EXE_igl"))
            .env("URC_BUDGET_LOG", &log)
            .env("RAYON_NUM_THREADS", "17")
            .args([
                "check",
                "--workspace",
                "--compiler",
                "urc",
                "--offline",
                "--rebuild-all",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let recorded = std::fs::read_to_string(&log).unwrap();
        assert_eq!(recorded.lines().count(), 2, "{recorded:?}");
        assert!(
            recorded.lines().all(|line| line == expected),
            "{recorded:?}"
        );
    }
}

#[test]
fn pipelined_failure_is_not_a_successful_workspace_check() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for package in ["producer", "consumer"] {
        std::fs::create_dir_all(root.join(package).join("src")).unwrap();
    }
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"producer\",\"consumer\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("producer/Cargo.toml"),
        "[package]\nname=\"producer\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("consumer/Cargo.toml"), "[package]\nname=\"consumer\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nproducer={path=\"../producer\"}\n").unwrap();
    std::fs::write(
        root.join("consumer/src/lib.rs"),
        "pub fn answer()->u32 {producer::value()}\n",
    )
    .unwrap();
    for batch in ["0", "1"] {
        let target = root.join(format!("target-{batch}"));
        let check = || {
            Command::new(env!("CARGO_BIN_EXE_igl"))
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .env_remove("RUSTC_WRAPPER")
                .env_remove("RUSTC_WORKSPACE_WRAPPER")
                .env_remove("URC")
                .args([
                    "check",
                    "--workspace",
                    "--compiler",
                    "urc",
                    "--offline",
                    "--target-dir",
                ])
                .arg(&target)
                .output()
                .unwrap()
        };
        let producer = root.join("producer/src/lib.rs");
        std::fs::write(&producer, "pub fn value()->u32 {false}\n").unwrap();
        for _ in 0..2 {
            let output = check();
            assert!(!output.status.success(), "a failed producer was accepted");
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains("E0308"), "{stderr}");
            if batch == "1" {
                assert!(stderr.contains("workspace checking failed"), "{stderr}");
                if let Ok(entries) = std::fs::read_dir(target.join("debug/deps")) {
                    assert!(
                        !entries.flatten().any(|entry| entry
                            .path()
                            .extension()
                            .is_some_and(|extension| extension == "rmeta")),
                        "provisional outputs survived failure"
                    );
                }
            }
        }
        std::fs::write(&producer, "pub fn value()->u32 {42}\n").unwrap();
        let output = check();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let cached = check();
        let stderr = String::from_utf8_lossy(&cached.stderr);
        assert!(cached.status.success(), "{stderr}");
        assert!(
            stderr.contains("0 compiled") && stderr.contains("2 cached"),
            "{stderr}"
        );
    }
}

#[test]
fn shared_workspace_check_restores_each_packages_generated_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"alpha\",\"beta\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    for name in ["alpha", "beta"] {
        let package = root.join(name);
        std::fs::create_dir_all(package.join("src")).unwrap();
        std::fs::write(
            package.join("Cargo.toml"),
            format!("[package]\nname=\"{name}\"\nversion=\"0.0.0\"\nedition=\"2021\"\n"),
        )
        .unwrap();
        std::fs::write(package.join("build.rs"),r#"
            fn main() {
                let name=std::env::var("CARGO_PKG_NAME").unwrap();
                std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("generated.rs"),
                    format!("pub const SIZE:usize={};",name.len())).unwrap();
                println!("cargo::rustc-env=PACKAGE_TAG={name}");
            }
        "#).unwrap();
        std::fs::write(
            package.join("src/lib.rs"),
            r#"
            include!(concat!(env!("OUT_DIR"),"/generated.rs"));
            pub fn check_generated(){let _:[();SIZE]=[();env!("PACKAGE_TAG").len()];}
        "#,
        )
        .unwrap();
    }
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_igl"))
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .env_remove("IGEL_URC_BATCH")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env_remove("URC")
            .args(["check", "--workspace", "--compiler", "urc", "--offline"])
            .output()
            .unwrap()
    };
    for _ in 0..2 {
        let output = check();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    // One package changes while the other's interfaces and script outputs are cached.
    std::fs::write(
        root.join("alpha/src/lib.rs"),
        r#"
        include!(concat!(env!("OUT_DIR"),"/generated.rs"));
        pub fn check_generated(){let _:[();SIZE]=[();env!("PACKAGE_TAG").len()];}
        pub fn changed()->u32 {42}
    "#,
    )
    .unwrap();
    let output = check();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cached = check();
    assert!(
        cached.status.success(),
        "{}",
        String::from_utf8_lossy(&cached.stderr)
    );
    assert!(String::from_utf8_lossy(&cached.stderr).contains("0 compiled"));
}

#[test]
fn shared_checks_can_share_a_target_and_relocate_cached_interfaces() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"leaf\",\"middle\",\"app\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    for name in ["leaf", "middle", "app"] {
        let package = root.join(name);
        std::fs::create_dir_all(package.join("src")).unwrap();
        let dependency = match name {
            "middle" => "[dependencies]\nleaf={path=\"../leaf\"}\n",
            "app" => "[dependencies]\nmiddle={path=\"../middle\"}\n",
            _ => "",
        };
        std::fs::write(
            package.join("Cargo.toml"),
            format!(
                "[package]\nname=\"{name}\"\nversion=\"0.0.0\"\nedition=\"2021\"\n{dependency}"
            ),
        )
        .unwrap();
        let source = match name {
            "leaf" => "mod nested; pub fn value()->u32 {nested::value()}\n",
            "middle" => "pub fn value()->u32 {leaf::value()}\n",
            _ => "pub fn value()->u32 {middle::value()}\n",
        };
        std::fs::write(package.join("src/lib.rs"), source).unwrap();
    }
    std::fs::write(
        root.join("leaf/src/nested.rs"),
        "pub fn value()->u32 {42}\n",
    )
    .unwrap();
    // The lib and bin share their package's build-script lock.
    std::fs::write(root.join("app/build.rs"), "fn main(){}\n").unwrap();
    std::fs::write(
        root.join("app/src/main.rs"),
        "fn main(){let _:u32=app::value();}\n",
    )
    .unwrap();
    let first = root.join("target-first");
    let command = |target: &std::path::Path| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_igl"));
        command
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .env("IGEL_URC_BATCH", "1")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env_remove("URC")
            .args([
                "check",
                "--workspace",
                "--compiler",
                "urc",
                "--offline",
                "--target-dir",
            ])
            .arg(target);
        command
    };
    let mut children: Vec<_> = (0..2)
        .map(|index| {
            let log = root.join(format!("concurrent-{index}.log"));
            let file = std::fs::File::create(&log).unwrap();
            let child = command(&first)
                .stdout(file.try_clone().unwrap())
                .stderr(file)
                .spawn()
                .unwrap();
            (child, log)
        })
        .collect();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if children
            .iter_mut()
            .all(|(child, _)| child.try_wait().unwrap().is_some())
        {
            break;
        }
        if std::time::Instant::now() >= deadline {
            for (child, _) in &mut children {
                let _ = child.kill();
                let _ = child.wait();
            }
            panic!("concurrent shared checks did not finish");
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    for (mut child, log) in children {
        assert!(
            child.wait().unwrap().success(),
            "{}",
            std::fs::read_to_string(log).unwrap()
        );
    }
    let second = root.join("target-second");
    let output = command(&second).output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(
        stderr.contains("0 compiled"),
        "cache restore recompiled: {stderr}"
    );
    std::fs::remove_dir_all(&first).unwrap();
    // Only the root changes. Its cached dependencies still name the removed
    // original target directory; the checker must use this build's snapshots.
    std::fs::write(
        root.join("app/src/lib.rs"),
        "pub fn value()->u32 {middle::value()+1}\n",
    )
    .unwrap();
    let output = command(&second).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cached = command(&second).output().unwrap();
    assert!(
        cached.status.success(),
        "{}",
        String::from_utf8_lossy(&cached.stderr)
    );
    assert!(String::from_utf8_lossy(&cached.stderr).contains("0 compiled"));
    std::fs::write(
        root.join("leaf/src/nested.rs"),
        "pub fn value()->u32 {false}\n",
    )
    .unwrap();
    let failed = command(&second).output().unwrap();
    assert!(
        !failed.status.success(),
        "a changed module was incorrectly cached"
    );
    assert!(String::from_utf8_lossy(&failed.stderr).contains("E0308"));
}

#[test]
fn repeated_source_roots_share_frontend_and_keep_binary_contexts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        r#"
        [package]
        name="shared-root"
        version="0.0.0"
        edition="2021"
        [[bin]]
        name="first"
        path="src/shared.rs"
        [[bin]]
        name="second"
        path="src/shared.rs"
    "#,
    )
    .unwrap();
    std::fs::write(
        root.join("src/shared.rs"),
        r#"fn main(){println!("{}:{}",env!("CARGO_CRATE_NAME"),module_path!());}"#,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_igl"))
        .current_dir(root)
        .env("IGEL_HOME", root.join("home"))
        .env("IGEL_URC_BATCH", "1")
        .env("IGEL_TIMINGS", "1")
        .env_remove("URC")
        .env_remove("RUSTC_WRAPPER")
        .env_remove("RUSTC_WORKSPACE_WRAPPER")
        .args(["build", "--compiler", "urc", "--offline"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("2 compiled"), "{stderr}");
    assert!(stderr.contains("workspace build"), "{stderr}");
    for name in ["first", "second"] {
        let output = Command::new(root.join(".igel/target/debug").join(name))
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            format!("{name}:{name}\n")
        );
    }
}

#[test]
fn repeated_library_sources_keep_each_producers_features_and_environment() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"first\",\"second\",\"app\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("shared.rs"),
        r#"
        #![cfg_attr(feature="independent-core",no_core)]
        #[cfg(feature="first")] pub fn value()->u32 {11}
        #[cfg(feature="second")] pub fn value()->u32 {31}
        pub fn producer()->&'static str {env!("CARGO_PKG_NAME")}
    "#,
    )
    .unwrap();
    for name in ["first", "second"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
        std::fs::write(root.join(name).join("Cargo.toml"),format!("[package]\nname=\"{name}\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[lib]\npath=\"../shared.rs\"\n[features]\ndefault=[\"{name}\"]\n{name}=[]\n")).unwrap();
    }
    std::fs::create_dir_all(root.join("app/src")).unwrap();
    std::fs::write(root.join("app/Cargo.toml"),"[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nfirst={path=\"../first\"}\nsecond={path=\"../second\"}\n").unwrap();
    std::fs::write(root.join("app/src/main.rs"),r#"fn main(){assert_eq!(first::value()+second::value(),42);println!("{}:{}",first::producer(),second::producer());}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_igl"))
        .current_dir(root)
        .env("IGEL_HOME", root.join("home"))
        .env("IGEL_TIMINGS", "1")
        .args(["build", "-p", "app", "--compiler", "urc", "--offline"])
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    assert!(stderr.contains("workspace build"), "{stderr}");
    let output = Command::new(root.join(".igel/target/debug/app"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"first:second\n");
}

#[test]
fn shared_native_builds_isolate_binary_exports_and_do_not_cache_failed_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"helper\",\"first\",\"second\",\"third\",\"macros\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    for name in ["helper", "first", "second", "third", "macros"] {
        std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        let dependency = if name == "macros" {
            "[lib]\nproc-macro=true\n"
        } else if name == "helper" {
            "[dependencies]\nmacros={path=\"../macros\"}\n"
        } else {
            "[dependencies]\nhelper={path=\"../helper\"}\n"
        };
        std::fs::write(
            root.join(name).join("Cargo.toml"),
            format!(
                "[package]\nname=\"{name}\"\nversion=\"0.0.0\"\nedition=\"2021\"\n{dependency}"
            ),
        )
        .unwrap();
    }
    std::fs::write(root.join("helper/src/lib.rs"), "pub fn value()->u32 {42}\n").unwrap();
    // Merely depending on a host macro must not grant target dependencies
    // access to sibling binaries. The third binary uses the default allocator.
    std::fs::write(root.join("macros/src/lib.rs"), "extern crate proc_macro;\n").unwrap();
    for (name, number) in [("first", 11), ("second", 22), ("third", 33)] {
        let (attribute, signature, tail) = if name == "first" {
            (
                "#![no_main]",
                "#[no_mangle] pub extern \"C\" fn main()->i32",
                "0",
            )
        } else {
            ("", "fn main()", "")
        };
        let allocator_attribute = if name == "third" {
            ""
        } else {
            "#[global_allocator]"
        };
        std::fs::write(root.join(name).join("src/main.rs"),format!(r#"
            {attribute}
            struct PerBinaryAllocator;
            unsafe impl core::alloc::GlobalAlloc for PerBinaryAllocator {{
                unsafe fn alloc(&self, layout:core::alloc::Layout)->*mut u8 {{
                    extern "C" {{fn malloc(size:usize)->*mut u8;}}
                    unsafe {{malloc(layout.size())}}
                }}
                unsafe fn dealloc(&self, pointer:*mut u8, _:core::alloc::Layout) {{
                    extern "C" {{fn free(pointer:*mut u8);}}
                    unsafe {{free(pointer);}}
                }}
            }}
            {allocator_attribute} static ALLOCATOR:PerBinaryAllocator=PerBinaryAllocator;
            #[no_mangle] pub extern "C" fn per_binary_export()->u32 {{{number}}}
            {signature} {{assert_eq!(per_binary_export(),{number});assert_eq!(helper::value(),42);let boxed=Box::new({number});assert_eq!(*boxed,{number});drop(boxed);println!("{{}}",env!("CARGO_PKG_NAME"));{tail}}}
        "#)).unwrap();
    }
    // A native link failure after the first binary was staged must not publish
    // either binary or any successful target-library cache entry.
    let second = root.join("second/src/main.rs");
    let good = std::fs::read_to_string(&second).unwrap();
    std::fs::write(
        &second,
        format!(
            "{good}\n#[link(name=\"urc_missing_native_peer\",kind=\"static\")] extern \"C\" {{}}\n"
        ),
    )
    .unwrap();
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_igl"))
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .args(["build", "--compiler", "urc", "--offline"])
            .output()
            .unwrap()
    };
    let failed = build();
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("urc_missing_native_peer"));
    for name in ["first", "second", "third"] {
        assert!(!root.join(".igel/target/debug").join(name).exists());
    }
    std::fs::write(&second, good).unwrap();
    let repaired = build();
    assert!(
        repaired.status.success(),
        "{}",
        String::from_utf8_lossy(&repaired.stderr)
    );
    assert!(
        String::from_utf8_lossy(&repaired.stderr).contains("2 cached"),
        "{}",
        String::from_utf8_lossy(&repaired.stderr)
    );
    for name in ["first", "second", "third"] {
        let output = Command::new(root.join(".igel/target/debug").join(name))
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), format!("{name}\n"));
    }
    let warm = build();
    assert!(
        warm.status.success(),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    assert!(
        String::from_utf8_lossy(&warm.stderr).contains("6 cached"),
        "{}",
        String::from_utf8_lossy(&warm.stderr)
    );
    let first = root.join("first/src/main.rs");
    let original_first = std::fs::read_to_string(&first).unwrap();
    std::fs::write(&first, format!("{original_first}\nfn undeclared_dependency() {{let _ = second::per_binary_export();}}\n")).unwrap();
    let isolated = build();
    assert!(
        !isolated.status.success(),
        "one binary could see an undeclared sibling crate"
    );
    std::fs::write(&first, original_first).unwrap();
    // Unused invalid producer bodies still need checking before publication.
    std::fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn value()->u32 {42}\npub fn unused()->u32 {false}\n",
    )
    .unwrap();
    let invalid = build();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("E0308"));
}

#[test]
fn shared_native_symbols_distinguish_two_versions_of_the_same_crate() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"app\"]\nexclude=[\"version1\",\"version2\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    for (path, version, value) in [("version1", "1.0.0", 17), ("version2", "2.0.0", 25)] {
        std::fs::create_dir_all(root.join(path).join("src")).unwrap();
        std::fs::write(
            root.join(path).join("Cargo.toml"),
            format!("[package]\nname=\"versioned\"\nversion=\"{version}\"\nedition=\"2021\"\n"),
        )
        .unwrap();
        std::fs::write(
            root.join(path).join("src/lib.rs"),
            format!("pub static VALUE:u32={value}; pub fn value()->u32 {{VALUE}}\n"),
        )
        .unwrap();
    }
    std::fs::create_dir_all(root.join("app/src")).unwrap();
    std::fs::write(root.join("app/Cargo.toml"),"[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\none={package=\"versioned\",path=\"../version1\"}\ntwo={package=\"versioned\",path=\"../version2\"}\n").unwrap();
    std::fs::write(root.join("app/src/main.rs"),"fn main(){assert_eq!(one::value(),17);assert_eq!(two::value(),25);assert_eq!(one::VALUE+two::VALUE,42);}\n").unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_igl"))
        .current_dir(root)
        .env("IGEL_HOME", root.join("home"))
        .args(["build", "--compiler", "urc", "--offline"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let output = Command::new(root.join(".igel/target/debug/app"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn metadata_isolated_across_backends_and_transitive_feature_variants() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    for name in ["app", "helper", "middle", "probe"] {
        std::fs::create_dir_all(root.join(name).join("src")).unwrap();
    }
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers=[\"app\",\"helper\",\"middle\",\"probe\"]\nresolver=\"2\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/Cargo.toml"),
        "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[features]\nextra=[]\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn value()->u32{if cfg!(feature=\"extra\"){43}else{42}}\n",
    )
    .unwrap();
    std::fs::write(root.join("middle/Cargo.toml"),"[package]\nname=\"middle\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
    std::fs::write(
        root.join("middle/src/lib.rs"),
        "pub fn value()->u32{helper::value()}\n",
    )
    .unwrap();
    std::fs::write(root.join("probe/Cargo.toml"),"[package]\nname=\"probe\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[lib]\nproc-macro=true\n[dependencies]\nmiddle={path=\"../middle\"}\nhelper={path=\"../helper\"}\n[features]\nextra=[\"helper/extra\"]\n").unwrap();
    std::fs::write(root.join("probe/src/lib.rs"),"extern crate proc_macro;\n#[proc_macro] pub fn number(_:proc_macro::TokenStream)->proc_macro::TokenStream{format!(\"{}\",middle::value()).parse().unwrap()}\n").unwrap();
    std::fs::write(root.join("app/Cargo.toml"),"[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nprobe={path=\"../probe\"}\nmiddle={path=\"../middle\"}\nhelper={path=\"../helper\"}\n[features]\nextra=[\"probe/extra\",\"helper/extra\"]\n").unwrap();
    std::fs::write(root.join("app/src/main.rs"),"fn main(){let expected=if cfg!(feature=\"extra\"){43}else{42};assert_eq!(probe::number!(),expected);assert_eq!(middle::value(),expected);}\n").unwrap();
    let command = |compiler: &str, extra: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_igl"));
        command
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .args(["build", "-p", "app", "--offline", "--compiler", compiler]);
        if extra {
            command.args(["--features", "extra"]);
        }
        command
    };
    for compiler in ["rustc", "urc"] {
        for extra in [false, true, false] {
            let built = command(compiler, extra).output().unwrap();
            assert!(
                built.status.success(),
                "{compiler} extra={extra}: {}",
                String::from_utf8_lossy(&built.stderr)
            );
            let ran = Command::new(root.join(".igel/target/debug/app"))
                .output()
                .unwrap();
            assert!(
                ran.status.success(),
                "{compiler}: {}",
                String::from_utf8_lossy(&ran.stderr)
            );
        }
    }
    let first = command("rustc", true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let second = command("urc", false).output().unwrap();
    let first = first.wait_with_output().unwrap();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let metadata: Vec<_> = std::fs::read_dir(root.join(".igel/target/debug/deps"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("libmiddle-")
                && p.extension().is_some_and(|s| s == "rmeta")
        })
        .collect();
    assert!(
        metadata
            .iter()
            .any(|p| std::fs::read(p).unwrap().starts_with(b"URC_META\n"))
    );
    assert!(
        metadata
            .iter()
            .any(|p| !std::fs::read(p).unwrap().starts_with(b"URC_META\n"))
    );
}

#[test]
fn urc_test_runner_handles_units_integrations_docs_and_failures() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(root.join("Cargo.toml"), "[package]\nname=\"harness-probe\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[features]\nfail=[]\n[workspace]\n").unwrap();
    std::fs::write(
        root.join("build.rs"),
        r#"fn main(){
            let out=std::process::Command::new(std::env::var_os("RUSTC").unwrap())
                .arg("--version").output().unwrap();
            assert!(out.status.success());
            assert!(String::from_utf8(out.stdout).unwrap().starts_with("rustc "));
            println!("cargo:rustc-env=HARNESS_BUILD_VALUE=42");
        }"#,
    )
    .unwrap();
    std::fs::write(
        root.join("src/lib.rs"),
        r#"
/// ```
/// assert_eq!(harness_probe::value(),42);
/// ```
/// ```compile_fail
/// let invalid: u32 = "not an integer";
/// ```
pub fn value()->u32 { env!("HARNESS_BUILD_VALUE").parse().unwrap() }
#[cfg(test)] mod tests {
    #[test] fn pass(){assert_eq!(super::value(),42);}
    #[test] #[should_panic(expected="expected marker")] fn expected(){panic!("expected marker");}
    #[test] #[ignore] fn ignored(){}
    #[cfg(feature="fail")] #[test] fn reports_failure(){assert_eq!(super::value(),0);}
}
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("tests/integration.rs"),
        "#[test] fn external_library(){assert_eq!(harness_probe::value(),42);}\n",
    )
    .unwrap();
    let invoke = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_igl"))
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .args(["test", "--compiler", "urc", "--offline", "--cached=false"])
            .args(extra)
            .output()
            .unwrap()
    };
    let output = invoke(&["--", "--nocapture"]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    assert!(text.contains("tests::pass"), "{text}");
    assert!(text.contains("external_library"), "{text}");
    assert!(text.contains("doc-tests"), "{text}");
    assert!(text.contains("5 passed"), "{text}");
    let output = invoke(&["--lib", "--", "--ignored"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = invoke(&["--features", "fail", "--no-doc"]);
    assert_eq!(
        output.status.code(),
        Some(101),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = invoke(&["--features", "fail", "--no-doc", "--failed"]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(101), "{text}");
    assert!(text.contains("reports_failure"), "{text}");
    let output = invoke(&[
        "--features",
        "fail",
        "--lib",
        "--",
        "--skip",
        "reports_failure",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn urc_test_targets_that_do_not_compile_leave_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for directory in ["src", "tests"] {
        std::fs::create_dir_all(root.join(directory)).unwrap();
    }
    let write = |path: &str, text: &str| std::fs::write(root.join(path), text).unwrap();
    write(
        "Cargo.toml",
        "[package]\nname=\"partly\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[workspace]\n",
    );
    write(
        "src/lib.rs",
        "pub fn value()->u32{42}\n#[test] fn inside(){assert_eq!(value(),42);}\n",
    );
    write(
        "tests/good.rs",
        "#[test] fn outside(){assert_eq!(partly::value(),42);}\n",
    );
    for (broken, code) in [
        ("mod missing;\n", "E0583"),
        ("#[test] fn t(){let _:u8=\"\";}\n", "E0308"),
    ] {
        write("tests/broken.rs", broken);
        let output = Command::new(env!("CARGO_BIN_EXE_igl"))
            .current_dir(root)
            .env("IGEL_HOME", root.join("home"))
            .args(["test", "--compiler", "urc", "--offline", "--cached=false"])
            .args(["--no-doc", "--no-fail-fast", "--", "--nocapture"])
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!output.status.success(), "{text}");
        assert!(text.contains("test inside ... ok"), "{text}");
        assert!(text.contains("test outside ... ok"), "{text}");
        assert_eq!(text.matches(&format!("error[{code}]")).count(), 1, "{text}");
    }
}

#[test]
fn boxed_once_callbacks_build_run_and_cache_across_crates() {
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for member in ["helper", "app"] {
            std::fs::create_dir_all(root.join(member).join("src")).unwrap();
        }
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=[\"helper\",\"app\"]\nresolver=\"2\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("helper/Cargo.toml"),
            "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("app/Cargo.toml"), "[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
        let source = |offset| {
            format!(
                "pub fn task(n:u32)->Box<dyn FnOnce()->u32>{{let owned=Box::new(n);Box::new(move || {{let n=*owned;drop(owned);n+{offset}}})}}\n"
            )
        };
        std::fs::write(root.join("helper/src/lib.rs"), source(1)).unwrap();
        std::fs::write(
            root.join("app/src/main.rs"),
            "fn main(){let task=helper::task(41);println!(\"{}\",task());}\n",
        )
        .unwrap();
        let build = || {
            let output = Command::new(env!("CARGO_BIN_EXE_igl"))
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .args(["build", "--compiler", "urc", "--offline"])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "batch={batch}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stderr).into_owned()
        };
        let run = |expected: &str| {
            let output = Command::new(root.join(".igel/target/debug/app"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "batch={batch}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, expected.as_bytes(), "batch={batch}");
        };
        build();
        run("42\n");
        assert!(build().contains("0 compiled"), "batch={batch}");
        std::fs::write(root.join("helper/src/lib.rs"), source(2)).unwrap();
        assert!(!build().contains("0 compiled"), "batch={batch}");
        run("43\n");
    }
}

#[test]
fn precise_literals_and_promoted_tables_survive_dependency_caching() {
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for member in ["helper", "app"] {
            std::fs::create_dir_all(root.join(member).join("src")).unwrap();
        }
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=[\"helper\",\"app\"]\nresolver=\"2\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("helper/Cargo.toml"),
            "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("app/Cargo.toml"), "[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
        let source = |literal: &str| {
            format!(
                "pub fn value()->f32{{{literal}f32}} pub fn table()->&'static[f64]{{&[1.25,-0.0,1.25+2.5]}} pub fn words()->impl Iterator<Item=&'static str>{{[\"true\",\"false\"].iter().copied()}} #[derive(Clone,Copy)] #[repr(u16)] pub enum Mode{{First=7,Last=13}} impl Mode{{pub fn variants()->&'static[Self]{{&[Self::First,Self::Last]}}}}\n"
            )
        };
        std::fs::write(
            root.join("helper/src/lib.rs"),
            source("1.0000000596046447753906250000000000000000000000000001"),
        )
        .unwrap();
        std::fs::write(root.join("app/src/main.rs"), "fn main(){let mut words=helper::words();let modes=helper::Mode::variants();std::hint::black_box([0x5555555555555555u64;1024]);assert_eq!(words.next(),Some(\"true\"));assert_eq!(words.next(),Some(\"false\"));assert_eq!(modes[0] as u16,7);assert_eq!(modes[1] as u16,13);let table=helper::table();assert_eq!(table[0],1.25f64);assert_eq!(table[1].to_bits(),0x8000000000000000);assert_eq!(table[2],3.75f64);println!(\"{}\",helper::value().to_bits());}\n").unwrap();
        let build = || {
            let output = Command::new(env!("CARGO_BIN_EXE_igl"))
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .args(["build", "--compiler", "urc", "--offline"])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "batch={batch}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8_lossy(&output.stderr).into_owned()
        };
        let run = |expected: &str| {
            let output = Command::new(root.join(".igel/target/debug/app"))
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "batch={batch}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(output.stdout, expected.as_bytes(), "batch={batch}");
        };
        build();
        run("1065353217\n");
        assert!(build().contains("0 compiled"), "batch={batch}");
        std::fs::write(
            root.join("helper/src/lib.rs"),
            source("1.000000059604644775390625"),
        )
        .unwrap();
        assert!(!build().contains("0 compiled"), "batch={batch}");
        run("1065353216\n");
    }
}

#[test]
fn native_colored_output_respects_terminals_environment_and_overrides() {
    use std::fs::File;
    use std::process::Stdio;
    use std::time::Duration;

    // Use the workspace's locked dependency sources with path manifests so
    // this test remains offline even with a completely private Igel cache.
    let metadata = Command::new("cargo")
        .args([
            "metadata",
            "--offline",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"))
        .arg("--filter-platform")
        .arg(format!("{}-apple-darwin", std::env::consts::ARCH))
        .output()
        .unwrap();
    assert!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    let source = |name: &str| {
        let package = metadata["packages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|package| package["name"].as_str() == Some(name))
            .unwrap();
        std::path::Path::new(package["manifest_path"].as_str().unwrap())
            .parent()
            .unwrap()
            .join("src/lib.rs")
    };
    let colored_source = source("colored");
    let lazy_source = source("lazy_static");
    let pty = terminal::Pty::open().unwrap();
    assert!(pty.path.exists());
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        for dependency in ["colored", "lazy_static"] {
            std::fs::create_dir_all(root.join("vendor").join(dependency)).unwrap();
        }
        std::fs::write(root.join("Cargo.toml"), "[package]\nname=\"terminal-color-probe\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\ncolored={path=\"vendor/colored\"}\n").unwrap();
        std::fs::write(root.join("vendor/colored/Cargo.toml"), format!(
            "[package]\nname=\"colored\"\nversion=\"2.2.0\"\nedition=\"2021\"\n[lib]\npath={colored_source:?}\n[dependencies]\nlazy_static={{path=\"../lazy_static\"}}\n[features]\nno-color=[]\n"
        )).unwrap();
        std::fs::write(root.join("vendor/lazy_static/Cargo.toml"), format!(
            "[package]\nname=\"lazy_static\"\nversion=\"1.5.0\"\n[lib]\npath={lazy_source:?}\n[features]\nspin_no_std=[]\n"
        )).unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            r#"
use colored::Colorize;
fn main() {
    let args: Vec<_> = std::env::args().collect();
    match args[2].as_str() {
        "always" => colored::control::set_override(true),
        "never" => colored::control::set_override(false),
        _ => {}
    }
    std::fs::write(&args[1], format!("{}", "native colors".green())).unwrap();
}
"#,
        )
        .unwrap();
        for release in [false, true] {
            let log = root.join("build.log");
            let mut build = Command::new(env!("CARGO_BIN_EXE_igl"));
            build
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .args(["build", "--compiler", "urc", "--offline"])
                .stdout(File::create(&log).unwrap())
                .stderr(File::options().append(true).open(&log).unwrap());
            if release {
                build.arg("--release");
            }
            assert!(
                terminal::status(&mut build, Duration::from_secs(90))
                    .unwrap()
                    .success(),
                "{}",
                std::fs::read_to_string(&log).unwrap()
            );
            let exe = root
                .join(".igel/target")
                .join(if release { "release" } else { "debug" })
                .join("terminal-color-probe");
            for (tty, no_color, clicolor, force, override_color, expected) in [
                (true, false, None, None, "auto", true),
                (false, false, None, None, "auto", false),
                (true, true, None, None, "auto", false),
                (true, false, Some("0"), None, "auto", false),
                (false, false, None, Some("1"), "auto", true),
                (false, false, None, None, "always", true),
                (true, false, None, None, "never", false),
            ] {
                let report = root.join("color-report");
                let mut command = Command::new(&exe);
                command
                    .arg(&report)
                    .arg(override_color)
                    .env("TERM", "xterm-256color")
                    .env_remove("NO_COLOR")
                    .env_remove("CLICOLOR")
                    .env_remove("CLICOLOR_FORCE")
                    .stdin(Stdio::null())
                    .stderr(Stdio::null());
                if no_color {
                    command.env("NO_COLOR", "1");
                }
                if let Some(value) = clicolor {
                    command.env("CLICOLOR", value);
                }
                if let Some(value) = force {
                    command.env("CLICOLOR_FORCE", value);
                }
                command.stdout(if tty {
                    Stdio::from(pty.slave.try_clone().unwrap())
                } else {
                    Stdio::piped()
                });
                assert!(
                    terminal::status(&mut command, Duration::from_secs(10))
                        .unwrap()
                        .success()
                );
                let text = std::fs::read_to_string(report).unwrap();
                assert!(text.contains("native colors"));
                assert_eq!(
                    text.contains("\x1b["),
                    expected,
                    "batch={batch}, release={release}, tty={tty}, NO_COLOR={no_color}, CLICOLOR={clicolor:?}, force={force:?}, override={override_color}: {text:?}"
                );
            }
        }
    }
}

#[test]
fn native_clap_help_keeps_literal_iterators_and_enum_tables_alive() {
    use std::fs::File;
    use std::time::Duration;

    let metadata = Command::new("cargo")
        .args([
            "metadata",
            "--offline",
            "--format-version",
            "1",
            "--manifest-path",
        ])
        .arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml"))
        .arg("--filter-platform")
        .arg(format!("{}-apple-darwin", std::env::consts::ARCH))
        .output()
        .unwrap();
    assert!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("src")).unwrap();
        // Compile the actual locked sources. Only path manifests and the
        // focused std/help/usage/string feature set are supplied by the test.
        for name in ["clap_builder", "clap_lex", "anstyle"] {
            let package = metadata["packages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|package| package["name"].as_str() == Some(name))
                .unwrap();
            let source = std::path::Path::new(package["manifest_path"].as_str().unwrap())
                .parent()
                .unwrap()
                .join("src/lib.rs");
            let path = root.join("vendor").join(name);
            std::fs::create_dir_all(&path).unwrap();
            let mut manifest = format!(
                "[package]\nname={name:?}\nversion={}\nedition={}\n[lib]\npath={source:?}\n",
                package["version"], package["edition"]
            );
            if name == "clap_builder" {
                manifest.push_str("[dependencies]\nanstyle={path=\"../anstyle\"}\nclap_lex={path=\"../clap_lex\"}\n[features]\ndefault=[\"std\",\"help\",\"usage\",\"string\"]\nstd=[]\nhelp=[]\nusage=[]\nstring=[]\n");
            } else {
                manifest.push_str("[features]\ndefault=[\"std\"]\nstd=[]\n");
            }
            std::fs::write(path.join("Cargo.toml"), manifest).unwrap();
        }
        std::fs::write(root.join("Cargo.toml"), "[package]\nname=\"clap-help-probe\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nclap_builder={path=\"vendor/clap_builder\"}\n").unwrap();
        std::fs::write(root.join("src/main.rs"), r#"
#[derive(Clone)] enum Mode { Auto, Always, Never }
impl clap_builder::ValueEnum for Mode {
    fn value_variants<'a>() -> &'a [Self] { &[Self::Auto, Self::Always, Self::Never] }
    fn to_possible_value(&self) -> Option<clap_builder::builder::PossibleValue> {
        Some(clap_builder::builder::PossibleValue::new(match self {
            Self::Auto => "auto", Self::Always => "always", Self::Never => "never"
        }))
    }
}
fn main() {
    let mut command = clap_builder::Command::new("probe")
        .arg(clap_builder::Arg::new("mode").long("mode").value_parser(clap_builder::value_parser!(Mode)))
        .arg(clap_builder::Arg::new("boolean").long("boolean").value_parser(clap_builder::value_parser!(bool)))
        .arg(clap_builder::Arg::new("float").long("float").value_parser(clap_builder::value_parser!(f32)));
    for _ in 0..4 {
        let text = command.render_help().to_string();
        assert!(text.contains("auto, always, never"));
        assert!(text.contains("true, false"));
    }
    println!("clap values ok");
}
"#).unwrap();
        for release in [false, true] {
            let log = root.join("build.log");
            let mut build = Command::new(env!("CARGO_BIN_EXE_igl"));
            build
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .args(["build", "--compiler", "urc", "--offline"])
                .stdout(File::create(&log).unwrap())
                .stderr(File::options().append(true).open(&log).unwrap());
            if release {
                build.arg("--release");
            }
            assert!(
                terminal::status(&mut build, Duration::from_secs(90))
                    .unwrap()
                    .success(),
                "{}",
                std::fs::read_to_string(log).unwrap()
            );
            let exe = root
                .join(".igel/target")
                .join(if release { "release" } else { "debug" })
                .join("clap-help-probe");
            let stdout = root.join("stdout");
            let stderr = root.join("stderr");
            let mut run = Command::new(exe);
            run.env("NO_COLOR", "1")
                .stdout(File::create(&stdout).unwrap())
                .stderr(File::create(&stderr).unwrap());
            assert!(
                terminal::status(&mut run, Duration::from_secs(15))
                    .unwrap()
                    .success(),
                "{}",
                std::fs::read_to_string(stderr).unwrap()
            );
            assert_eq!(std::fs::read_to_string(stdout).unwrap(), "clap values ok\n");
        }
    }
}

#[test]
fn thread_local_cleanup_survives_dependency_caching() {
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["helper", "app"] {
            std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        }
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=[\"helper\",\"app\"]\nresolver=\"2\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("helper/Cargo.toml"),
            "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("app/Cargo.toml"), "[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
        let source = |value: u32| {
            format!(
                r#"
use std::sync::atomic::{{AtomicUsize,Ordering}};
static DROPS:AtomicUsize=AtomicUsize::new(0);
struct Guard;
impl Drop for Guard{{fn drop(&mut self){{DROPS.fetch_add(1,Ordering::SeqCst);}}}}
std::thread_local!{{static VALUE:std::cell::Cell<u32>=std::cell::Cell::new(0);static OWNER:Guard=Guard;}}
pub fn enter()->u32{{assert_eq!(VALUE.get(),0);VALUE.set({value});OWNER.with(|_|());VALUE.get()}}
pub fn drops()->usize{{DROPS.load(Ordering::SeqCst)}}
"#
            )
        };
        std::fs::write(root.join("helper/src/lib.rs"), source(42)).unwrap();
        std::fs::write(root.join("app/src/main.rs"), r#"
fn main(){let mut ids=Vec::new();let mut value=0;for n in 1..=8{let h=std::thread::spawn(||(std::thread::current().id(),helper::enter()));let expected=h.thread().id();let (id,v)=h.join().unwrap();assert_eq!(id,expected);assert!(!ids.contains(&id));ids.push(id);value=v;assert_eq!(helper::drops(),n);}println!("TLS {value}");}
"#).unwrap();
        for release in [false, true] {
            std::fs::write(root.join("helper/src/lib.rs"), source(42)).unwrap();
            let build = || {
                let mut command = Command::new(env!("CARGO_BIN_EXE_igl"));
                command
                    .current_dir(root)
                    .env("IGEL_HOME", root.join("home"))
                    .env("IGEL_URC_BATCH", batch)
                    .args(["build", "--compiler", "urc", "--offline"]);
                if release {
                    command.arg("--release");
                }
                let log = root.join("build.log");
                command
                    .stdout(std::fs::File::create(&log).unwrap())
                    .stderr(std::fs::File::options().append(true).open(&log).unwrap());
                let status =
                    terminal::status(&mut command, std::time::Duration::from_secs(90)).unwrap();
                let output = std::fs::read_to_string(&log).unwrap();
                assert!(
                    status.success(),
                    "batch={batch}, release={release}: {output}"
                );
                output
            };
            let run = |expected: &str| {
                let exe = root
                    .join(".igel/target")
                    .join(if release { "release" } else { "debug" })
                    .join("app");
                let stdout = root.join("stdout");
                let stderr = root.join("stderr");
                let mut command = Command::new(exe);
                command
                    .stdout(std::fs::File::create(&stdout).unwrap())
                    .stderr(std::fs::File::create(&stderr).unwrap());
                assert!(
                    terminal::status(&mut command, std::time::Duration::from_secs(20))
                        .unwrap()
                        .success(),
                    "{}",
                    std::fs::read_to_string(stderr).unwrap()
                );
                assert_eq!(std::fs::read_to_string(stdout).unwrap(), expected);
            };
            build();
            run("TLS 42\n");
            assert!(build().contains("0 compiled"));
            run("TLS 42\n");
            std::fs::write(root.join("helper/src/lib.rs"), source(43)).unwrap();
            assert!(!build().contains("0 compiled"));
            run("TLS 43\n");
        }
    }
}

#[test]
fn io_error_payloads_survive_dependency_caching() {
    for batch in ["1", "0"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for name in ["helper", "app"] {
            std::fs::create_dir_all(root.join(name).join("src")).unwrap();
        }
        std::fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers=[\"helper\",\"app\"]\nresolver=\"2\"\n",
        )
        .unwrap();
        std::fs::write(
            root.join("helper/Cargo.toml"),
            "[package]\nname=\"helper\"\nversion=\"0.0.0\"\nedition=\"2021\"\n",
        )
        .unwrap();
        std::fs::write(root.join("app/Cargo.toml"), "[package]\nname=\"app\"\nversion=\"0.0.0\"\nedition=\"2021\"\n[dependencies]\nhelper={path=\"../helper\"}\n").unwrap();
        let helper = |value: u32| {
            format!(
                r#"
#[derive(Debug)]pub struct Failure(pub u32);
impl std::fmt::Display for Failure{{fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{{write!(f,"failure {{}}",self.0)}}}}
impl std::error::Error for Failure{{}}
pub fn error()->std::io::Error{{std::io::Error::new(std::io::ErrorKind::InvalidData,Failure({value}))}}
"#
            )
        };
        std::fs::write(root.join("app/src/main.rs"),r#"
fn main(){let error=helper::error();assert_eq!(error.kind(),std::io::ErrorKind::InvalidData);assert!(error.get_ref().unwrap().is::<helper::Failure>());let value=error.downcast::<helper::Failure>().unwrap();println!("IO {}",value.0);}
"#).unwrap();
        for release in [false, true] {
            std::fs::write(root.join("helper/src/lib.rs"), helper(42)).unwrap();
            let build = || {
                let mut command = Command::new(env!("CARGO_BIN_EXE_igl"));
                command
                    .current_dir(root)
                    .env("IGEL_HOME", root.join("home"))
                    .env("IGEL_URC_BATCH", batch)
                    .args(["build", "--compiler", "urc", "--offline"]);
                if release {
                    command.arg("--release");
                }
                let log = root.join("build.log");
                command
                    .stdout(std::fs::File::create(&log).unwrap())
                    .stderr(std::fs::File::options().append(true).open(&log).unwrap());
                let status =
                    terminal::status(&mut command, std::time::Duration::from_secs(90)).unwrap();
                let output = std::fs::read_to_string(&log).unwrap();
                assert!(
                    status.success(),
                    "batch={batch} release={release}: {output}"
                );
                output
            };
            let run = |expected: &str| {
                let exe = root
                    .join(".igel/target")
                    .join(if release { "release" } else { "debug" })
                    .join("app");
                let stdout = root.join("stdout");
                let stderr = root.join("stderr");
                let mut command = Command::new(exe);
                command
                    .stdout(std::fs::File::create(&stdout).unwrap())
                    .stderr(std::fs::File::create(&stderr).unwrap());
                assert!(
                    terminal::status(&mut command, std::time::Duration::from_secs(20))
                        .unwrap()
                        .success(),
                    "{}",
                    std::fs::read_to_string(&stderr).unwrap()
                );
                assert_eq!(std::fs::read_to_string(stdout).unwrap(), expected);
                assert!(std::fs::read_to_string(stderr).unwrap().is_empty());
            };
            build();
            run("IO 42\n");
            assert!(build().contains("0 compiled"));
            run("IO 42\n");
            std::fs::write(root.join("helper/src/lib.rs"), helper(43)).unwrap();
            assert!(!build().contains("0 compiled"));
            run("IO 43\n");
        }
    }
}

#[test]
fn abort_profile_keeps_build_dependencies_compatible_with_host_unwinding() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::create_dir_all(root.join("helper/src")).unwrap();

    std::fs::write(
        root.join("Cargo.toml"),
        r#"
[package]
name = "host-panic-profile"
version = "0.0.0"
edition = "2021"

[build-dependencies]
helper = { path = "helper" }

[profile.release]
panic = "abort"
"#,
    )
    .unwrap();
    std::fs::write(
        root.join("helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("helper/src/lib.rs"),
        "pub fn message() -> &'static str { \"host tool ran\" }",
    )
    .unwrap();
    std::fs::write(
        root.join("build.rs"),
        "fn main() { println!(\"cargo::rustc-env=HOST_RESULT={}\", helper::message()); }",
    )
    .unwrap();
    std::fs::write(
        root.join("src/main.rs"),
        "fn main() { println!(\"{}\", env!(\"HOST_RESULT\")); }",
    )
    .unwrap();

    let result = Command::new(env!("CARGO_BIN_EXE_igl"))
        .current_dir(root)
        .env("IGEL_HOME", root.join("home"))
        .args(["run", "--release", "--compiler", "urc", "--offline"])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&result.stdout), "host tool ran\n");
}

#[test]
fn binaries_can_use_libraries_that_also_emit_native_artifacts() {
    for batch in ["0", "1"] {
        let project = tempfile::tempdir().unwrap();
        let root = project.path();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(
            root.join("Cargo.toml"),
            r#"[package]
name = "app"
version = "0.0.0"
edition = "2021"
[lib]
name = "mixed"
crate-type = ["rlib", "cdylib", "staticlib"]
"#,
        )
        .unwrap();
        std::fs::write(root.join("src/lib.rs"), "pub fn number() -> u8 { 42 }").unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            r#"fn main() { println!("{}", mixed::number()); }"#,
        )
        .unwrap();

        for _ in 0..2 {
            let run = Command::new(env!("CARGO_BIN_EXE_igl"))
                .current_dir(root)
                .env("IGEL_HOME", root.join("home"))
                .env("IGEL_URC_BATCH", batch)
                .args(["run", "--compiler", "urc", "--offline"])
                .output()
                .unwrap();
            assert!(
                run.status.success(),
                "batch={batch}: {}",
                String::from_utf8_lossy(&run.stderr)
            );
            assert_eq!(run.stdout, b"42\n");
        }

        let dependencies = root.join(".igel/target/debug/deps");
        for extension in ["a", "dylib", "rlib", "rmeta"] {
            assert!(
                std::fs::read_dir(&dependencies).unwrap().any(|entry| {
                    let name = entry.unwrap().file_name();
                    let name = name.to_string_lossy();
                    name.starts_with("libmixed-") && name.ends_with(&format!(".{extension}"))
                }),
                "batch={batch}: missing {extension}"
            );
        }
    }
}
