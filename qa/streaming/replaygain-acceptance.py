#!/usr/bin/env python3
"""Real native SILLYPEE ReplayGain PCM gate using locally generated tagged FLAC."""
import argparse
import array
from contextlib import contextmanager
from dataclasses import dataclass
import importlib.util
import json
import math
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location(
    "gapless_acceptance", Path(__file__).resolve().with_name("gapless-acceptance.py"),
)
meter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(meter)
Client, Capture, keys, activate, until, sha, samples, le, anchor = (
    meter.Client, meter.Capture, meter.keys, meter.activate, meter.until, meter.sha,
    meter.samples, meter.le, meter.anchor,
)
RATE=44_100
HALF_WINDOW=RATE//20
TRANSITION_KEYS={"gapless":"settings-transition-gapless","crossfade":"settings-transition-crossfade"}


@dataclass(frozen=True)
class Probe:
    name:str
    hz:int
    amplitude:int
    track_db:float|None=None
    track_peak:float|None=None
    album_db:float|None=None
    album_peak:float|None=None

    def tags(self):
        result={}
        for prefix, db, peak in (("TRACK",self.track_db,self.track_peak),
                                  ("ALBUM",self.album_db,self.album_peak)):
            if db is not None:result[f"REPLAYGAIN_{prefix}_GAIN"]=f"{db:+.2f} dB"
            if peak is not None:result[f"REPLAYGAIN_{prefix}_PEAK"]=f"{peak:.6f}"
        return result


PROBES=[
    Probe("01-Quiet",440,4000,6.02,.125,-3.01,.5),
    Probe("02-Loud",880,16000,-6.02,.5,-3.01,.5),
    Probe("03-Untagged",1320,6000),
    Probe("04-No-Peak",1760,6500,6.02),
    Probe("05-Limited",2200,26000,6.02,.9),
    Probe("06-Album-No-Peak",2640,5000,6.02,.2,6.02,None),
    Probe("07-Negative-No-Peak",3080,12000,-6.02),
]


def fixture(probe,n):
    return array.array("h",(round(probe.amplitude*math.sin(2*math.pi*probe.hz*i/RATE+0.371))
                            for i in range(n)))


def enc(path,source,tags):
    cmd=["ffmpeg","-nostdin","-v","error","-f","s16le","-ar",str(RATE),"-ac","1","-i","pipe:0"]
    for k,v in tags.items():cmd+=["-metadata",f"{k}={v}"]
    subprocess.run([*cmd,"-c:a","flac",str(path)],input=le(source),check=True)
    check=subprocess.check_output(["ffprobe","-v","error","-show_entries","format_tags","-of","json",str(path)])
    actual={k.upper():v for k,v in json.loads(check).get("format",{}).get("tags",{}).items()}
    assert all(actual.get(k)==v for k,v in tags.items()),(tags,actual)


@contextmanager
def setup(binary,case):
    with tempfile.TemporaryDirectory(prefix="sillypee-replaygain-") as temp:
        base=Path(temp)
        chosen=PROBES[:2] if case in ("gapless","crossfade") else PROBES
        tracks=[]
        for i,p in enumerate(chosen):
            frames=(RATE*7+137+i*17) if case=="crossfade" else (RATE+12_137+i*17)
            signal=fixture(p,frames)
            path=base/f"{p.name}.flac"
            enc(path,signal,p.tags())
            tracks.append((path,p,signal))
        data=base/"data"/"spotify-rs";data.mkdir(parents=True)
        (data/"local-library.json").write_text(json.dumps({
            "version":1,"entries":[{"path":str(path),"bytes":path.stat().st_size} for path,_,_ in tracks]}))
        fifo=base/"audio.pcm";os.mkfifo(fifo,0o600)
        config=base/"alsa.conf";config.write_text(meter.alsa(fifo,1))
        env={**os.environ,**{f"XDG_{k}_HOME":str(base/k.lower()) for k in ("CONFIG","CACHE","DATA")},
             "XDG_RUNTIME_DIR":temp,"ALSA_CONFIG_PATH":str(config),
             "LP_NUM_THREADS":os.environ.get("LP_NUM_THREADS","2")}
        for n in ("RUNE_CONTROL_PORT","RUNE_CONTROL_TOKEN_FILE","RUNE_INSPECT_SOCKET"):
            env.pop(n,None)
        out=Capture(fifo,1)
        c=Client(binary,env)
        try:
            assert c.call("hello")["windows"][0]["clockMode"]=="wall"
            yield c,out,tracks,data
        finally:
            c.p.terminate()
            try:c.p.wait(timeout=4)
            except subprocess.TimeoutExpired:c.p.kill();c.p.wait()
            out.close()


