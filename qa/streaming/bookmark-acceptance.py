#!/usr/bin/env python3
"""Drive Sillypee's native bookmark UI and check decoded PCM, using generated files only."""
import argparse
import array
from collections import deque
import importlib.util
import json
import math
import os
from pathlib import Path
import subprocess
import sys
import time

sys.dont_write_bytecode = True


def sibling(name):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


qa = sibling("queue-acceptance")
p = qa.portable
ui = p.ui
keys, locate, sha, until = p.keys, p.locate, p.sha, p.until
local, play_button, timeline = qa.local, qa.play_button, p.timeline
MARKER_START = 3.773
MARKER_END = 9.817
LABEL = "QA saved chorus"


def make_audio(path, bands):
    path.parent.mkdir(exist_ok=True)
    cmd = ["ffmpeg", "-nostdin", "-v", "error"]
    for hz, seconds in bands:
        cmd += ["-f", "lavfi", "-i", f"sine=frequency={hz}:sample_rate=44100:duration={seconds:.6f}"]
    if len(bands) > 1:
        cmd += ["-filter_complex", f"concat=n={len(bands)}:v=0:a=1"]
    cmd += ["-metadata", "title=Same title", "-c:a"]
    cmd += ["flac"] if path.suffix == ".flac" else ["libmp3lame", "-q:a", "1"]
    subprocess.run([*cmd, str(path)], check=True)
    if path.suffix == ".mp3":
        # At 44.1 kHz a CBR MP3 has at most two adjacent frame sizes due to padding.
        packets = subprocess.check_output([
            "ffprobe", "-v", "error", "-select_streams", "a:0",
            "-show_entries", "packet=size", "-of", "json", str(path),
        ], text=True)
        sizes = {int(x["size"]) for x in json.loads(packets)["packets"]}
        assert max(sizes) - min(sizes) > 10 and len(sizes) >= 3, sizes
        print(f"fixture VBR frame sizes={sorted(sizes)}", flush=True)
    return path


class Client(ui.Client):
    def __init__(self, binary, env, size):
        self.p = subprocess.Popen([
            str(binary), "--realtime", "--inspect-socket", "stdin", "--size", size,
            "--scale", "1", "--max-duration", "185",
        ], text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env)
        self.ident = 0


class MarkerCapture(p.PCM):
    """Band correlation distinguishes a partial-window 880 Hz onset from genuine 440 Hz."""
    RATE = 44100
    WINDOW = RATE // 20

    def __init__(self, *args):
        self.windows = deque(maxlen=180)
        super().__init__(*args)

    def read(self, pace):
        buf = bytearray()
        block = self.WINDOW * 2
        bands = {}
        for hz in (440, 880, 1320, 1760):
            phases = [2 * math.pi * hz * i / self.RATE for i in range(self.WINDOW)]
            bands[hz] = ([math.cos(v) for v in phases], [math.sin(v) for v in phases])
        while not self.event.is_set():
            try:
                chunk = os.read(self.rfd, block - len(buf))
            except BlockingIOError:
                chunk = b""
            if not chunk:
                self.event.wait(.005)
                continue
            buf.extend(chunk)
            if len(buf) < block:
                continue
            at = self.server.now()
            pcm = array.array("h")
            pcm.frombytes(buf)
            buf.clear()
            if sys.byteorder != "little":
                pcm.byteswap()
            if max(pcm) - min(pcm) > 250:
                scores = {hz: math.hypot(sum(a*b for a,b in zip(pcm,i)),
                                         sum(a*b for a,b in zip(pcm,q)))
                          for hz, (i, q) in bands.items()}
                dominant = max(scores, key=scores.get)
                if scores[dominant] > self.WINDOW * 45:
                    with self.lock:
                        self.coverage.append((at, dominant))
                        self.windows.append((at, {k: v / self.WINDOW for k, v in scores.items()},
                                             pcm.tobytes()))
            if pace:
                self.event.wait(max(0, at + .05 - self.server.now()))


class Fixture(p.Fixture):
    def __init__(self, binary, codec, size):
        super().__init__(binary)
        self.size = size
        self.paths["A"] = make_audio(self.audio / "first" / f"Same title.{codec}", [
            (440, MARKER_START), (880, MARKER_END - MARKER_START), (1320, 19 - MARKER_END),
        ])
        self.paths["B"] = make_audio(self.audio / "second" / f"Same title.{codec}", [
            (1760, 19),
        ])
        self.json(self.data / "local-library.json", self.index("A", "B"))
        # The privacy negative opens the very same file under a different profile.
        self.json(self.alternate / "local-library.json", self.index("A"))
        for root in (self.data, self.alternate):
            self.json(root / "preferences.json", {"version": 1, "settings": {"autoplay": False}})

    def start(self):
        assert self.client is None
        self.capture = MarkerCapture(self.fifo, self)
        self.client = Client(self.app, self.env, self.size)
        lane = self.client.call("hello")["windows"][0]
        assert lane["clockMode"] == "wall", lane
        return self.client


