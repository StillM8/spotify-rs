#!/usr/bin/env python3
"""Native Sillypee ALSA exact-sample boundary gate; never plays personal music."""
import argparse
import array
from contextlib import contextmanager
import json
import math
import importlib.util
import os
from pathlib import Path
import random
import subprocess
import sys
import tempfile
import threading
import time

# Reuse the repository's native headless client, without checkout-specific paths.
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location(
    "queue_fixture", Path(__file__).resolve().with_name("queue-fixture.py"),
)
portable = importlib.util.module_from_spec(spec)
spec.loader.exec_module(portable)
Client, keys, locate, sha, until = (
    portable.Client, portable.keys, portable.locate, portable.sha, portable.until,
)


def activate(c,key):
    locate(c,key)
    rev=c.call("tree.diff")["revision"]
    return c.call("action",{"key":key,"action":"click","revision":rev,"awaitFrame":True})


RATE=44100
WIDTH=2
# Odd sample counts isolate genuine boundary errors from millisecond rounding.
A_LEN=79_393
CANCEL_A_LEN=RATE*7+137
B_LEN=76_227
C_LEN=74_113
SILENCE=12_347
TOTAL=A_LEN+B_LEN+C_LEN
FLAG={"gapless":"settings-transition-gapless","standard":"settings-transition-standard"}


def le(samples):
    cooked=array.array("h",samples)
    if sys.byteorder!="little":cooked.byteswap()
    return cooked.tobytes()


