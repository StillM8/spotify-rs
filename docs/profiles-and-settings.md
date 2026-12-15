# Profiles, search, and settings

## Switch listeners

Open **Profile** from the top bar, name a new profile, and select it when you want to listen.
The default profile keeps the original Sillypee data. Other profiles start with their own empty
library, catalog links, preferences, listening history, and download folder. Adding or removing
a bookmark does not copy, move, or delete the original media file. If two people choose the same
file on disk, both can still play it.

Sillypee keeps one active player. Switching stops the current player and replaces the visible
library, results, source, and settings. OpenSubsonic sign-in details are kept separately in memory
for the current app run. They are not written to disk. A local playback API started at launch is
closed when switching profiles; to enable it for a different profile, select that profile and
restart Sillypee with the API enabled.

Profiles are not an OS permission boundary. Anyone using the same OS account can switch local
profiles. Use separate OS accounts if devices or files must be private from other people.

### Spotify sign-in

Connect Spotify separately under each profile. Use the intended account on Spotify's own browser
page. If the browser is already signed into someone else's account, switch accounts there before
approving. Sillypee does not collect Spotify passwords. Only the selected profile's Spotify connection
runs, but its saved session is kept when you switch. **Sign out of Spotify** applies to that
profile. OAuth registration and account-plan limits still apply. See [Spotify’s redirect URI
rules](https://developer.spotify.com/personal/documentation/web-api/concepts/redirect_uri).

## Search the whole app

Home, Library, Catalog, Search, Profile, and Settings are in the top bar. In smaller windows,
navigation buttons use icons; hovering or focusing a button reveals its name. Press **Ctrl/⌘ + K**
to focus search. Enter a recording, album,
or artist; Sillypee can search saved local filenames and the catalog without a Spotify account.
From a catalog artist or album search result, open its recordings. For a signed-in profile,
Spotify results include a **View tracks** action for artists. **Search server** hands the query to
the profile's own OpenSubsonic connection. Sillypee does not send local filenames or listening history
to these services, only the search text you choose to submit.

## Preferences by profile

| Area | What it changes |
| --- | --- |
| Display | English or Spanish for navigation, profiles, search, and Settings; cover shelf or list for playlists; 85–130% interface zoom; reduced artwork motion. Imported titles and credits are not translated. |
| Playback | Local library autoplay, initial local shuffle, local track transitions (Standard, Gapless, or adjustable Crossfade), tagged FLAC volume normalization, live Flat/Warm/Bright/Vocal EQ, and optional FLAC bypass of Sillypee's EQ. The bypass does not promise that your OS or output device is bit-perfect. |
| Spotify quality | 96/160/320 kbps presets for the next native Premium player startup. Auto uses the default, not an adaptive stream. Sillypee does not offer Spotify Lossless, Spotify Canvas, or video playback. |
| Privacy & storage | The current profile's library/download usage, private listening controls, and portable profile cards. |
| Connection | A direct connection by default, or an explicitly configured HTTPS proxy origin for your OpenSubsonic HTTPS source. No proxy credentials are stored; reconnect after changing it. Loopback HTTP test sources stay direct. |
| Startup & window | Start on Home, Local audio, or Catalog, and select a compact, standard, or wide window for the next launch. The OS can clamp window size. |

## Browse Your Library and tune transitions

Toggle **Your Library** from the top bar or with **Ctrl/⌘ + Shift + L**. On wide windows it is
docked on the left and stays open while browsing. Your profile remembers whether you hid it.
On narrow windows it becomes an overlay to leave room for the page. Press **Esc**, use the close
button, or pick a destination to dismiss the narrow overlay. The library contains Files, Music
sources, and, when connected to Spotify, Liked Songs and Queue.

**Your Library** has Playlist and Artist filters, search within the list, Recents and A–Z sorting,
and per-profile pins. Open a row, use the play action on supported covers, or use the row’s actions
menu to pin and unpin. The expand control gives the rail more room when the window can fit it.
**Create** opens Sillypee’s portable playlist list; it does not create a playlist on Spotify. Catalog
artists and individually pinned Spotify artist bookmarks are distinct from followed artists.

Open **Settings → Playback → Track transitions**:

- **Standard** plays each track separately. Autoplay still advances when enabled.
- **Gapless** joins ready, compatible local FLAC tracks without inserting silence or mixing the recordings. It does not remove silence already present in a recording. Start the local queue with Gapless selected for the first join. Incompatible or unready files use ordinary playback instead. The first pass requires matching sample rate and channel count (mono or stereo, up to 192 kHz), a known FLAC frame count, and no more than 48 MiB of decoded audio per track.
- **Crossfade** blends consecutive local tracks over 1–12 seconds, with shorter overlaps for short tracks. Changing modes keeps your last fade length. Existing profiles with a nonzero fade remain on Crossfade until changed.

These options do not blend or stitch Spotify or individual OpenSubsonic streams. Unreadable local bookmarks are skipped in queue order; no genre weighting is used.

## Match track loudness without changing the files

In **Settings → Playback → Volume normalization**, pick **Off** (the default), **Track** for mixed playlists, or **Album** to use the album’s shared gain and peak when available. A file without usable album gain can use its Track tags instead. The setting is saved per profile and takes effect on the next track rather than restarting the current one.

Sillypee reads existing ReplayGain tags in local FLAC files without analyzing audio or writing back to them. If there is no usable gain, playback stays unchanged. Boosts are capped at +12 dB and may be limited further by the matching peak tag. A missing or invalid peak does not permit a boost. This is not a true-peak limiter and does not guarantee that EQ or your operating system cannot clip later. MP3, Spotify and server playback are unaffected. An authorized file explicitly added to and played from the local library is treated as an on-device file.

## Save a moment in local playback

For a seekable on-device MP3 or FLAC, select **Bookmark here** in the player. A small timeline
notch marks the saved position. **Saved moments** lists those timestamps in order; select one
to jump, or use the row menu to rename or remove it. If playback was paused, the jump keeps it
paused. Seek placement depends on the file’s decoder; the displayed timestamp is not a
guarantee of frame-perfect output.

These bookmarks belong to the current profile and exact local recording. Reopen the same file
to access its markers again. Another copy with the same visible title, or a changed file at
the old path, does not automatically inherit them. No changes are made to your audio file.
The first pass does not sync between devices or bookmark Spotify or home-server streams.

## Pause playback with the sleep timer

For on-device MP3 and FLAC, open the moon control in Orbit (expand the player if you’re on a
narrow screen). Choose 15, 30, 45 or 60 minutes, or **End of this track**. The countdown pauses
playback without sounding an alarm. **End of this track** finishes the current item without
letting Repeat, Gapless or Crossfade start the next one. Manually skipping cancels the
end-of-track choice. For a timed countdown, ordinary queue advancement does not reset it.

Open the same control to check or cancel a timer; cancelling doesn’t change playback. Stop,
opening another file or collection, leaving the on-device source, switching profiles, and
quitting the app clear the timer. Timers are not saved across launches or applied to server or
Spotify playback. The shared audio worker owns the deadline; there is no extra alarm or wake
lock. Android uses a suspend-aware clock, but screen-off behavior still needs a device test.

## Change the speed of a local track

Open the **1×** control in Orbit (expand the player if the screen is narrow). Choose 0.75×,
1×, 1.25×, 1.5×, 1.75×, or 2×. The first release supports on-device mono and stereo MP3/FLAC
(8–96 kHz) with a known duration and a valid local file identity. The audio is time-stretched
rather than sped up by changing pitch. Selecting a speed leaves a paused
track paused. The timeline, seeks, and bookmarks still refer to the original time in the file;
the sleep timer’s minute choices still use real elapsed time.

The speed applies only to the current item. The next item opens at 1×, and a new session or
profile never inherits a previous speed. While a different speed is active, transitions use
Standard instead of Gapless or Crossfade; this does not modify your saved preferences.
At 1× the speed processor is bypassed. You can switch back to 1× without changing the saved
transition setting. A nondefault speed processes the audio and is not bit-perfect output.
Spotify and server playback are not affected.

## Let someone view your profile

In **Profile**, type a public alias, opt into sharing top tracks or artists if you want, and
preview the card before saving it to a new JSON file. Each category and play counts are off by
default. Send the file yourself to whoever should see it; they can open it in Sillypee. The file
does not contain your Spotify account, current playback, local paths, private settings, or audio.
This is not a hosted people directory or a live presence feed.

### Track controls

In Music sources, the left sleeve plays or pauses the current server track. The arrow-in-tray
saves the MP3/FLAC returned by the server to this device. If the server transcodes downloads,
that is not necessarily the original file. The highlighted row and the source playback strip
reflect the active track, not merely the last search result selected. The artwork used for a
server row is a Sillypee illustration unless the applicable view has an actual locally available cover.

Playlist tracks carry their numbers beside the cover action, and the playlist header has its
own whole-playlist action. Spotify browsing without an eligible in-app player uses the official
Web Player action. A metadata-only catalog track offers details and source search; it only gets
a play action once it is explicitly linked to a local file.

On hover-capable devices, hover a track row or Tab to its controls to reveal the cover action
and, for Music sources, the download shortcut. The cover itself stays visible, as do the
active local/server track's play or pause control, the playlist header action, and the row
ellipsis. On touch or other devices without hover, the shortcuts are visible without hovering.

Right-click a supported music row, hold it, or use the ellipsis to reveal its available actions.
Escape closes the open row menu.
