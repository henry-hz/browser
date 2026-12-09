//! Reads an Apple Music / iTunes `Library.xml` export (File → Library → Export Library…).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::naming::Naming;
use crate::track::Track;

pub struct Library {
    /// Songs only, ordered by artist / album / disc / track.
    tracks: Vec<Track>,
    playlists: Vec<Playlist>,
}

pub struct Playlist {
    pub name: String,
    pub track_ids: Vec<u64>,
}

impl Library {
    pub fn load(path: &Path, naming: &Naming) -> Result<Self> {
        let raw: RawLibrary = plist::from_file(path)
            .with_context(|| format!("reading library {}", path.display()))?;
        Ok(Self::from_raw(raw, naming))
    }

    fn from_raw(raw: RawLibrary, naming: &Naming) -> Self {
        let mut tracks: Vec<Track> = raw
            .tracks
            .into_values()
            .filter(RawTrack::is_song)
            .filter_map(RawTrack::into_track)
            .map(|mut track| {
                track.path_stem = naming.path_stem(&track);
                track
            })
            .collect();
        tracks.sort_by(|a, b| {
            (&a.path_stem, a.disc_number, a.track_number, a.id).cmp(&(
                &b.path_stem,
                b.disc_number,
                b.track_number,
                b.id,
            ))
        });

        let playlists = raw
            .playlists
            .into_iter()
            .map(|p| Playlist {
                name: p.name,
                track_ids: p.items.into_iter().map(|i| i.track_id).collect(),
            })
            .collect();

        Self { tracks, playlists }
    }

    pub fn playlists(&self) -> &[Playlist] {
        &self.playlists
    }

    /// Tracks to process: the whole library or one playlist (in playlist order),
    /// without duplicates that would land on the same file, capped by `limit`.
    pub fn select(&self, playlist: Option<&str>, limit: Option<usize>) -> Result<Vec<Track>> {
        let candidates: Vec<&Track> = match playlist {
            None => self.tracks.iter().collect(),
            Some(name) => {
                let Some(playlist) = self.playlists.iter().find(|p| p.name.trim() == name.trim())
                else {
                    bail!("playlist {name:?} not found (run `musicsync playlists`)");
                };
                let by_id: HashMap<u64, &Track> = self.tracks.iter().map(|t| (t.id, t)).collect();
                playlist
                    .track_ids
                    .iter()
                    .filter_map(|id| by_id.get(id).copied())
                    .collect()
            }
        };

        let mut seen = HashSet::new();
        Ok(candidates
            .into_iter()
            .filter(|t| seen.insert(t.path_stem.as_str()))
            .take(limit.unwrap_or(usize::MAX))
            .cloned()
            .collect())
    }
}

#[derive(Deserialize)]
struct RawLibrary {
    #[serde(rename = "Tracks")]
    tracks: HashMap<String, RawTrack>,
    #[serde(rename = "Playlists", default)]
    playlists: Vec<RawPlaylist>,
}

#[derive(Deserialize)]
struct RawPlaylist {
    #[serde(rename = "Name")]
    name: String,
    #[serde(rename = "Playlist Items", default)]
    items: Vec<RawPlaylistItem>,
}

#[derive(Deserialize)]
struct RawPlaylistItem {
    #[serde(rename = "Track ID")]
    track_id: u64,
}

#[derive(Deserialize)]
struct RawTrack {
    #[serde(rename = "Track ID")]
    id: u64,
    #[serde(rename = "Name")]
    name: Option<String>,
    #[serde(rename = "Artist")]
    artist: Option<String>,
    #[serde(rename = "Album Artist")]
    album_artist: Option<String>,
    #[serde(rename = "Album")]
    album: Option<String>,
    #[serde(rename = "Genre")]
    genre: Option<String>,
    #[serde(rename = "Kind")]
    kind: Option<String>,
    #[serde(rename = "Total Time")]
    total_time_ms: Option<u64>,
    #[serde(rename = "Track Number")]
    track_number: Option<u32>,
    #[serde(rename = "Track Count")]
    track_count: Option<u32>,
    #[serde(rename = "Disc Number")]
    disc_number: Option<u32>,
    #[serde(rename = "Disc Count")]
    disc_count: Option<u32>,
    #[serde(rename = "Year")]
    year: Option<u16>,
    #[serde(rename = "Compilation", default)]
    compilation: bool,
    #[serde(rename = "Podcast", default)]
    podcast: bool,
    #[serde(rename = "Movie", default)]
    movie: bool,
    #[serde(rename = "TV Show", default)]
    tv_show: bool,
    #[serde(rename = "Has Video", default)]
    has_video: bool,
    #[serde(rename = "Music Video", default)]
    music_video: bool,
}

