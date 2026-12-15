# How Stillwave counts plays and suggests recordings

Listening history is local and opt-in. Stillwave keeps only aggregate qualified-play totals, display
names (title and artist), opaque recording IDs and the order in which totals last changed.
It doesn't store your audio, file paths, passwords, tokens, or a timestamped playback timeline in
this history. It doesn't send listening totals to any catalog, recommendation service, or shared
playlist. Clear history from Stillwave to delete the index without touching your music.

## What counts as a play

Stillwave counts a track run once when it observes approximately 30 seconds of active playback, or
half the duration of a track shorter than a minute. When duration is unknown, the threshold is
30 seconds. It approximates time heard by comparing position and elapsed wall time while both
samples report that playback is active. Paused time, implausible position jumps, and observation
gaps longer than three seconds add no time. Slow or sparse updates may undercount. This measures
Stillwave's playback state, not whether the speakers were audible or whether a third-party app played
something outside Stillwave.

Resuming a paused track keeps the current run. A new recording, explicit restart, or detected
natural end-to-start repeat starts a new run. Seeking doesn't itself add a play. The engine limits
stored totals to 2,000 recordings, dropping the least-played and oldest-updated totals first if
that limit is reached. Most-played entries are ordered by total, breaking ties by latest
qualified play.

## What drives recommendations

Stillwave prioritizes unplayed catalog recordings from artists in your local history. It ranks those
artists by the number of qualified plays and uses a stable alphabetical tie-break. Then it suggests
other unplayed catalog entries, and fills any remaining spots from your listening history.
Without history, results are unpersonalized catalog suggestions. Reasons are shown beside the
recommendations. Exact recording identity comes from the catalog/source mapping; two unrelated
recordings with the same title aren't combined on title alone. A recommendation is a metadata
reference: whether you can play it depends on your linked source.
