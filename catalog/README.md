# Stillwave catalog snapshots

A portable **metadata-only** index for recordings. The catalog does not host, download, share,
or locate original audio. An entry can be visible here even when the listener has no playable
copy. Stillwave uses an explicitly linked local file or the listener’s existing, authorized playback
source. These snapshots are not a marketplace checkout service or a hosted discovery backend.

## Files

- [index.json](index.json) is the bundled sample catalog: **every title, artist and book in it
  is fictional**. It contains no third-party audio, streaming links, official artwork or
  invented industry identifiers.
- [examples/pink-moon.json](examples/pink-moon.json) is a real, metadata-only sample. See the [source and plugin design](../docs/catalog-and-source-plugins.md).
- [schema.json](schema.json) is the JSON Schema for version 1. The Rust loader additionally
  enforces a 2 MiB UTF-8 limit, 4096 entries, unique Stillwave IDs, and short, nonblank, control-free
  text. Unknown fields are rejected. Schema users should write canonical uppercase ISRC values
  and hyphenated MBIDs. The Rust loader additionally accepts common printed ISRC spelling and
  normalizes it.

## Entries and artwork

Keep the ID stable after publishing, since shared playlists reference this slug rather than a
file path. A release can contain multiple recordings, and live versions, remasters, narrators
or editions can warrant different identities. Use **contributor** for the person or group who
added the metadata, not the performer and not an assertion that anybody uploaded audio. List
performers, composers, producers, authors, and narrators in **credits** as appropriate. Include
the primary artist/creator and release/book titles for browsing and search. The optional
**release_date** accepts YYYY, YYYY-MM, or YYYY-MM-DD; use only the precision supplied by the
source. The optional **track_position** is a one-based order across the edition’s discs.

**Cover** is optional. Its palette (0–4) and description specify an illustration drawn by Stillwave,
not an actual album jacket. Stillwave can show a fallback sleeve when no palette is supplied. The
index does not accept remote image links, image blobs, audio, credentials, personal paths, or
instructions asking the app to open sites. Do not submit private listening history, copyrighted
artwork, or copied service metadata unless you have the rights and permission to distribute it.

## Identifying recordings

The optional **mbid** is the [MusicBrainz recording identifier](https://musicbrainz.org/doc/Recording),
not a release or work ID. **isrc**, if known, is the recording's
[International Standard Recording Code](https://isrc.ifpi.org/isrc-standard/isrc-structure).
Assign neither from a title alone. Stillwave first checks known IDs and refuses conflicting or
ambiguous results. With no IDs supplied, an unambiguous normalized title **and** artist may
yield a *suggestion*, not an automatic link; different editions with the same display names
stay ambiguous. This is metadata matching, not acoustic fingerprinting. Stillwave does not make live
requests to MusicBrainz, IFPI, or any other catalog to perform a match.
