#!/usr/bin/env python3
"""Native queue acceptance: real PCM and the product's portable UI."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import re
import time

SPEC = importlib.util.spec_from_file_location(
    "queue_fixture", Path(__file__).resolve().with_name("queue-fixture.py")
)
portable = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(portable)
Fixture, PROFILE_B = portable.Fixture, portable.PROFILE_B
go_local, keys, locate, profile = portable.go_local, portable.keys, portable.locate, portable.profile
sha, timeline, until = portable.sha, portable.timeline, portable.until


def keyed(name,default):
    return os.environ.get("SILLY_QA_"+name.upper(),default)


def tap_named(c, regex, timeout=5):
    rexp=re.compile(regex,re.I)
    chosen=until(lambda:next((n for n in c.nodes() if n.get("role")=="button"
                              and n.get("key") and "disabled" not in n.get("states",())
                              and rexp.fullmatch(n.get("name",""))),None),
                 timeout,f"no enabled button named {regex!r}")
    c.tap(chosen["key"])
    return chosen["key"]


def tap(c,key,name=None):
    node=keys(c).get(key)
    if node and "disabled" not in node.get("states",()):
        c.tap(key)
    elif name:
        return tap_named(c,name)
    else:
        locate(c,key)
        c.tap(key)
    return key


def local(c):
    go_local(c)
    if "explore-device" in keys(c) and "library-play-0" not in keys(c):
        c.tap("explore-device")


def activate(c,key):
    locate(c,key)
    revision=c.call("tree.diff")["revision"]
    return c.call("action",{"key":key,"action":"click","revision":revision,"awaitFrame":True})


def add(c,i,slot):
    if f"local-add-playlist-{i}" not in keys(c):
        activate(c,f"local-actions-{i}")
    activate(c,f"local-add-playlist-{i}")
    locate(c,f"local-playlist-track-{slot}")


def queue(c):
    d=keys(c)
    if "local-queue-panel" in d:return
    for key in ("local-queue-open","island-local-queue"):
        if key in d:
            c.tap(key)
            locate(c,"local-queue-panel")
            return
    raise AssertionError("native queue is not available yet")


def close_queue(c):
    if "local-queue-close" in keys(c):c.tap("local-queue-close")


def populate(c):
    local(c)
    locate(c,"library-play-0")
    c.form("local-playlist-name","Queue QA ABA")
    c.tap("local-playlist-create")
    locate(c,"local-playlist-select-0")
    for slot,i in enumerate((0,1,0)):add(c,i,slot)
    d=keys(c)
    names=[d[f"local-playlist-track-{i}"]["name"] for i in range(3)]
    assert names==["1. A","2. B","3. A"],names
    return names


def disk(q,alt=False):
    path=(q.alternate if alt else q.data)/"local-queue.json"
    try:return json.loads(path.read_text())
    except (FileNotFoundError,json.JSONDecodeError):return {}


def current_slot(q):
    return disk(q).get("order",{}).get("slot")


def verify_occurrences(q):
    saved=disk(q)
    assert saved.get("paths")==[str(q.paths[k]) for k in "ABA"],saved
    return saved


def expanded_timeline(c):
    if timeline(c) is None and "island-expand" in keys(c):
        c.tap("island-expand")
    return until(lambda:timeline(c),4,"playback clock missing")


def stable_around(c,f,seconds):
    initial=f(c)
    time.sleep(seconds)
    assert f(c)==initial,(initial,f(c))
    return initial


def play_button(c):
    for k in ("local-toggle","island-toggle"):
        if k in keys(c):return k
    return keyed("transport","queue-toggle")


def toggle(c):
    queue(c)
    before=locate(c,"local-queue-shuffle")["name"]
    c.tap("local-queue-shuffle")
    after=until(lambda:(n if (n:=locate(c,"local-queue-shuffle")["name"])!=before else None),
                5,"queue shuffle mode did not toggle")
    close_queue(c)
    return after


def play_slot(c,index):
    locate(c,f"local-playlist-track-{index}")
    c.tap(f"local-playlist-track-{index}")


def test_toggle(q,c):
    populate(c)
    since=q.now()
    c.call("input",{"type":"key","name":"s","cmd":True,"shift":True})
    q.silent(since,1.15)
    assert not disk(q), "idle Shuffle shortcut unexpectedly started a queue"
    time_before_play=q.now()
    c.tap("local-shuffle-play")
    until(lambda:q.audio_log(time_before_play),8,"one-tap Shuffle Play did not emit real PCM")
    until(lambda:disk(q),8,"no persisted queue session after Shuffle Play")
    saved=verify_occurrences(q)
    assert saved["order"]["shuffle"],saved
    original=saved["order"]["slot"]
    expanded_timeline(c)
    until(lambda:(t if (t:=timeline(c)) and t>2_400 else None),8,"need nonzero elapsed before toggle")
    initial=expanded_timeline(c)
    at=q.now()
    current=q.audio_log(at-.35)
    toggle(c)
    until(lambda:not disk(q).get("order",{}).get("shuffle",True),5,"shuffle mode did not turn off")
    time.sleep(.85)
    later=expanded_timeline(c)
    assert current_slot(q)==original,(original,current_slot(q))
    delta=1000*(q.now()-at)
    assert later>=initial-30 and abs(later-initial-delta)<1800,(initial,later,delta)
    since=q.audio_log(at-.25)
    assert since and since[-1][0]>q.now()-.4, "mode toggle silenced active audio"
    gaps=[b[0]-a[0] for a,b in zip(since,since[1:])]
    assert gaps and max(gaps)<.35, (max(gaps,default=99),since[:3])
    if current:
        before=current[-1][1]
        assert all(m==before for _,m in q.audio_log(at+.35)),(before,q.audio_log(at+.35))
    print(f"PASS stopped toggle silent; Shuffle Play started once, active slot {original+1} "
          f"survived toggle ({initial:g} → {later:g} ms) with continuous PCM",flush=True)
    c.tap(play_button(c))
    until(lambda:keys(c).get(play_button(c),{}).get("name") in ("Play","Resume"),
          5,"toggle scenario failed to pause")
    pos=expanded_timeline(c)
    time.sleep(.8)
    quiet=q.now()
    toggle(c)
    until(lambda:disk(q).get("order",{}).get("shuffle",False),5,"paused toggle did not turn shuffle on")
    q.silent(quiet,1.05)
    assert current_slot(q)==original and abs(expanded_timeline(c)-pos)<80,(original,pos)
    print("PASS Shuffle mode toggle did not resume paused audio or move its clock",flush=True)


def test_cycle(q,c,show_panel=False):
    populate(c)
    at=q.now()
    c.tap("local-shuffle-play")
    until(lambda:disk(q),5,"queue not acknowledged")
    saved=verify_occurrences(q)
    expected=saved["order"]["ordering"]
    assert len(expected)==3 and set(expected)=={0,1,2} and saved["order"]["shuffle"], saved
    assert saved["order"]["slot"]==expected[0],saved
    states=[saved["order"]["slot"]]
    c.tap("catalog")
    if show_panel:queue(c)
    else:assert "local-queue-panel" not in keys(c)
    end=time.monotonic()+22
    while time.monotonic()<end:
        if show_panel:
            node=keys(c).get("local-queue-current")
            def names(n):
                yield n.get("name","")
                for child in n.get("children",[]):yield from names(child)
            slot=next((int(n.split()[-1])-1 for n in names(node)
                       if n.startswith("Playlist slot ")),None) if node else None
            if slot is not None and states[-1]!=slot:states.append(slot)
        tail=q.audio_log(at)
        if len(tail)>=340 and tail[-1][0]<q.now()-1:break
        time.sleep(.05)
    if not show_panel:assert "local-queue-panel" not in keys(c)
    pulses=q.audio_log(at)
    def grouped(items):
        out=[]
        for hz,n in items:
            if out and out[-1][0]==hz:out[-1]=(hz,out[-1][1]+n)
            else:out.append((hz,n))
        return out
    marker={0:440,1:880,2:440}
    want=grouped((marker[slot],120) for slot in expected)
    got=grouped((hz,1) for _,hz in pulses)
    # A/B/A paths use identical audio for both A occurrences. Adjacent A slots
    # legitimately merge to a single contiguous PCM group containing ~240
    # capture windows. Preserve separate slot IDs in expected permutation.
    assert [m for m,_ in got]==[m for m,_ in want] and all(abs(n-e)<16
        for (_,n),(_,e) in zip(got,want)),(expected,want,got)
    assert pulses[-1][0]<q.now()-.8, "shuffle did not stop at end with Repeat Off"
    if show_panel:assert states==expected,(states,expected)
    verify_occurrences(q)
    print(f"PASS Shuffle Play expected slots {[s+1 for s in expected]}, actual PCM groups {got}, "
          f"live slot IDs {[s+1 for s in states] if show_panel else 'not polled'}; "
          f"worker ended while Catalog open and queue panel {'open' if show_panel else 'closed'}",flush=True)


def assert_restored(q,c,want):
    local(c)
    until(lambda:(qtime if (qtime:=timeline(c)) and abs(qtime-want)<800 else None),
          6,"paused queue did not restore the expected elapsed")
    assert current_slot(q)==2,verify_occurrences(q)
    assert keys(c)[play_button(c)]["name"] in ("Play","Resume")
    stable_around(c,timeline,1.1)
    queue(c)
    current=locate(c,"local-queue-current")
    labels=[]
    def flatten(n):
        if n.get("name"):labels.append(n["name"])
        for child in n.get("children",[]):flatten(child)
    flatten(current)
    assert "Playlist slot 3" in labels,labels
    close_queue(c)
    q.silent(q.now(),.9)


def test_restore(q,c):
    populate(c)
    at=q.now()
    play_slot(c,2)
    q.marker(1320,at)
    saved=until(lambda:(d if (d:=disk(q)).get("order",{}).get("slot")==2 else None),
                8,"the second A occurrence was not persisted")
    assert saved["paths"]==[str(q.paths[k]) for k in "ABA"]
    c.tap(play_button(c))
    until(lambda:keys(c).get(play_button(c),{}).get("name") in ("Play","Resume"),
          5,"did not pause active occurrence")
    expanded_timeline(c)
    target=stable_around(c,timeline,.6)
    assert target and target>2000,target
    profile(c,PROFILE_B)
    local(c)
    assert "QA-Private-B" in locate(c,"library-play-0")["name"]
    assert "library-play-1" not in keys(c)
    assert not disk(q,True), "profile B unexpectedly inherited a saved queue"
    at=q.now()
    c.tap("library-play-0")
    q.marker(1760,at)
    profile(c,"default")
    assert_restored(q,c,target)
    q.close_process()
    c=q.start()
    assert_restored(q,c,target)
    at=q.now()
    c.tap(play_button(c))
    q.marker(1320,at)
    assert not any(m==440 for _,m in q.audio_log(at+.15)), "relaunch falsely restarted A at zero"
    print(f"PASS distinct occurrence 3 retained across isolated profile switch and relaunch; "
          f"paused at {target:g} ms, starts only on Play and emits 1320 Hz not track-start 440 Hz",flush=True)


if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("case",choices=("toggle","cycle","cycle-panel","restore"))
    p.add_argument("--app",type=Path,required=True)
    a=p.parse_args()
    with Fixture(a.app,fast=a.case.startswith("cycle")) as q:
        print("desktop candidate SHA-256",sha(q.app),flush=True)
        c=q.start()
        try: {"toggle":test_toggle,"cycle":test_cycle,"cycle-panel":lambda q,c:test_cycle(q,c,True),"restore":test_restore}[a.case](q,c)
        except Exception:
            c=q.client
            if c:
                try: print("live controls",[(k,n.get("name")) for k,n in keys(c).items()],flush=True)
                except Exception:pass
            raise
