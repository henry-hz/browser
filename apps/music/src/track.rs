use std::time::Duration;

pub const UNKNOWN_ARTIST: &str = "Unknown Artist";

/// A song from the library: the metadata used to search, tag and name the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: u64,
    pub title: String,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub duration: Option<Duration>,
    pub track_number: Option<u32>,
    pub track_count: Option<u32>,
    pub disc_number: Option<u32>,
    pub disc_count: Option<u32>,
    pub year: Option<u16>,
    pub compilation: bool,
    /// Where the file lives, without extension: `album-artist/album/nn-title`.
    /// Set by the library from [`crate::naming::Naming`].
    pub path_stem: String,
}

impl Track {
    /// Performing artist, used for display and search.
    pub fn artist(&self) -> &str {
        self.artist
            .as_deref()
            .or(self.album_artist.as_deref())
            .unwrap_or(UNKNOWN_ARTIST)
    }

    /// Text sent to the search engine: "artist title".
    pub fn search_query(&self) -> String {
        match self.artist.as_deref().or(self.album_artist.as_deref()) {
            Some(artist) => format!("{artist} {}", self.title),
            None => self.title.clone(),
        }
    }
}

impl std::fmt::Display for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} — {}", self.artist(), self.title)
    }
}
