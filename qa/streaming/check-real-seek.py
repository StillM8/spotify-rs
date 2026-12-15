"""Private FLAC seek fixture: real Navidrome/gonic -> candidate desktop UI -> ALSA PCM."""
import argparse
import hashlib
import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

from measure import PCM, alsa_config, port, until, protocol

SPEC = importlib.util.spec_from_file_location(
    "seek_acceptance", Path(__file__).resolve().with_name("seek-acceptance.py")
)
seek_test = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(seek_test)
drag_seek = seek_test.drag_seek
marker_since = seek_test.marker_since
wrong_markers_since = seek_test.wrong_markers_since
elapsed = seek_test.elapsed
seek_marker_track = seek_test.seek_marker_track
ui = seek_test.ui



class Clock:
    origin = 0
    def retained_bytes(self, ident):
        return None # No proxy: no end-to-end HTTP timing assertion for real servers.

def verify(provider, binary, track, exe):
    with tempfile.TemporaryDirectory(prefix=f"sillypee-{provider}-prog-") as temp:
        root = Path(temp)
        for name in ('music','cache','playlists','podcasts','data'):
            (root/name).mkdir()
        title="Sillypee Progressive Real Server Fixture"
        album=root/'music'/'Sillypee Audio QA'/'Marker Verification'
        album.mkdir(parents=True)
        audio=album/'marker.flac'
        # Retag only: encoded audio, timeline, and STREAMINFO checksum remain intact.
        subprocess.run(["ffmpeg","-nostdin","-v","error","-i",str(track),"-c:a","copy",
                        "-metadata","title="+title,"-metadata","artist=Sillypee Audio QA",
                        "-metadata","album=Marker Verification",str(audio)], check=True)
        addr=f"127.0.0.1:{port()}"
        url="http://"+addr
        if provider == 'gonic':
            cmd=[str(exe),'-listen-addr',addr,'-music-path',str(root/'music'),
                 '-cache-path',str(root/'cache'),'-db-path',str(root/'qa.db'),
                 '-playlists-path',str(root/'playlists'),'-podcast-path',str(root/'podcasts'),
                 '-scan-at-start-enabled','-http-log=false']
        else:
            conf=root/'navidrome.toml'
            conf.write_text(f'''Address = "127.0.0.1"
Port = {addr.split(':')[1]}
MusicFolder = {json.dumps(str(root/'music'))}
DataFolder = {json.dumps(str(root/'data'))}
DevAutoCreateAdminPassword = "admin"
EnableInsightsCollector = false
Scanner.ScanOnStartup = true
AutoTranscodeDownload = false
''')
            cmd=[str(exe),'--configfile',str(conf)]
        clean={k:v for k,v in os.environ.items() if not k.startswith(('ND_','GONIC_'))}
        clean.update(HOME=temp,XDG_CONFIG_HOME=str(root/'server-config'),
                     XDG_CACHE_HOME=str(root/'cache'))
        serverlog=root/'server.log'
        with serverlog.open('w') as serverout:
            server=subprocess.Popen(cmd, cwd=root,env=clean,stdout=serverout,stderr=serverout)
        def request(endpoint, **query):
            salt='fixture-only'
            values={'u':'admin','s':salt,'t':hashlib.md5(('admin'+salt).encode()).hexdigest(),
                    'c':'Spotify-rs-Rune','v':'1.16.1','f':'json',**query}
            return urlopen(url+f'/rest/{endpoint}.view?'+urlencode(values), timeout=4)
        c=None
        capture=None
        try:
            def indexed():
                try:
                    with request('search3', query=title, songCount=1, albumCount=0, artistCount=0) as r:
                        songs=json.load(r)['subsonic-response'].get('searchResult3',{}).get('song',[])
                    return next((s for s in songs if s['title']==title),None)
                except OSError:
                    if server.poll() is not None: raise RuntimeError("real server failed to start")
                    return None
            song=until(indexed,15,"real server didn't index fixture")
            with request('stream',id=song['id'],format='raw') as r:
                codec=r.headers.get('Content-Type','')
                body=r.read()
            expected=audio.read_bytes()
            assert body==expected and body.startswith(b'fLaC'), (len(body), len(expected),codec)
            print(f"{provider}: authenticated raw HTTP is byte-identical ({len(body)} bytes, {hashlib.sha256(body).hexdigest()}, {codec})",flush=True)

            bridge=root/'audio.pcm'
            os.mkfifo(bridge,0o600)
            alsa=root/'alsa.conf'; alsa.write_text(alsa_config(bridge))
            appenv={**os.environ,**{f'XDG_{k}_HOME':str(root/k.lower()) for k in ('CONFIG','DATA','CACHE')},
                    'XDG_RUNTIME_DIR':temp,'ALSA_CONFIG_PATH':str(alsa),
                    'LP_NUM_THREADS':os.environ.get('LP_NUM_THREADS','2')}
            clock=Clock()
            capture=PCM(bridge,clock)
            c=ui.Client(binary,appenv)
            def keys():return {n['key']:n.get('name','') for n in c.nodes() if n.get('key')}
            c.call('hello'); c.tap('login-sources')
            for field,value in [('url',url),('username','admin'),('password','admin')]:
                c.form('source-'+field,value)
            c.tap('source-connect')
            until(lambda:'source-disconnect' in keys(),8,"candidate didn't connect to real server")
            c.tap('explore'); c.tap('explore-server')
            action=until(lambda:next((n['key'] for n in c.nodes()
                 if n.get('role')=='button' and n.get('name','').startswith('Play: '+title+' by ')),None),
                 8,"real server item missing")
            clock.origin=time.monotonic()
            c.tap(action)
            until(lambda:keys().get('stream-phase')=='Streaming',8,"candidate never displayed Streaming")
            tone=until(lambda:capture.get(440),8,"candidate emitted no 440 Hz native PCM")
            assert tone['first_at'] < 8, tone
            for target,hz in ((42,1320),(25,880),(6,1760)):
                t=time.monotonic()-clock.origin
                drag_seek(c,target)
                marker=until(lambda:marker_since(capture,hz,t+.15),8,
                             f"{provider}: no {hz} Hz PCM after UI seek {target}s")
                committed(c,target)
                time.sleep(.3)
                assert not wrong_markers_since(capture,hz,marker[0]), (target,marker)
                print(f"{provider}: UI target {target}s decoded {hz} Hz ALSA PCM in {marker[0]-t:.3f}s",flush=True)
            assert 'stream-stop' in keys(), keys()
            c.tap('stream-stop')
            until(lambda:'stream-phase' not in keys(),6,"candidate didn't Stop")
            print(f"{provider}: native desktop RAW FLAC seek markers passed, Stop cleared stream.",flush=True)
        except Exception:
            print('Server log tail (isolated QA only):',serverlog.read_text()[-1800:],file=sys.stderr)
            raise
        finally:
            if c:
                c.p.terminate()
                try:c.p.wait(5)
                except subprocess.TimeoutExpired:c.p.kill(); c.p.wait()
            if capture:capture.close()
            server.terminate()
            try:server.wait(5)
            except subprocess.TimeoutExpired:server.kill(); server.wait()

if __name__=="__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("provider", choices=("gonic", "navidrome"))
    cli.add_argument("server", type=Path)
    cli.add_argument("--app", required=True, type=Path)
    args = cli.parse_args()
    app = args.app.resolve()
    with app.open("rb") as handle:
        print("candidate SHA-256", hashlib.file_digest(handle, "sha256").hexdigest(), flush=True)
    with tempfile.TemporaryDirectory(prefix="sillypee-pcm-fixture-") as folder:
        track = Path(folder) / "marker.flac"
        track.write_bytes(seek_marker_track())
        verify(args.provider, app, track, args.server.resolve())
