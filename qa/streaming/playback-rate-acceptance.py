#!/usr/bin/env python3
"""Real native playback-speed QA: generated source cues, emitted PCM and live Orbit UI."""
import argparse
import array
from collections import deque
import importlib.util
import math
import os
from pathlib import Path
import re
from statistics import median
import sys
import threading
import time

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location(
    "sleep",Path(__file__).resolve().with_name("sleep-timer-acceptance.py"))
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)
b = ui.b
TOGGLE = "playback-rate-toggle"
PANEL = "playback-rate-panel"
CLOSE = "playback-rate-close"
OPTIONS = tuple(f"playback-rate-{v:03}" for v in (75,100,125,150,175,200))
PLAY = "island-toggle"
CLOCK = 44100
BLOCK = CLOCK // 20
A_INTERVAL = 6.620
B_INTERVAL = 4.930
# Unique start-of-file marker on B and at least ~3 seconds after each last cue.
A = [(440,4.373),(1320,A_INTERVAL),(1760,5.234)]
B = [(880,2.341),(1320,B_INTERVAL),(440,4.271)]


class ToneCapture(b.p.PCM):
    """Retain actual PCM block ordinal (audio-time), not scheduler wall gaps."""
    def __init__(self,*args):
        self.blocks=deque(maxlen=2400)
        self.index=0
        self.nonquiet=deque(maxlen=4096)
        super().__init__(*args)

    def read(self,pace):
        buf=bytearray()
        refs={}
        for hz in (440,660,880,1320,1760,1980,2640):
            phase=[2*math.pi*hz*i/CLOCK for i in range(BLOCK)]
            refs[hz]=([math.cos(x) for x in phase],[math.sin(x) for x in phase])
        while not self.event.is_set():
            try:
                chunk=os.read(self.rfd,BLOCK*2-len(buf))
            except BlockingIOError:
                chunk=b""
            if not chunk:
                self.event.wait(.004)
                continue
            buf.extend(chunk)
            if len(buf)<BLOCK*2:continue
            at=self.server.now()
            samples=array.array("h")
            samples.frombytes(buf)
            buf.clear()
            if sys.byteorder!="little":samples.byteswap()
            if max(samples)-min(samples)>250:
                with self.lock:
                    self.nonquiet.append(at)
                scores={hz:math.hypot(sum(a*x for a,x in zip(samples,i)),sum(a*x for a,x in zip(samples,q)))/BLOCK
                        for hz,(i,q) in refs.items()}
                top=max(scores,key=scores.get)
                if scores[top]>190:
                    # Independent frequency estimate from a central crossing span.
                    crossings=[j-1+(-samples[j-1])/(samples[j]-samples[j-1]) for j in range(1,len(samples))
                               if samples[j-1]<=0<samples[j]]
                    pitch=CLOCK*(len(crossings)-1)/(crossings[-1]-crossings[0]) if len(crossings)>2 else 0
                    with self.lock:
                        self.coverage.append((at,top))
                        self.blocks.append((self.index,at,top,pitch,scores[top]))
            self.index+=1
            if pace:self.event.wait(max(0,at+.05-self.server.now()))

    def has_signal(self,since):
        with self.lock:
            return any(at>=since for at in self.nonquiet)

    def read_blocks(self,since):
        with self.lock:
            return [x for x in self.blocks if x[1]>=since]


class Fixture(b.Fixture):
    def __init__(self,app,codec,zoom,case):
        super().__init__(app,"flac","1140x760")
        root_a=self.audio/"speed-a"
        root_b=self.audio/"speed-b"
        self.paths["A"]=b.make_audio(root_a/f"Speed audition A.{codec}",A)
        self.paths["B"]=b.make_audio(root_b/"Normal successor B.flac",B)
        self.json(self.data/"local-library.json",self.index("A","B"))
        self.json(self.data/"preferences.json",{"version":1,"settings":{
            "autoplay":True,"zoom_percent":zoom,"transition_mode":"gapless",
        }})

    def start(self):
        self.capture=ToneCapture(self.fifo,self)
        self.client=b.Client(self.app,self.env,self.size)
        l=self.client.call("hello")["windows"][0]
        assert l["clockMode"]=="wall",l
        return self.client


