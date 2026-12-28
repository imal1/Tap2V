#!/usr/bin/env python3
"""Check the actual signed distributions on the macOS cross-build host."""
import argparse
import json
import os
from pathlib import Path
import re
import plistlib
import struct
import subprocess as sp
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"


def output(*args):
    return sp.check_output(args, text=True, stderr=sp.STDOUT).strip()


def verify(test, label):
    print(f"test {label} ... {'ok' if test else 'FAILED'}", flush=True)
    if not test:
        raise ValueError(label)


def signed_claims(bundle):
    raw = sp.check_output(["codesign", "-d", "--entitlements", "-", "--xml", bundle],
                          stderr=sp.DEVNULL).strip()
    return plistlib.loads(raw) if raw else {}


def check_claims(bundle, label, *, group=None, cloud=False):
    from apple_profiles import GROUPS, SERVICES, CONTAINERS, documents
    claims = signed_claims(bundle)
    if group is not None:
        verify(claims.get(GROUPS) == [group], label + "_signed_application_group")
    keys = [*CONTAINERS, SERVICES]
    actual = {k: claims[k] for k in keys if k in claims}
    required = plistlib.loads((ROOT / "packaging/macos/Cloud.entitlements").read_bytes())
    expected = required if cloud else {}
    verify(actual == expected and documents(claims) == expected, label + "_signed_cloud_scope")
    return claims


def portable_paths(data):
    """Check both native UTF-8 locations and wide Windows string literals."""
    home = Path.home()
    cargo = Path(os.environ.get("CARGO_HOME") or home / ".cargo").absolute()
    for path in (home, cargo, ROOT):
        for prefix in (path, path.resolve()):
            if prefix == prefix.parent:
                continue
            for codec in ("utf-8", "utf-16le"):
                if (str(prefix) + os.sep).encode(codec) in data:
                    return False
    # Also catch binaries from another builder's normal cargo registry.
    return not re.search(rb"/(?:Users|home)/[^/\0]{1,255}/\.cargo/(?:registry|git)/", data)


def aligned_loads(lib):
    # zipalign only checks the APK offset. The ELF's PT_LOAD segments must
    # also be independently mappable on an Android 16 KiB page kernel.
    if len(lib) < 64 or lib[:6] != b"\x7fELF\x02\x01":
        return False
    start, = struct.unpack_from("<Q", lib, 32)
    stride, count = struct.unpack_from("<HH", lib, 54)
    if stride < 56 or start < 64 or start + count * stride > len(lib):
        return False
    found = False
    for i in range(count):
        kind, _, offset, address, _, length, memory, align = struct.unpack_from(
            "<II6Q", lib, start + i * stride)
        if kind == 1:
            found = True
            if (length > memory or offset + length > len(lib) or align < 16384
                    or align & (align - 1) or offset % align != address % align):
                return False
    return found


def apple(bundle, binary, cpu):
    output("codesign", "--verify", "--deep", "--strict", bundle)
    verify(output("xcrun", "lipo", "-archs", binary) == cpu,
           f"{bundle.relative_to(DIST)}_signature_and_architecture")
    verify(portable_paths(binary.read_bytes()), f"{bundle.relative_to(DIST)}_no_local_build_paths")
    base = bundle / "Contents" if (bundle / "Contents").is_dir() else bundle
    info = plistlib.loads((base / "Info.plist").read_bytes())
    build = {}
    for line in output("xcrun", "vtool", "-show-build", binary).splitlines():
        fields = line.split()
        if len(fields) == 2 and fields[0] in {"platform", "minos", "sdk"}:
            build[fields[0]] = fields[1]
    mac = base != bundle
    expected = "MACOS" if mac else {"iPhoneOS": "IOS", "iPhoneSimulator": "IOSSIMULATOR"}[
        info["CFBundleSupportedPlatforms"][0]]
    minimum = info["LSMinimumSystemVersion" if mac else "MinimumOSVersion"]
    verify(build["platform"] == expected and build["minos"] == minimum,
           f"{bundle.relative_to(DIST)}_deployment_target_matches_Info")
    if mac and tuple(map(int, build["sdk"].split(".")[:2])) >= (27, 3):
        imports = output("xcrun", "nm", "-m", "-u", binary)
        verify(all("weak external _" + name in imports for name in
                   ("kAXTrustedCheckOptionTargetBundleIdentifier", "kAXTrustedCheckTargetAllApplications")),
               f"macOS_{cpu}_granular_Accessibility_is_weak_linked")
    if bundle.suffix == ".app":
        verify(info["CFBundleURLTypes"][0]["CFBundleURLSchemes"] == ["tap2v"],
               f"{bundle.parent.name}_url_registration")
    return info


