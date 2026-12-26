fn main() {
    if std::env::var("AIRHAND_UPDATE_TOKEN").is_ok_and(|token| !token.trim().is_empty()) {
        panic!(
            "AIRHAND_UPDATE_TOKEN cannot be embedded in a client build; use a public release repository"
        );
    }

    let ios_defaults =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".cargo/ios-build-defaults.json");
    println!("cargo:rerun-if-changed={}", ios_defaults.display());
    let mut ios_values = std::collections::BTreeMap::<String, String>::new();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") && ios_defaults.is_file() {
        let data = std::fs::read(&ios_defaults).expect("read generated iOS build defaults");
        ios_values = serde_json::from_slice(&data).expect("parse generated iOS build defaults");
        for key in [
            "AIRHAND_SERVER",
            "AIRHAND_SERVER_FP",
            "AIRHAND_SERVERS",
            "AIRHAND_SCANDROP_URL",
            "AIRHAND_AUTH_URL",
            "AIRHAND_LOCK_SERVERS",
            "AIRHAND_UPDATE_REPO",
        ] {
            if let Some(value) = ios_values.get(key) {
                assert!(
                    !value.chars().any(|c| c.is_control()),
                    "invalid iOS build default"
                );
                println!("cargo:rustc-env={key}={value}");
            }
        }
    }
    let build_setting = |key: &str| {
        std::env::var(key)
            .ok()
            .filter(|value| !value.is_empty())
            .or_else(|| ios_values.get(key).cloned())
            .unwrap_or_default()
    };
    let lock_servers = build_setting("AIRHAND_LOCK_SERVERS");
    if matches!(
        lock_servers.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    ) {
        let server = build_setting("AIRHAND_SERVER");
        assert!(
            !server.trim().is_empty()
                && !server
                    .chars()
                    .any(|character| character.is_whitespace() || character.is_control()),
            "locked builds require a relay server address"
        );

        let fingerprint = build_setting("AIRHAND_SERVER_FP");
        let mut fingerprint_digits = 0;
        let fingerprint_valid = fingerprint.chars().all(|character| {
            if character.is_ascii_hexdigit() {
                fingerprint_digits += 1;
                true
            } else {
                character == ':' || character.is_ascii_whitespace()
            }
        });
        assert!(
            fingerprint_valid && fingerprint_digits == 64,
            "locked builds require a 64-digit relay certificate fingerprint"
        );

        let auth_url = build_setting("AIRHAND_AUTH_URL");
        let auth_entries: Vec<&str> = auth_url
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let auth_valid = !auth_entries.is_empty()
            && auth_entries.iter().all(|entry| {
                entry.strip_prefix("https://").is_some_and(|rest| {
                    let authority = rest.split('/').next().unwrap_or_default();
                    !authority.is_empty()
                        && !authority.contains('@')
                        && !entry.chars().any(|character| {
                            character.is_whitespace()
                                || character.is_control()
                                || matches!(character, '?' | '#' | '\\')
                        })
                })
            });
        assert!(
            auth_valid,
            "locked builds require one or more HTTPS account service URLs"
        );
    }
    println!("cargo:rerun-if-env-changed=AIRHAND_UPDATE_REPO");
    println!("cargo:rerun-if-env-changed=AIRHAND_SERVER");
    println!("cargo:rerun-if-env-changed=AIRHAND_SERVER_FP");
    println!("cargo:rerun-if-env-changed=AIRHAND_SERVERS");
    println!("cargo:rerun-if-env-changed=AIRHAND_SCANDROP_URL");
    println!("cargo:rerun-if-env-changed=AIRHAND_AUTH_URL");
    println!("cargo:rerun-if-env-changed=AIRHAND_LOCK_SERVERS");
    // Media Foundation 延迟加载：Windows N/KN 版（未装媒体功能包）没有 mfplat.dll，
    // 延迟加载后程序仍能启动，并自动回退到软件编码。
    let target = std::env::var("TARGET").unwrap_or_default();
    if target.contains("windows-msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:mfplat.dll");
        // 链接参数对这个包的所有目标生效：没有用到 Media Foundation 的（airhand.exe 的单元测试程序）链接器会报
        // LNK4199（没有来自 mfplat.dll 的导入，忽略 /DELAYLOAD）。本来就是无事可做，不算问题
        println!("cargo:rustc-link-arg=/IGNORE:4199");
        println!("cargo:rustc-link-lib=delayimp");
    }
    let mic = "src/host/mic";
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("macos") => {
            let launch = "src/launch_macos.m";
            println!("cargo:rerun-if-changed={launch}");
            let unlock = "src/host/unlock_macos.m";
            println!("cargo:rerun-if-changed={unlock}");
            cc::Build::new()
                .flag("-fobjc-arc")
                .file(launch)
                .file(unlock)
                .compile("airhand_launch");
            println!("cargo:rerun-if-changed={mic}/pcm.h");
            println!("cargo:rerun-if-changed={mic}/tap.m");
            cc::Build::new()
                .std("gnu11")
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .file(format!("{mic}/tap.m"))
                .compile("airhand_mic");
            // 补屏的虚拟显示器（见 src/host/virtual_display/mac.rs）
            let vd = "src/host/virtual_display/mac.m";
            println!("cargo:rerun-if-changed={vd}");
            cc::Build::new()
                .std("gnu11")
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .file(vd)
                .compile("airhand_vd");
            // 防窥模式盖在本机显示器上的黑窗口（见 src/host/virtual_display/curtain.rs）
            let curtain = "src/host/virtual_display/curtain.m";
            println!("cargo:rerun-if-changed={curtain}");
            cc::Build::new()
                .std("gnu11")
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .file(curtain)
                .compile("airhand_curtain");
            awdl_helper();
            for framework in [
                "AppKit",
                "AVFAudio",
                "CoreAudio",
                "CoreGraphics",
                "ApplicationServices",
                "Foundation",
            ] {
                println!("cargo:rustc-link-lib=framework={framework}");
            }
        }
        Ok("linux") => {
            println!("cargo:rerun-if-changed={mic}/pcm.h");
            println!("cargo:rerun-if-changed={mic}/pipewire.c");
            let pw = pkg_config::Config::new()
                .cargo_metadata(false)
                .atleast_version("0.3.49")
                .probe("libpipewire-0.3")
                .expect("install libpipewire-0.3-dev to build the virtual microphone");
            cc::Build::new()
                .std("gnu11")
                .includes(pw.include_paths)
                .file(format!("{mic}/pipewire.c"))
                .compile("airhand_mic");
            // The archive that references PipeWire must precede it in the ELF linker's input.
            for path in pw.link_paths {
                println!("cargo:rustc-link-search=native={}", path.display());
            }
            for lib in pw.libs {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        _ => {}
    }
    tauri_build::build()
}

