#!/usr/bin/env python3
"""Exercise real native Sillypee UI transport via Rune inspector stdin and real ALSA PCM."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import urllib.parse
from measure import PCM, Server, MeteredHandler, alsa_config, until, protocol

class Client:
    """Drive the real desktop UI over Rune's wall-clock stdin inspector."""

    def __init__(self, binary, env):
        self.p = subprocess.Popen(
            [str(binary), "--realtime", "--inspect-socket", "stdin",
             "--size", "1000x760", "--scale", "1", "--max-duration", "185"],
            text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env,
        )
        self.ident = 0

    def call(self, method, params=None):
        self.ident += 1
        self.p.stdin.write(json.dumps({
            "jsonrpc": "2.0", "id": self.ident, "method": method, "params": params or {},
        }) + "\n")
        self.p.stdin.flush()
        while line := self.p.stdout.readline():
            if not line.startswith("{"):
                continue
            response = json.loads(line)
            if response.get("id") == self.ident:
                if "error" in response:
                    raise RuntimeError(response["error"])
                return response["result"]
        raise RuntimeError(f"headless player ended: {self.p.poll()}")

    def nodes(self):
        def walk(node):
            yield node
            for child in node.get("children", []):
                yield from walk(child)

        return list(walk(self.call("tree")["tree"]["accessibility"]))

    def tap(self, key):
        self.call("input", {"type": "tap", "key": key})

    def form(self, key, value):
        self.call("input", {"events": [{"type": "tap", "key": key}, {"type": "type", "text": value}]})



class Cases(Server):
    def __init__(self, case):
        super().__init__()
        self.RequestHandlerClass = CaseHandler
        self.case = case
        self.cut = threading.Event()
        self.short = protocol.wav_track(440, 880, 1320, seconds=4)
        self.tracks["stall"] = ("Intentional stall", self.short)
        self.attempt = 0

    def read_events(self, name, ident="stall"):
        with self.lock:
            return [e for e in self.events if e["event"] == name and e.get("id") == ident]