def silent(q,since,seconds):
    time.sleep(seconds)
    assert not q.capture.has_signal(since), "audible-width PCM signal occurred while paused"


def has(c,key):return ui.has(c,key)
def name(c,key):return ui.name(c,key)
def press(c,key):return ui.press(c,key)
def focus(c,key):return ui.focus(c,key)
def key(c,keyname):return ui.key(c,keyname)
def loc(c,key):return b.locate(c,key)


def apply(c,opt):
    expand(c)
    show(c)
    press(c,opt)
    if has(c,PANEL):
        press(c,CLOSE)
    b.until(lambda:not has(c,PANEL),5,"speed panel did not close")


def expand(c):
    if not has(c,TOGGLE):
        press(c,"island-title")
    loc(c,TOGGLE)


def show(c,keyboard=False):
    expand(c)
    if keyboard:
        focus(c,TOGGLE)
        key(c,"Enter")
    else:
        press(c,TOGGLE)
    p=loc(c,PANEL)
    return p


def close(c,how="Escape"):
    if how=="Escape":
        key(c,"Escape")
    else:
        press(c,CLOSE)
    b.until(lambda:not has(c,PANEL),4,"speed panel did not close")
    b.until(lambda:ui.focused(c,TOGGLE),4,"speed trigger focus not restored")


def boot(q,c,control=True):
    b.local(c)
    start=q.now()
    press(c,"local-collection-play")
    q.marker(440,start,8)
    b.until(lambda:name(c,PLAY)=="Pause",4,"did not start A")
    press(c,PLAY)
    b.until(lambda:name(c,PLAY)=="Play",4,"could not pause A")
    if control:expand(c)
    pos=b.timeline(c)
    if pos and pos>3500:
        c.call("input", {"type":"key","name":"Left","cmd":True,"shift":True})
        b.until(lambda:(b.timeline(c) or 0)<3500,4,"could not return paused fixture to its lead-in")
    time.sleep(.65)
    return q.now()


def hits(trace,hz,after=-1):
    for i,x in enumerate(trace[:-3]):
        if x[0]<=after:continue
        run=trace[i:i+4]
        if all(v[2]==hz and v[0]==x[0]+j for j,v in enumerate(run)):
            return x[0]
    return None


def phases(q,at,order,timeout):
    def compute():
        trace=q.capture.read_blocks(at)
        match=[]
        for hz in order:
            i=hits(trace,hz,match[-1] if match else -1)
            if i is None:return None
            match.append(i)
        return trace,match
    return b.until(compute,timeout,f"missing ordered PCM markers {order}")


def pitch_check(trace,start,hz):
    points=[t[3] for t in trace if start+4<=t[0]<start+22 and t[2]==hz]
    assert len(points)>=8,(hz,len(points))
    frequency=median(points)
    assert abs(frequency-hz)<=max(12,hz*.027),(hz,frequency,points)
    return round(frequency,2)