/// macOS：远程控制时暂停 AWDL 的助手（src/awdl/helper.c）是一个单独的可执行文件，由 launchd 以 root 身份运行。
/// 编译到 OUT_DIR 里，再整个放进 Airhand 的可执行文件（`include_bytes!`）：安装时由管理员权限的脚本写到
/// /Library/PrivilegedHelperTools（见 src/awdl/helper.rs），不经过普通用户写得了的临时文件。
/// 编译器和目标架构（交叉编译 Intel 版时是 x86_64）由 cc 按 `--target` 定；连接器给 Apple 芯片的可执行文件自动签上 ad-hoc 签名
fn awdl_helper() {
    let src = "src/awdl/helper.c";
    println!("cargo:rerun-if-changed={src}");
    let out =
        std::path::PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("airhand-awdl");
    let compiler = cc::Build::new()
        .std("gnu11")
        .opt_level(2)
        .debug(false)
        .warnings(true)
        .get_compiler();
    let status = compiler
        .to_command()
        .arg(src)
        .arg("-o")
        .arg(&out)
        // 不要调试信息、本地符号：只是一个很小的守护进程
        .args(["-Wl,-dead_strip", "-Wl,-S", "-Wl,-x"])
        .status()
        .expect("run the C compiler for the AWDL helper");
    assert!(status.success(), "compiling {src} failed");
}
