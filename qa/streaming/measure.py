#!/usr/bin/env python3
"""Run a real Rune playback acceptance check against a disposable local server.

No user credentials, copyrighted recordings, repository edits, or external server needed.
Run --help for the desktop entry point and --self-test to check the instrumentation only.
"""
import argparse
import array
from collections import deque
import http.client
import importlib.util
import json
import os
from pathlib import Path
import secrets
import shlex
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.parse

ROOT = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location(
    "deadline_fixture", ROOT / "deadline-fixture.py"
)
protocol = importlib.util.module_from_spec(spec)
spec.loader.exec_module(protocol)

RATE = 44100
STOP_GRACE = 3.0


class Server(protocol.Fixture):
    def __init__(self, scale=1.0):
        super().__init__(0, scale)
        self.RequestHandlerClass = MeteredHandler
        self._bytes = {}
        self.origin = time.monotonic()

    def first(self, name, ident):
        with self.lock:
            return next((e for e in self.events if e["event"] == name and e.get("id") == ident), None)

    def retained_bytes(self, ident):
        with self.lock:
            return self._bytes.get(ident, 0)

    def update_bytes(self, ident, written):
        with self.lock:
            self._bytes[ident] = written


class MeteredHandler(protocol.Handler):
    def do_GET(self):
        url = urllib.parse.urlparse(self.path)
        endpoint = url.path.rsplit("/", 1)[-1].removesuffix(".view")
        if endpoint in ("getRandomSongs", "search3"):
            songs = [{"id": k, "title": v[0], "artist": "Synthetic markers", "suffix": "flac",
                      "duration": 60 if k == "replacement" else 135}
                     for k, v in self.server.tracks.items()]
            self.send_body(json.dumps({"subsonic-response": {
                "status": "ok", "version": "1.16.1", "type": "rune-fixture",
                ("randomSongs" if endpoint == "getRandomSongs" else "searchResult3"): {"song": songs}
            }}).encode(), "application/json")
            return
        return super().do_GET()

    def send_audio(self, ident, body):
        header = self.headers.get("Range")
        if header and header != "bytes=0-":
            return super().send_audio(ident, body)
        self.send_response(206 if header else 200)
        if header:
            self.send_header("Content-Range", f"bytes 0-{len(body)-1}/{len(body)}")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Type", "audio/flac")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        self.server.record("body_started", id=ident, length=len(body), start=0)
        written = 0
        try:
            if ident == "replacement":
                # Still give replacement a paced socket; EOF must not be the only source of PCM.
                chunks, step = 60, 0.65
            else:
                chunks, step = 115, 1.0
            width = (len(body) + chunks - 1) // chunks
            if ident == "stall":
                # A long prefix means the decoder can emit real PCM despite the subsequent stall.
                width *= 17
            for i in range(0, len(body), width):
                chunk = body[i:i + width]
                self.wfile.write(chunk)
                written += len(chunk)
                self.server.update_bytes(ident, written)
                if written < len(body):
                    delay = (25.0 if i == 0 and ident == "stall" else step) * self.server.scale
                    if not self.wait_peer(delay):
                        raise BrokenPipeError
            self.server.record("body_completed", id=ident, bytes=written)
        except (BrokenPipeError, ConnectionResetError):
            self.server.record("peer_closed", id=ident, bytes=written)