def activate(c, key):
    # While playing the clock can publish a frame between revision lookup and click.
    for attempt in range(8):
        try:
            return qa.activate(c, key)
        except RuntimeError as error:
            if not isinstance(error.args[0], dict) or error.args[0].get("code") != -32007 or attempt == 7:
                raise


def playing_clock(c):
    if timeline(c) is None and "island-expand" in keys(c):
        activate(c, "island-expand")
    return until(lambda: timeline(c), 5, "playback clock absent")


def pause(c):
    c.tap(play_button(c))
    until(lambda: keys(c).get(play_button(c), {}).get("name") in ("Play", "Resume"),
          5, "transport failed to enter paused state")


def rows(c):
    return {k.removeprefix("bookmark-jump-"): v for k, v in keys(c).items()
            if k.startswith("bookmark-jump-")}


def open_list(c):
    if "bookmarks-panel" not in keys(c):
        activate(c, "bookmark-list")
    locate(c, "bookmarks-panel")


def close_list(c):
    if "bookmarks-panel" in keys(c):
        activate(c, "bookmarks-close")


def save(q, c, index, first_tone, target_min, expect):
    local(c)
    at = q.now()
    # Distinct native indexed control for each identically named path.
    activate(c, f"library-play-{index}")
    q.marker(first_tone, at)
    playing_clock(c)
    until(lambda: (timeline(c) or 0) > target_min, 8, "never reached save interval")
    pause(c)
    pos = playing_clock(c)
    activate(c, "bookmark-add")
    open_list(c)
    new = until(lambda: (d if len(d := rows(c)) == expect else None), 6,
                "direct Save did not create a Saved moments row")
    return pos, new


def saved(q, ident):
    index = json.loads((q.data / "playback-bookmarks.json").read_text())
    return next(m for t in index["tracks"] for m in t["markers"] if str(m["id"]) == ident)


