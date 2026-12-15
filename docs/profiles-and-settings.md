# Profiles, search, and settings

## Switch listeners

Open **Profile** from the top bar, name a new profile, and select it when you want to listen.
The default profile keeps the original Stillwave data. Other profiles start with their own empty
library, catalog links, preferences, listening history, and download folder. Adding or removing
a bookmark does not copy, move, or delete the original media file. If two people choose the same
file on disk, both can still play it.

Stillwave keeps one active player. Switching stops the current player and replaces the visible
library, results, source, and settings. OpenSubsonic sign-in details are kept separately in memory
for the current app run. They are not written to disk. A local playback API started at launch is
closed when switching profiles; to enable it for a different profile, select that profile and
restart Stillwave with the API enabled.

Profiles are not an OS permission boundary. Anyone using the same OS account can switch local
profiles. Use separate OS accounts if devices or files must be private from other people.

### Spotify sign-in

Connect Spotify separately under each profile. Use the intended account on Spotify's own browser
page. If the browser is already signed into someone else's account, switch accounts there before
approving. Stillwave does not collect Spotify passwords. Only the selected profile's Spotify connection
runs, but its saved session is kept when you switch. **Sign out of Spotify** applies to that
profile. OAuth registration and account-plan limits still apply. See [Spotify’s redirect URI
rules](https://developer.spotify.com/personal/documentation/web-api/concepts/redirect_uri).

## Search the whole app

Home, Library, Catalog, Search, Profile, and Settings are in the top bar. In smaller windows,
navigation buttons use icons; hovering or focusing a button reveals its name. Press **Ctrl/⌘ + K**
to focus search. Enter a recording, album,
or artist; Stillwave can search saved local filenames and the catalog without a Spotify account.
From a catalog artist or album search result, open its recordings. For a signed-in profile,
Spotify results include a **View tracks** action for artists. **Search server** hands the query to
the profile's own OpenSubsonic connection. Stillwave does not send local filenames or listening history
to these services, only the search text you choose to submit.

## Preferences by profile

| Area | What it changes |
| --- | --- |
| Display | English or Spanish for navigation, profiles, search, and Settings; cover shelf or list for playlists; 85–130% interface zoom; reduced artwork motion. Imported titles and credits are not translated. |
| Playback | Local library autoplay, initial local shuffle, adjustable local crossfade, live Flat/Warm/Bright/Vocal EQ, and optional FLAC bypass of Stillwave's EQ. The bypass does not promise that your OS or output device is bit-perfect. |
| Spotify quality | 96/160/320 kbps presets for the next native Premium player startup. Auto uses the default, not an adaptive stream. Stillwave does not offer Spotify Lossless, Spotify Canvas, or video playback. |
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
**Create** opens Stillwave’s portable playlist list; it does not create a playlist on Spotify. Catalog
artists and individually pinned Spotify artist bookmarks are distinct from followed artists.

Set **Settings → Playback → Crossfade** from **Off** to **12 seconds**. Five seconds is a useful
starting point. This blends consecutive files in Stillwave’s saved local library, including when shuffled.
For very short tracks Stillwave uses a shorter overlap. With Crossfade off, normal autoplay still advances
when enabled. Unreadable bookmarks are skipped in queue order; no genre weighting is used. Repeat One
restarts the same track without blending it with itself. Spotify and individual OpenSubsonic streams
are not crossfaded.

## Let someone view your profile

In **Profile**, type a public alias, opt into sharing top tracks or artists if you want, and
preview the card before saving it to a new JSON file. Each category and play counts are off by
default. Send the file yourself to whoever should see it; they can open it in Stillwave. The file
does not contain your Spotify account, current playback, local paths, private settings, or audio.
This is not a hosted people directory or a live presence feed.

### Track controls

In Music sources, the left sleeve plays or pauses the current server track. The arrow-in-tray
saves the MP3/FLAC returned by the server to this device. If the server transcodes downloads,
that is not necessarily the original file. The highlighted row and the source playback strip
reflect the active track, not merely the last search result selected. The artwork used for a
server row is a Stillwave illustration unless the applicable view has an actual locally available cover.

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