def set_mode(c,data,mode,transition=None):
    doc=data/"preferences.json"
    activate(c,"top-settings")
    activate(c,"settings-tab-playback")
    if mode=="off":
        activate(c,"settings-replaygain-track") # ensure Off is a real user change
    activate(c,f"settings-replaygain-{mode}")
    if transition:
        activate(c,TRANSITION_KEYS[transition])
    def saved():
        if not doc.exists():return False
        settings=json.loads(doc.read_text()).get("settings",{})
        return settings.get("replay_gain","off")==mode and (
            not transition or settings.get("transition_mode")==transition)
    until(saved,4,f"UI did not persist ReplayGain={mode} transition={transition}")
    meter.local(c)


def playback(c,out,duration):
    activate(c,"local-collection-play")
    def playing():
        d=keys(c)
        return any(d.get(k,{}).get("name")=="Pause" for k in ("local-toggle","island-toggle"))
    until(playing,8,"native playback never started")
    until(lambda:keys(c).get("island-toggle",{}).get("name")=="Play",max(20,duration+10),
          "native queue never reached its expected EOF")
    time.sleep(.65) # drain retained ALSA FIFO after UI reaches EOF
    return samples(out.raw())


def factor(p,mode):
    """Album fallback is a complete Track pair only when Album gain is absent."""
    if mode=="off":return 1.
    db, peak=(p.album_db,p.album_peak) if mode=="album" and p.album_db is not None else (p.track_db,p.track_peak)
    if db is None or (db>0 and peak is None):return 1.
    gain=10**(db/20)
    return min(gain,1./peak) if peak else gain


def measurements(actual,tracks):
    """Identify steady windows via frequency and quantify output independent of UI elapsed."""
    med={p.hz:[] for _,p,_ in tracks}
    peaks={p.hz:[] for _,p,_ in tracks}
    for i in range(0,len(actual)-HALF_WINDOW,HALF_WINDOW):
        block=actual[i:i+HALF_WINDOW]
        if max(block)-min(block)<500:continue
        zc=sum(x<=0<y for x,y in zip(block,block[1:]))
        approx=zc*RATE/(len(block)-1)
        target=min(med,key=lambda n:abs(n-approx))
        if abs(target-approx)>32:continue
        rms=math.sqrt(sum(x*x for x in block)/len(block))
        med[target].append(rms)
        peaks[target].append(max(abs(x) for x in block))
    return med,peaks


def number_check(actual,tracks,mode):
    med,peaks=measurements(actual,tracks)
    assert all(-32768<x<32767 for x in actual), "unexpected 16-bit rail clipping"
    for _,p,signal in tracks:
        options=med[p.hz]
        observed=statistics.median(options) if options else 0
        expected=(p.amplitude/math.sqrt(2))*factor(p,mode)
        assert len(options)>=9 and abs(observed-expected)<=max(3,.012*expected), (
            p.name,p.hz,len(options),expected,observed)
        peak=statistics.median(peaks[p.hz])
        expected_peak=p.amplitude*factor(p,mode)
        assert abs(peak-expected_peak)<=max(3,.008*expected_peak),(p.name,peak,expected_peak)
        print(f"PASS {mode} {p.name} {p.hz}Hz: {len(options)} PCM windows; "
              f"RMS {observed:.2f}/{expected:.2f}, median peak {peak:g}/{expected_peak:.2f}",flush=True)
    if mode=="album":
        ratio=statistics.median(med[880])/statistics.median(med[440])
        assert abs(ratio-4)<.06,ratio
        print(f"PASS shared Album gain preserves 4:1 contrast (observed {ratio:.5f})",flush=True)


