# Sillypee feature parity reference

Sillypee is a music-first player for local files and home servers, with separately approved source integrations. Rune is the UI toolkit. This reference preserves ideas that are not in the current release. It is neither the release changelog nor a promise that every mode of every media application belongs in one product.

## Research coverage

- [GitHub discovery snapshot](feature-parity/github-discovery.md): 168 unique candidate repositories from ten topic searches, with the exact queries and scope limits. A discovery hit is not a feature review.
- The detailed reference notes below cite project documentation or source for individual feature groups. Look at those first when designing an implementation. Project listings do not mean code can be reused under Sillypee’s license or that a third-party service permits the equivalent use.
- [Current release gates](release-goals.md) remain the first stop for work in progress. The matrix does not silently move a feature ahead of current playback or installation blockers.

## Detailed lanes

- [Offline desktop and audio fidelity](feature-parity/offline-desktop-audio.md): codecs, gapless, crossfade, ReplayGain, output devices, file roots, tags, playlists, CUE and advanced audio.
- [Home servers and streaming](feature-parity/home-servers.md): capabilities, progressively decoded audio, seek, offline, server adapters, network shares and multiroom.
- [Library, queue and player experience](feature-parity/library-and-queue-ux.md): no-repeat shuffle, queue restore, edition-aware search, rules, art, lyrics, motion and accessibility.
- [Catalog, discovery and sharing](feature-parity/metadata-and-discovery.md): recording identity, fingerprints, valid artwork, metadata provenance, private suggestions, portable playlists and long-form media.
- [Connected devices, accounts and headless players](feature-parity/connected-devices.md): local/remote controls, cross-location identity, playback handoff, Home Assistant, and ESP32 receivers.
- [Mobile and platform integration](feature-parity/mobile-platforms.md): signed Android updates, lifecycle, power, system controls, iOS, casting and car playback.
- [Subscriptions, integrations and extensibility](feature-parity/integrations-and-subscriptions.md): service permissions, MPRIS, Home Assistant, events, adapter safety and opt-in scrobbling.
- [Specialist features and release operations](feature-parity/specialist-and-release.md): radio, visualizers, spoken-word, DJ and general-video boundaries, packaging and verification.

## How to read and maintain the backlog

| Label | Meaning |
|---|---|
| P0 | Finish or verify a core player or update path before the next release. |
| P1 | Next broad-use capability once the relevant P0 path is stable. |
| P2 | Important to a defined audience, or a substantial optional extension. |
| P3 | Park until there is evidence of demand, a viable implementation, or a scope decision. |
| Implemented | Source code supports it. A build/device claim needs separate evidence. |
| Partial / prototype | Some foundation exists, but key scenarios or actual user-facing wiring are missing. |
| Planned / unverified | Not shipped, or no verified coverage for the declared platform. |
| Conditional | Depends on provider permission, platform entitlement, rights, or a deliberate boundary decision. |

1. Start with a real user job. Record platform and source: local file, home server, authorized service, or speech. Same label on two players does not prove equivalent behavior.
2. Add upstream links (prefer README, manual or pinned source), exact action, prerequisite, known limitations, and what Sillypee currently does. Tag the relevant lane instead of duplicating implementation requests across all lanes.
3. Define a failing reproducible test with licensed or synthetic media. For playback, inspect decoded output and state transitions, not just app labels. For libraries, use ambiguous titles, duplicate occurrences, conflicting tags, and removable/unreachable storage.
4. Record the exact app commit, platform, test mode, provider revision, fixtures, output, and remaining failures before changing its status. Mock, loopback, live server, emulator and physical-device evidence are separate.
5. Search beyond popular apps when revisiting a lane: untagged projects, non-English repos, older reference versions, feature-specific libraries, and upstream issue trackers. Add the find even when the decision is “not now,” and explain why.

## Next implementation order

1. **Home-stream transport:** actual device audio before HTTP completion, bounded buffering, Stop/replacement cancellation, then proven seek and reconnect. Maintain a distinct original/download/offline path.
2. **Queue and decoding:** occurrence-aware shuffle wired into the playback worker, queue restore per profile, then gapless and ReplayGain tested separately from crossfade.
3. **Android update and playback:** produce a versioned Sillypee build with the original signer, test install-over and profile preservation, then verify physical-device screen-off controls and energy use.
4. **A broader library and source surface:** format/import coverage, richer metadata and search, dedicated spoken-word flows, verified additional server adapters, scoped sharing and integrations.
5. **Optional / approval-gated work:** outbound provider controls, casting, plugins, and social/sync features each start with an explicit privacy and licensing boundary. A source may support some rows without supporting all rows in this document.

The free Sillypee player must keep working without account prerequisites. Paid providers’ subscriptions, offline access, and supported controls remain governed by those providers. Handling licensed metadata, linking to a track, and playing or storing the audio are separate permissions.
