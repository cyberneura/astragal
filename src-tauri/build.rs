use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    emit_build_time();

    // The version written to panic.log (`crash_log.rs`). The source of truth for the version is
    // tauri.conf.json; the version in Cargo.toml is not bumped
    println!("cargo:rerun-if-changed=tauri.conf.json");
    println!("cargo:rustc-env=ASTRAGAL_VERSION={}", app_version());

    // Called by `objc_exception.rs` and `notify.rs`. The target is decided by what is being built, not by the
    // environment the build script runs in (a universal build builds aarch64 and x86_64 separately)
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rerun-if-changed=src/macos/exception_guard.m");
        println!("cargo:rerun-if-changed=src/macos/notification.m");
        cc::Build::new()
            .file("src/macos/exception_guard.m")
            .file("src/macos/notification.m")
            .flag("-fobjc-exceptions")
            .compile("astragal_macos");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
    tauri_build::build()
}

/// Embeds the time of the build as `ASTRAGAL_BUILT_AT` (seconds since 1970, UTC) for the About window
/// (CYBERNEURA-DEV-1458). It is a number, not a formatted string, so that the window can show it in the time zone
/// of the machine it runs on: releases are built by GitHub Actions in UTC.
fn emit_build_time() {
    /// 9999-12-31 23:59:59 UTC. A later time does not fit the four-digit year the window shows, and far later
    /// ones make the page's `Date` / `Intl` throw.
    const LATEST_SHOWABLE: u64 = 253_402_300_799;
    // The convention of reproducible builds: when it is set, it stands for the time of the build.
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    let built_at = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        // A value the window cannot show is ignored, as an unparsable one is: the clock is used instead.
        .filter(|&value| value <= LATEST_SHOWABLE)
        .unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs())
        });
    println!("cargo:rustc-env=ASTRAGAL_BUILT_AT={built_at}");
    // tauri-build only emits rerun-if-changed for its config files, so a build that only changed the sources would
    // keep an old time. Watching a path that never exists runs this script on every release build. Development
    // builds leave it out so that they are not recompiled every time; their time can be old.
    if std::env::var("PROFILE").is_ok_and(|profile| profile == "release") {
        println!("cargo:rerun-if-changed=rerun-on-every-release-build");
    }
}

// The top-level "version" of tauri.conf.json (read without adding a JSON parser to build-dependencies)
fn app_version() -> String {
    let config = std::fs::read_to_string("tauri.conf.json").expect("tauri.conf.json is readable");
    config
        .lines()
        .find_map(|line| {
            let value = line.trim().strip_prefix("\"version\":")?.trim();
            Some(value.trim_end_matches(',').trim_matches('"').to_string())
        })
        .expect("tauri.conf.json has a version")
}
