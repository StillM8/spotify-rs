# Signal Deck integration

Signal Deck uses the shared Rune UI on desktop and Android. A narrow window uses Home,
Explore and Library tabs. The desktop Library can stay pinned or be closed; it opens as a
drawer when space is tight. Explore shows the user's device files and connected music
server, and Catalog is a separate metadata view. Home displays only the existing
profile-local listening history when the profile has opted in. This pass adds no
tracking, shared account history, or Spotify access.

| Existing feature | Placement and verification |
| --- | --- |
| Server playback and seek (1–2) | The home-server player has the same colors and cue ticks, with its own truthful buffering, pending-seek, failure and read-only states. The actual authenticated loopback FLAC played before EOF and Stop closed the partial transfer. Forward/backward jumps to 42/25/6 seconds were confirmed by distinct audio tones. Unknown-checksum FLAC played without advertising seek; Stop canceled an in-flight seek without restarting. |
| Playlists and the queue (3) | Library/Explore local actions stay available by keyboard and pointer; mobile keeps visible actions. The existing local queue and the player's Queue are separate entry points. The player-origin Queue replaces the open Deck without advancing or restarting playback. The same occurrence continued through a live desktop-to-phone resize. Shuffle, repeat, and stored duplicate occurrences still use the existing shared worker; tests cover their order. |
| Gapless, Crossfade and ReplayGain (4–5) | Settings → Playback. Verified saving the transition and normalization selections and adjusting Crossfade by keyboard at narrow and desktop widths. An alternate profile kept its independent defaults. This pass did not expand format eligibility or remeasure bit-exact gapless output or ReplayGain levels. |
| Bookmarks and sleep (6–7) | Save and reopen Saved Moments in the deck. A saved moment remained visible through live desktop-to-phone resize; the panel held focus, dismissed, and returned to the deck. End-of-track Sleep Timer could be armed and canceled without resuming paused audio. This pass did not retest physical-device suspend or battery life. |
| Local speed (9) | Speed stays beside Sleep in the open deck. Changing a paused FLAC to 1.5× preserved its source-time cursor and output stayed silent. Unsupported sources do not expose active local-only actions. Speed processing and eligibility are unchanged. |
| Catalog, Library, Search and profiles | Native input exercised the desktop Library pin, phone drawer, and focus return. Existing automated tests exercised Library chip/search filtering, pinned ordering, signed-out Search, sample results, metadata Catalog and playlist share manifests. Home with fictional opted-in history showed ranks and counts. Switching profiles stopped the old player and only the other profile's fixture played. The Spotify handoff and dedicated Spotify Library route are unchanged; mobile Spotify Remote (8) is still deferred. |

The full same-process native Linux resize sweep used 1140×760, 740×550, 390×844,
and 320×568 at both 100% and 130%. It used Rune's real wall-clock renderer and its
inspector (hover, keyboard and touch-sized pointer input), plus generated FLAC played into
a private ALSA FIFO. These sizes evaluate the shared layouts, not a real Android device.
No physical speaker comparison, Windows, real Spotify account, or Android APK upgrade was
tested in this pass. Earlier independent Navidrome/gonic results are not reruns on this build.

Native Linux holding a seek preview during desktop-to-phone resize originally let an
old coordinate jump to the end. The final ruler cancels the in-flight gesture when its
layout moves. A held preview to 64.330 s was discarded on resize: releasing at the old
pointer or inside the new ruler both retained the already-paused 27.598 s source clock.
A fresh 9.661 s seek on the resized ruler still worked and stayed paused.

Exact final UI build SHA-256:
`555d3e7c3cf8565a7a61a1e86b5aac1897a433e588c8bba1fe3876b97f15c3d2`.
The complete resize sweep used
`9e4a8340febace7fc514daaf0b3787ff12ce6a8838a80a63d0fb25297096e72e`;
the next build, `83b22c4d50ac96c0bf000ab4b0d9638eb169a1acda160a5d4d824aa349eea6d3`,
added Enter to row actions and shortened streaming help. It passed the focused keyboard,
server and local playback checks above, and the locked Rust suite (174 passed, 24 optional
fixture tests ignored). The final build adds the resize gesture fix and its regression test.

See [native visual QA](visual-qa.md) and the
[streaming acceptance cases](../qa/streaming/README.md) for reproduction and limits.
