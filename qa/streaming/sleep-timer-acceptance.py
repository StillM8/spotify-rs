#!/usr/bin/env python3
"""Native Sleep timer acceptance: actual UI, live resize and generated FLAC PCM."""
import argparse
import importlib.util
import json
from pathlib import Path
import re
import sys
import time

sys.dont_write_bytecode = True
HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("bookmark_gate", HERE / "bookmark-acceptance.py")
b = importlib.util.module_from_spec(spec)
spec.loader.exec_module(b)
keys, until, locate, activate = b.keys, b.until, b.locate, b.activate
TOGGLE = "sleep-timer-toggle"
PANEL = "sleep-timer-panel"
CLOSE = "sleep-timer-close"
OPTIONS = "sleep-timer-options"
PRESETS = ("sleep-timer-15", "sleep-timer-30", "sleep-timer-45", "sleep-timer-60")
PLAY = "island-toggle"
COUNTDOWN = re.compile(r"Sleep timer, remaining (\d\d):(\d\d)$")
A_SECONDS = 21.377


class Fixture(b.Fixture):
    def __init__(self, app, case, zoom):
        super().__init__(app, "flac", "1140x760")
        length = 60 if case in ("visual", "countdown") else A_SECONDS
        self.paths["A"] = self.audio / "A - long warm tone.flac"
        self.paths["B"] = self.audio / "B - distinct next tone.flac"
        b.make_audio(self.paths["A"], [(440,2.113),(1320,length-2.113)])
        b.make_audio(self.paths["B"], [(880,10.0)])
        self.json(self.data/"local-library.json",self.index("A","B"))
        self.json(self.data/"preferences.json", {"version":1,"settings":{
            "autoplay":True, "zoom_percent":zoom, "transition_mode":"gapless",
        }})


def has(c,key):
    return keys(c).get(key)


def name(c,key):
    return (has(c,key) or {}).get("name","")


def focused(c,key):
    return "focused" in (has(c,key) or {}).get("states",())


def press(c,key):
    locate(c,key)
    c.tap(key)


def key(c,keyname):
    c.call("input", {"type":"key","name":keyname})


def focus(c,target):
    for _ in range(8):
        rev=c.call("tree.diff")["revision"]
        try:
            c.call("action",{"key":target,"action":"focus","revision":rev,"awaitFrame":True})
            break
        except RuntimeError as e:
            if not isinstance(e.args[0],dict) or e.args[0].get("code") != -32007:
                raise
    until(lambda:focused(c,target),4,f"could not focus {target}")


def rect(node):
    x,y,w,h=node["bounds"]
    return x,y,x+w,y+h


def inside(parent,child,tolerance=.5):
    l,t,r,d=rect(parent)
    x,y,w,h=rect(child)
    return l-tolerance <= x and t-tolerance <= y and r+tolerance >= w and d+tolerance >= h


def size(c,w,h,zoom):
    c.call("window.resize",{"window":"main","width":w,"height":h,"awaitFrame":True})
    view={"bounds":[0,0,w*100/zoom,h*100/zoom]}
    panel=until(lambda:(p if inside(view,p:=locate(c,PANEL)) else None),3,
                f"timer panel extends outside {w}×{h} (zoom {zoom})")
    assert inside(panel,locate(c,CLOSE)), "close button is outside timer panel"
    return panel


def show(c,*,keyboard=None):
    if not has(c,TOGGLE):
        press(c,"island-title")
    locate(c,TOGGLE)
    if keyboard:
        focus(c,TOGGLE)
        if keyboard=="Space":
            c.call("input", {"type":"type","text":" "})
        else:
            key(c,keyboard)
    else:
        press(c,TOGGLE)
    locate(c,PANEL)
    until(lambda:focused(c,CLOSE),4,"opening timer did not focus close")


def closed(c):
    until(lambda:not has(c,PANEL),5,"timer sheet did not close")
    until(lambda:focused(c,TOGGLE),5,"closing timer did not restore its trigger focus")


def escape(c):
    key(c,"Escape")
    closed(c)


def snap(c,args,name):
    if not args.snaps:return
    folder=args.snaps.resolve()
    folder.mkdir(parents=True,exist_ok=True)
    path=folder/f"{args.case}-{args.zoom}-{name}.png"
    if path.exists():path=path.with_stem(f"{path.stem}-{time.time_ns()}")
    c.call("snap", {"path":str(path)})
    assert path.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")


def hover(c,n):
    x,y,r,d=rect(n)
    c.call("input", {"type":"move","x":(x+r)/2,"y":(y+d)/2})
    time.sleep(.32)


def wheel(c,dy):
    x,y,r,d=rect(locate(c,OPTIONS))
    c.call("input", {"type":"scroll","x":(x+r)/2,"y":(y+d)/2,"dx":0,"dy":dy,"dur":.26})