def pcm_case(q,c,rate,control=True):
    quiet=boot(q,c,control)
    if control:assert re.search(r"\b1(?:\.0+)?[×x]",name(c,TOGGLE)),name(c,TOGGLE)
    if rate==1.5:
        show(c)
        label_set=[n.get("name","") for n in c.nodes()]
        assert any("this track only" in n.lower() for n in label_set),label_set
        press(c,"playback-rate-150")
        if has(c,PANEL):
            b.until(lambda:any("standard" in n.get("name","").lower() for n in c.nodes()),5,
                    "non-1× Standard transition hint was not shown")
            close(c,"X")
        b.until(lambda:"1.5" in name(c,TOGGLE),6,"selected 1.5× not acknowledged")
    assert name(c,PLAY)=="Play","setting speed unpaused the actual player"
    silent(q,quiet,.9)
    print(f"PASS selected {rate:g}× while paused without PCM or a Play-state change",flush=True)
    at=q.now()
    press(c,PLAY)
    trace,a=phases(q,at,(440,1320,1760),25)
    # Wait additional stable third-tone blocks for the numerical pitch estimates.
    time.sleep(1.05)
    trace=q.capture.read_blocks(at)
    pitch_a = [pitch_check(trace,i,hz) for i,hz in zip(a,(440,1320,1760))]
    interval=(a[2]-a[1])*.05
    expected=A_INTERVAL/rate
    assert abs(interval-expected)<=.30,(rate,interval,expected,a)
    print(f"PASS A {rate:g}× marker spacing {interval:.2f}s of emitted PCM (expected {expected:.3f}s); "
          f"measured pitches {pitch_a}",flush=True)
    trace,all_phases=phases(q,at,(440,1320,1760,880,1320,440),30)
    sb=all_phases[3:]
    successor=(sb[2]-sb[1])*.05
    assert abs(successor-B_INTERVAL)<=.27,(rate,successor,sb)
    if control:assert re.search(r"\b1(?:\.0+)?[×x]",name(c,TOGGLE)),name(c,TOGGLE)
    assert abs(pitch_check(trace,sb[0],880)-880)<12
    print(f"PASS successor B {successor:.2f}s marker spacing vs {B_INTERVAL:.3f}s authored, native badge {name(c,TOGGLE)!r}",
          flush=True)
    return interval


def seek(q,c):
    quiet=boot(q,c)
    apply(c,"playback-rate-150")
    b.until(lambda:"1.5" in name(c,TOGGLE),6,"1.5× not acknowledged")
    at_old=b.until(lambda:b.timeline(c),5,"paused slider has no source clock")
    c.call("input",{"type":"key","name":"Right","cmd":True,"shift":True})
    at_new=b.until(lambda:(v if (v:=b.timeline(c)) and abs(v-at_old-5000)<300 else None),
                   6,"native seek did not advance the paused source clock by five seconds")
    assert 4400<at_new<10600 and name(c,PLAY)=="Play" and "1.5" in name(c,TOGGLE)
    silent(q,quiet,1)
    at=q.now()
    press(c,PLAY)
    trace,markers=phases(q,at,(1320,1760),15)
    assert not any(m==440 and i<markers[0] for i,_,m,_,_ in trace),trace[:5]
    ahead=(markers[1]-markers[0])*.05
    expected=(A[0][1]+A_INTERVAL-at_new/1000)/1.5
    assert abs(ahead-expected)<.34,(at_new,ahead,expected)
    print(f"PASS 1.5× seek stayed paused at {at_new}ms; explicit Play yielded expected source cue "
          f"with {ahead:.2f}s until next tone (expected {expected:.2f}s)",flush=True)

def live_switch(q,c):
    boot(q,c)
    start=q.now()
    press(c,PLAY)
    show(c)
    q.marker(1320,start,10)
    epoch=q.now()
    press(c,"playback-rate-150")
    b.until(lambda:"current speed" in name(c,"playback-rate-150"),5,"while-playing change not acknowledged")
    close(c,"X")
    assert name(c,PLAY)=="Pause","live rate change paused playback"
    clock=b.timeline(c)
    assert clock is None or 4300<=clock<=sum(t for _,t in A)*1000,(clock,"track cursor reset or exceeded source")
    q.marker(1760,epoch,11)
    trace=q.audio_log(epoch+.35)
    assert len([m for _,m in trace if m==1320])>=4,trace[:10]
    assert all(m in (1320,1760) for _,m in trace),trace[:10]
    print(f"PASS changed speed mid-1320Hz cue while playing, cursor={clock}ms, neither reset to 440Hz nor jumped "
          "straight to the next cue; 1760Hz followed naturally",flush=True)