class PCM:
    """Capture signed little-endian PCM on a private FIFO and measure actual marker samples."""
    def __init__(self, path, server, pace=True):
        self.server = server
        self.path = path
        self.samples = {}
        self.coverage = deque(maxlen=36000)
        self.lock = threading.Lock()
        self.event = threading.Event()
        self.rfd = os.open(path, os.O_RDONLY | os.O_NONBLOCK)
        # Hold an unused write fd so initial O_NONBLOCK reads can wait for the app to open.
        self.keepalive = os.open(path, os.O_WRONLY | os.O_NONBLOCK)
        self.thread = threading.Thread(target=self.read, args=(pace,), daemon=True)
        self.thread.start()

    def read(self, pace):
        buf = bytearray()
        frames = RATE // 20
        block = frames * 2
        while not self.event.is_set():
            try:
                piece = os.read(self.rfd, block - len(buf))
            except BlockingIOError:
                self.event.wait(0.005)
                continue
            if not piece:
                self.event.wait(0.005)
                continue
            buf.extend(piece)
            if len(buf) < block:
                continue
            at = time.monotonic() - self.server.origin
            data = array.array("h")
            data.frombytes(buf)
            buf.clear()
            if sys.byteorder != "little":
                data.byteswap()
            if max(data) - min(data) > 250:
                zc = sum(a <= 0 < b for a, b in zip(data, data[1:]))
                approx = zc * RATE / (frames - 1)
                frequencies = (440, 880, 1320, 1760)
                nearest = min(frequencies, key=lambda f: abs(f - approx))
                marker = nearest if abs(nearest - approx) <= 29 else None
                if marker:
                    playing = {440: ("slow", "stall"), 880: ("slow", "stall"),
                               1320: ("slow", "stall"), 1760: ("replacement",)}[marker]
                    counts = {ident: self.server.retained_bytes(ident) for ident in playing}
                    with self.lock:
                        self.coverage.append((at, marker))
                        entry = self.samples.setdefault(marker, {
                            "first_at": at, "first_body_bytes": counts, "last_at": at, "count": 0
                        })
                        entry["last_at"] = at
                        entry["count"] += 1
            if pace:
                self.event.wait(max(0, at + 0.05 - (time.monotonic() - self.server.origin)))

    def get(self, marker):
        with self.lock:
            item = self.samples.get(marker)
            return dict(item) if item else None

    def marker_gap(self, start, end):
        with self.lock:
            present = [at for at, marker in self.coverage
                       if marker != 1760 and start <= at <= end]
        ordered = [start, *present, end]
        return max(b - a for a, b in zip(ordered, ordered[1:]))

    def close(self):
        self.event.set()
        self.thread.join(1)
        os.close(self.keepalive)
        os.close(self.rfd)


def until(condition, seconds, failure):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = condition()
        if result:
            return result
        time.sleep(0.02)
    raise AssertionError(failure)


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def control(addr, token, action=None):
    c = http.client.HTTPConnection("127.0.0.1", addr, timeout=0.5)
    headers = {"Authorization": "Bearer " + token}
    try:
        if action:
            c.request("POST", "/v1/control", json.dumps({"action": action}),
                      {**headers, "Content-Type": "application/json"})
        else:
            c.request("GET", "/v1/state", headers=headers)
        result = c.getresponse()
        body = result.read()
        if result.status != (202 if action else 200):
            raise AssertionError(f"Rune control request returned HTTP {result.status}")
        return json.loads(body)
    finally:
        c.close()


def api_state(p, token):
    try:
        return control(p, token)
    except (OSError, http.client.HTTPException):
        return None


def cleanup(child):
    if child and child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=3)
        except subprocess.TimeoutExpired:
            child.kill()
            child.wait()


def alsa_config(fifo):
    return f'''pcm.rune_gate_null {{ type null }}
pcm.rune_gate_capture {{
    type file
    slave.pcm "rune_gate_null"
    file {json.dumps(str(fifo))}
    format "raw"
}}
pcm.!default {{
    type plug
    slave {{
        pcm "rune_gate_capture"
        rate {RATE}
        format S16_LE
        channels 1
    }}
}}
'''


