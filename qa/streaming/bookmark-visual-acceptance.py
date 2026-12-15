#!/usr/bin/env python3
"""Short/narrow real desktop panel checks with disposable synthetic fixtures."""
import argparse
import importlib.util
import hashlib
import os
import struct
import json
import sys
import time
from pathlib import Path
DIR = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("bookmarks", DIR / "bookmark-acceptance.py")
b = importlib.util.module_from_spec(spec)
spec.loader.exec_module(b)

LONG = "The extraordinarily long saved chorus title which should retain its full name!!!"
TITLE = "A very long track title for an intentional responsive bookmarking test track"
MAX_ID = 12
GATE_NAMES = ("bookmark-rename-input", "bookmark-rename-submit", "bookmark-remove-confirm")


def edges(node):
    x, y, w, h = node["bounds"]
    return x, y, x+w, y+h


def inside(outer, inner, margin=-.5):
    l, t, r, d = edges(outer)
    x, y, a, e = edges(inner)
    return x >= l+margin and y >= t+margin and a <= r-margin and e <= d-margin


def focus(c):
    return [(k, v.get("bounds")) for k,v in b.keys(c).items() if "focused" in v.get("states",())]


def state(c, key):
    return b.keys(c).get(key)


def screenshot(c, folder, name):
    if folder:
        folder.mkdir(parents=True, exist_ok=True)
        file = folder.resolve() / f"{name}.png"
        if file.exists():file=file.with_stem(f"{file.stem}-{time.time_ns()}")
        c.call("snap", {"path": str(file)})
        assert file.read_bytes().startswith(b"\x89PNG\r\n\x1a\n")


def click(c,key):
    b.locate(c,key)
    c.tap(key)


def go_local(c):
    if "login-web" in b.keys(c):
        b.activate(c, "login-web")
    else:
        b.activate(c, "explore")
        b.activate(c, "explore-import")
    b.locate(c, "local-collection-play")


def wheel(c, dy):
    l, t, r, d = edges(b.locate(c, "bookmarks-chronological"))
    c.call("input", {"type":"scroll","x":(l+r)/2,"y":(t+d)/2,"dx":0,"dy":dy,"dur":.28})


def in_list(node, key):
    return bool(node and (node.get("key") == key or any(in_list(child,key) for child in node.get("children",()))))


def clip(d,key):
    ls=d.get("bookmarks-chronological")
    return ls if in_list(ls,key) else d["bookmarks-panel"]


def reachable(d,key):
    return inside(clip(d,key),d[key])


def ready(c, *wanted):
    d=b.keys(c)
    return d if all(k in d and reachable(d,k) for k in wanted) else None


def bring(c,key):
    for _ in range(3):
        d=b.keys(c)
        parent=clip(d,key)
        target=d[key]
        if inside(parent,target):return
        if not in_list(d.get("bookmarks-chronological"), key):
            raise AssertionError(("non-scrolling editor outside panel",key,target,parent))
        dy=edges(target)[3]-edges(parent)[3]
        wheel(c, -max(75,dy+25) if dy > 0 else max(75,edges(parent)[1]-edges(target)[1]+25))


def seed(q, zoom):
    # This fixture's deterministic index identity is Linux-only. The native
    # app still opens, displays, scrolls, focuses, renames and removes real rows.
    q.paths["A"] = b.make_audio(q.audio / f"{TITLE}.flac", [(440, 35)])
    q.json(q.data / "local-library.json", q.index("A"))
    path=q.paths["A"].resolve()
    raw=os.fsencode(path)
    st=path.stat()
    ctime, cns=divmod(st.st_ctime_ns,10**9)
    mtime, mns=divmod(st.st_mtime_ns,10**9)
    digest=hashlib.sha256(b"rune-playback-bookmark-file-v1\0")
    digest.update(struct.pack("<Q",len(raw))+raw)
    digest.update(struct.pack("<QQqqQBQI",st.st_dev,st.st_ino,ctime,cns,st.st_size,0,mtime,mns))
    p = q.data / "playback-bookmarks.json"
    doc={"version":1,"next_id":MAX_ID+1,"tracks":[{
        "key":digest.hexdigest(),
        "markers":[{"id": v, "at_ms": 1300+1010*v, "label": LONG if v in (1, MAX_ID) else f"Marker {v:02}"}
                   for v in range(1, MAX_ID+1)],
    }]}
    q.json(p,doc)
    q.json(q.data / "preferences.json", {"version":1,"settings":{"autoplay":False,"zoom_percent":zoom}})
    return p


