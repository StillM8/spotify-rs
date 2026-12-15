#!/usr/bin/env python3
"""Desktop UI/ALSA seek gate for same-representation authenticated raw FLAC."""
import argparse
import hashlib
import importlib.util
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading
import time
import urllib.parse

from measure import PCM, MeteredHandler, alsa_config, protocol, until

SPEC = importlib.util.spec_from_file_location(
    "ui_acceptance", Path(__file__).resolve().with_name("ui-acceptance.py")
)
ui = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ui)
Cases, Client, demand, layout, phase, select = (
    ui.Cases, ui.Client, ui.demand, ui.layout, ui.phase, ui.select
)


SEEK_KEY=os.environ.get("RUNE_QA_SEEK_KEY","stream-seek")
TRACK="Sillypee FLAC seek markers"
BAND_SECONDS=18
TOTAL_SECONDS=BAND_SECONDS*3
PASS="fixture-pass"
USER="fixture"


def seek_marker_track():
    # A separate backward target at 6s makes rewind-to-zero fail even if the UI
    # falsely shows request success at 0:06. Each band is long enough for ALSA pacing.
    bands=[(440,4),(1760,8),(440,6),(880,18),(1320,18)]
    cmd=["ffmpeg","-nostdin","-v","error"]
    for hz,duration in bands:
        cmd+=["-f","lavfi","-i",f"sine=frequency={hz}:sample_rate=44100:duration={duration}"]
    with tempfile.TemporaryDirectory(prefix="sillypee-marker-") as temp:
        path=Path(temp)/"markers.flac"
        subprocess.run([*cmd,"-filter_complex",f"concat=n={len(bands)}:v=0:a=1",
                        "-c:a","flac",str(path)],check=True)
        return path.read_bytes()


class SeekFixture(Cases):
    def __init__(self, case):
        super().__init__(case)
        self.RequestHandlerClass=SeekHandler
        marker=seek_marker_track()
        assert marker.startswith(b"fLaC\x00\x00\x00\x22")
        assert any(marker[26:42]), "FFmpeg fixture must have STREAMINFO MD5"
        self.changed=protocol.wav_track(1760,1760,1760,seconds=BAND_SECONDS) if case=="changed" else None
        if case=="unsupported":
            marker=marker[:26]+bytes(16)+marker[42:]
        self.tracks={"stall":(TRACK,marker)}


class SeekHandler(MeteredHandler):
    def do_GET(self):
        u=urllib.parse.urlsplit(self.path)
        q=urllib.parse.parse_qs(u.query)
        auth=q.get("u")==[USER] and bool(q.get("s")) and (
            q.get("t")==[hashlib.md5((PASS+q["s"][0]).encode()).hexdigest()])
        if not auth:
            self.send_body(b'{"subsonic-response":{"status":"failed","error":{"code":40}}}',
                           "application/json",status=401)
            return
        self.request_query=q
        return super().do_GET()

    def send_audio(self, ident, body):
        srv=self.server
        with srv.lock:
            srv.attempt+=1
            seq=srv.attempt
        q=self.request_query
        srv.record("request",id=ident,attempt=seq,authenticated=True,
                   raw=q.get("format")==["raw"],range=self.headers.get("Range"),
                   time_offset=q.get("timeOffset"),offset=q.get("offset"))
        if self.headers.get("Range") or q.get("timeOffset") or q.get("offset"):
            self.send_body(b"Unexpected range/offset on linear seek fixture","text/plain",status=416)
            return
        if seq>1 and srv.changed:
            body=srv.changed
        self.send_response(200)
        self.send_header("Content-Length",str(len(body)))
        self.send_header("Content-Type","audio/flac")
        self.send_header("Connection","close")
        self.end_headers()
        self.close_connection=True
        srv.record("body_started",id=ident,attempt=seq,start=0,length=len(body))
        sent=0
        try:
            if seq>1 and srv.case=="pending":
                if not self.wait_peer(14):
                    raise BrokenPipeError
            elif seq>1 and srv.case=="changed":
                self.wfile.write(body[:16384]); sent=16384
                srv.update_bytes(ident,sent)
                if not self.wait_peer(10):
                    raise BrokenPipeError
            # Eight bounded writes, far faster than realtime, preserve a live response
            # during initial playback and permit software discard near target.
            step=(len(body)-sent+7)//8
            for o in range(sent,len(body),step):
                b=body[o:o+step]
                self.wfile.write(b)
                sent+=len(b); srv.update_bytes(ident,sent)
                if sent<len(body) and not self.wait_peer(.13):
                    raise BrokenPipeError
            srv.record("body_completed",id=ident,attempt=seq,bytes=sent)
        except (BrokenPipeError,ConnectionResetError):
            srv.record("peer_closed",id=ident,attempt=seq,bytes=sent)


