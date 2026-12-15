"""Run Rune's browse/download acceptance tests against an isolated, loopback-only gonic or Navidrome."""
import hashlib, json, os, socket, subprocess, sys, tempfile, time
from pathlib import Path
from urllib.parse import urlencode
from urllib.request import urlopen

def check(provider, exe, test):
    with tempfile.TemporaryDirectory(prefix='rune-server-release-') as temp:
        d=Path(temp)
        for name in ('music','cache','playlists','podcasts','data'):
            (d/name).mkdir()
        title='Verified Rune Fixture'
        album=d/'music'/'Rune Fixture'/'Rune Release QA'
        album.mkdir(parents=True)
        audio=album/'01-fixture.flac'
        subprocess.run(['ffmpeg','-nostdin','-v','error','-f','lavfi','-i','sine=frequency=700:sample_rate=44100:duration=8',
          '-metadata','title='+title,'-metadata','artist=Rune Fixture','-metadata','album=Rune Release QA',str(audio)],check=True)
        with socket.socket() as s:
            s.bind(('127.0.0.1',0)); port=s.getsockname()[1]
        url=f'http://127.0.0.1:{port}'
        log=d/'server.log'
        with log.open('w') as output:
            if provider == 'gonic':
                command=[exe,'-listen-addr',f'127.0.0.1:{port}','-music-path',str(d/'music'),
                  '-cache-path',str(d/'cache'),'-db-path',str(d/'qa.db'),'-playlists-path',str(d/'playlists'),
                  '-podcast-path',str(d/'podcasts'),'-scan-at-start-enabled','-http-log=false']
            elif provider == 'navidrome':
                config=d/'navidrome.toml'
                config.write_text(f'''Address = "127.0.0.1"
Port = {port}
MusicFolder = {json.dumps(str(d/'music'))}
DataFolder = {json.dumps(str(d/'data'))}
DevAutoCreateAdminPassword = "admin"
EnableInsightsCollector = false
Scanner.ScanOnStartup = true
AutoTranscodeDownload = false
''')
                command=[exe,'--configfile',str(config)]
            else:
                raise ValueError('expected gonic or navidrome')
            clean = {key: value for key, value in os.environ.items()
                     if not key.startswith(("ND_", "GONIC_"))}
            clean.update(HOME=str(d), XDG_CONFIG_HOME=str(d/'config'), XDG_CACHE_HOME=str(d/'cache'))
            p=subprocess.Popen(command, cwd=d, env=clean, stdout=output, stderr=output)
            try:
                salt='fixture-only'
                query=urlencode(dict(u='admin',s=salt,t=hashlib.md5(('admin'+salt).encode()).hexdigest(),
                    c='RuneQA',v='1.16.1',f='json',query=title))
                end=time.monotonic()+12
                while time.monotonic()<end:
                    try:
                        with urlopen(url+'/rest/search3.view?'+query, timeout=1) as r:
                            if json.load(r)['subsonic-response'].get('searchResult3',{}).get('song'):
                                break
                    except (OSError,ValueError,KeyError): pass
                    if p.poll() is not None: raise RuntimeError('server stopped')
                    time.sleep(.2)
                else: raise RuntimeError('fixture did not index the FLAC')
                env={**os.environ,'RUNE_BROWSE_FIXTURE':url,'RUNE_BROWSE_TITLE':title,'RUNE_BROWSE_ORIGINAL':str(audio)}
                tests=subprocess.check_output([test,'--list'],env=env,text=True)
                for name in ('explore_browses_a_real_fixture_and_preserves_catalog_separation',
                             'explicit_download_matches_fixture_and_enters_only_the_local_library'):
                    full='server::tests::'+name
                    assert full+': test' in tests, 'Test missing: '+full
                    subprocess.run([test,full,'--exact','--ignored','--nocapture'],env=env,check=True)
            except Exception:
                print(log.read_text(),file=sys.stderr)
                raise
            finally:
                p.terminate()
                try: p.wait(5)
                except subprocess.TimeoutExpired: p.kill(); p.wait()
if __name__ == '__main__':
    if len(sys.argv) != 4:
        raise SystemExit('usage: check-server.py gonic|navidrome SERVER-BINARY RUNE-TEST-BINARY')
    check(sys.argv[1], *(str(Path(x).resolve()) for x in sys.argv[2:]))