def run(q,args):
    p=seed(q,args.zoom)
    print("fixture seeded",flush=True)
    c=q.start()
    print("real inspector live",flush=True)
    go_local(c)
    print("local collection reached",flush=True)
    # Portable navigation can return to accepted paused recent; otherwise prepare it.
    if "bookmark-list" not in b.keys(c):
        b.activate(c,"local-collection-play")
        print("Play issued",flush=True)
        b.locate(c,"bookmark-list")
        click(c,"island-toggle")
    b.open_list(c)
    w,h=map(int,args.size.split("x"))
    c.call("window.resize", {"window":"main","width":w,"height":h,"awaitFrame":True})
    time.sleep(.35)
    panel=b.locate(c,"bookmarks-panel")
    view={"bounds":[0,0,*(int(v)*100/args.zoom for v in args.size.split("x"))]}
    assert inside(view,panel), (view,panel)
    b.locate(c,"bookmarks-close")
    tree=b.keys(c)
    klist=tree["bookmarks-chronological"]
    first=tree["bookmark-menu-1"]
    right=round(edges(klist)[2]-edges(first)[2],2)
    print(f"panel={panel['bounds']} role={panel['role']} list={klist['bounds']}; first menu right focus gutter={right}px",flush=True)
    screenshot(c,args.snaps,"list")
    # Genuine scroll input goes through the same wheel handling as a desktop pointer.
    menu=f"bookmark-menu-{MAX_ID}"
    for i in range(5):
        d=b.keys(c)
        if menu in d and inside(d["bookmarks-chronological"],d[menu]):break
        if i == 4:
            print("ending scroll geometry",d["bookmarks-chronological"]["bounds"],
                  d.get(menu,{}).get("bounds"),flush=True)
        wheel(c, -550)
    d=b.keys(c)
    assert menu in d and inside(d["bookmarks-chronological"],d[menu]), (
        "last menu unreachable through scrolling",d.get(menu),d["bookmarks-chronological"])
    print("last row physically reachable in scroll viewport",flush=True)
    if args.strict:assert right>=3,right
    click(c,menu)
    rename=f"bookmark-rename-{MAX_ID}"
    b.locate(c,rename)
    seen=b.keys(c)
    rename_in=reachable(seen,rename)
    print(f"rename action fully reachable on open={rename_in}; focus={focus(c)}",flush=True)
    screenshot(c,args.snaps,"overflow")
    if args.strict:
        b.until(lambda:ready(c,rename),.9,"focused Rename never became fully onscreen")
    # If the action starts below the scroll edge, try one intentional scroll and check reachability separately.
    if not rename_in:
        bring(c,rename)
        seen=b.keys(c)
        assert reachable(seen,rename), ("rename clipped after scroll",seen[rename])
    click(c,rename)
    b.locate(c,"bookmark-rename-input")
    seen=b.keys(c)
    print("rename initial nested geometry",[(k,seen[k]["bounds"],reachable(seen,k))
          for k in GATE_NAMES if k in seen], "focus",focus(c),flush=True)
    screenshot(c,args.snaps,"rename")
    if args.strict:
        seen=b.until(lambda:ready(c,"bookmark-rename-input","bookmark-rename-submit"),.9,
                     "Rename input and Save did not settle fully onscreen")
        print("settled Rename controls fully visible",flush=True)
    if args.breakpoints:
        assert args.zoom == 100, "breakpoint widths are specified at 100% app zoom"
        for width,role in ((559,"dialog"),(560,"region"),(1039,"region"),(1040,"region"),(559,"dialog")):
            c.call("window.resize",{"window":"main","width":width,"height":h,"awaitFrame":True})
            time.sleep(.35)
            d=b.keys(c)
            assert d["bookmarks-panel"]["role"]==role,(width,role,d["bookmarks-panel"])
            assert all(reachable(d,k) for k in ("bookmark-rename-input","bookmark-rename-submit")), (width,d["bookmark-rename-input"],d["bookmark-rename-submit"])
            assert any(k=="bookmark-rename-input" for k,_ in focus(c)),(width,focus(c))
            print(f"active Rename preserved across {width}px: {role}, visible input/actions and focus",flush=True)
            screenshot(c,args.snaps,f"breakpoint-{width}")
        c.call("window.resize",{"window":"main","width":w,"height":h,"awaitFrame":True})
        time.sleep(.35)
        seen=b.keys(c)
    if args.occluded_size:
        ow,oh=map(int,args.occluded_size.split("x"))
        c.call("window.resize",{"window":"main","width":ow,"height":oh,"awaitFrame":True})
        time.sleep(.35)
        oc=b.keys(c)
        oc_view={"bounds":[0,0,ow*100/args.zoom,oh*100/args.zoom]}
        assert inside(oc_view,oc["bookmarks-panel"]),oc["bookmarks-panel"]
        assert all(reachable(oc,k) for k in ("bookmark-rename-input","bookmark-rename-submit","bookmarks-close")),oc
        print(f"rename remains reachable in {args.occluded_size} reduced-height simulation, not OS keyboard",flush=True)
        screenshot(c,args.snaps,"rename-reduced-height")
        c.call("window.resize",{"window":"main","width":w,"height":h,"awaitFrame":True})
        time.sleep(.35)
        seen=b.keys(c)
    if not reachable(seen,"bookmark-rename-submit"):
        bring(c,"bookmark-rename-submit")
        seen=b.keys(c)
    for control in ("bookmark-rename-input","bookmark-rename-submit"):
        assert reachable(seen,control), ("rename remains clipped after scroll",control,seen[control],clip(seen,control))
    c.call("input", {"type":"key","name":"Escape"})
    b.until(lambda:not state(c,"bookmark-rename-input"),4,"Escape must dismiss only rename")
    assert state(c,"bookmarks-panel"),"first Escape unexpectedly closed panel"
    nested_focus=focus(c)
    d=b.keys(c)
    print("after nested Escape focus",nested_focus, "visible", menu in d and reachable(d,menu),flush=True)
    if args.strict:
        b.until(lambda:ready(c,menu) and any(k==menu for k,_ in focus(c)),.9,
                "nested Escape restored focus to an offscreen row")
    seen=b.keys(c)
    if not reachable(seen,menu):
        bring(c,menu)
    click(c,menu)
    rm=f"bookmark-remove-{MAX_ID}"
    b.locate(c,rm)
    seen=b.keys(c)
    if not reachable(seen,rm):bring(c,rm)
    click(c,rm)
    b.locate(c,"bookmark-remove-confirm")
    seen=b.keys(c)
    print("remove initial nested geometry",[(k,seen[k]["bounds"],reachable(seen,k))
          for k in ("bookmark-remove-cancel","bookmark-remove-confirm")], "focus",focus(c),flush=True)
    screenshot(c,args.snaps,"remove")
    if args.strict:
        seen=b.until(lambda:ready(c,"bookmark-remove-cancel","bookmark-remove-confirm"),.9,
                     "Remove/Cancel did not settle fully onscreen")
        print("settled Remove controls fully visible",flush=True)
    if not reachable(seen,"bookmark-remove-cancel"):
        bring(c,"bookmark-remove-cancel")
    click(c,"bookmark-remove-cancel")
    b.until(lambda:not state(c,"bookmark-remove-confirm"),4,"Cancel failed to dismiss confirmation")
    assert len(json.loads(p.read_text())["tracks"][0]["markers"])==MAX_ID
    assert state(c,"bookmark-jump-12")
    c.call("input",{"type":"key","name":"Escape"})
    b.until(lambda:not state(c,"bookmarks-panel"),5,"second Escape did not close panel")
    print("after panel Escape focus",focus(c),flush=True)
    assert any(k=="bookmark-list" for k,_ in focus(c)),focus(c)
    if args.outside_tap:
        b.open_list(c)
        d=b.locate(c,"bookmarks-panel")
        assert d["role"]=="dialog",d
        x,y,_,_=edges(d)
        c.call("input",{"type":"tap","x":x/2,"y":max(3,y/2)})
        b.until(lambda:not state(c,"bookmarks-panel"),5,"outside tap did not dismiss phone dialog")
        assert any(k=="bookmark-list" for k,_ in focus(c)),focus(c)
        print("outside phone dialog tap restored trigger focus",flush=True)
    print("PASS list, final row, nested actions, focus and safe Cancel",flush=True)


if __name__ == "__main__":
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--app",type=Path,required=True)
    ap.add_argument("--size",required=True)
    ap.add_argument("--zoom",type=int,choices=(100,130),default=100)
    ap.add_argument("--snaps",type=Path)
    ap.add_argument("--strict",action="store_true")
    ap.add_argument("--occluded-size")
    ap.add_argument("--breakpoints",action="store_true")
    ap.add_argument("--outside-tap",action="store_true")
    a=ap.parse_args()
    print(f"SHA {b.sha(a.app)} size {a.size} zoom {a.zoom}%",flush=True)
    with b.Fixture(a.app,"flac","1200x1080") as fixture:
        try:run(fixture,a)
        except Exception:
            if fixture.client is not None:
                print({k:(v.get("name"),v.get("bounds"),v.get("states")) for k,v in b.keys(fixture.client).items() if k.startswith(("local-collection", "island", "bookmark", "login", "library-play"))},file=sys.stderr)
                screenshot(fixture.client,a.snaps,"failure")
            raise
