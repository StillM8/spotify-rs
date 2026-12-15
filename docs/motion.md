# Motion in Stillwave

D3 Motion Pro is the design reference for the shared UI, not a browser runtime dependency. Rust uses Rune's retargetable native springs. The shared `motion.rs` is the source of truth for physical feedback, panel timing, neutral paint fades, and concentric radii. Keep Rune's peach accent and preserve actual artwork colors; settings stay readable rather than picking up artwork tints.

- Navigation, Library, settings, profile, catalog, and search share page and control motion. Keep the scroll root independent of page entrances so old content cannot steal scroll or focus.
- Cover and row actions reveal without moving titles or hit targets. Touch keeps those actions visible, and keyboard focus can reveal them. Context menus use a small entrance rather than scaling the entire list.
- Orbit resizes on a soft spring. Its play/pause and disclosure icons crossfade inside fixed hit targets. Time readouts reserve width and use tabular digits. Sliders follow touch directly; keyboard steps on the settings slider settle.
- Animate the state change, not the whole list. Use paint-only fades for color and opacity; use bounce for small transforms that don't affect layout. Preserve the system Reduce Motion preference (or turn motion off via Animated artwork).
- Export hooks and browser-only magnetic/cursor effects aren't part of the native app.

Acceptance: test rapid press/reversal, keyboard access, touch without hover, reduced motion, and layouts at small phone width and desktop width. Test the Android shell separately before claiming hardware or frame-rate performance.
