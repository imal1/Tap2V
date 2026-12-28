#!/usr/bin/env python3
"""Black-box Android checks for the dedicated Tap2VPhone AVD. Never run on a physical device."""
import argparse
import base64
import hashlib
import json
import os
import re
from pathlib import Path
import shlex
import sqlite3
import subprocess as sp
import struct
import tempfile
import time
import uuid

ROOT = Path(__file__).resolve().parents[1]
APP = "app.tap2v"
ACTIVITY = APP + "/.MainActivity"
KEYBOARD = APP + "/.Keyboard"


def selection(rgb):
    # On the 320 dpi test AVD the selected padding is 80 px tall for a
    # compact row and 116 px for a row with a subtitle. Verify the entire
    # highlighted band, including its origin, before mapping it to a row.
    highlighted = []
    for y in range(260, 1400):
        red, _, blue = rgb(768, y)
        if blue > red + 12:
            highlighted.append(y)
    if not highlighted or highlighted[-1] - highlighted[0] + 1 != len(highlighted):
        raise ValueError("Expected one continuous highlighted row")
    for pitch in (88, 124):
        row = round((highlighted[0] - 275) / pitch)
        if (abs(len(highlighted) - (pitch - 8)) <= 2 and row >= 0
                and abs(highlighted[0] - 275 - row * pitch) <= 2):
            return row, pitch
    raise ValueError("Unknown history row dimensions")