def run(args):
    with tempfile.TemporaryDirectory(prefix="rune-stream-gate-") as td, Server() as server:
        base = Path(td)
        fifo = base / "player.pcm"
        alsa = base / "alsa.conf"
        os.mkfifo(fifo, mode=0o600)
        alsa.write_text(alsa_config(fifo))
        tfile = base / "control.token"
        token = secrets.token_hex(32)
        fd = os.open(tfile, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w") as f:
            f.write(token + "\n")
        control_port = port()
        server_url = f"http://127.0.0.1:{server.server_port}"
        env = {
            "ALSA_CONFIG_PATH": str(alsa),
            "RUNE_CONTROL_PORT": str(control_port),
            "RUNE_CONTROL_TOKEN_FILE": str(tfile),
            "RUNE_QA_SERVER_URL": server_url,
            "RUNE_QA_PCM_FIFO": str(fifo),
            "XDG_CONFIG_HOME": str(base / "config"),
            "XDG_DATA_HOME": str(base / "data"),
            "XDG_CACHE_HOME": str(base / "cache"),
        }
        track = "slow" if args.case == "steady" else "stall"
        title = server.tracks[track][0]
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        pcm = PCM(fifo, server)
        child = None
        try:
            print(f"Rune private test fixture URL: {server_url}", flush=True)
            print(f"Connect in Sources with disposable username/password; search for and play: {title}", flush=True)
            if args.rune:
                child = subprocess.Popen([str(Path(args.rune).resolve())], env={**os.environ, **env})
            else:
                print("Run the following in a second terminal (append the Rune binary path):", flush=True)
                print("env " + " ".join(f"{key}={shlex.quote(value)}" for key, value in env.items()) + " /path/to/rune", flush=True)
            def requested():
                if child and child.poll() is not None:
                    raise AssertionError(f"Rune exited before streaming (exit {child.returncode})")
                return server.first("body_started", track)
            started = until(requested, args.setup_timeout, "No track request; check source connection, query and Play.")
            def early_audio():
                result = pcm.get(440)
                if result:
                    return result
                if server.first("body_completed", track):
                    raise AssertionError("The whole HTTP body finished before first marker PCM.")
            early = until(early_audio, 12, "No valid 440 Hz PCM within 12 seconds of stream headers.")
            early_bytes = early["first_body_bytes"][track]
            if not 0 < early_bytes < started["length"]:
                raise AssertionError("The first decoded-audio marker was not measured while bytes remained.")
            mark_seconds = early["first_at"] - started["t"]
            print(f"PASS first 440 Hz PCM after {mark_seconds:.2f}s and {early_bytes}/{started['length']} body bytes", flush=True)

            if args.case == "steady":
                late = until(lambda: (
                    marker if (marker := pcm.get(1320)) and marker["last_at"] >= started["t"] + 92 else None
                ), 105, "No 1320 Hz PCM at least 92 wall seconds after the stream began.")
                if server.first("body_completed", track):
                    raise AssertionError("Late PCM was not observed while response was still in flight.")
                if not pcm.get(880):
                    raise AssertionError("The expected middle 880 Hz segment never reached the output.")
                max_gap = pcm.marker_gap(early["first_at"], late["last_at"])
                if max_gap > 4:
                    raise AssertionError(f"Healthy server playback had a {max_gap:.2f}s measured marker gap.")
                print(f"PASS worst marker gap between first and late PCM: {max_gap:.2f}s", flush=True)
                print(f"PASS 1320 Hz PCM at {late['last_at'] - started['t']:.2f}s with response still open", flush=True)

            if args.case == "replace":
                print("Now play Replacement track. Do not press Stop or disconnect.", flush=True)
                replacement = until(lambda: server.first("body_started", "replacement"), 12,
                                    "No replacement request while the old body was still stalled.")
                old_close = until(lambda: server.first("peer_closed", track), STOP_GRACE,
                                  "Opening another track did not close the original socket.")
                if abs(old_close["t"] - replacement["t"]) > STOP_GRACE or old_close["bytes"] >= started["length"]:
                    raise AssertionError(f"Old HTTP transfer persisted or closed outside the switch window: {old_close}")
                newer = until(lambda: pcm.get(1760), 8, "No decoded 1760 Hz replacement audio.")
                if not 0 < newer["first_body_bytes"]["replacement"] < replacement["length"]:
                    raise AssertionError("Replacement PCM was not proven before its response EOF.")
                time.sleep(1.1)
                last_old = max((p["last_at"] for m in (440, 880, 1320) if (p := pcm.get(m))), default=0)
                if last_old > newer["first_at"] + 1:
                    raise AssertionError("Stale old audio emitted after replacement started.")
                print("PASS switching during a stall closed the old socket, started replacement PCM, and did not replay old audio.",
                      flush=True)
                return

            current = until(lambda: api_state(control_port, token), 4, "Rune's control API was not reachable.")
            if current.get("can_seek"):
                raise AssertionError("Progressive stream advertised seek; test seek marker explicitly before shipping.")
            stop_at = time.monotonic() - server.origin
            stop_reply = control(control_port, token, "stop")
            if not stop_reply.get("queued"):
                raise AssertionError("Stop was not queued.")
            closed = until(lambda: server.first("peer_closed", track), STOP_GRACE,
                           "Stop did not close the real serving TCP socket within 3 seconds.")
            if not (stop_at - 0.05 <= closed["t"] < stop_at + STOP_GRACE and 0 < closed["bytes"] < started["length"]):
                raise AssertionError(f"Peer close occurred outside Stop window or after body completion: {closed}")
            print(f"PASS Stop closed the still-open response after {closed['t'] - stop_at:.2f}s, at "
                  f"{closed['bytes']}/{started['length']} bytes", flush=True)
            time.sleep(1.1)
            last = max((p["last_at"] for m in (440, 880, 1320) if (p := pcm.get(m))), default=0)
            if last > stop_at + 1:
                raise AssertionError("Old audio was still emitted >1 second after Stop.")
            stopped = until(lambda: (
                st if (st := api_state(control_port, token)) and not st.get("playing") else None
            ), 2, "Rune still reported audio playing after Stop.")
            _ = stopped
            print("PASS no stale marker audio or playing state after Stop", flush=True)
        finally:
            cleanup(child)
            pcm.close()
            server.shutdown()
            thread.join(timeout=3)


def self_test(full_wall=False):
    """Accelerated instrument test; explicitly not a Rune app test."""
    with tempfile.TemporaryDirectory(prefix="rune-stream-meter-") as td, Server(1.0 if full_wall else 0.08) as server:
        fifo = Path(td) / "capture.pcm"
        os.mkfifo(fifo, mode=0o600)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        pcm = PCM(fifo, server, pace=False)
        child = None
        try:
            cmd = ["ffmpeg", "-nostdin", "-v", "error", "-y", "-probesize", "4096",
                   "-i", f"http://127.0.0.1:{server.server_port}/rest/stream.view?id=slow",
                   "-ac", "1", "-ar", str(RATE), "-f", "s16le", str(fifo)]
            child = subprocess.Popen(cmd)
            started = until(lambda: server.first("body_started", "slow"), 4, "Reference decoder did not begin counting.")
            marker = until(lambda: pcm.get(440), 4, "Reference 440 Hz PCM marker missing.")
            assert 0 < marker["first_body_bytes"]["slow"] < started["length"], marker
            if full_wall:
                late = until(lambda: (
                    m if (m := pcm.get(1320)) and m["last_at"] >= started["t"] + 92 else None
                ), 105, "Reference decoder did not emit a 1320 Hz marker after the wall-clock boundary.")
                assert not server.first("body_completed", "slow"), "Reference response ended before late check."
                print(f"PASS reference decoder emitted 1320 Hz PCM at {late['last_at']-started['t']:.2f}s; stream still open.",
                      flush=True)
            stopped_at = time.monotonic() - server.origin
            cleanup(child)
            closed = until(lambda: server.first("peer_closed", "slow"), 3, "Reference socket did not close.")
            assert closed["t"] >= stopped_at - .01 and closed["bytes"] < started["length"], closed
            print("PASS instrumentation: correct marker samples before EOF, then real peer close. Not Rune validation.")
        finally:
            cleanup(child)
            pcm.close()
            server.shutdown()
            thread.join(timeout=3)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rune", help="Launch this Rune executable with isolated settings (requires its desktop display)")
    parser.add_argument("--case", choices=("steady", "stall", "replace"), default="steady")
    parser.add_argument("--setup-timeout", type=float, default=150)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--self-test-long", action="store_true", help="Calibrate against FFmpeg for 92 real wall seconds")
    args = parser.parse_args()
    try:
        self_test(args.self_test_long) if args.self_test or args.self_test_long else run(args)
    except (AssertionError, OSError) as exc:
        print(f"FAIL: {exc}", file=sys.stderr)
        raise SystemExit(1)