def samples(raw):
    a=array.array("h")
    a.frombytes(raw[:len(raw)//WIDTH*WIDTH])
    if sys.byteorder!="little":a.byteswap()
    return a


def fixture(channels,a_len=A_LEN):
    rng=random.Random(309_711)
    pcm=array.array("h",(rng.randrange(-12000,12001) for _ in range((a_len+B_LEN+C_LEN)*channels)))
    start=(a_len+B_LEN)*channels
    end=start+SILENCE*channels
    pcm[start:end]=array.array("h",[0])*(SILENCE*channels)
    assert all(pcm[j]!=0 for j in [0,a_len*channels-1,a_len*channels,start-1,end])
    return pcm


def flac(p,source,rate=RATE,channels=1):
    subprocess.run(["ffmpeg","-nostdin","-v","error","-f","s16le","-ar",str(rate),"-ac",str(channels),
                    "-i","pipe:0","-c:a","flac",str(p)],input=le(source),check=True)
    return p


def alsa(fifo,channels):
    if channels==2:
        # Capture the default stereo-capable null device's native F32 directly;
        # the ALSA plug's conversion graph is deliberately not in this proof.
        return f"""pcm.sillypee_qa_null {{ type null }}
pcm.!default {{
    type file
    slave.pcm "sillypee_qa_null"
    file "{fifo}"
    format "raw"
}}
"""
    return f"""pcm.sillypee_qa_null {{ type null }}
pcm.sillypee_qa_record {{
    type file
    slave.pcm "sillypee_qa_null"
    file "{fifo}"
    format "raw"
}}
pcm.!default {{
    type plug
    slave {{ pcm "sillypee_qa_record" rate {RATE} format S16_LE channels {channels} }}
}}
"""


class Capture:
    """Keep the sink near wall playback speed; retain actual PCM, not frame logs."""
    def __init__(self,fifo,channels):
        self.channels=channels
        self.bytes_per_sample=4 if channels==2 else WIDTH
        self.rfd=os.open(fifo,os.O_RDONLY|os.O_NONBLOCK)
        self.wfd=os.open(fifo,os.O_WRONLY|os.O_NONBLOCK)
        self.data=bytearray()
        self.end=threading.Event()
        self.lock=threading.Lock()
        self.thread=threading.Thread(target=self.read,daemon=True)
        self.thread.start()
    def read(self):
        target=RATE*self.bytes_per_sample*self.channels//100
        block=bytearray()
        while not self.end.is_set():
            try:
                part=os.read(self.rfd,target-len(block))
            except BlockingIOError:
                part=b""
            if not part:
                self.end.wait(.002)
                continue
            block.extend(part)
            if len(block)==target:
                with self.lock:
                    self.data+=block
                    if len(self.data)>RATE*self.bytes_per_sample*self.channels*32:
                        self.end.set()
                block.clear()
                self.end.wait(.01)
    def frame_count(self):
        with self.lock:return len(self.data)//(self.bytes_per_sample*self.channels)
    def raw(self):
        with self.lock:raw=bytes(self.data)
        if self.channels==1:return raw
        f=array.array("f")
        f.frombytes(raw[:len(raw)//4*4])
        assert all(math.isfinite(x) and -1<=x<=1 for x in f), "expected native stereo F32 PCM"
        return le(max(-32768,min(32767,round(x*32768))) for x in f)
    def close(self):
        self.end.set();self.thread.join(2)
        os.close(self.wfd);os.close(self.rfd)


@contextmanager
def setup(binary,reference=False,fallback=False,cancel=False,channels=1):
    with tempfile.TemporaryDirectory(prefix="sillypee-gapless-") as temp:
        base=Path(temp)
        a_len=CANCEL_A_LEN if cancel else A_LEN
        pcm=fixture(channels,a_len)
        a=a_len*channels
        b=(a_len+B_LEN)*channels
        if reference:
            paths=[flac(base/"Reference.flac",pcm,channels=channels)]
        else:
            middle=pcm[a:b]
            if fallback:
                middle=array.array("h",(round(9500*math.sin(2*math.pi*880*i/48000))
                                        for i in range(81_600)))
            paths=[flac(base/"A.flac",pcm[:a],channels=channels),
                   flac(base/"B.flac",middle,rate=48_000 if fallback else RATE,channels=channels),
                   flac(base/"C.flac",pcm[b:],channels=channels)]
        data=base/"data"/"spotify-rs";data.mkdir(parents=True)
        (data/"local-library.json").write_text(json.dumps({
            "version":1,"entries":[{"path":str(p),"bytes":p.stat().st_size} for p in paths]}))
        fifo=base/"audio.pcm";os.mkfifo(fifo,0o600)
        config=base/"alsa.conf";config.write_text(alsa(fifo,channels))
        env={**os.environ,**{f"XDG_{k}_HOME":str(base/k.lower()) for k in ("CONFIG","CACHE","DATA")},
              "XDG_RUNTIME_DIR":temp,"ALSA_CONFIG_PATH":str(config),
             "LP_NUM_THREADS":os.environ.get("LP_NUM_THREADS","2")}
        for n in ("RUNE_CONTROL_PORT","RUNE_CONTROL_TOKEN_FILE","RUNE_INSPECT_SOCKET"):
            env.pop(n,None)
        out=Capture(fifo,channels)
        c=Client(binary,env,("--size","1200x1080"))
        try:
            assert c.call("hello")["windows"][0]["clockMode"]=="wall"
            yield c,out,pcm,base
        finally:
            c.p.terminate()
            try:c.p.wait(timeout=4)
            except subprocess.TimeoutExpired:c.p.kill();c.p.wait()
            out.close()


def local(c):
    d=keys(c)
    if "local" in d:
        activate(c,"local")
    elif "login-web" in d:
        activate(c,"login-web")
    else:
        activate(c,"explore")
        activate(c,"explore-import")
    locate(c,"library-play-0")


def set_transition(c,mode,ctx):
    activate(c,"top-settings")
    activate(c,"settings-tab-playback")
    if mode=="standard":activate(c,FLAG["gapless"])  # ensure a real persisted choice from clean defaults
    activate(c,FLAG[mode])
    preference=ctx/"data"/"spotify-rs"/"preferences.json"
    def selected():
        return preference.exists() and json.loads(preference.read_text()).get("settings",{}).get("transition_mode")==mode
    until(selected,4,f"UI did not persist {mode} mode")
    # Settings radio is orthogonal to volume and EQ; fixture starts clean.
    local(c)


def playlist(c):
    c.form("local-playlist-name","Reference split A B C")
    activate(c,"local-playlist-create")
    for i in range(3):
        activate(c,f"local-actions-{i}")
        activate(c,f"local-add-playlist-{i}")
        locate(c,f"local-playlist-track-{i}")
    d=keys(c)
    assert [d[f"local-playlist-track-{i}"]["name"] for i in range(3)]==["1. A","2. B","3. C"]


def anchor(a,b,start=0,end=None):
    """Find 24 consecutive sample values to within ±1 LSB, no wall/GUI assumptions."""
    end=min(len(a)-len(b)+1,end or len(a))
    for i in range(max(0,start),end):
        if abs(a[i]-b[0])<=1 and all(abs(a[i+j]-v)<=1 for j,v in enumerate(b)):
            return i
    return None


def compare(captured,expect,negative=False,channels=1):
    actual=samples(captured)
    w=24
    # Old native Rodio/ALSA stereo opens with a short channel setup prelude
    # even for one uninterrupted file. Align only after it; both joins and
    # authored silence remain far beyond this calibration-derived exclusion.
    excluded=2048*channels if channels==2 else 0
    matched=anchor(actual,expect[excluded:excluded+w],end=RATE*2*channels)
    assert matched is not None, "reference anchor absent from captured PCM"
    start=matched-excluded
    b0=A_LEN*channels
    c0=(A_LEN+B_LEN+SILENCE)*channels
    b=anchor(actual,expect[b0:b0+w],start=start+b0-100,end=start+b0+RATE*channels)
    z=anchor(actual,expect[c0:c0+w],start=start+c0-100,end=start+c0+RATE*channels)
    assert b is not None and z is not None, (b,z,start,len(actual))
    d1=b-(start+b0)
    d2=z-(start+c0)-d1
    print(f"ALSA sample anchors: start={start}, B boundary={b}, C post-silence={z}; "
          f"delta A/B={d1/channels:g} frames, delta B/C={d2/channels:g} frames",flush=True)
    if negative:
        assert d1 or d2,(d1,d2)
        print("PASS negative control detects ordinary transition differs from exact gapless sequence",flush=True)
        return
    assert d1==d2==0,(d1,d2)
    segment=actual[start+excluded:start+len(expect)]
    interior=expect[excluded:]
    assert len(segment)==len(interior),len(segment)
    bad=sum(abs(x-y)>1 for x,y in zip(segment,interior))
    maximum=max(abs(x-y) for x,y in zip(segment,interior))
    assert not bad, f"{bad} content samples outside ±1 LSB, max error {maximum}"
    s=start+(A_LEN+B_LEN)*channels
    consecutive=next((i for i,v in enumerate(actual[s:]) if v),None)
    assert consecutive==SILENCE*channels,consecutive
    print(f"PASS {len(segment)//channels} audio frames ({channels}ch, excluded startup {excluded//channels}) at ±1 LSB (max {maximum}); "
          f"authored silence exactly {consecutive//channels} frames; no boundary loss, gap, repeat or overlap",flush=True)


def compare_fallback(captured,expect):
    actual=samples(captured)
    a=anchor(actual,expect[:24],end=RATE*2)
    assert a is not None,"first compatible FLAC did not output"
    z0=A_LEN+B_LEN+SILENCE
    c=anchor(actual,expect[z0:z0+24],start=a+A_LEN,end=a+A_LEN+RATE*6)
    assert c is not None,"fallback lost next compatible FLAC"
    middle=[]
    w=RATE//20
    for i in range(a+A_LEN,c-w,w):
        block=actual[i:i+w]
        if max(block)-min(block)<1000: continue
        zc=sum(x<=0<y for x,y in zip(block,block[1:]))
        if abs(zc*RATE/(len(block)-1)-880)<27:middle.append(i)
    assert len(middle)>15, f"only {len(middle)} 880 Hz windows from incompatible 48k segment"
    assert a+A_LEN-24 <= middle[0] < middle[-1] < c
    print(f"PASS Gapless mode kept playable 48k FLAC fallback: 44.1k A anchor={a}, "
          f"880 Hz B windows={len(middle)}, 44.1k C post-silence anchor={c}; "
          "no gapless guarantee for mixed rates",flush=True)


def stop_before_join(c,out,expected,channels):
    a_len=CANCEL_A_LEN*channels
    initial=expected[:24]
    start=until(lambda:((x,) if (x:=anchor(samples(out.raw()),initial,end=RATE*2*channels))
                        is not None else None),8,"no first-track authored PCM")[0]
    until(lambda:out.frame_count()>=start//channels+RATE*2,6,"first track did not settle")
    at=out.frame_count()
    assert at-start//channels < CANCEL_A_LEN-RATE*2, "fixture left too little time before join"
    activate(c,"local-stop")
    until(lambda:keys(c).get("island-toggle",{}).get("name")!="Pause",5,"native Stop stayed playing")
    # Deliberately wait past where an un-cancelled source would hand off.
    time.sleep(max(1.0,1.0+(CANCEL_A_LEN+start//channels-at)/RATE))
    observed=samples(out.raw())
    b=anchor(observed,expected[a_len:a_len+24],start=start)
    assert b is None, f"stale successor audio at sample {b} after Stop"
    last=next((i for i in range(len(observed)-1,start,-1) if observed[i]),0)
    assert last>start+RATE*channels and last<start+a_len-RATE//4*channels,(start,last,a_len)
    print(f"PASS native Stop during A after {(at-start/channels)/RATE:.3f}s, "
          f"last A PCM at {(last-start)/RATE/channels:.3f}s (< A EOF); "
          "no B samples or late restart beyond the boundary",flush=True)


def run(args):
    bad=args.case in ("standard","baseline")
    single=args.case=="reference"
    print("desktop candidate SHA-256",sha(args.app),flush=True)
    fallback=args.case=="fallback"
    cancel=args.case=="cancel"
    channels=2 if args.stereo else 1
    if (fallback or cancel) and args.stereo:raise SystemExit("mixed-rate and cancel probes are mono only")
    with setup(args.app.resolve(),reference=single,fallback=fallback,cancel=cancel,channels=channels) as (c,out,expected,ctx):
        if args.case in FLAG or fallback or cancel:set_transition(c,"gapless" if fallback or cancel else args.case,ctx)
        else:local(c)
        if single:
            activate(c,"library-play-0")
        else:
            playlist(c)
            activate(c,"local-collection-play")
        # Wait for real completion UI as well as sufficient captured raw PCM.
        until(lambda:any(n.get("name")=="Pause" for k,n in keys(c).items()
                         if k in ("local-toggle","island-toggle")),8,"native playback never started")
        if cancel:
            stop_before_join(c,out,expected,channels)
            return
        until(lambda:keys(c).get("island-toggle",{}).get("name")=="Play",16,
              "player never reached natural queue stop")
        # Worker EOF can lead what the paced ALSA test FIFO has drained.
        # Wait for reference-length bytes, then allow the final device batch through.
        try: until(lambda:out.frame_count()>=len(expected)//channels,2,"ALSA tail not yet drained")
        except AssertionError: pass
        time.sleep(.5)
        cap=out.raw()
        print(f"captured {len(cap)//(WIDTH*channels)} frames ({channels}ch) over ALSA",flush=True)
        if args.pcm:args.pcm.write_bytes(cap)
        if fallback:compare_fallback(cap,expected)
        else:compare(cap,expected,negative=bad,channels=channels)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("case",choices=["reference","baseline","gapless","standard","fallback","cancel"])
    p.add_argument("--app",type=Path,required=True)
    p.add_argument("--stereo",action="store_true",help="generate independent left/right 44.1 kHz samples")
    p.add_argument("--pcm",type=Path,help="optional temporary raw PCM capture for debugging")
    run(p.parse_args())