def exact_off(actual,tracks):
    cursor=0
    for _,p,signal in tracks:
        match=anchor(actual,signal[:24],start=cursor)
        assert match is not None,(p.name,cursor)
        interior=actual[match:match+len(signal)]
        assert len(interior)==len(signal) and all(a==b for a,b in zip(interior,signal)),p.name
        cursor=match+len(signal)
    print(f"PASS Off is bit-exact for {sum(len(a) for _,_,a in tracks)} authored samples across {len(tracks)} tracks",flush=True)


def exact_gapless(actual,tracks):
    expected=[]
    for _,p,signal in tracks:
        expected.extend(round(x*factor(p,"track")) for x in signal)
    start=anchor(actual,expected[:24])
    assert start is not None,"could not locate ReplayGain-adjusted A in captured output"
    boundary=len(tracks[0][2])
    bstart=anchor(actual,expected[boundary:boundary+24],start=start+boundary-48)
    assert bstart==start+boundary,(start,bstart,boundary)
    content=actual[start:start+len(expected)]
    assert len(content)==len(expected)
    worst=max(abs(x-y) for x,y in zip(content,expected))
    assert worst<=2,worst
    print(f"PASS exact Gapless join at {boundary} frames; 0 added/lost/overlapped frames, "
          f"{len(content)} adjusted samples at ±{worst} LSB",flush=True)


def two_tone_windows(actual):
    w=HALF_WINDOW
    phases={hz:([math.sin(2*math.pi*hz*i/RATE) for i in range(w)],
                [math.cos(2*math.pi*hz*i/RATE) for i in range(w)]) for hz in (440,880)}
    result=[]
    for offset in range(0,len(actual)-w,w):
        a=actual[offset:offset+w]
        row=[]
        for hz in (440,880):
            sin,cos=phases[hz]
            row.append(2*math.hypot(sum(x*y for x,y in zip(a,sin)),sum(x*y for x,y in zip(a,cos)))/w)
        result.append(row)
    return result


def crossfade(actual,tracks):
    result=two_tone_windows(actual)
    first=[a for a,b in result if a>6000 and b<150]
    second=[b for a,b in result if b>6000 and a<150]
    overlap=[(a,b) for a,b in result if min(a,b)>1400]
    assert min(len(first),len(second),len(overlap))>=6,(len(first),len(second),len(overlap))
    assert abs(statistics.median(first)-8000)<225 and abs(statistics.median(second)-8000)<225
    print(f"PASS normalized 440/880 Hz base levels remain near 8000 before/after Crossfade; "
          f"{len(overlap)} actual double-tone overlap windows",flush=True)


def run(args):
    print("desktop candidate SHA-256",sha(args.app),flush=True)
    with setup(args.app.resolve(),args.case) as (c,out,tracks,data):
        if args.case=="reference":
            meter.local(c)
        else:
            mode="track" if args.case in ("gapless","crossfade") else args.case
            transition=args.case if args.case in TRANSITION_KEYS else None
            set_mode(c,data,mode,transition)
        actual=playback(c,out,sum(len(s) for _,_,s in tracks)/RATE)
        print(f"captured {len(actual)} mono frames over real ALSA sink",flush=True)
        if args.case=="gapless":exact_gapless(actual,tracks)
        elif args.case=="crossfade":crossfade(actual,tracks)
        else:
            mode="off" if args.case=="reference" else args.case
            number_check(actual,tracks,mode)
            if mode=="off":exact_off(actual,tracks)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("case",choices=["reference","off","track","album","gapless","crossfade"])
    p.add_argument("--app",type=Path,required=True)
    run(p.parse_args())