class CaseHandler(MeteredHandler):
    def send_audio(self, ident, body):
        if ident != "stall":
            return super().send_audio(ident, body)
        srv = self.server
        with srv.lock:
            srv.attempt += 1
            request = srv.attempt
        opts = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
        srv.record("request", id=ident, attempt=request, range=self.headers.get("Range"),
                   time_offset=opts.get("timeOffset"))
        sent = 0
        try:
            pending = srv.case == "cancel-headers"
            if pending and not self.wait_peer(12):
                raise BrokenPipeError
            self.send_response(200)
            self.send_header("Content-Type", "audio/flac")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.close_connection = True
            srv.record("body_started", id=ident, attempt=request, length=len(body), start=0)
            if srv.case.startswith("cancel"):
                prefix = b""
            elif srv.case == "stop":
                prefix = body[:len(body)//4]
            elif request == 1:
                prefix = body[:len(body)*7//10]
            else:
                prefix = body[:len(body)*2//5]
            if prefix:
                self.wfile.write(prefix)
                sent = len(prefix)
                srv.update_bytes(ident, sent)
            if srv.case == "retry" and request == 1:
                if not srv.cut.wait(18):
                    raise AssertionError("test never requested fault injection")
                srv.record("fixture_cut", id=ident, attempt=request, bytes=sent)
                # Advertised Content-Length was larger; deliberate truncation.
                return
            if not self.wait_peer(15):
                raise BrokenPipeError
            self.wfile.write(body[sent:])
            srv.record("body_completed", id=ident, attempt=request, bytes=len(body))
        except (BrokenPipeError, ConnectionResetError):
            srv.record("peer_closed", id=ident, attempt=request, bytes=sent)


def layout(c):
    return {n["key"]: n.get("name", "") for n in c.nodes() if n.get("key")}


def demand(c, k, timeout=8):
    return until(lambda: (d if k in (d := layout(c)) else None), timeout, f"missing UI key: {k}")


def phase(c, name, timeout=12):
    try:
        return until(lambda: (d if (d := layout(c)).get("stream-phase") == name else None),
                     timeout, f"UI phase never became {name!r}")
    except AssertionError as exc:
        actual = {a: b for a, b in layout(c).items() if a.startswith("stream-")}
        raise AssertionError(f"{exc}; observed stream UI: {actual}") from None


def open_server_setup(c):
    """Use the current Home/Explore entry, or the legacy login entry for an older binary."""
    c.call("hello")
    if "home-server" in layout(c):
        c.tap("home-server")
        demand(c, "explore-connect")
        c.tap("explore-connect")
    else:
        c.tap("login-sources")
    demand(c, "source-url")


def select(c, addr, title):
    open_server_setup(c)
    c.form("source-url", addr)
    c.form("source-username", "fixture")
    c.form("source-password", "fixture-pass")
    c.tap("source-connect")
    demand(c, "source-disconnect")
    c.tap("explore")
    c.tap("explore-server")
    b = until(lambda: next((n for n in c.nodes() if n.get("role") == "button"
                            and n.get("name", "").startswith(f"Play: {title} by ")), None),
              8, f"missing Play button for {title}")
    c.tap(b["key"])


def command(c, srv, pcm, key, ident="stall", before_eof=True):
    demand(c, key)
    when = time.monotonic() - srv.origin
    c.tap(key)
    close = until(lambda: next((e for e in srv.read_events("peer_closed", ident)
                                 if e["t"] >= when-.025), None),
                  3, f"UI {key} did not close peer in 3 sec")
    assert close["t"] < when+3, close
    if before_eof:
        assert not srv.read_events("body_completed", ident), srv.events
    gone = layout(c)
    assert "stream-phase" not in gone, gone
    time.sleep(1.1)
    for marker in (440, 880, 1320):
        assert not pcm.get(marker) or pcm.get(marker)["last_at"] <= when+1, marker
    print(f"PASS {key} peer close={close['t']-when:.3f}s bytes={close['bytes']} no late audible PCM",
          flush=True)


def snap(c, args, phase):
    if not args.snaps:
        return
    name=args.snaps.resolve()/f"{args.case}-{phase}.png"
    name.parent.mkdir(parents=True,exist_ok=True)
    c.call("snap",{"path":str(name)})
    assert name.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
    print(f"captured {name}",flush=True)


def main(args):
    binary = args.app.resolve()
    with binary.open("rb") as executable:
        print("Linux desktop executable SHA256="
              + hashlib.file_digest(executable, "sha256").hexdigest(), flush=True)
    with tempfile.TemporaryDirectory(prefix="sillypee-ui-") as p, Cases(args.case) as srv:
        root = Path(p)
        fifo = root/"audio.pcm"
        os.mkfifo(fifo,0o600)
        conf = root/"alsa.conf"
        conf.write_text(alsa_config(fifo))
        env = {**os.environ,
               **{f"XDG_{k}_HOME":str(root/k.lower()) for k in ("CONFIG","DATA","CACHE")},
               "XDG_RUNTIME_DIR":p,"ALSA_CONFIG_PATH":str(conf),
               "LP_NUM_THREADS":os.environ.get("LP_NUM_THREADS","2")}
        srv.origin = time.monotonic()
        thread = threading.Thread(target=srv.serve_forever, daemon=True)
        thread.start()
        capture = PCM(fifo,srv)
        c = Client(binary,env)
        ident = "slow" if args.case == "steady" else "stall"
        try:
            select(c, f"http://127.0.0.1:{srv.server_port}",srv.tracks[ident][0])
            if args.case == "cancel-headers":
                until(lambda: srv.read_events("request"), 4, "no accepted HTTP request")
            else:
                until(lambda: srv.read_events("body_started",ident), 4, "no started response")
            if args.case.startswith("cancel"):
                starting = phase(c,"Starting…",4)
                time.sleep(1.1)
                assert phase(c,"Starting…",2)["stream-elapsed"] == starting["stream-elapsed"], starting
                assert all(capture.get(k) is None for k in [440,880,1320])
                if args.case=="cancel-headers":
                    assert not srv.read_events("body_started"), srv.events
                snap(c,args,"starting")
                command(c,srv,capture,"stream-cancel")
                return
            early = until(lambda: capture.get(440), 12, "no native 440 Hz PCM in 12 sec")
            assert 0 < early["first_body_bytes"][ident] < len(srv.tracks[ident][1]), early
            t0 = srv.read_events("body_started",ident)[0]["t"]
            print(f"PASS first PCM {early['first_at']-t0:.3f}s after headers at "
                  f"{early['first_body_bytes'][ident]} bytes", flush=True)
            if args.case == "steady":
                def late_marker():
                    m = capture.get(1320)
                    return m if m and m["last_at"]>=t0+92 else None
                late = until(late_marker,108,"no 1320 Hz PCM beyond 92 wall seconds")
                assert not srv.read_events("body_completed",ident), srv.events
                assert capture.get(880), "missing middle marker"
                gap=capture.marker_gap(early["first_at"],late["last_at"])
                assert gap <= 4, gap
                print(f"PASS 1320 Hz at {late['last_at']-t0:.3f}s before EOF; max gap={gap:.3f}s",flush=True)
                command(c,srv,capture,"stream-stop",ident)
            elif args.case == "stop":
                def sustained_buffering():
                    d = layout(c)
                    recent = capture.get(440)
                    if (d.get("stream-phase") == "Buffering…" and recent
                        and time.monotonic() - srv.origin - recent["last_at"] >= .65):
                        return d
                buffering = until(sustained_buffering, 10, "no sustained starvation after real PCM")
                mark = buffering["stream-elapsed"]
                time.sleep(1.25)
                assert phase(c,"Buffering…",2)["stream-elapsed"] == mark, mark
                assert capture.get(440)["last_at"] < time.monotonic()-srv.origin-.8
                assert "stream-retry" not in layout(c)
                print(f"PASS post-PCM buffering clock frozen at {mark}",flush=True)
                snap(c,args,"buffering")
                command(c,srv,capture,"stream-stop")
            elif args.case == "retry":
                until(lambda: capture.get(880), 10, "first stream did not advance to 880 Hz")
                srv.cut.set()
                failed=phase(c,"Stream interrupted",12)
                assert "stream-retry" in failed and "stream-stop" not in failed, failed
                snap(c,args,"interrupted")
                time.sleep(2.2)
                assert len(srv.read_events("request"))==1, srv.events
                retry_at=time.monotonic()-srv.origin
                c.tap("stream-retry")
                reqs=until(lambda: (rs if len(rs := srv.read_events("request"))>=2 else None),
                           6,"retry did not make a new HTTP request")
                assert len(reqs)==2 and reqs[-1]["t"]>=retry_at-.025 and reqs[-1]["time_offset"] in (None, ["0"]), reqs
                assert reqs[-1]["range"] in (None,"bytes=0-"), reqs
                def first_after_retry():
                    with capture.lock:
                        return next(((ts,m) for ts,m in capture.coverage if ts>=retry_at+.15),None)
                restart=until(first_after_retry,8,"no PCM after retry")
                assert restart[1]==440, restart
                print(f"PASS retry was manual, started at byte 0; first PCM marker was {restart[1]}",flush=True)
                phase(c,"Streaming",5)
                snap(c,args,"playing")
                command(c,srv,capture,"stream-stop")
        finally:
            c.p.terminate()
            try: c.p.wait(timeout=5)
            except subprocess.TimeoutExpired: c.p.kill(); c.p.wait()
            capture.close()
            srv.shutdown()
            thread.join(3)


if __name__=="__main__":
    p=argparse.ArgumentParser()
    p.add_argument("case",choices=["cancel-headers","cancel-first-byte","stop","retry","steady"])
    p.add_argument("--app",type=Path,required=True,help="path to the candidate Sillypee desktop binary")
    p.add_argument("--snaps",type=Path,help="optional desktop PNG evidence directory")
    main(p.parse_args())