def choices(q,c):
    quiet=boot(q,c)
    origin=b.timeline(c)
    labels=("0.75×","1.25×","1.5×","1.75×","2×","1×")
    ids=("075","125","150","175","200","100")
    for ident,value in zip(ids,labels):
        apply(c,f"playback-rate-{ident}")
        b.until(lambda:name(c,TOGGLE).endswith(f", {value}"),5,
                f"worker did not acknowledge preset {value}")
        assert name(c,PLAY)=="Play",value
    clock=b.timeline(c)
    assert clock is not None and origin is not None and abs(origin-clock)<=260,(clock,origin)
    silent(q,quiet,.7)
    print("PASS all six actual presets acknowledge while paused; reverting to 1× left the source cursor and pause intact",
          flush=True)


def sleep_guard(q,c):
    quiet=boot(q,c)
    apply(c,"playback-rate-150")
    b.until(lambda:"1.5" in name(c,TOGGLE),6,"1.5× not acknowledged before arming sleep")
    ui.show(c)
    ui.press(c,"sleep-timer-end")
    ui.closed(c)
    b.until(lambda:"end of this track" in name(c,"sleep-timer-toggle"),5,
            "End of track was not armed at 1.5×")
    assert name(c,PLAY)=="Play"
    silent(q,quiet,.6)
    at=q.now()
    press(c,PLAY)
    trace,a=phases(q,at,(440,1320,1760),19)
    assert abs((a[2]-a[1])*.05-A_INTERVAL/1.5)<.31, a
    b.until(lambda:"timer ended, paused" in name(c,"sleep-timer-toggle") and name(c,PLAY)=="Play",20,
            "End sleep did not pause the accelerated track at EOF")
    time.sleep(1.2)
    trace=q.audio_log(at)
    assert not any(m==880 for _,m in trace),"accelerated End slept after next track already played"
    print("PASS accelerated 1.5× cue spacing, timed-to-track sleep pause at true EOF and no successor marker",
          flush=True)

def server_guard(q,c):
    # Synthetic local-only OpenSubsonic endpoint; no user account and no connector.
    fixture=b.ui
    with fixture.Cases("stop") as host:
        server=threading.Thread(target=host.serve_forever,daemon=True)
        server.start()
        try:
            at=q.now()
            fixture.select(c,f"http://127.0.0.1:{host.server_port}",host.tracks["stall"][0])
            q.marker(440,at,12)
            loc(c,"stream-stop")
            assert not any(k.startswith("playback-rate") for k in b.keys(c)),b.keys(c)
            press(c,"stream-stop")
            print("PASS authenticated loopback OpenSubsonic emitted native PCM, without local speed controls",flush=True)
        finally:
            host.shutdown()
            server.join(2)