def child_nodes(node):
    yield node
    for c in node.get("children", ()):
        yield from child_nodes(c)


def stream_nodes(c):
    nodes=c.nodes()
    player=next((n for n in nodes if n.get("key")=="stream-player"),None)
    return list(child_nodes(player)) if player else [n for n in nodes if n.get("key","").startswith("stream-")]


def seek_node(c):
    return next((n for n in c.nodes() if n.get("key")==SEEK_KEY), None)


def elapsed_layout(d):
    value=d.get("stream-elapsed","")
    m=re.match(r"^(?:Last played )?(\d+):(\d{2})",value)
    if m: return int(m[1])*60+int(m[2])
    raise AssertionError(f"stream elapsed unavailable/invalid: {value!r}")


def elapsed(c):
    return elapsed_layout(layout(c))


def committed(c,target,required="Streaming"):
    def read():
        d=layout(c)
        if d.get("stream-phase")==required:
            pos=elapsed_layout(d)
            if abs(pos-target)<=2.5:
                return (pos,d["stream-elapsed"])
    return until(read,4,f"decoded seek {target}s did not commit {required} within 4s")


def drag_seek(c, secs):
    n=until(lambda:seek_node(c),8,"verified RAW FLAC seek control unavailable")
    assert "disabled" not in n.get("states",()), n
    x,y,w,h=n["bounds"]
    # Slider clamp/handle insets must be small relative to these 18 s bands.
    pad=6
    rail=w-2*pad
    target=x+pad+(secs/TOTAL_SECONDS)*rail
    start=x+pad+min(.99,max(.01,elapsed(c)/TOTAL_SECONDS))*rail
    c.call("input",{"type":"drag","x":start,"y":y+h/2,"dx":target-start,"dy":0,"dur":0.26})


def get_attempt(srv,n):
    rs=srv.read_events("request")
    return rs[n-1] if len(rs)>=n else None


def valid_request(srv,n):
    r=until(lambda:get_attempt(srv,n),8,f"no authenticated seek request {n}")
    assert r["authenticated"] and r["raw"] and not (r["range"] or r["time_offset"] or r["offset"]),r
    return r


def marker_since(pcm, marker, when):
    with pcm.lock:
        return next(((t,f) for t,f in pcm.coverage if f==marker and t>=when),None)


def wrong_markers_since(pcm, marker, when):
    with pcm.lock:
        return [(round(t,3),f) for t,f in pcm.coverage if f!=marker and t>=when]


def wait_clock(c, target):
    """PCM can be captured just before the next real UI poll. Wait for both."""
    def committed():
        values = layout(c)
        if values.get("stream-phase") not in ("Streaming", "Buffering…"):
            return None
        m = re.match(r"^(\d+):(\d{2})", values.get("stream-elapsed", ""))
        if not m:
            return None
        at = int(m.group(1)) * 60 + int(m.group(2))
        return values if abs(at - target) <= 2.5 else None
    return until(committed, 3, "target audio arrived but the UI did not confirm the clock")


def detect_seek(c,srv,pcm,target,expected,attempt):
    drag_seek(c,target)
    req=valid_request(srv,attempt)
    first=until(lambda:marker_since(pcm,expected,req["t"]),8,
                f"no real {expected} Hz after seek to {target:g} seconds")
    committed(c,target)
    time.sleep(.45)
    assert not wrong_markers_since(pcm,expected,first[0]),         (first,wrong_markers_since(pcm,expected,first[0]))
    assert len(srv.read_events("request"))==attempt, "one seek gesture must start exactly one request"
    print(f"PASS target {target:g}s yielded real {expected} Hz PCM after "
          f"{first[0]-req['t']:.3f}s, authenticated raw byte-zero reload",flush=True)
    return first


