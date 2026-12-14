#!/usr/bin/env python3
"""Fetch and pin two attributed Wikimedia Commons MP3 transcodes for offline use."""
import hashlib
import pathlib
import sys
import tempfile
import urllib.request

ROOT = "https://upload.wikimedia.org/wikipedia/commons/transcoded"
SAMPLES = (
    ("6/6b", "01_Prelude", "prelude.mp3", 3221075,
     "140de345a4ffb92a78f68af1ee8b119295bdab7e54312e3bdc0b1a01b280a87f"),
    ("9/98", "02_Fugue", "fugue.mp3", 2570262,
     "ebb0a7629e6a262ab14b0d0a59da580125077699f20024f3d7cd15c2ef03dd6d"),
)


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, descriptor, code, message, headers, url):
        return None


def prepare(destination):
    destination.mkdir(parents=True, exist_ok=True)
    opener = urllib.request.build_opener(NoRedirect())
    for directory, title, name, count, expected in SAMPLES:
        target = destination / name
        if target.is_file() and target.stat().st_size == count and hashlib.sha256(target.read_bytes()).hexdigest() == expected:
            continue
        stem = f"Kimiko_Ishizaka_-_Bach-_Well-Tempered_Clavier%2C_Book_1_-_{title}_No._1_in_C_major%2C_BWV_846.flac"
        request = urllib.request.Request(f"{ROOT}/{directory}/{stem}/{stem}.mp3",
            headers={"User-Agent": "RuneMusicPreview/0.1.4 (https://github.com/StillM8/spotify-rs)"})
        with opener.open(request, timeout=40) as response:
            data = response.read(count + 1)
        if len(data) != count or hashlib.sha256(data).hexdigest() != expected:
            raise SystemExit(f"Unexpected bytes for {name}; refusing to package an unverified recording.")
        with tempfile.NamedTemporaryFile(dir=destination, delete=False) as f:
            temp = pathlib.Path(f.name)
            try:
                f.write(data)
                f.flush()
                temp.replace(target)
            finally:
                temp.unlink(missing_ok=True)


if __name__ == "__main__":
    prepare(pathlib.Path(sys.argv[1]))