def visual(q,c,args):
    boot(q,c)
    trigger=loc(c,TOGGLE)
    c.call("input",{"type":"move","x":2,"y":2})
    ui.snap(c,args,"trigger-default")
    ui.hover(c,trigger)
    ui.snap(c,args,"trigger-hover")
    show(c,keyboard=True)
    b.until(lambda:ui.focused(c,CLOSE) or any(ui.focused(c,k) for k in OPTIONS),4,
            "Enter opened the panel without visible focus")
    focus(c,"playback-rate-150")
    for w,h in ((1140,760),(740,550),(390,844),(320,568)):
        c.call("window.resize",{"window":"main","width":w,"height":h,"awaitFrame":True})
        time.sleep(.22)
        p=loc(c,PANEL)
        viewport={"bounds":[0,0,w*100/args.zoom,h*100/args.zoom]}
        assert ui.inside(viewport,p) and ui.inside(p,loc(c,CLOSE)),p
        assert ui.focused(c,"playback-rate-150"),(w,h,"focused option lost across resize")
        for k in OPTIONS:
            n=loc(c,k)
            assert ui.inside(p,n),(k,n["bounds"],p["bounds"])
        scroller=loc(c,"playback-rate-options")
        gutter=min(ui.rect(loc(c,k))[0]-ui.rect(scroller)[0] for k in OPTIONS)
        gutter_r=min(ui.rect(scroller)[2]-ui.rect(loc(c,k))[2] for k in OPTIONS)
        if args.strict_gutter:assert min(gutter,gutter_r)>=3,(w,h,gutter,gutter_r)
        ui.snap(c,args,f"{w}x{h}-open")
        print(f"PASS live paused speed panel {w}×{h}/{args.zoom}%, all six options in viewport"
              f"; focus gutters {gutter:.1f}/{gutter_r:.1f}px",flush=True)
    close(c)
    assert name(c,PLAY)=="Play"
    show(c)
    press(c,"playback-rate-125")
    if has(c,PANEL):close(c,"X")
    b.until(lambda:"1.25" in name(c,TOGGLE),5,"narrow visible row did not select 1.25×")
    show(c)
    x,y,_,_=ui.rect(loc(c,PANEL))
    c.call("input",{"type":"tap","x":max(2,x/2),"y":max(2,y/2)})
    b.until(lambda:not has(c,PANEL) and ui.focused(c,TOGGLE),5,"outside tap did not close/focus")
    # Ordinary companions may live in details on the narrow Orbit.
    if not has(c,"orbit-details"):
        press(c,"island-title")
    for opener,panel,closer in (
        ("island-local-queue","local-queue-panel","local-queue-close"),
        ("bookmark-list","bookmarks-panel","bookmarks-close"),
        ("sleep-timer-toggle","sleep-timer-panel","sleep-timer-close"),
    ):
        at=q.now()
        press(c,opener)
        loc(c,panel)
        press(c,closer)
        b.until(lambda:not has(c,panel),5,f"{panel} blocked after speed close")
        assert name(c,PLAY)=="Play",(panel,name(c,PLAY))
        q.silent(at,.25)
    ui.snap(c,args,"320x568-restored")
    print("PASS Enter, Escape, pointer selection and outside tap; Queue, Bookmarks and Sleep timer open/close while paused",
          flush=True)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--app",type=Path,required=True)
    p.add_argument("--case",choices=("rate","accelerated","visual","baseline","seek","sleep","presets","live","server"),required=True)
    p.add_argument("--codec",choices=("flac","mp3"),default="flac")
    p.add_argument("--zoom",type=int,choices=(100,130),default=100)
    p.add_argument("--snaps",type=Path)
    p.add_argument("--strict-gutter",action="store_true")
    args=p.parse_args()
    print(f"SHA {b.sha(args.app)} mode={args.case} codec={args.codec} zoom={args.zoom}",flush=True)
    rates={"rate":(1.0,1.5),"baseline":(1.0,),"accelerated":(1.5,)}.get(args.case,(None,))
    intervals=[]
    for speed in rates:
        with Fixture(args.app,args.codec,args.zoom,args.case) as q:
            c=q.start()
            try:
                if args.case=="seek":seek(q,c)
                elif args.case=="sleep":sleep_guard(q,c)
                elif args.case=="presets":choices(q,c)
                elif args.case=="live":live_switch(q,c)
                elif args.case=="server":server_guard(q,c)
                elif speed is None:visual(q,c,args)
                else:intervals.append(pcm_case(q,c,speed,args.case!="baseline"))
            except Exception:
                print("FAILED UI",{k:(n.get("name"),n.get("states"),n.get("bounds"))
                      for k,n in b.keys(c).items() if k.startswith(("playback-rate","island","orbit","local-seek"))},
                      file=sys.stderr,flush=True)
                ui.snap(c,args,"failure")
                raise
    if len(intervals)==2:
        ratio=intervals[0]/intervals[1]
        assert 1.43<=ratio<=1.57,(intervals,ratio)
        print(f"PASS actual output spacing normal/faster = {ratio:.3f}×",flush=True)


if __name__=="__main__":
    main()