def run(q, c, codec, narrow, snaps=None):
    pos, items = save(q, c, 0, 440, 4300, 1)
    assert 4200 <= pos <= 8550 and pos % 1000 != 0, pos
    (a,) = items
    authored = saved(q, a)["at_ms"]
    assert abs(authored - pos) <= 110, (authored, pos)
    pos = authored
    panel = locate(c, "bookmarks-panel")
    assert panel["role"] == ("dialog" if narrow else "region"), panel
    if narrow:
        x, y, w, h = panel["bounds"]
        assert x >= 0 and y > 300 and x + w <= 390 and 825 < y + h <= 845, panel
    activate(c, f"bookmark-menu-{a}")
    activate(c, f"bookmark-rename-{a}")
    c.call("input", {"events": [{"type": "tap", "key": "bookmark-rename-input"},
                                {"type": "key", "name": "a", "cmd": True},
                                {"type": "type", "text": LABEL}]})
    activate(c, "bookmark-rename-submit")
    until(lambda: LABEL in rows(c).get(a, {}).get("name", ""), 5,
          "renamed bookmark is not exposed in the native saved list")
    assert saved(q, a)["label"] == LABEL, saved(q, a)
    if snaps:
        time.sleep(.4)  # Capture the stable panel after the rename form's exit animation.
        snaps.mkdir(parents=True, exist_ok=True)
        snap = snaps.resolve() / f"{codec}-{'narrow' if narrow else 'desktop'}-saved-moments.png"
        if snap.exists():
            snap = snap.with_stem(f"{snap.stem}-{time.time_ns()}")
        c.call("snap", {"path": str(snap)})
        assert snap.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
    close_list(c)
    shadow_pos, items = save(q, c, 1, 1760, 1350, 1)
    (b,) = items
    assert b != a and LABEL not in items[b].get("name", ""), items
    print(f"PASS direct Save/rename and separate same-title rows {a} and {b}; "
          f"original bookmarks={pos}/{shadow_pos} ms", flush=True)
    close_list(c)

    q.close_process()
    c = q.start()
    local(c)
    open_list(c)  # B was the paused local queue occurrence checkpointed on quit.
    after = until(lambda: (r if set(r := rows(c)) == {b} else None), 8,
                  "restart did not retain B's same-title moment separately")
    assert LABEL not in after[b].get("name", ""), after
    close_list(c)

    p.profile(c, p.PROFILE_B)
    local(c)
    tick = q.now()
    activate(c, "library-play-0")
    q.marker(440, tick)
    pause(c)
    open_list(c)
    assert not rows(c), "another profile sees a saved moment for the exact same audio file"
    close_list(c)
    p.profile(c, "default")
    local(c)
    tick = q.now()
    activate(c, "library-play-0")
    q.marker(440, tick)
    pause(c)
    initial = playing_clock(c)
    assert initial < MARKER_START * 1000, initial
    time.sleep(.8)  # Let backend FIFO playback issued before pausing drain.
    open_list(c)
    assert set(rows(c)) == {a} and LABEL in rows(c)[a].get("name", ""), rows(c)
    assert saved(q, a)["label"] == LABEL
    tick = q.now()
    activate(c, f"bookmark-jump-{a}")
    expected = f"Back at {pos // 60000}:{pos // 1000 % 60:02d} · Paused"
    until(lambda: keys(c).get("bookmark-notice", {}).get("name") == expected,
          8, "no acknowledged paused jump in the Saved moments panel")
    assert keys(c)["bookmarks-play-toggle"]["name"] == "Play"
    # Also confirm actual player clock after dismissing the modal.
    close_list(c)
    mapped = until(lambda: (i if abs((i := playing_clock(c)) - pos) <= 110 else None),
                   8, f"paused jump did not reach {pos} ms")
    assert keys(c)[play_button(c)]["name"] in ("Play", "Resume")
    q.silent(tick, 1.15)
    assert timeline(c) == mapped, (mapped, timeline(c))
    open_list(c)
    tick = q.now()
    activate(c, "bookmarks-play-toggle")
    q.marker(1320, tick)
    evidence = [m for _, m in q.audio_log(tick)]
    if isinstance(q.capture, MarkerCapture):
        with q.capture.lock:
            windows = [(scores, raw) for t, scores, raw in q.capture.windows if t >= tick]
        # An initial partial window must not mask clearly audible old-track energy.
        wrong = [(scores, raw) for scores, raw in windows if any(
            scores[hz] > max(80, max(scores.values()) * .40) for hz in (440, 1760))]
        if wrong and snaps:
            (snaps / f"{codec}-unexpected-onset.s16le").write_bytes(b"".join(x[1] for x in windows[:5]))
        assert not wrong, [x[0] for x in wrong[:5]]
    assert evidence and evidence[0] == 880 and set(evidence) <= {880, 1320}, evidence
    assert evidence.count(880) >= 8, evidence
    approximate_pcm_start = (MARKER_END - evidence.count(880) * .05) * 1000
    delta = abs(approximate_pcm_start - pos)
    assert delta <= 250, (codec, pos, approximate_pcm_start, evidence)
    print(f"PASS persisted renamed moment private to profile and correct identical-title file; "
          f"paused at {mapped} ms, no PCM before explicit Play; first marker 880 Hz then 1320 Hz; "
          f"estimated PCM start {approximate_pcm_start:.0f} ms ({delta:.0f} ms from saved; "
          f"50ms analysis windows, not sample-exact)", flush=True)
    return c


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--codec", choices=("flac", "mp3"), required=True)
    parser.add_argument("--size", choices=("1200x1080", "390x844"), default="1200x1080")
    parser.add_argument("--snaps", type=Path)
    parser.add_argument("--calibrate", action="store_true",
                        help="only confirm fixtures and normal native PCM before bookmark code exists")
    args = parser.parse_args()
    print(f"app_sha256={sha(args.app)} codec={args.codec} viewport={args.size}", flush=True)
    with Fixture(args.app, args.codec, args.size) as q:
        c = q.start()
        if args.calibrate:
            local(c)
            activate(c, "library-play-0")
            q.marker(440, 0)
            q.marker(880, 0)
            at = q.now()
            activate(c, "library-play-1")
            q.marker(1760, at)
            print("PASS fixture calibration: first file 440→880 Hz, same-title second file 1760 Hz",
                  flush=True)
        else:
            try:
                run(q, c, args.codec, args.size == "390x844", args.snaps)
            except Exception:
                if q.client is not None:
                    print("FAILED tree subset", {k: (v.get("name"), v.get("states"), v.get("bounds"))
                          for k, v in keys(q.client).items() if any(
                             x in k for x in ("bookmark", "toggle", "seek", "library-play"))},
                          file=sys.stderr, flush=True)
                raise


if __name__ == "__main__":
    main()
