# Sillypee native visual QA

Before shipping a user-facing change, review it through the real player UI. Capture the interaction while the pointer is over the control, then move off it, Tab to it, and check how the same action is reached in a narrow touch layout. Keep the feature open while resizing through its layout switch in both directions; separate launch screenshots do not reveal a stale backdrop, focus target or clipped editor.

Use synthetic music and isolated profile data. The Rune realtime inspector lets us move the pointer and resize the same native Linux runtime when a display server is unavailable. This is browser-independent Linux evidence, **not** a compositor or physical Android test. Read the actual resulting viewport rather than assuming a resize request took effect.

## Minimum sweep for changed and adjacent features

| Surface | Interactions to verify |
| --- | --- |
| Home-server playback and seek | Ready, paused, pending and recoverable failure. Hover and focus the source-row actions. Check that a pending row cannot suggest starting it again, and that Last played, Target, Cancel/Stop and the timeline remain in the player at tight widths. |
| Local playlist, Shuffle and Queue | One-tap shuffle starts playback; the normal toggle preserves the current track. Keep Queue open while crossing its dock threshold at both zoom levels. Make sure underlying content keeps a usable width; in the sheet, Escape, Tab, scroll, and close must not operate controls behind it. |
| Gapless / Crossfade / Volume normalization | Open Playback settings, switch modes, and reach the Crossfade slider by scroll and keyboard. Resize with a nondefault choice active. Check that focus remains visible, all controls fit horizontally, and existing settings do not change from resizing. |
| Playback bookmarks | Save directly, resize while Saved moments or its editor is open, and use Rename and Remove with a long label and a long list. Focus must stay visible; Escape dismisses only the topmost UI state. A timeline notch must not catch a seek drag. |
| Sleep timer | Open, arm, cancel and expire silently. Resize while the panel is open; the timer trigger and presets must stay reachable, the active countdown must stay readable, and Escape must close UI without canceling playback or the timer. |
| Playback speed | Keep the selector open going from desktop to the narrow layout. Check all rates, the selected rate, the lower edge of keyboard focus and dismissal restoring the rate button. Select a rate while paused; it must not appear to resume. On the next track the control returns to 1×. |

Cover normal and short desktop windows, 390×844 and 320×568 reference widths, and 100%/130% app zoom where the UI supports it. Test around the actual effective-width thresholds rather than assuming scaled window dimensions. Reuse the [native audio fixtures](../qa/streaming/README.md) when playback state drives the visual feedback. Keep the exact build, viewport, zoom, and input used with any before/after captures.

For a signed Android release, separately verify real touch, Android Back, screen reader focus, and the keyboard/safe inset with Rename open on a device. Record untested combinations rather than treating one resize sweep as proof of no defects.

## First six-feature sweep

The F1–F6 sweep fixed stream-player overflow and misleading pending Play icons; queue docking
that squeezed content and sheet focus that fell behind the overlay; offscreen bookmark actions,
clipped rings and exit ghosts; and clipped Playback settings controls at phone width and 130%
zoom. The ReplayGain and track-transition settings themselves continued to work. The final
Linux executable SHA-256 was `db5d6ae2c23a951d03d761b4911f59a1b38eb7265c8cc1b66c082875f637807e`;
the final default Rust test suite passed 159 tests (21 optional tests ignored).

- **F1/F2:** The integrated preview build `0a6fb3a02481f29d9fb5cba9e9f719cff47aadaa8ca193cde8c63c6fc9d28095` exercised the same active FLAC stream at 1140×760, 740×550, 390×844 and 320×568, including focus, pending seek, failed seek and scroll-end. Subsequent changes did not modify this surface. At 320px Cancel/Stop, the elapsed time, the seek target and the full timeline remained inside the card.
- **F3:** Verified dock-to-sheet and sheet-to-dock around 719/720 logical-width breakpoints with the Library out of the way. Tab stayed inside the modal. On the final build, Escape revealed and refocused the original Local Queue action at 320×400 and 320×568, at 100% and 130% zoom; a real pointer click reopened it. The dock makes this decision from the width left after the Library, not just the window width.
- **F4/F5 and adjacent Playback settings:** An actual Linux X11 window, with no window manager, was resized live through 1140×760, 740×550, 390×844, and 320×568. Pointer hover, scroll, radio Space, slider drag and arrow keys were exercised. On the final build at 320×568/130%, all four bitrate choices fit, mouse and Space saved 320 kbps, and both vertical sides of the focused Crossfade ring were visible.
- **F6:** On the integrated build (bookmark source unchanged afterward), actual native window resizing and pointer/keyboard checks passed at 390×844 and 740×550 (100%), and 320×568 and 740×550 (130%). Rename remained active through 559/560/1039/1040 width changes and through a reduced-height 320×330 simulation. Escape restored the visible overflow control for the last of twelve moments; Cancel preserved the marker and Confirm removed it. The decorative notch did not intercept a physical slider drag.

The bookmark regression script uses the running native player and isolated fixtures:

```sh
python3 qa/streaming/bookmark-visual-acceptance.py \
  --app target/debug/spotify-rune --size 390x844 --strict --breakpoints --outside-tap
python3 qa/streaming/bookmark-visual-acceptance.py \
  --app target/debug/spotify-rune --size 320x568 --zoom 130 --strict --occluded-size 320x330 --outside-tap
```

A reduced-height simulation checks whether controls remain reachable; it is not a test of the
Android system keyboard. Normal desktop window managers may enforce minimum dimensions unlike
the X11 harness. We did not claim a handset test, full accessibility conformance, or a performance
benchmark from this sweep.

The sleep-timer panel passed on one running native window as it resized through 1140×760,
740×550, 390×844 and 320×568 at 100% and 130% zoom. Enter opens the focused control; Escape
and a click outside dismiss the panel and restore focus. At 320×568 and 130%, the full
heading and timer options fit, and Queue and Bookmarks still open after dismissal. This is
desktop resize evidence, not an Android device test.

The playback-speed selector retained its focused preset through a live desktop-to-phone resize
at 100% and 130% zoom; the final 320×568 capture shows an unclipped focus ring and all six options.
Enter, Escape and outside tap were exercised. Queue, Bookmarks and the Sleep timer opened
after dismissal, and selecting a rate left the current track paused.