def boot(q,c):
    b.local(c)
    locate(c,"local-collection-play")
    at=q.now()
    press(c,"local-collection-play")
    q.marker(440,at)
    until(lambda:name(c,PLAY)=="Pause",6,"local audio never entered playing state")
    return at


def visual(q,c,args):
    boot(q,c)
    press(c,PLAY)
    until(lambda:name(c,PLAY)=="Play",4,"local audio not paused for screenshot")
    trigger=locate(c,TOGGLE)
    c.call("input",{"type":"move","x":2,"y":2})
    snap(c,args,"trigger-default")
    hover(c,trigger)
    snap(c,args,"trigger-hover")
    # Expanded player keeps a reachable moon control even where compact Orbit hides it.
    if not has(c,"orbit-details"):
        press(c,"island-title")
    show(c,keyboard=args.keyboard)
    snap(c,args,"1140-focused")
    for w,h in ((740,550),(390,844),(320,568),(1140,760),(320,568)):
        panel=size(c,w,h,args.zoom)
        assert focused(c,CLOSE), (w,h,"focus lost during resize")
        options=locate(c,OPTIONS)
        for pkey in (*PRESETS,"sleep-timer-end"):
            node=locate(c,pkey)
            if not inside(options,node):
                wheel(c,-140)
                options=locate(c,OPTIONS)
                node=locate(c,pkey)
            assert inside(panel,node) and inside(options,node), (w,h,pkey,node["bounds"],options["bounds"])
        snap(c,args,f"{w}x{h}-open")
        print(f"PASS live resize {w}×{h} at {args.zoom}%; four presets and End reachable",flush=True)
    escape(c)
    assert name(c,PLAY)=="Play",name(c,PLAY)
    show(c)
    p=locate(c,PANEL)
    x,y,_,_=rect(p)
    c.call("input",{"type":"tap","x":max(2,x/2),"y":max(2,y/2)})
    closed(c)
    assert name(c,PLAY)=="Play","dismissal resumed playback"
    print(f"PASS keyboard {args.keyboard} opens/focuses Close; Escape and narrow outside tap return to trigger without resuming",flush=True)
    if args.after_queue:
        # We're still expanded at an actual 320×568 viewport.
        viewport={"bounds":[0,0,32000/args.zoom,56800/args.zoom]}
        for k in ("island-local-queue","bookmark-add","bookmark-list",TOGGLE):
            assert inside(viewport,locate(c,k)), (k,locate(c,k)["bounds"])
        snap(c,args,"320x568-orbit-restored")
        press(c,"island-local-queue")
        panel=locate(c,"local-queue-panel")
        assert inside(viewport,panel) and inside(panel,locate(c,"local-queue-close"))
        snap(c,args,"320x568-ordinary-queue")
        press(c,"local-queue-close")
        until(lambda:not has(c,"local-queue-panel"),5,"ordinary Queue did not close")
        press(c,"bookmark-add")
        press(c,"bookmark-list")
        locate(c,"bookmarks-panel")
        assert any(k.startswith("bookmark-jump-") for k in keys(c)),"ordinary bookmark did not save"
        snap(c,args,"320x568-ordinary-bookmarks")
        press(c,"bookmarks-close")
        until(lambda:not has(c,"bookmarks-panel"),5,"ordinary Saved moments did not close")
        assert name(c,PLAY)=="Play","other panels resumed unexpectedly"
        print("PASS 320×568 expanded Orbit: actual Queue open/close and bookmark save/list remain reachable after timer",flush=True)


def remaining(c):
    matched=COUNTDOWN.fullmatch(name(c,TOGGLE))
    if matched:
        return int(matched[1])*60+int(matched[2])
    return None


def countdown(q,c,args):
    boot(q,c)
    show(c)
    at=q.now()
    press(c,"sleep-timer-30")
    closed(c)
    first=until(lambda:remaining(c),6,"countdown badge did not appear")
    assert 1792<=first<=1800,first
    second=until(lambda:(r if (r:=remaining(c)) and r<first else None),
                 6,"countdown badge did not decrement")
    assert 0<first-second<=6,(first,second)
    show(c)
    locate(c,"sleep-timer-cancel")
    snap(c,args,"running")
    marked=q.now()
    press(c,"sleep-timer-cancel")
    closed(c)
    until(lambda:name(c,TOGGLE)=="Sleep timer",4,"cancel did not clear badge")
    assert name(c,PLAY)=="Pause","cancel unexpectedly paused transport"
    q.marker(1320,marked,5)
    time.sleep(.75)
    run=q.audio_log(marked)
    assert len(run)>7 and all(hz in (440,1320) for _,hz in run),run
    print(f"PASS 30 min counted {first}s→{second}s at native badge, cancel after {q.now()-at:.2f}s "
          f"kept actual decoded local PCM flowing ({len(run)} windows)",flush=True)
    press(c,PLAY)
    until(lambda:name(c,PLAY)=="Play",4,"could not enter paused test state")
    time.sleep(.9) # let queued synthetic capture after Pause drain
    quiet=q.now()
    show(c)
    press(c,"sleep-timer-15")
    closed(c)
    until(lambda:remaining(c),5,"cannot arm timer from paused local playback")
    show(c)
    press(c,"sleep-timer-cancel")
    closed(c)
    assert name(c,PLAY)=="Play","cancel resumed paused playback"
    q.silent(quiet,1.05)
    print("PASS arming and canceling while paused did not emit marker PCM or resume",flush=True)


