fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    if matches!(os.as_str(), "macos" | "ios") {
        println!("cargo:rerun-if-changed=native/ubiquity.h");
        println!("cargo:rerun-if-changed=native/inspector.h");
        println!("cargo:rerun-if-changed=native/preview.h");
        println!("cargo:rerun-if-changed=native/markup.h");
    }
    if os == "windows" {
        let dir = "../../packaging/windows";
        println!("cargo:rerun-if-changed={dir}/Tap2V.rc");
        println!("cargo:rerun-if-changed={dir}/Tap2V.ico");
        embed_resource::compile_for(
            format!("{dir}/Tap2V.rc"),
            ["tap2v"],
            embed_resource::ParamsIncludeDirs([dir]),
        )
        .manifest_required()
        .expect("Tap2V Windows resources");
    }
    if os == "ios" {
        if std::env::var("CARGO_CFG_TARGET_ABI").as_deref() == Ok("sim") {
            println!("cargo:rerun-if-env-changed=TAP2V_SIM_ENTITLEMENTS");
            if let Ok(dir) = std::env::var("TAP2V_SIM_ENTITLEMENTS") {
                for (section, file) in [
                    ("__entitlements", "simulated.xcent"),
                    ("__ents_der", "simulated.xcent.der"),
                ] {
                    println!("cargo:rerun-if-changed={dir}/{file}");
                    println!(
                        "cargo:rustc-link-arg-bin=tap2v=-Wl,-sectcreate,__TEXT,{section},{dir}/{file}"
                    );
                }
            }
        }
        let file = "native/ios.m";
        println!("cargo:rerun-if-changed={file}");
        println!("cargo:rerun-if-changed=native/providers.h");
        let mut build = cc::Build::new();
        build
            .file(file)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-Wno-deprecated-declarations")
            .compile("tap_ios");
        println!("cargo:rustc-link-arg-bin=tap2v=-ltap_ios");
        // Rust omits the compiler runtime that implements Objective-C @available.
        // Ask the same Clang instance for the selected device/simulator archive.
        let runtime = build
            .get_compiler()
            .to_command()
            .arg("-print-libgcc-file-name")
            .output()
            .expect("locate Apple compiler runtime");
        assert!(
            runtime.status.success(),
            "could not locate Apple compiler runtime"
        );
        println!(
            "cargo:rustc-link-arg-bin=tap2v={}",
            String::from_utf8(runtime.stdout).unwrap().trim()
        );
        for framework in [
            "Foundation",
            "UIKit",
            "UniformTypeIdentifiers",
            "ImageIO",
            "CoreGraphics",
            "QuartzCore",
        ] {
            println!("cargo:rustc-link-arg-bin=tap2v=-Wl,-framework,{framework}");
        }
    }
    if os == "macos" {
        let file = if std::env::var_os("CARGO_FEATURE_QA").is_some() {
            println!("cargo:rerun-if-changed=native/macos.m");
            "../../scripts/mac-consumer.m"
        } else {
            "native/macos.m"
        };
        let out = std::env::var("OUT_DIR").unwrap();
        let arch = if std::env::var("CARGO_CFG_TARGET_ARCH").unwrap() == "aarch64" {
            "arm64"
        } else {
            "x86_64"
        };
        let script = "../../scripts/compile-intents.sh";
        println!("cargo:rerun-if-changed={script}");
        println!("cargo:rerun-if-changed=../../packaging/macos/Intents.swift");
        assert!(
            std::process::Command::new("bash")
                .args([script, &out, arch])
                .status()
                .unwrap()
                .success()
        );
        let sdk = std::process::Command::new("xcrun")
            .args(["--sdk", "macosx", "--show-sdk-path"])
            .output()
            .unwrap();
        println!(
            "cargo:rustc-link-search=native={}/usr/lib/swift",
            String::from_utf8(sdk.stdout).unwrap().trim()
        );
        println!("cargo:rustc-link-arg-bin=tap2v={out}/Intents.o");
        if std::env::var_os("CARGO_FEATURE_QA").is_some() {
            let test = "../../scripts/mac-input.m";
            println!("cargo:rerun-if-changed={test}");
            cc::Build::new()
                .file(test)
                .flag("-fobjc-arc")
                .flag("-fblocks")
                .compile("tv_input_qa");
            println!("cargo:rustc-link-arg-bin=tap2v=-ltv_input_qa");
        }
        println!("cargo:rerun-if-changed=native/writing.h");
        println!("cargo:rustc-link-arg-bin=tap2v=-ltap_mac");
        println!("cargo:rerun-if-changed={file}");
        let mut native = cc::Build::new();
        native
            .file(file)
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .flag("-Wno-deprecated-declarations")
            .flag("-Wno-unused-parameter")
            .compile("tap_mac");
        if std::env::var_os("CARGO_FEATURE_QA").is_some() {
            let result = native
                .get_compiler()
                .to_command()
                .args([
                    "-DTV_STANDALONE_RECEIVER",
                    file,
                    "-framework",
                    "AppKit",
                    "-o",
                ])
                .arg(std::path::Path::new(&out).join("tap2v-appkit-reader"))
                .status()
                .expect("build the separate AppKit test destination");
            assert!(
                result.success(),
                "could not compile the AppKit test destination"
            );
        }
        // The target-specific Accessibility APIs need @available checks.
        // Rust's release link can omit Clang's platform-version helper.
        let runtime = native
            .get_compiler()
            .to_command()
            .arg("-print-libgcc-file-name")
            .output()
            .expect("locate macOS compiler runtime");
        assert!(
            runtime.status.success(),
            "cannot locate macOS compiler runtime"
        );
        println!(
            "cargo:rustc-link-arg-bin=tap2v={}",
            String::from_utf8(runtime.stdout).unwrap().trim()
        );
        for framework in [
            "AppKit",
            "AVFAudio",
            "AppIntents",
            "Intents",
            "Carbon",
            "ServiceManagement",
            "ApplicationServices",
            "ImageIO",
            "QuartzCore",
            "Security",
            "UniformTypeIdentifiers",
        ] {
            println!("cargo:rustc-link-arg-bin=tap2v=-Wl,-framework,{framework}");
        }
    }
}
