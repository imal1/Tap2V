#!/usr/bin/env python3
"""Launch, layout, keyboard and share checks on dedicated iOS simulators."""
import argparse
import base64
import plistlib
import re
import struct
from datetime import datetime
import hashlib
import json
from pathlib import Path
import shutil
import sqlite3
import subprocess as sp
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
APP = "app.tap2v"
GROUP = "group.app.tap2v.shared"
PHONE = "iPhone-17"
LAYOUT_DEVICES = (PHONE, "iPhone-SE-3rd-generation", "iPad-Pro-11-inch-M5-12GB")


def se_grid_bounds(rgb):
    """Check the English demo at the SE's 375 by 667 points, rendered at 2x."""
    if len(rgb) != 750 * 1334 * 3:
        return False, False

    def ink(x, y):
        # Light text on the dark grid. The blue selection stays below this red threshold.
        return rgb[3 * (750 * y + x)] > 130

    # The five labels after All should be complete, including the last 'Colors'.
    # Count contiguous words rather than depending on the exact glyph antialiasing.
    words = []
    for x in range(125, 588):
        if sum(ink(x, y) for y in range(182, 221)) < 2:
            continue
        if not words or x - words[-1][1] > 12:
            words.append([x, x])
        words[-1][1] = x
    tabs_fit = len(words) == 5 and words[-1][1] - words[-1][0] >= 60 and words[-1][1] < 585

    def visible(top, bottom):
        return any(sum(ink(x, y) for x in range(35, 343)) > 4 for y in range(top, bottom))

    # The fourth line and the metadata are separated by a gutter. A clipped
    # fifth line used to occupy the top half of that gutter.
    preview_fits = visible(410, 445) and not visible(450, 485) and visible(493, 530)
    return tabs_fit, preview_fits