def arm_repeat(c):
    if not has(c,"island-repeat"):
        press(c,"island-title")
    locate(c,"island-repeat")
    for _ in range(3):
        if name(c,"island-repeat")=="Repeat all":break
        press(c,"island-repeat")
        time.sleep(.12)
    assert name(c,"island-repeat")=="Repeat all",name(c,"island-repeat")


def end(q,c,args,control):
    began=boot(q,c)
    arm_repeat(c)
    if control:
        q.marker(880,began,31)
        print("PASS same compatible FLAC queue with Repeat All/Gapless enabled plays the next marker without a timer",
              flush=True)
        return
    assert "sleep-timer-end" not in keys(c)
    show(c)
    press(c,"sleep-timer-end")
    closed(c)
    until(lambda:"end of this track" in name(c,TOGGLE),6,"end-of-track badge missing")
    armed=q.now()
    snap(c,args,"armed")
    q.marker(1320,began,8)
    until(lambda:"timer ended, paused" in name(c,TOGGLE),29,"End timer did not show paused expiry")
    assert name(c,PLAY)=="Play","End timer badge appeared without pause"
    expiry=q.now()
    time.sleep(2.15)
    trace=q.audio_log(began)
    assert all(m!=880 for _,m in trace),"next FLAC tone leaked"
    assert not any(t>expiry+.9 for t,m in trace),"PCM continued after end timer"
    assert any(t>=armed and hz==1320 for t,hz in trace),"current tail did not play with End timer armed"
    first_sample,last_sample=trace[0][0],trace[-1][0]
    assert last_sample-first_sample>A_SECONDS-1.85, (first_sample,last_sample,"timer cut original track short")
    assert len([m for _,m in trace if m==1320])>=110,"did not audibly keep playing original cue"
    snap(c,args,"expired")
    show(c)
    capture=keys(c)
    assert "sleep-timer-cancel" not in capture,"finished timer still offers Cancel as though active"
    assert any(n.get("name") == "Timer ended · Paused" for n in c.nodes())
    escape(c)
    assert name(c,PLAY)=="Play"
    quiet=q.now()
    q.silent(quiet,1)
    # An intentional Next can select B while paused; only Play should emit it.
    quiet=q.now()
    press(c,"island-next")
    assert name(c,PLAY)=="Play","Next from a paused Sleep-timer state unexpectedly resumed"
    q.silent(quiet,.8)
    at=q.now()
    press(c,PLAY)
    q.marker(880,at,5)
    print(f"PASS authored A at {A_SECONDS:.3f}s had {len(trace)} marked 50ms PCM windows "
          f"over {last_sample-first_sample:.2f}s of paced wall capture; "
          "End-of-track paused without B, neither badge nor dismissal resumed; B audible only after native Next and Play. "
          "Repeat All and Gapless enabled before arming.",flush=True)


def main():
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--app",type=Path,required=True)
    p.add_argument("--case",choices=("visual","countdown","end","control"),required=True)
    p.add_argument("--zoom",type=int,choices=(100,130),default=100)
    p.add_argument("--snaps",type=Path)
    p.add_argument("--keyboard",choices=("Space","Enter"),default="Space")
    p.add_argument("--after-queue",action="store_true",help="also exercise ordinary Queue/Saved moments after narrow timer dismissal")
    args=p.parse_args()
    print(f"SHA {b.sha(args.app)} case={args.case} zoom={args.zoom}",flush=True)
    with Fixture(args.app,args.case,args.zoom) as q:
        c=q.start()
        try:
            if args.case=="visual":visual(q,c,args)
            elif args.case=="countdown":countdown(q,c,args)
            else:end(q,c,args,args.case=="control")
        except Exception:
            print("FAILED tree", {k:(n.get("name"),n.get("bounds"),n.get("states"))
                  for k,n in keys(c).items() if k.startswith(("sleep-timer","island","orbit"))},
                  file=sys.stderr,flush=True)
            snap(c,args,"failure")
            raise


if __name__=="__main__":
    main()
