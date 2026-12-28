#!/usr/bin/env python3
"""Exercise four isolated copies of the production Rust store and LAN transport."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import tempfile
import uuid

ROOT = Path(__file__).resolve().parents[1]


def require(condition, why):
    if not condition:
        raise RuntimeError(why)


class Node:
    def __init__(self, stack, pool, command, slot, platform):
        self.name = platform
        self.pool = pool
        self.proc = sp.Popen([*command, "--interop", str(slot)], stdin=sp.PIPE,
                             stdout=sp.PIPE, text=True, encoding="utf-8")
        stack.callback(self.close)
        self.code = self.read()
        require(self.code.startswith("tap2v1@127.0.0.1:"), f"{platform} did not start")

    def read(self):
        line = self.pool.submit(self.proc.stdout.readline).result(timeout=45)
        require(line, f"{self.name} ended early")
        return line.strip()

    def send(self, text):
        self.proc.stdin.write(text + "\n")
        self.proc.stdin.flush()

    def call(self, action):
        self.send(action)
        return self.read()

    def run(self, action):
        require(self.call(action) == "ok", f"{self.name} failed {action}")

    def close(self):
        if self.proc.poll() is None:
            self.proc.kill()
        self.proc.wait()
        self.proc.stdin.close()
        self.proc.stdout.close()


def check(nodes, state):
    records = [node.call(state) for node in nodes]
    require(len(records[0]) == 64 and len(set(records)) == 1, "versioned stores diverged")
    return records[0]


def round_trip(hub, peers, replay=False):
    count = 0
    for guest in peers:
        code = hub.code
        if guest.name == "Android":
            code = code.replace("127.0.0.1", "10.0.2.2")
        action = "replay " if replay else "sync "
        hub.send(("accept-replay " if replay else "accept ") + guest.code)
        guest.send(action + code)
        transferred = int(hub.read())
        require(transferred == int(guest.read()), "peer disagrees on delivered count")
        count += transferred
    return count


def exercise(nodes):
    def passed(label):
        print("test " + label + " ... ok", flush=True)

    hub, *peers = nodes
    require(len(peers) == 3 and len({n.code.split("#")[1] for n in nodes}) == 4,
            "expected four independent identities")
    passed("distinct_temporary_identities")
    for node in nodes:
        node.run("seed")
    passed("each_peer_deduplicates_and_rejects_concealed_second_items")
    for node in nodes:
        node.run("check-private")
    passed("each_peer_rejects_recovery_keys_in_binary_utf16_and_list_metadata")
    round_trip(hub, peers)
    hub.run("lists")
    round_trip(hub, peers)
    check(nodes, "original")
    passed("html_rtf_multifile_unicode_and_multiframe_attachment_match_on_all_peers")
    passed("ordinary_list_order_and_smart_query_match_on_all_peers")

    # Disconnect before all four edit the same record. Preserve a stale replica
    # while another deletes a different record that belongs to a list.
    for node in nodes:
        node.send("offline")
    versions = [json.loads(node.read()) for node in nodes]
    require(len({v["device"] for v in versions}) == 4, "version writers not independent")
    winner = max(range(len(nodes)), key=lambda i: (versions[i]["clock"], versions[i]["device"]))
    for node in nodes:
        node.run("reopen")
    passed("offline_mutations_and_identity_survive_reopen")
    round_trip(hub, peers[::-1])
    round_trip(hub, peers)
    converged = check(nodes, f"updated {winner}")
    passed("concurrent_title_updates_keep_the_highest_version_on_every_peer")
    passed("cross_peer_recapture_reuses_the_original_record")
    passed("offline_tombstone_and_list_cleanup_replicated")
    for node in nodes:
        node.run("reopen")
    require(round_trip(hub, peers) == 0, "reopened peers unexpectedly sent old records")
    passed("acknowledged_cursors_survive_restart")
    require(round_trip(hub, peers, replay=True) > 0, "reset did not resend any versions")
    require(check(nodes, f"updated {winner}") == converged, "replay changed the store")
    require(round_trip(hub, peers[::-1]) == 0, "replication loop after replay")
    passed("forced_replay_is_idempotent_and_never_revives_deleted_records")

    # The three guests also exchange fresh edits directly with each other.
    # The Android emulator can dial the host alias but cannot accept inbound
    # loopback, so place it second. Each pair shares a node with its successor.
    ios, android, windows = peers
    latest = winner
    for receiver, client in ((ios, android), (windows, android), (ios, windows)):
        pair = [receiver, client]
        round_trip(receiver, [client])
        require(check(pair, f"updated {latest}") == converged, "direct link lost the previous update")
        for author in pair:
            latest = max(4, latest + 1)
            author.run(f"edit {latest}")
            require(round_trip(receiver, [client]) > 0, "fresh edit was not delivered directly")
            for node in pair:
                node.run("reopen")
            after = check(pair, f"updated {latest}")
            require(after != converged, "direct edit did not change the versioned record")
            converged = after
        require(round_trip(receiver, [client]) == 0, "direct link replayed an acknowledged update")
        passed(f"bidirectional_edits_without_host_{receiver.name}_{client.name}".replace(" ", "_"))
    round_trip(hub, peers)
    require(check(nodes, f"updated {latest}") == converged, "latest direct edit lost on reconnect")
    passed("all_six_links_converge_after_host_reconnect")
    for node in nodes:
        node.send("quit")
    for node in nodes:
        require(node.proc.wait(timeout=30) == 0, f"{node.name} did not close cleanly")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--simulator")
    parser.add_argument("--emulator")
    parser.add_argument("--wine", type=Path)
    args = parser.parse_args()
    targets = (args.simulator, args.emulator, args.wine)
    if any(targets) and not all(targets):
        parser.error("specify all three guests or none for a native self-test")
    os.chdir(ROOT)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve()
    cargo = ["cargo", "build", "--locked", "-p", "tap2v-sync", "--features", "qa",
             "--example", "performance"]
    sp.run([*cargo, "--release"], check=True)
    host = target / "release/examples" / ("performance.exe" if os.name == "nt" else "performance")
    with ExitStack() as stack:
        pool = stack.enter_context(ThreadPoolExecutor(max_workers=4))
        guests = [([host], f"Local {i}") for i in range(1, 4)]
        if all(targets):
            info = json.loads(sp.check_output(["xcrun", "simctl", "list", "devices", "-j"]))
            require(any(d["udid"] == args.simulator and d["state"] == "Booted"
                        and d["name"].startswith("Tap2V-QA-")
                        for kind, devs in info["devices"].items() if ".iOS-" in kind for d in devs),
                    "use a dedicated booted Tap2V-QA- iOS simulator")
            require(args.emulator.startswith("emulator-"), "expected a dedicated AVD")
            sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
            adb = [sdk / "platform-tools/adb", "-s", args.emulator]
            require(sp.check_output([*adb, "shell", "getprop", "ro.kernel.qemu"]).strip() == b"1",
                    "not an Android emulator")
            sp.run([*cargo, "--profile", "mobile", "--target", "aarch64-apple-ios-sim"], check=True)
            sp.run([ROOT / "scripts/package-android.sh", "--peer"], check=True)
            sp.run([ROOT / "scripts/package-windows.sh", "--peer"], check=True)
            ios = target / "aarch64-apple-ios-sim/mobile/examples/performance"
            staged = Path(stack.enter_context(tempfile.TemporaryDirectory())) / "performance"
            shutil.copy2(ios, staged)
            require(staged.read_bytes() == ios.read_bytes(), "staged iOS file changed")
            android = target / "aarch64-linux-android/mobile/examples/performance"
            remote = "/data/local/tmp/tap2v-interop-" + uuid.uuid4().hex
            sp.run([*adb, "push", android, remote], check=True, stdout=sp.DEVNULL)
            stack.callback(sp.run, [*adb, "shell", "rm", "-f", remote], check=True)
            windows = target / "x86_64-pc-windows-gnullvm/release/examples/performance.exe"
            guests = [
                (["xcrun", "simctl", "spawn", args.simulator, staged], "iOS"),
                ([*adb, "shell", "-T", "TMPDIR=/data/local/tmp", remote], "Android"),
                ([args.wine.resolve(strict=True), windows], "Windows"),
            ]
        commands = [([host], "Host"), *guests]
        nodes = [Node(stack, pool, cmd, i, name) for i, (cmd, name) in enumerate(commands)]
        exercise(nodes)
    print("Cross-platform stores converged" if all(targets) else "Native stores converged")


if __name__ == "__main__":
    main()
