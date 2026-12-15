# Stillwave's public music index and source plugins

The catalog is useful without a playback account. Browse an artist's credits and discography, pick a release edition, and see the date and its ordered tracklist. Each entry remains visible even if there is no playable copy. The index never holds audio masters, cached audio, subscription credentials, or private source addresses.

## Prototype → public index

- **Current:** bounded metadata-only JSON snapshots, including [one real release example](../catalog/examples/pink-moon.json). Open Catalog → Catalog file → Load JSON. The example uses the [original UK release](https://musicbrainz.org/release/c356465b-656b-4081-b474-dda0d08018a5) listed by [MusicBrainz](https://musicbrainz.org/release-group/740ec10a-e887-38a6-a04d-fe2069c9e2a7). The cover is a placeholder. The sample contains no recording, player URL, video, or remote image.
- **Prototype network access:** cache approved public lookups and use the [MusicBrainz API](https://musicbrainz.org/doc/MusicBrainz_API) under its client identification, rate and use terms. Don't upload users’ private file tags or listening history to power ordinary catalog browsing.
- **Public release:** import MusicBrainz's [CC0 core dump](https://musicbrainz.org/doc/MusicBrainz_Database/Download) into a separate read-only catalog service with a database and paginated search. Validate and version refreshes, stage each update and switch atomically, preserve redirects for upstream merges, never require the whole index on a device. Keep stable IDs for artist, release group (album), release (edition), track position on that edition, and recording. The current bounded demo groups display names; that is **not** a scalable identity scheme. Feed source corrections upstream rather than hand-entering the public catalog.
- **Images and video:** store your own or appropriately licensed portraits/covers with per-asset origin, credit, rights and removal records. Use placeholders when rights or release identity are uncertain. The core dump does not grant artwork rights. Prefer official video links or allowed embeds without autoplay; don't ingest video files by default. Store a video file only when Stillwave has permission to host that file. The current catalog doesn't fetch these assets.

## Playback does not pass through the Stillwave catalog server

Borrow [Stremio’s split](https://github.com/Stremio/stremio-addon-sdk/blob/master/docs/protocol.md) between metadata and a provider that can locate a playable item. Start with trusted Local Files and OpenSubsonic connectors. Then define a small versioned plugin manifest: name, maintainer, declared operation(s), allowed host(s) and the data the user permits sharing. User installs/enables it per profile, and can revoke its access. Prefer a declarative HTTPS resolver to running downloaded executable code. Store server credentials on the device per profile; don't send them to the Stillwave index or other plugins.

The request is for a recording ID, not simply a title. Use an exact provider-scoped link or known recording ID/ISRC where unambiguous. For approximate matches suggest candidates with performer, version, duration, format and source. Different recordings of the same musical work are not interchangeable. The resolver can return local playback, a user-authorized server connection or official provider handoff; it does not grant distribution rights. Playlist sharing carries recording references, never private source URLs, credentials or files. Home speakers are a separate output integration; Stillwave need not relay service audio to support them.

## Acceptance

- Browse artists, releases and tracklists without signing in or connecting an audio source.
- Distinguish a studio, live and alternate performance even when the title matches. A missing source never makes the artist/album page disappear.
- Search and page over a full catalog without downloading it to the device. Verify incremental updates, merged IDs and removed artwork.
- Test disabling a plugin, a revoked source credential, offline browsing from cache, and an unsupported service track. None should silently fall back to a random recording.
