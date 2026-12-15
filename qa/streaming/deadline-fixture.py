#!/usr/bin/env python3
"""Disposable OpenSubsonic-compatible test fixture. No user accounts or songs.
Usage: python deadline-fixture.py --self-test
       python deadline-fixture.py --port 7453
Use http://127.0.0.1:7453, fixture username and an arbitrary disposable password.
"""
import argparse
import hashlib
import http.client
import http.server
import json
import re
import select
import socket
import subprocess
import threading
import tempfile
from pathlib import Path
import time
import urllib.parse

def wav_track(*frequencies, seconds=45):
    args = []
    for f in frequencies:
        args += ["-f", "lavfi", "-i", f"sine=frequency={f}:sample_rate=44100:duration={seconds}"]
    with tempfile.TemporaryDirectory(prefix="rune-audio-fixture-") as directory:
        target = Path(directory) / "marker.flac"
        subprocess.run([
            "ffmpeg", "-v", "error", *args, "-filter_complex",
            f"concat=n={len(frequencies)}:v=0:a=1", "-c:a", "flac", str(target)
        ], check=True)
        return target.read_bytes()


class Fixture(http.server.ThreadingHTTPServer):
    daemon_threads = True
    def __init__(self, port, scale):
        super().__init__(("127.0.0.1", port), Handler)
        self.scale = scale
        self.origin = time.monotonic()
        self.events = []
        self.lock = threading.Lock()
        self.main = wav_track(440, 880, 1320, seconds=45)
        self.replacement = wav_track(1760, seconds=60)
        self.tracks = {
            "slow": ("Steady long transfer", self.main),
            "stall": ("Intentional stall", self.main),
            "replacement": ("Replacement track", self.replacement),
        }
    def record(self, event, **extra):
        with self.lock:
            row = dict(t=round(time.monotonic() - self.origin, 3), event=event, **extra)
            self.events.append(row)
            print(json.dumps(row), flush=True)

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *args):
        pass  # Never log request query strings.
    def send_body(self, body, mime, status=200):
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.close_connection = True
        self.wfile.write(body)

    def do_GET(self):
        u = urllib.parse.urlsplit(self.path)
        q = urllib.parse.parse_qs(u.query)
        endpoint = u.path.rsplit("/", 1)[-1].removesuffix(".view")
        ident = q.get("id", [""])[0]
        envelope = {"status":"ok", "version":"1.16.1", "type":"rune-fixture"}
        if endpoint == "search3":
            envelope["searchResult3"] = {"song": [
                {"id": id_, "title": title, "artist":"Synthetic markers", "suffix":"flac"}
                for id_, (title, _) in self.server.tracks.items()
            ]}
        elif endpoint == "download" and ident in self.server.tracks:
            buf = self.server.tracks[ident][1]
            self.send_body(buf,"audio/flac")
            self.server.record("explicit_download", id=ident, bytes=len(buf),
                               sha256=hashlib.sha256(buf).hexdigest())
            return
        elif endpoint == "stream" and ident in self.server.tracks:
            self.send_audio(ident, self.server.tracks[ident][1])
            return
        elif endpoint != "ping":
            envelope.update(status="failed", error={"code":70,"message":"Fixture endpoint not found"})
        self.send_body(json.dumps({"subsonic-response":envelope}).encode(), "application/json")

    def wait_peer(self, duration):
        end = time.monotonic() + duration
        while (left := end - time.monotonic()) > 0:
            readable, _, _ = select.select([self.connection], [], [], min(.1, left))
            if readable:
                try:
                    if not self.connection.recv(1, socket.MSG_PEEK):
                        return False
                    # A pipelined request isn't expected on this close-delimited fixture.
                    time.sleep(min(.05, left))
                except (BrokenPipeError, ConnectionResetError):
                    return False
        return True

    def send_audio(self, ident, body):
        range_header = self.headers.get("Range")
        start, end = 0, len(body)-1
        if range_header:
            m = re.fullmatch(r"bytes=(\d+)-(\d*)", range_header)
            if not m or int(m.group(1)) >= len(body):
                self.send_response(416)
                self.send_header("Content-Range", f"bytes */{len(body)}")
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
                self.close_connection=True
                return
            start = int(m.group(1))
            end = min(end, int(m.group(2))) if m.group(2) else end
            if end < start:
                self.send_error(400)
                return
        self.send_response(206 if range_header else 200)
        self.send_header("Content-Type","audio/flac")
        self.send_header("Content-Length",str(end-start+1))
        self.send_header("Accept-Ranges","bytes")
        if range_header:
            self.send_header("Content-Range",f"bytes {start}-{end}/{len(body)}")
        self.send_header("Connection","close")
        self.end_headers()
        self.close_connection=True
        self.server.record("body_started",id=ident,start=start,length=end-start+1)
        written=0
        try:
            if ident == "slow":
                # 115 one-second writes. Continuous data but intentionally >90 s total.
                size=(end-start+115)//115
                for i in range(start,end+1,size):
                    chunk=body[i:min(i+size,end+1)]
                    self.wfile.write(chunk); written+=len(chunk)
                    if i+len(chunk)<=end and not self.wait_peer(self.server.scale):
                        raise BrokenPipeError
            elif ident == "stall":
                chunk=body[start:min(start+len(body)//9,end+1)]
                self.wfile.write(chunk);written+=len(chunk)
                self.server.record("stall_started",id=ident,bytes=written)
                if not self.wait_peer(45*self.server.scale):
                    raise BrokenPipeError
                self.wfile.write(body[start+written:end+1]);written=end-start+1
            else:
                self.wfile.write(body[start:end+1]);written=end-start+1
            self.server.record("body_completed",id=ident,bytes=written)
        except (BrokenPipeError, ConnectionResetError):
            self.server.record("peer_closed",id=ident,bytes=written)

def self_test():
    s=Fixture(0,.01)
    thread=threading.Thread(target=s.serve_forever,daemon=True);thread.start()
    def open_(endpoint, headers=None):
        conn=http.client.HTTPConnection("127.0.0.1",s.server_port,timeout=3)
        conn.request("GET","/rest/"+endpoint,headers=headers or {})
        return conn,conn.getresponse()
    try:
        import array
        for body, offset, expected in [(s.main,5,440),(s.main,50,880),(s.main,95,1320),(s.replacement,5,1760)]:
            pcm = subprocess.check_output([
                "ffmpeg","-v","error","-i","pipe:0","-ss",str(offset),"-t","0.25",
                "-f","s16le","-ac","1","pipe:1"
            ], input=body)
            samples = array.array("h", pcm)
            assert len(samples) == 11025
            crossings = sum(a<=0<b for a,b in zip(samples,samples[1:]))
            assert abs(4*crossings-expected) <= 4,(offset,expected,crossings)
        c,r=open_("search3.view")
        assert len(json.load(r)["subsonic-response"]["searchResult3"]["song"]) == 3
        c.close()
        c,r=open_("stream.view?id=slow")
        t=time.monotonic()
        assert r.read()==s.main and time.monotonic()-t>1.
        c.close()
        c,r=open_("stream.view?id=replacement",{"Range":"bytes=1024-4095"})
        assert r.status==206 and r.getheader("Content-Range")==f"bytes 1024-4095/{len(s.replacement)}"
        assert r.read()==s.replacement[1024:4096]
        c.close()
        c,r=open_("stream.view?id=stall")
        assert r.read(44)==s.main[:44]
        r.close();c.close()
        end=time.monotonic()+.3
        while time.monotonic()<end:
            if any(e["event"]=="peer_closed" and e.get("id")=="stall" for e in s.events):
                break
            time.sleep(.01)
        else: raise AssertionError("Fixture failed to detect client closing stalled body")
        c,r=open_("download.view?id=slow")
        assert r.read()==s.main;c.close()
        print("PASS accelerated fixture: steady transfer, valid byte range, stall cancellation, exact explicit download.")
    finally:
        s.shutdown();s.server_close();thread.join()

if __name__=="__main__":
    p=argparse.ArgumentParser(description=__doc__)
    p.add_argument("--port",type=int,default=7453)
    p.add_argument("--self-test",action="store_true")
    args=p.parse_args()
    if args.self_test:self_test()
    else:
        with Fixture(args.port,1.) as srv:
            srv.record("ready",address="127.0.0.1",port=srv.server_port)
            try:srv.serve_forever()
            except KeyboardInterrupt:pass
