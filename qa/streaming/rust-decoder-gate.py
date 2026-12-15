#!/usr/bin/env python3
"""Check the experimental Rust decoder, not Rune's audio-device playback."""
import os
from pathlib import Path
import subprocess
import sys
import threading

from measure import Server, until


def main(binary):
    with Server() as server:
        handler = threading.Thread(target=server.serve_forever, daemon=True)
        handler.start()
        try:
            test = "progressive_http::tests::decoder_receives_late_marker_without_a_total_request_deadline"
            result = subprocess.run(
                [str(Path(binary).resolve()), test, "--exact", "--ignored", "--nocapture"],
                env={**os.environ, "RUNE_PROGRESSIVE_SLOW_URL":
                     f"http://127.0.0.1:{server.server_port}/rest/stream.view?id=slow"},
                check=True, timeout=110, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            )
            print(result.stdout, end="")
            assert "1 passed" in result.stdout, "The Rust test did not execute."
            started = server.first("body_started", "slow")
            closed = until(lambda: server.first("peer_closed", "slow"), 4,
                           "Server did not observe the peer closing the response.")
            assert 92 <= closed["t"] - started["t"] < 108
            assert 0 < closed["bytes"] < started["length"]
            assert not server.first("body_completed", "slow")
            print("PASS: Rust decoded expected markers; server observed TCP closure before EOF.")
        finally:
            server.shutdown()
            handler.join(timeout=3)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: rust-decoder-gate.py RUNE-TEST-BINARY")
    main(sys.argv[1])
