//! Plain data the UI renders. These are decoupled from rspotify's API types
//! so the UI never has to deal with lifetimes or API details.

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrackView {
    /// Full Spotify URI, e.g. `spotify:track:...`.
    pub uri: String,
    pub name: String,
    pub artists: String,
    pub album: String,
    pub duration_ms: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AlbumView {
    pub uri: String,
    pub name: String,
    pub artists: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistView {
    pub uri: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistView {
    pub id: String,
    pub uri: String,
    pub name: String,
    pub owner: String,
    pub track_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaybackView {
    pub is_playing: bool,
    pub track_name: String,
    pub artists: String,
    pub progress_ms: u32,
    pub duration_ms: u32,
    pub device_name: String,
    pub device_id: Option<String>,
    pub volume: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceView {
    pub id: Option<String>,
    pub name: String,
    pub is_active: bool,
    pub volume: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchResults {
    pub tracks: Vec<TrackView>,
    pub albums: Vec<AlbumView>,
    pub artists: Vec<ArtistView>,
}