impl RawTrack {
    /// Excludes podcasts, videos and internet radio streams.
    fn is_song(&self) -> bool {
        let video =
            self.podcast || self.movie || self.tv_show || self.has_video || self.music_video;
        let stream = self.kind.as_deref().is_some_and(|k| k.contains("HLS"));
        !video && !stream
    }

    fn into_track(self) -> Option<Track> {
        let title = non_empty(self.name)?;
        Some(Track {
            id: self.id,
            title,
            artist: non_empty(self.artist),
            album_artist: non_empty(self.album_artist),
            album: non_empty(self.album),
            genre: non_empty(self.genre),
            duration: self.total_time_ms.map(Duration::from_millis),
            track_number: self.track_number.filter(|&n| n > 0),
            track_count: self.track_count.filter(|&n| n > 0),
            disc_number: self.disc_number.filter(|&n| n > 0),
            disc_count: self.disc_count.filter(|&n| n > 0),
            year: self.year.filter(|&y| y > 0),
            compilation: self.compilation,
            path_stem: String::new(),
        })
    }
}

fn non_empty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple Computer//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Tracks</key>
  <dict>
    <key>1</key>
    <dict>
      <key>Track ID</key><integer>1</integer>
      <key>Name</key><string>Second Song</string>
      <key>Artist</key><string>Band</string>
      <key>Album</key><string>Record</string>
      <key>Track Number</key><integer>2</integer>
      <key>Total Time</key><integer>200500</integer>
      <key>Year</key><integer>1999</integer>
    </dict>
    <key>2</key>
    <dict>
      <key>Track ID</key><integer>2</integer>
      <key>Name</key><string>First Song</string>
      <key>Artist</key><string>Band</string>
      <key>Album</key><string>Record</string>
      <key>Track Number</key><integer>1</integer>
    </dict>
    <key>3</key>
    <dict>
      <key>Track ID</key><integer>3</integer>
      <key>Name</key><string>A Clip</string>
      <key>Has Video</key><true/>
    </dict>
    <key>4</key>
    <dict>
      <key>Track ID</key><integer>4</integer>
      <key>Name</key><string>Radio</string>
      <key>Kind</key><string>HLS media</string>
    </dict>
    <key>5</key>
    <dict>
      <key>Track ID</key><integer>5</integer>
      <key>Name</key><string>First Song</string>
      <key>Artist</key><string>Band</string>
      <key>Album</key><string>Record</string>
      <key>Track Number</key><integer>1</integer>
    </dict>
  </dict>
  <key>Playlists</key>
  <array>
    <dict>
      <key>Name</key><string>Favourites</string>
      <key>Playlist Items</key>
      <array>
        <dict><key>Track ID</key><integer>1</integer></dict>
        <dict><key>Track ID</key><integer>3</integer></dict>
        <dict><key>Track ID</key><integer>2</integer></dict>
      </array>
    </dict>
    <dict><key>Name</key><string>Empty</string></dict>
  </array>
</dict>
</plist>"#;

    fn library() -> Library {
        Library::from_raw(
            plist::from_bytes(FIXTURE.as_bytes()).unwrap(),
            &Naming::default(),
        )
    }

    fn titles(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|t| t.title.as_str()).collect()
    }

    #[test]
    fn parses_songs_sorted_and_deduplicated() {
        let tracks = library().select(None, None).unwrap();
        assert_eq!(titles(&tracks), ["First Song", "Second Song"]);

        let second = &tracks[1];
        assert_eq!(second.duration, Some(Duration::from_millis(200_500)));
        assert_eq!(second.year, Some(1999));
    }

    #[test]
    fn selects_playlist_in_playlist_order_without_videos() {
        let tracks = library().select(Some("Favourites"), None).unwrap();
        assert_eq!(titles(&tracks), ["Second Song", "First Song"]);
    }

    #[test]
    fn applies_limit_and_reports_unknown_playlist() {
        let lib = library();
        assert_eq!(lib.select(None, Some(1)).unwrap().len(), 1);
        assert!(lib.select(Some("Nope"), None).is_err());
        assert_eq!(lib.playlists().len(), 2);
    }
}