def unpack_apple(app, archive, executables, launch=False, background=False):
    # The ZIP can have the right bytes and still lose the executable bit.
    with tempfile.TemporaryDirectory(prefix="tap2v-package-") as dest:
        output("ditto", "-x", "-k", app.parent / archive, dest)
        restored = Path(dest) / ("Payload" if archive.endswith(".ipa") else "") / app.name
        output("codesign", "--verify", "--deep", "--strict", restored)
        verify(all(os.access(restored / exe, os.X_OK) and
                   (restored / exe).read_bytes() == (app / exe).read_bytes()
                   for exe in executables), f"{app.parent.name}_extracted_signature_and_permissions")
        if launch:
            for flag, marker in (("--mac-smoke", "private pasteboard smoke passed"),
                                 ("--smoke-ui", "Tap2V panel ready")):
                hidden = background and flag == "--smoke-ui"
                command = [restored / executables[0], flag]
                if hidden:
                    command.append("--background")
                result = sp.run(command, text=True, capture_output=True,
                                timeout=60)
                if result.returncode:
                    # Only the isolated smoke modes run here. Preserve the failing
                    # check instead of losing the captured output to CalledProcessError.
                    raise RuntimeError(f"{app.parent.name} {flag} exited {result.returncode}\n"
                                       f"{result.stdout[-1500:]}\n{result.stderr[-1500:]}")
                verify(marker in result.stdout + result.stderr,
                       f"{app.parent.name}_extracted_{flag[2:].replace('-', '_')}")
                if hidden:
                    verify("test background_panel_stays_hidden ... ok" in result.stdout,
                           f"{app.parent.name}_extracted_background")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run-macos", action="store_true",
                        help="Launch both extracted Mac applications with disposable profiles")
    parser.add_argument("--background", action="store_true",
                        help="Check hidden startup without presenting the Mac panels")
    args = parser.parse_args()
    if args.background and not args.run_macos:
        parser.error("--background needs --run-macos")
    for cpu in ("arm64", "x86_64"):
        app = DIST / f"macos-{cpu}" / "Tap2V.app"
        contents = app / "Contents"
        info = apple(app, contents / "MacOS/Tap2V", cpu)
        check_claims(app, f"macOS_{cpu}", cloud=(contents / "embedded.provisionprofile").is_file())
        unpack_apple(app, f"Tap2V-{cpu}.zip", ["Contents/MacOS/Tap2V"], launch=args.run_macos,
                     background=args.background)
        verify(info["LSUIElement"] and info["CFBundleIdentifier"] == "app.tap2v.mac",
               f"macOS_{cpu}_menu_bar_application")
        actions = json.loads((contents / "Resources/Metadata.appintents/extract.actionsdata").read_text())
        verify({"PauseHistory", "ResumeHistory"} <= actions["actions"].keys(),
               f"macOS_{cpu}_shortcuts_metadata")

    for kind, platform in [("device", "iPhoneOS"), ("simulator", "iPhoneSimulator")]:
        app = DIST / f"ios-{kind}-arm64" / "Tap2V.app"
        info = apple(app, app / "Tap2V", "arm64")
        archive = ("Tap2V-simulator.zip" if kind == "simulator" else "Tap2V.ipa"
                   if (app / "embedded.mobileprovision").is_file() else "Tap2V-unprovisioned.ipa")
        unpack_apple(app, archive, ["Tap2V", "PlugIns/Share.appex/Share", "PlugIns/Keyboard.appex/Keyboard"])
        group = info["Tap2VGroup"]
        from apple_profiles import SERVICES, TEAM, ios_entitlements
        provisioned = (app / "embedded.mobileprovision").is_file()
        team = None
        for product in ("Tap2V", "Share", "Keyboard"):
            bundle = app if product == "Tap2V" else app / "PlugIns" / (product + ".appex")
            profile = bundle / "embedded.mobileprovision"
            label = f"iOS_{kind}_{product}"
            verify(provisioned == profile.is_file() and (kind == "device" or not provisioned),
                   label + "_provisioning_consistent")
            desired = None
            if provisioned:
                payload = plistlib.loads(sp.check_output(["security", "cms", "-D", "-i", profile]))
                identifier = plistlib.loads((bundle / "Info.plist").read_bytes())["CFBundleIdentifier"]
                desired = ios_entitlements(payload, identifier, group, product == "Tap2V", team)
                team = desired[TEAM]
            claims = check_claims(bundle, label, group=group, cloud=bool(desired and SERVICES in desired))
            if desired:
                verify(all(claims.get(k) == v for k, v in desired.items()), label + "_profile_grants")
        for name, point in [("Share", "com.apple.share-services"), ("Keyboard", "com.apple.keyboard-service")]:
            extension = app / "PlugIns" / (name + ".appex")
            ext = apple(extension, extension / name, "arm64")
            verify(info["CFBundleSupportedPlatforms"] == ext["CFBundleSupportedPlatforms"] == [platform]
                   and group == ext["Tap2VGroup"] and ext["NSExtension"]["NSExtensionPointIdentifier"] == point,
                   f"iOS_{kind}_{name}_configuration")
            if name == "Keyboard":
                verify(ext["NSExtension"]["NSExtensionAttributes"]["RequestsOpenAccess"] is False,
                       f"iOS_{kind}_keyboard_limited_access")

    win = DIST / "windows-x86_64/Tap2V"
    binary = win / "Tap2V.exe"
    trusted = [] if os.environ.get("TAP2V_WIN_PFX") else ["-CAfile", ROOT / "target/windows-dev.crt"]
    output(os.environ.get("OSSLSIGNCODE", "osslsigncode"), "verify", *trusted, "-in", binary)
    exe = binary.read_bytes()
    verify(portable_paths(exe), "Windows_x64_no_local_build_paths")
    pe = struct.unpack_from("<I", exe, 0x3c)[0]
    verify(exe[pe:pe + 6] == b"PE\0\0\x64\x86" and list(win.iterdir()) == [binary],
           "Windows_x64_signature_single_executable_without_Wine_runtime")

    sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
    tools = sdk / "build-tools" / os.environ.get("ANDROID_BUILD_TOOLS", "36.0.0")
    apk = DIST / "android-arm64-v8a/Tap2V.apk"
    output(tools / "apksigner", "verify", apk)
    output(tools / "zipalign", "-c", "-P", "16", "4", apk)
    manifest = output(tools / "aapt2", "dump", "badging", apk)
    with zipfile.ZipFile(apk) as package:
        libs = [p for p in package.namelist() if p.endswith(".so")]
        lib = package.read("lib/arm64-v8a/libtap2v.so")
        verify(portable_paths(lib) and portable_paths(package.read("classes.dex")),
               "Android_arm64_no_local_build_paths")
        verify(libs == ["lib/arm64-v8a/libtap2v.so"] and lib[:5] == b"\x7fELF\x02"
               and struct.unpack_from("<H", lib, 18)[0] == 183, "Android_arm64_signature_and_alignment")
        verify(aligned_loads(lib), "Android_arm64_16k_elf_load_segments")
    verify("package: name='app.tap2v'" in manifest and "application-debuggable" not in manifest,
           "Android_release_identity_and_debugging_disabled")
    print("Package checks complete")


if __name__ == "__main__":
    main()