def night_mode(output):
    # A Google APIs image may use the bedtime schedule on a fresh AVD.
    match = re.fullmatch(r"Night mode:\s*(yes|no|auto|custom_schedule|custom_bedtime)", output.strip())
    if not match:
        raise ValueError("Unknown AVD night mode")
    return match[1]


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--emulator", required=True)
    p.add_argument("--page-size", type=int, choices=(4096, 16384),
                   help="Require the given kernel page size in bytes before installing")
    p.add_argument("--release", action="store_true", help="Verify the signed non-debuggable APK")
    p.add_argument("--reports", type=Path, default=ROOT / "target/reports/android")
    a = p.parse_args()
    serial = a.emulator
    if not serial.startswith("emulator-"):
        raise ValueError("Tap2VPhone is required")
    sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))

    def adb(*args):
        return sp.check_output([sdk / "platform-tools/adb", "-s", serial, *args], timeout=60)

    def shell(*args):
        return adb("shell", shlex.join(args)).decode().strip()

    def check(ok, message):
        if not ok:
            raise RuntimeError(message)

    check(adb("emu", "avd", "name").decode().splitlines()[0] == "Tap2VPhone" and
          shell("getprop", "ro.kernel.qemu") == "1", "Use the disposable Tap2VPhone AVD")
    check(shell("wm", "size").endswith("800x1600") and shell("wm", "density").endswith("320"),
          "Tap coordinates require portrait 800x1600 @ 320 dpi")
    page_size = int(shell("getconf", "PAGE_SIZE"))
    check(page_size in (4096, 16384) and a.page_size in (None, page_size),
          f"Unexpected kernel page size {page_size}")
    print(f"test emulator_kernel_page_size_{page_size} ... ok", flush=True)
    a.reports.mkdir(parents=True, exist_ok=True)
    if a.release:
        def verify(ok, name):
            print(f"test {name} ... {'ok' if ok else 'FAILED'}", flush=True)
            check(ok, name)

        apk = ROOT / "dist/android-arm64-v8a/Tap2V.apk"
        result = adb("install", "--no-incremental", "-r", apk).decode()
        installed = shell("pm", "path", APP).removeprefix("package:")
        verify(installed.startswith("/") and
               shell("sha256sum", installed).split()[0] == hashlib.sha256(apk.read_bytes()).hexdigest(),
               "installed_apk_matches_signed_artifact")
        package = shell("dumpsys", "package", APP)
        flags = re.findall(r"(?im)^\s*(?:pkg)?flags=\[([^\]]*)\]", package)
        verify(flags and "DEBUGGABLE" not in " ".join(flags), "release_has_no_debuggable_bit")
        probe = sp.run([sdk / "platform-tools/adb", "-s", serial, "shell", "run-as", APP, "id"],
                       stdout=sp.PIPE, stderr=sp.STDOUT, timeout=10)
        verify(probe.returncode != 0 and b"not debuggable" in probe.stdout, "release_denies_run_as")
        launch = shell("am", "start", "-W", "-S", "-n", ACTIVITY, "--ei", "tap2v.qa.rows", "10000")
        (a.reports / "android-release-install.log").write_text(result + launch + "\n")
        check("Status: ok" in launch and "LaunchState: COLD" in launch, "Cold launch failed")
        pid = shell("pidof", APP)
        time.sleep(1.5)
        windows = re.split(r"(?m)^\s*Window #\d+ ", shell("dumpsys", "window", "windows"))[1:]
        verify(any(APP + "/" in w.splitlines()[0] and re.search(r"\bfl=.*\bSECURE\b", w)
                   for w in windows), "main_window_protected")
        verify(pid and pid == shell("pidof", APP), "process_survives_launch")
        return

    apk = ROOT / "dist/android-qa-arm64-v8a/Tap2V.apk"
    adb("install", "--no-incremental", "-r", apk)
    installed = shell("pm", "path", APP).removeprefix("package:")
    check(installed.startswith("/") and
          shell("sha256sum", installed).split()[0] == hashlib.sha256(apk.read_bytes()).hexdigest(),
          "Wrong QA package")
    print("test installed_qa_apk_matches ... ok", flush=True)
    shell("run-as", APP, "id")
    original = shell("settings", "get", "secure", "default_input_method")
    show = shell("settings", "get", "secure", "show_ime_with_hard_keyboard")
    was_enabled = KEYBOARD in shell("ime", "list", "-s").splitlines()
    check(original and original != "null" and original != KEYBOARD, "Expected a stock input method")
    stamp = uuid.uuid4().hex[:8]
    shared = "Tap2V-Android-" + stamp

    def snapshot(format_name=None):
        with tempfile.TemporaryDirectory() as tmp:
            db = Path(tmp) / "tap2v.sqlite3"
            for suffix in ("", "-wal"):
                path = db.name + suffix
                data = adb("exec-out", "run-as", APP, "cat", "files/Tap2V/" + path)
                if data and (not suffix or data[:4] in (b"7\x7f\x06\x82", b"7\x7f\x06\x83")):
                    (db.parent / path).write_bytes(data)
            conn = sqlite3.connect(db)
            try:
                check(conn.execute("pragma quick_check").fetchone() == ("ok",), "SQLite integrity")
                if format_name:
                    raw = conn.execute("select payload from records where kind=1 order by seq desc limit 1").fetchone()
                    check(raw and raw[0], "Expected an inline payload")
                    values = {v["uti"]: v["data"] for v in json.loads(raw[0])["items"][0]["formats"]}
                    check(format_name in values, "Expected " + format_name)
                    return base64.b64decode(values[format_name], validate=True)
                return [json.loads(row[0]) for row in
                        conn.execute("select meta from records where kind=1 order by seq desc")]
            finally:
                conn.close()

    def capture(name):
        image = adb("exec-out", "screencap", "-p")
        check(image.startswith(b"\x89PNG"), "screenshot failed")
        (a.reports / (name + ".png")).write_bytes(image)

    def pixels():
        raw = adb("exec-out", "screencap")
        width, height, fmt = struct.unpack_from("<III", raw)
        offset = len(raw) - width * height * 4
        check((width, height, fmt) == (800, 1600, 1) and 12 <= offset <= 64, "Expected portrait RGBA")

        def rgb(x, y):
            point = offset + (y * width + x) * 4
            return raw[point:point+3]
        return rgb

    def clock_contrast(rgb, dark):
        # Use the clock area only. The emulator's system dark icons are #666
        # on white. Check relative luminance rather than assuming black ink.
        def linear(channel):
            s = channel / 255
            return s / 12.92 if s <= 0.04045 else ((s + 0.055) / 1.055) ** 2.4

        def light(pixel):
            r, g, b = map(linear, pixel)
            return 0.2126 * r + 0.7152 * g + 0.0722 * b
        samples = sorted(light(rgb(x, y)) for x in range(25, 91) for y in range(5, 46))
        paper = samples[len(samples) // 2]
        ink = samples[-80] if dark else samples[79]
        bright, dim = (ink, paper) if dark else (paper, ink)
        return (bright + 0.05) / (dim + 0.05)

    def tap(x, y, delay=0.4):
        shell("input", "tap", str(x), str(y))
        time.sleep(delay)

    def start(*args):
        output = shell("am", "start", "-W", "-n", ACTIVITY, *args)
        check("Status: ok" in output, "App failed to start")
        time.sleep(0.6)

    def confirm_visible():
        screen = adb("exec-out", "uiautomator", "dump", "/dev/tty")
        check(b"<hierarchy" in screen and APP.encode() in screen, "Expected Tap2V on the test display")
        return b'android:id/button1' in screen

    def send(value, confirm=True):
        start("-a", "android.intent.action.SEND", "-t", "text/plain",
              "--es", "android.intent.extra.TEXT", value)
        if not confirm:
            check(confirm_visible(), "Ordinary share did not open a confirmation")
        tap(658 if confirm else 515, 877, 0.6)

    def restore_keyboard():
        shell("ime", "set", original)
        if not was_enabled:
            shell("ime", "disable", KEYBOARD)
        if show == "null":
            shell("settings", "delete", "secure", "show_ime_with_hard_keyboard")
        else:
            shell("settings", "put", "secure", "show_ime_with_hard_keyboard", show)

    shell("am", "force-stop", APP)
    start()
    current = night_mode(shell("cmd", "uimode", "night"))
    pid = shell("pidof", APP)
    try:
        for mode in ("yes", "no"):
            dark = mode == "yes"
            shell("cmd", "uimode", "night", mode)
            time.sleep(1.25)
            capture("theme-dark" if dark else "theme-light")
            rgb = pixels()
            clock = sorted(rgb(x, y)[1] for x in range(10, 175) for y in range(4, 49))
            for value in (clock[len(clock) // 2], rgb(434, 107)[1]):
                check(value < 95 if dark else value > 205, "Panel and status bar must follow system theme")
            ratio = clock_contrast(rgb, dark)
            print(f"{mode} clock contrast {ratio:.2f}", flush=True)
            check(ratio >= 4.5, "Status bar clock should be legible")
            check(pid and pid == shell("pidof", APP), "UI mode must update in place")
    finally:
        shell("cmd", "uimode", "night", current)
        check(night_mode(shell("cmd", "uimode", "night")) == current, "AVD night mode not restored")
    print("test system_theme_and_clock_contrast ... ok", flush=True)
    start("-a", "android.intent.action.SEND", "-t", "text/plain",
          "--es", "android.intent.extra.TEXT", "private" + stamp,
          "--ez", "android.content.extra.IS_SENSITIVE", "true")
    check(not confirm_visible(), "Sensitive share should be denied before the save prompt")
    check(all("private" + stamp != row["text"] for row in snapshot()), "Sensitive item retained")
    print("test sensitive_share_not_added ... ok", flush=True)
    send(shared, False)
    check(all(shared != row["text"] for row in snapshot()), "Cancelled share was stored")
    print("test share_requires_confirmation ... ok", flush=True)
    send(shared)
    rows = snapshot()
    check(rows and rows[0]["text"] == shared and rows[0]["source"] == "android.share", "Missing share")
    first = rows[0]["id"]
    send(shared)
    rows = snapshot()
    check(rows[0]["id"] == first and sum(row["text"] == shared for row in rows) == 1, "Duplicate share")
    print("test share_and_deduplication ... ok", flush=True)
    try:
        shell("settings", "put", "secure", "show_ime_with_hard_keyboard", "1")
        shell("ime", "enable", KEYBOARD)
        shell("ime", "set", KEYBOARD)
        tap(741, 212, 1.1)
        capture("keyboard")
        tap(230, 1249)
        shell("input", "keyevent", "66")
        long_line = "first-line-fi" + "1234567890" * 12
        shell("input", "text", long_line)
        time.sleep(0.55)
        capture("editor")
        rgb = pixels()
        background = rgb(45, 328)[1]
        # The third visual line must contain text despite only one explicit newline.
        ink = sum(abs(rgb(x, y)[1] - background) > 75 for x in range(64, 500) for y in range(301, 391))
        check(ink > 700, "Unbroken text must wrap within the editor")
        print("test long_paragraph_wraps_in_place ... ok", flush=True)
        tap(60, 105, 0.8)
        capture("unsaved")
        check(not any(long_line in record["text"] for record in snapshot()),
              "Leaving the editor wrote the draft without confirmation")
        # Return from the confirmation, then use the original save action.
        tap(60, 105, 0.8)
        tap(697, 105, 0.7)
        rows = snapshot()
        check(rows[0]["text"] == shared + "\n" + long_line and rows[0]["source"] == APP,
              "Keyboard did not commit into the multi-line editor")
        print("test android_unsaved_back_preserves_draft ... ok", flush=True)
        print("test keyboard_insert_multiline_and_save ... ok", flush=True)
    finally:
        restore_keyboard()
    shell("am", "force-stop", APP)
    start()
    check(snapshot()[:2] == rows[:2], "History lost after process restart")
    print("test restart_history_and_wal_integrity ... ok", flush=True)
    for item, kind in (("https://example.org/tap2v/" + stamp, "link"), ("#3563DE", "color"),
                       ("跨端剪贴板 · 项目笔记 " + stamp, "text")):
        send(item)
        row = snapshot()[0]
        check(row["text"] == item and row["kind"] == kind, "Unexpected classification " + kind)
    print("test url_color_and_unicode_share ... ok", flush=True)
    capture("list")
    before_link = snapshot()
    current, pitch = selection(pixels())
    check(before_link[4]["id"] == first and current == 0, "Unexpected initial selection")
    start("-a", "android.intent.action.VIEW", "-d", "tap2v://item/" + first)
    capture("item-link")
    check(selection(pixels()) == (4, pitch) and snapshot() == before_link,
          "Link did not select the correct row")
    print("test deep_link_selects_requested_row_without_history_changes ... ok", flush=True)
    plain = "Tap2V Rich 测试 " + stamp
    markup = "<b>Tap2V</b> Rich 测试 " + stamp
    start("-a", "android.intent.action.SEND", "-t", "text/html",
          "--es", "android.intent.extra.TEXT", plain,
          "--es", "android.intent.extra.HTML_TEXT", markup)
    tap(658, 877, 0.6)
    row = snapshot()[0]
    check(row["kind"] == "rich" and row["text"] == plain and
          snapshot("public.html") == markup.encode(), "HTML/plain share lost an alternate representation")
    print("test share_preserves_html_and_plain_text ... ok", flush=True)
    previous = snapshot()
    start("-a", "android.intent.action.SEND", "-t", "text/html",
          "--es", "android.intent.extra.TEXT", "Innocuous caption " + stamp,
          "--es", "android.intent.extra.HTML_TEXT",
          "<span data-private='tap2v-cloud:" + "A" * 43 + "'>Innocuous caption</span>")
    check(confirm_visible(), "Unmarked HTML share should require consent")
    tap(658, 877, 0.6)
    check(snapshot() == previous, "A recovery key in the secondary HTML was persisted")
    print("test alternate_html_with_recovery_key_excluded_after_consent ... ok", flush=True)
    # MediaStore import exercises the actual Android URI permission grant. The
    # input is the app's own PNG icon, embedded in its Windows icon resource.
    ico = (ROOT / "packaging/windows/Tap2V.ico").read_bytes()
    count = struct.unpack_from("<H", ico, 4)[0]
    length, offset = max(struct.unpack_from("<II", ico, 14 + n * 16) for n in range(count))
    png = ico[offset:offset + length]
    check(png.startswith(b"\x89PNG") and struct.unpack_from(">II", png, 16) == (256, 256), "Icon input")
    name = "Tap2V-QA-" + stamp + ".png"
    remote = "/sdcard/Pictures/" + name
    with tempfile.TemporaryDirectory() as tmp:
        icon = Path(tmp) / name
        icon.write_bytes(png)
        adb("push", icon, remote)
    media = "content://media/external/images/media"
    try:
        shell("am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE",
              "-d", "file://" + remote)
        for _ in range(10):
            result = shell("content", "query", "--uri", media, "--projection", "_id",
                           "--where", "_display_name='" + name + "'")
            found = re.search(r"_id=(\d+)", result)
            if found:
                break
            time.sleep(0.3)
        check(found, "Missing image URI")
        uri = media + "/" + found.group(1)
        start("-a", "android.intent.action.SEND", "-t", "image/png", "--grant-read-uri-permission",
              "--eu", "android.intent.extra.STREAM", uri, "-d", uri)
        tap(659, 878, 0.8)
        check(snapshot("public.png") == png, "Shared PNG differs")
        print("test share_png_with_read_grant ... ok", flush=True)
        tap(170, 315, 0.6)
        tap(654, 119, 0.7)
        tap(156, 215)
        tap(274, 349)
        tap(532, 554)
        tap(246, 217)
        tap(363, 432)
        tap(497, 473)
        tap(75, 217)
        tap(236, 288)
        tap(558, 611)
        capture("crop")
        tap(700, 108, 0.8)
        saved = snapshot("public.png")
        w, h = struct.unpack_from(">II", saved, 16)
        check(216 <= w <= 238 and 216 <= h <= 238, "Unexpected crop dimensions")
        check(saved != png, "Image did not change")
        tap(170, 315, 0.6)
        capture("annotated")
        print("test crop_and_mark_with_touch_input ... ok", flush=True)
    finally:
        shell("rm", "-f", remote)


if __name__ == "__main__":
    main()