def verify(c,srv,pcm,case,snap_path=None):
    select(c,f"http://127.0.0.1:{srv.server_port}",TRACK)
    first=valid_request(srv,1)
    until(lambda:marker_since(pcm,440,first["t"]),8,"marker playback never started")
    phase(c,"Streaming")
    if case=="unsupported":
        n=seek_node(c)
        assert n is None or "disabled" in n.get("states",()), n
        assert demand(c,"stream-unavailable")["stream-unavailable"] == "Seeking unavailable for this stream"
        time.sleep(.8)
        assert not get_attempt(srv,2), srv.events
        print("PASS zero STREAMINFO digest plays normally but has no enabled seek",flush=True)
        return
    if case=="markers":
        detect_seek(c,srv,pcm,42,1320,2)
        detect_seek(c,srv,pcm,25,880,3)
        detect_seek(c,srv,pcm,6,1760,4)
        return
    if case=="paused":
        c.tap("stream-toggle")
        phase(c,"Paused")
        time.sleep(1.15)
        now=time.monotonic()-srv.origin
        drag_seek(c,42)
        req=valid_request(srv,2)
        _,old=committed(c,42,"Paused")
        time.sleep(1.25)
        assert phase(c,"Paused",1)["stream-elapsed"]==old
        assert not any(marker_since(pcm,m,max(now,req["t"])) for m in (440,880,1320,1760)), "audio emitted while paused"
        resumed=time.monotonic()-srv.origin
        c.tap("stream-toggle")
        tone=until(lambda:marker_since(pcm,1320,resumed),8,"resume did not begin from paused seek target")
        assert not wrong_markers_since(pcm,1320,tone[0]), tone
        print(f"PASS paused seek froze at {old}, emitted no marker until explicit Play, then 1320 Hz",flush=True)
        return
    if case=="pending":
        drag_seek(c,42)
        req=valid_request(srv,2)
        until(lambda: next((e for e in srv.read_events("body_started") if e["attempt"]==2),None),
              4,"seek response headers did not arrive")
        seeking=phase(c,"Seeking…",5)
        assert seeking["stream-seek-target"].startswith("Target 0:4"), seeking
        assert seeking["stream-elapsed"].startswith("Last played 0:0"), seeking
        assert seek_node(c) is None, "busy seek should not expose a second active slider"
        if snap_path:
            c.call("snap", {"path":str(snap_path.resolve())})
            assert snap_path.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")
        demand(c,"stream-stop")
        at=time.monotonic()-srv.origin
        c.tap("stream-stop")
        closed=until(lambda:next((e for e in srv.read_events("peer_closed")
                                 if e["attempt"]==2 and e["t"]>=at-.025),None),3,
                     "UI Stop did not close pending seek TCP")
        assert closed["t"] < at+3 and closed["bytes"]==0, closed
        until(lambda:"stream-phase" not in layout(c),4,"stopped seek left stream UI visible")
        time.sleep(1.1)
        assert not get_attempt(srv,3)
        assert not any(marker_since(pcm,m,at+1) for m in (440,880,1320,1760))
        print(f"PASS UI Stop closed pending seek {closed['t']-at:.3f}s; no late/restart PCM",flush=True)
        return
    if case=="changed":
        drag_seek(c,42)
        req=valid_request(srv,2)
        failed=phase(c,"Couldn’t seek",10)
        assert failed["stream-retry"]=="Restart track" and failed["stream-elapsed"].startswith("Last played "), failed
        time.sleep(.8)
        assert not marker_since(pcm,1760,req["t"]), "mismatched representation reached output"
        assert not marker_since(pcm,1320,req["t"]), "claimed target audio despite mismatched source"
        assert not get_attempt(srv,3)
        assert abs(elapsed(c)-42)>2.5, "failed seek pretended target elapsed"
        print("PASS changed FLAC checksum failed closed, no fake target clock, no automatic retry",flush=True)


def run(args):
    executable=args.app.resolve()
    with executable.open("rb") as fp:
        print("desktop candidate SHA-256",hashlib.file_digest(fp,"sha256").hexdigest(),flush=True)
    with tempfile.TemporaryDirectory(prefix="sillypee-seek-ui-") as temp, SeekFixture(args.case) as srv:
        root=Path(temp)
        fifo=root/"audio.pcm"; os.mkfifo(fifo,0o600)
        config=root/"alsa.conf"; config.write_text(alsa_config(fifo))
        env={**os.environ,**{f"XDG_{k}_HOME":str(root/k.lower()) for k in ("CONFIG","DATA","CACHE")},
             "XDG_RUNTIME_DIR":temp,"ALSA_CONFIG_PATH":str(config),
             "LP_NUM_THREADS":os.environ.get("LP_NUM_THREADS","2")}
        srv.origin=time.monotonic()
        thread=threading.Thread(target=srv.serve_forever,daemon=True);thread.start()
        pcm=PCM(fifo,srv)
        c=Client(executable,env)
        try:
            verify(c,srv,pcm,args.case,args.snap)
        except Exception:
            try: print("UI status:",{k:v for k,v in layout(c).items() if k.startswith("stream-")},flush=True)
            except Exception: pass
            raise
        finally:
            c.p.terminate()
            try:c.p.wait(timeout=5)
            except subprocess.TimeoutExpired:c.p.kill();c.p.wait()
            pcm.close()
            srv.shutdown();thread.join(3)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("case",choices=["markers","paused","pending","changed","unsupported"])
    p.add_argument("--app",type=Path,required=True)
    p.add_argument("--snap",type=Path,help="optional pending-state PNG under the current directory or temp")
    run(p.parse_args())