def main():
    args = argparse.ArgumentParser()
    args.add_argument("--simulator", required=True)
    mode = args.add_mutually_exclusive_group()
    mode.add_argument("--native", action="store_true",
                      help="Use the QA simulator app to test a private named pasteboard")
    mode.add_argument("--link", action="store_true",
                      help="After the normal suite, check selection by installed app URL")
    mode.add_argument("--keyboard", action="store_true",
                      help="After the normal suite, enable and test Tap2V's keyboard on this disposable simulator")
    mode.add_argument("--pinyin", action="store_true",
                      help="Add and exercise Apple's Simplified Chinese keyboard on this disposable simulator")
    mode.add_argument("--layout", action="store_true",
                      help="Check demo layouts on an isolated small phone or tablet using ffmpeg")
    args.add_argument("--reports", type=Path, default=ROOT / "target/reports")
    a = args.parse_args()
    sim = a.simulator
    devices = json.loads(sp.check_output(["xcrun", "simctl", "list", "devices", "-j"]))["devices"]
    allowed = LAYOUT_DEVICES if a.layout else (PHONE,)
    device = next((d for group in devices.values() for d in group if d["udid"] == sim
                   and d["state"] == "Booted" and d["name"].startswith("Tap2V-QA-")
                   and d["deviceTypeIdentifier"].split(".")[-1] in allowed), None)
    if device is None:
        raise SystemExit("Use a booted dedicated Tap2V-QA-... simulator of type " + ", ".join(allowed))

    def control(cmd, *params):
        return sp.check_output(["xcrun", "simctl", cmd, sim, *params], text=True, timeout=90).strip()

    def launch(*params):
        status = sp.check_output(["xcrun", "simctl", "launch", "--terminate-running-process",
                                  sim, APP, *params], text=True, timeout=90).strip()
        match = re.fullmatch(re.escape(APP) + r": (\d+)", status)
        if not match:
            raise RuntimeError("Simulator launch did not return the app PID")
        return match[1]

    def check(ok, name):
        print(f"test {name} ... {'ok' if ok else 'FAILED'}", flush=True)
        if not ok:
            raise RuntimeError(name)

    a.reports.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(prefix=datetime.now().strftime("iphone-%Y%m%d-%H%M%S-"),
                                dir=a.reports.resolve()))
    print(out, flush=True)
    app = ROOT / ("dist/ios-simulator-qa-arm64/Tap2V.app" if a.native
                  else "dist/ios-simulator-arm64/Tap2V.app")
    control("install", app)
    installed = Path(control("get_app_container", APP, "app"))
    for binary in ("Tap2V", "PlugIns/Share.appex/Share", "PlugIns/Keyboard.appex/Keyboard"):
        check(hashlib.sha256((installed / binary).read_bytes()).digest() ==
              hashlib.sha256((app / binary).read_bytes()).digest(),
              f"installed_{Path(binary).name}_matches_{'qa' if a.native else 'release'}")
    info = plistlib.loads((installed / "PlugIns/Keyboard.appex/Info.plist").read_bytes())
    check(info["NSExtension"]["NSExtensionAttributes"]["RequestsOpenAccess"] is False,
          "keyboard_does_not_request_full_access")
    group = Path(control("get_app_container", APP, GROUP))
    check(group.is_absolute() and group.is_dir(), "app_group_container")
    if a.layout:
        if not shutil.which("ffmpeg"):
            raise SystemExit("Install ffmpeg to read screenshot pixels")
        check(not set(group.rglob("tap2v.sqlite3")), "layout_requires_unused_app_group")
    if a.native:
        result = Path(control("get_app_container", APP, "data")) / "tmp/qa-ios-native.json"
        result.unlink(missing_ok=True)
        launch("--smoke-ui")
        for _ in range(150):
            if result.is_file():
                break
            time.sleep(0.1)
        check(result.is_file(), "isolated_clipboard_suite_completed")
        tests = json.loads(result.read_text())
        for name in ("private_named_board", "multiple_item_roundtrip", "multiple_file_urls_in_order",
                     "stale_generation_rejected",
                     "foreground_shared_history", "second_item_concealed_blocked"):
            check(name in tests, name)
        return
    store = group / "Tap2V/tap2v.sqlite3"
    if not a.layout:
        launch()
        for _ in range(80):
            if store.is_file():
                break
            time.sleep(0.1)
        check(store.is_file(), "app_opens_group_database")

    def snapshot():
        conn = sqlite3.connect(store.as_uri() + "?mode=ro", uri=True)
        try:
            return [(s, name, json.loads(item)["text"]) for s, name, item in
                    conn.execute("SELECT seq,id,meta FROM records WHERE kind=1")]
        finally:
            conn.close()

    start = 0 if a.layout else max((r[0] for r in snapshot()), default=0)
    if a.keyboard:
        check({"tap2v-test-ia-193", "Tap2V-share-confirm-测试"} <= {v for _, _, v in snapshot()},
              "keyboard_has_fixtures_from_share_and_editor_tests")
    project = ROOT / "target/ios-probe"
    shutil.copytree(ROOT / "scripts/ios-smoke", project, dirs_exist_ok=True)
    if a.layout:
        config = project / "project.yml"
        config.write_text(config.read_text().replace('TARGETED_DEVICE_FAMILY: "1"', 'TARGETED_DEVICE_FAMILY: "1,2"'))
    if a.link:
        items = sorted(snapshot(), reverse=True)[:6]
        check(len(items) == 6 and items[5][2] == "tap2v-test-ia-193"
              and items[0][2] == "https://example.org/tap2v-share"
              and all(re.fullmatch("[0-9a-fA-F]{32}", row[1]) for row in items),
              "link_has_fixtures_from_share_and_editor_tests")
        template = project / "Tap2VLinkTests.swift"
        template.write_text(template.read_text().replace("__TAP2V_NEWEST__", items[0][1])
                            .replace("__TAP2V_OLDER__", items[5][1]))
    sp.run(["xcodegen", "generate"], cwd=project, check=True)
    results = out / "Tests.xcresult"
    suite_id = "Tap2VKeyboardTests/testKeyboardExtension" if a.keyboard else "Tap2VTests"
    if a.layout:
        suite_id = "Tap2VLayoutTests"
    if a.pinyin:
        suite_id = "Tap2VKeyboardTests/testPinyin"
    if a.link:
        suite_id = "Tap2VLinkTests"
    derived = ROOT / "target/ios-probe-derived"
    target = ["-project", project / "Tap2VProbe.xcodeproj", "-scheme", "Tap2VProbe",
              "-destination", f"platform=iOS Simulator,id={sim}", "-derivedDataPath", derived]
    action = "test"
    if a.keyboard:
        # Build and verify the synthetic editor before changing the simulator's
        # keyboard settings. This also isolates install errors from IME errors.
        sp.run(["xcodebuild", "build-for-testing", *target], check=True, timeout=240)
        editor = derived / "Build/Products/Debug-iphonesimulator/Tap2VProbe.app"
        control("install", editor)
        host = Path(control("get_app_container", "app.tap2v.probe", "app"))
        binaries = [editor / "Tap2VProbe", *editor.glob("*.debug.dylib")]
        check(all(hashlib.sha256(f.read_bytes()).digest()
                  == hashlib.sha256((host / f.name).read_bytes()).digest() for f in binaries),
              "keyboard_host_installed_before_settings")
        action = "test-without-building"
    proc = sp.run(["xcodebuild", action, *target, "-parallel-testing-enabled", "NO",
                   "-resultBundlePath", results, "-test-timeouts-enabled", "YES",
                   "-collect-test-diagnostics", "never", f"-only-testing:Tap2VTests/{suite_id}",
                   "-default-test-execution-time-allowance", "60",
                   "-maximum-test-execution-time-allowance", "90"], timeout=510)
    if results.exists():
        sp.run(["xcrun", "xcresulttool", "export", "attachments", "--path", results, "--output-path",
                out / "frames"], check=True)
    cases = {}
    if results.exists():
        suite = json.loads(sp.check_output(["xcrun", "xcresulttool", "get", "test-results", "tests",
                                            "--path", results]))
        nodes = list(suite["testNodes"])
        while nodes:
            node = nodes.pop()
            if node.get("nodeType") == "Test Case":
                cases[node["name"]] = node["result"]
            nodes.extend(node.get("children", []))
    if a.layout:
        check(cases.get("testDemoLayouts()") == "Passed", "XCTest_demo_layouts")
        proc.check_returncode()
        model = device["deviceTypeIdentifier"].split(".")[-1]
        tablet = model.startswith("iPad-")
        frames = []
        manifest = json.loads((out / "frames/manifest.json").read_text())
        for layout in ("list", "grid"):
            file, = [attachment["exportedFileName"] for case in manifest for attachment in case["attachments"]
                     if attachment["suggestedHumanReadableName"].split("_")[0] == "layout-" + layout
                     and not attachment["isAssociatedWithFailure"]]
            image = out / (layout + ".png")
            shutil.copyfile(out / "frames" / file, image)
            width, height = struct.unpack_from(">II", image.read_bytes(), 16)
            raw = sp.check_output(["ffmpeg", "-loglevel", "error", "-i", image, "-pix_fmt",
                                   "rgb24", "-f", "rawvideo", "-"], timeout=20)
            check(len(raw) == width * height * 3, layout + "_complete_rgb_readback")
            # Ignore system bars and require a populated scene in the requested theme.
            body = memoryview(raw)[width*3*(height//12):width*3*(height*11//12)]
            paper = sorted(body[1::48])
            median = paper[len(paper)//2]
            accents = sum(body[x+2] - body[x] > 90 for x in range(0, len(body), 48))
            check((median > 215 if layout == "list" else median < 70) and accents > 80,
                  layout + "_background_and_blue_content")
            check((min(width, height) >= 1500) == tablet, layout + "_expected_window_size")
            if model == "iPhone-SE-3rd-generation" and layout == "grid":
                tabs, preview = se_grid_bounds(raw)
                check(tabs, "se_english_tabs_fit")
                check(preview, "se_grid_preview_ends_before_metadata")
            frames.append(dict(model=model, name=layout, width=width, height=height, green_median=median,
                               accent_samples=accents, sha256=hashlib.sha256(image.read_bytes()).hexdigest()))
        check(not set(group.rglob("tap2v.sqlite3")), "demo_kept_out_of_group")
        (out / "layout.json").write_text(json.dumps(frames, indent=2) + "\n")
        return
    if a.link:
        check(cases.get("testLiveAppearance()") == "Passed", "XCTest_system_theme_and_clock_contrast")
        check(cases.get("testOpenItem()") == "Passed", "XCTest_deep_link_selects_both_rows")
        proc.check_returncode()
        check(max((r[0] for r in snapshot()), default=0) == start, "deep_link_does_not_change_history")
        return
    if a.pinyin:
        check(cases.get("testPinyin()") == "Passed", "XCTest_chinese_pinyin_keyboard_candidate")
        proc.check_returncode()
        check([text for s, _, text in snapshot() if s > start] == ["你好"],
              "only_committed_chinese_text_stored")
        return
    if a.keyboard:
        check(cases.get("testKeyboardExtension()") == "Passed", "XCTest_keyboard_insert_refresh_backspace")
        proc.check_returncode()
        check(max((r[0] for r in snapshot()), default=0) == start, "keyboard_does_not_change_history")
        return
    for case in ("testCreateTextFromSoftwareKeyboard", "testSearchUsesKeyboardOnTap", "testWrappedDraft",
                 "testShareCancel", "testShareConfirm", "testShareURL", "testShareImage", "testSharePDF",
                 "testSharePrivate", "testShareRich"):
        check(cases.get(case + "()") == "Passed", "XCTest_" + case)
    saved = {value: name for s, name, value in snapshot() if s > start}
    check("Tap2V-share-cancel-测试" not in saved, "cancelled_share_not_persisted")
    check(not any("tap2v-filter-me" in value or "tap2v-group-ordinary" in value for value in saved),
          "concealed_share_group_not_persisted")
    check("Tap2V-share-confirm-测试" in saved, "share_extension_wrote_to_group")
    check("https://example.org/tap2v-share" in saved, "share_extension_preserves_link")
    check("tap2v-test-ia-193" in saved, "software_keyboard_saved_text")
    check(sum(value == "tap2v-test-ia-193" for s, name, value in snapshot() if s > start) == 1,
          "ios_unsaved_back_preserves_replaced_draft")
    check("tap2v-test-ia-999" not in saved and "999" not in saved and "193" not in saved,
          "find_replace_keeps_fields_and_draft_out_of_history")
    read = sqlite3.connect(store.as_uri() + "?mode=ro", uri=True)
    try:
        rows = read.execute("SELECT meta,payload FROM records WHERE seq>? AND kind=1", (start,)).fetchall()
    finally:
        read.close()
    check("tap2v-filter-me" not in saved, "concealed_provider_was_not_saved")
    check(len(rows) == 6, "only_confirmed_entries_written")
    # Fixtures are deliberately small enough to fit in the inline blob.
    formats = {(json.loads(meta)["kind"], fmt["uti"]): base64.b64decode(fmt["data"], validate=True)
               for meta, raw in rows if raw
               for item in json.loads(raw)["items"] for fmt in item["formats"]}
    check("Rich Tap2V" in saved and formats.get(("rich", "public.html")) == b"<strong>Rich</strong> Tap2V"
          and formats.get(("rich", "public.rtf")) == rb"{\rtf1\ansi \b Rich\b0  Tap2V}",
          "share_preserves_html_rtf_and_plain_text")
    png = formats.get(("image", "public.png"), b"")
    check(png.startswith(b"\x89PNG\r\n\x1a\n") and struct.unpack(">II", png[16:24]) == (32, 16),
          "image_is_portable_png_with_original_size")
    pdf = formats.get(("pdf", "com.adobe.pdf"), b"")
    check(pdf.startswith(b"%PDF-") and b"%%EOF" in pdf[-1024:], "embedded_pdf_was_preserved")
    proc.check_returncode()
    pid = launch()
    # simctl io screenshot can wait indefinitely on a headless simulator.
    # Check that the relaunched process itself reopened this exact database.
    for _ in range(40):
        opened = sp.run(["lsof", "-nP", "-a", "-p", pid, "-Fn", store], timeout=10,
                        stdout=sp.DEVNULL, stderr=sp.DEVNULL).returncode == 0
        if opened:
            break
        time.sleep(0.2)
    check(opened, "restarted_process_has_group_store_open")
    check(any(s > start and v == "tap2v-test-ia-193" for s, _, v in snapshot()), "text_survives_restart")


if __name__ == "__main__":
    main()
