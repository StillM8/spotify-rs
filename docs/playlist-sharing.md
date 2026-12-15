# Share a Stillwave playlist without sharing the audio

A Stillwave playlist manifest is an ordered list of recording IDs. People can exchange it through an
existing private group, a direct message, or a shared folder. A group label is only a label on
the manifest. It does not create a group, add members, enforce access control, or publish anything
to a service. Use the sharing controls of the chat or folder to choose who can see it.

For example:

```json
{
  "version": 1,
  "title": "Sunday piano",
  "group": "Listening club",
  "entries": [
    {
      "id": "sample-piano-prelude",
      "title": "Prelude",
      "artist": "Example artist"
    }
  ]
}
```

- `version` must be `1`. A manifest can hold up to 250 unique IDs and must be no larger than 256 KiB.
- A missing or blank playlist title displays as **Shared playlist**. The group and per-recording
  title/artist hints are optional. Hints are display text, not matching or authorization.
- IDs are catalog slugs: lowercase ASCII letters and digits, separated by single hyphens, 1–96
  characters long. A recipient should use the same catalog namespace as the sender. Unrecognized
  IDs remain in the list; a hint does not automatically pick a replacement recording.
- The manifest carries no audio, cover image files, playback URLs, local paths, account details,
  or access credentials. Each listener links and plays a copy they can access independently.
- Export creates a new file; it does not replace an existing file. Import does not modify the
  original file or download or open anything the manifest describes.

A playlist can still reveal someone's interests or the name of a private group. Check its title,
optional group label, and entries before sending it.

Version 1 also permits optional `mbid` (MusicBrainz recording ID) and `isrc` on an entry.
If supplied, Stillwave requires a unique identifier match in the recipient's catalog, so different
catalog slugs can refer to the same recording. Conflicting or ambiguous identifiers remain
unresolved. Without these identifiers, Stillwave looks up the catalog slug and checks any text hints.
Importing a playlist does not start playback.
