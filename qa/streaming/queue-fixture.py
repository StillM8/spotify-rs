"""Desktop native inspector/ALSA tools with isolated profiles and generated audio."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import time

from measure import PCM, alsa_config, until

SPEC = importlib.util.spec_from_file_location(
    "ui_acceptance", Path(__file__).resolve().with_name("ui-acceptance.py")
)
ui = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ui)

class Client(ui.Client):
    def __init__(self, binary, env, extra=()):
        self.p = subprocess.Popen(
            [str(binary), "--realtime", "--inspect-socket", "stdin",
             "--size", "1200x1080", "--scale", "1", "--max-duration", "185"],
            text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env,
        )
        self.ident = 0

PROFILE_B="p-0000000000000000000000000000000b"


class Fixture:
    def __init__(self,binary,fast=False):
        self.tmp=tempfile.TemporaryDirectory(prefix="sillypee-queue-qa-")
        self.root=Path(self.tmp.name)
        self.app=Path(binary).resolve()
        self.client=None
        self.capture=None
        self.origin=time.monotonic()
        self.audio=self.root/"music"
        self.audio.mkdir()
        self.paths={
            "A":make_flac(self.audio/"A.flac",[(440,6)] if fast else [(440,2),(1320,34)]),
            "B":make_flac(self.audio/"B.flac",[(880,6)] if fast else [(880,36)]),
            "Q":make_flac(self.audio/"QA-Private-B.flac",[(1760,6)] if fast else [(1760,36)]),
        }
        self.data=self.root/"data"/"spotify-rs"
        self.data.mkdir(parents=True)
        self.alternate=self.data/"profiles"/PROFILE_B
        self.alternate.mkdir(parents=True)
        # These are disposable fixture library/profile records, not queue state.
        # Candidate queue and persistence must be authored via its real UI.
        self.json(self.data/"profiles.json",{"version":1,"active":"default","profiles":[
            {"id":"default","name":"Default"},{"id":PROFILE_B,"name":"QA profile B"}]})
        self.json(self.data/"local-library.json",self.index("A","B"))
        self.json(self.alternate/"local-library.json",self.index("Q"))
        self.fifo=self.root/"audio.pcm"
        os.mkfifo(self.fifo,0o600)
        alsa=self.root/"alsa.conf"
        alsa.write_text(alsa_config(self.fifo))
        self.env={**os.environ,**{f"XDG_{k}_HOME":str(self.root/k.lower()) for k in ("CONFIG","DATA","CACHE")},
                  "XDG_RUNTIME_DIR":str(self.root),"ALSA_CONFIG_PATH":str(alsa),
                  "LP_NUM_THREADS":os.environ.get("LP_NUM_THREADS","2")}
        for key in ("RUNE_CONTROL_TOKEN_FILE","RUNE_CONTROL_PORT","RUNE_INSPECT_SOCKET"):
            self.env.pop(key,None)
    @staticmethod
    def json(path,obj):
        path.write_text(json.dumps(obj)+"\n"); path.chmod(0o600)
    def index(self,*ids):
        return {"version":1,"entries":[{"path":str(self.paths[k]),"bytes":self.paths[k].stat().st_size}
                                     for k in ids]}
    def retained_bytes(self,_):
        return 0
    def now(self):
        return time.monotonic()-self.origin
    def start(self):
        if self.client: raise RuntimeError("desktop process already active")
        self.capture=PCM(self.fifo,self)
        self.client=Client(self.app,self.env,("--size","1200x1080"))
        if self.client.call("hello")["windows"][0]["clockMode"]!="wall":
            raise RuntimeError("not a native wall-clock inspector run")
        return self.client
    def close_process(self,graceful=True):
        if self.client:
            child=self.client.p
            if graceful and child.poll() is None:
                try:self.client.call("quit")
                except (BrokenPipeError,RuntimeError):pass
            if not graceful and child.poll() is None:child.terminate()
            try:child.wait(timeout=5)
            except subprocess.TimeoutExpired:child.kill();child.wait()
            self.client=None
        if self.capture:self.capture.close();self.capture=None
    def close(self):
        self.close_process(graceful=False)
        self.tmp.cleanup()
    def __enter__(self):
        return self
    def __exit__(self,*_):
        self.close()
    def audio_log(self,since,until_time=float("inf")):
        with self.capture.lock:
            return [(t,hz) for t,hz in self.capture.coverage if since<=t<=until_time]
    def marker(self,hz,since,timeout=8):
        return until(lambda:next(((t,m) for t,m in self.audio_log(since) if m==hz),None),
                     timeout,f"missing expected {hz} Hz ALSA PCM")
    def silent(self,since,seconds=1):
        time.sleep(seconds)
        data=self.audio_log(since)
        assert not data, f"unexpected ALSA marker output: {data[:3]}"


def make_flac(path,bands):
    cmd=["ffmpeg","-nostdin","-v","error"]
    for hz,seconds in bands:
        cmd+=["-f","lavfi","-i",f"sine=frequency={hz}:sample_rate=44100:duration={seconds}"]
    if len(bands)>1:cmd+=["-filter_complex",f"concat=n={len(bands)}:v=0:a=1"]
    subprocess.run([*cmd,"-c:a","flac",str(path)],check=True)
    return path


def keys(c):
    return {n["key"]:n for n in c.nodes() if n.get("key")}


def locate(c,k,timeout=8):
    return until(lambda:keys(c).get(k),timeout,f"missing UI key {k}")


def go_local(c):
    d=keys(c)
    if "login-web" in d:c.tap("login-web")
    else:
        c.tap("explore")
        locate(c,"explore-import")
        c.tap("explore-import")


def profile(c,id):
    c.tap("top-profile")
    locate(c,f"switch-profile-{id}")
    c.tap(f"switch-profile-{id}")
    until(lambda:f"switch-profile-{id}" not in keys(c),5,"profile switch did not apply")


def timeline(c):
    tree=keys(c)
    n=next((tree[k] for k in ("local-seek","orbit-seek") if k in tree),None)
    if not n: return None
    v=n.get("value")
    if isinstance(v,(int,float)):return v
    if isinstance(v,str) and re.fullmatch(r"[0-9.]+",v):return float(v)
    # Rune export typically puts the numeric fields in a range object.
    if isinstance(n.get("range"),list) and n["range"] and isinstance(n["range"][0],(float,int)):
        return n["range"][0]
    if isinstance(n.get("range"),dict):
        v=n["range"].get("value")
        if isinstance(v,(int,float)):return v
    return None


def sha(path):
    with Path(path).open("rb") as source:
        return hashlib.file_digest(source,"sha256").hexdigest()
