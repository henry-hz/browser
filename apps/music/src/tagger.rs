//! Writes the library's metadata into the downloaded file, so tags come from
//! your library rather than from the YouTube upload. Cover art is preserved.

use std::path::Path;

use anyhow::{Context, Result};
use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::Tag;
use lofty::tag::items::Timestamp;

use crate::track::Track;

pub fn apply(path: &Path, track: &Track) -> Result<()> {
    let mut file = lofty::read_from_path(path)
        .with_context(|| format!("reading tags of {}", path.display()))?;

    if file.primary_tag().is_none() {
        let tag_type = file.primary_tag_type();
        file.insert_tag(Tag::new(tag_type));
    }
    let tag = file
        .primary_tag_mut()
        .context("file format does not support tags")?;

    tag.set_title(track.title.clone());
    tag.set_artist(track.artist().to_owned());
    if let Some(album) = &track.album {
        tag.set_album(album.clone());
    }
    if let Some(album_artist) = &track.album_artist {
        tag.insert_text(ItemKey::AlbumArtist, album_artist.clone());
    }
    if let Some(genre) = &track.genre {
        tag.set_genre(genre.clone());
    }
    if let Some(n) = track.track_number {
        tag.set_track(n);
    }
    if let Some(n) = track.track_count {
        tag.set_track_total(n);
    }
    if let Some(n) = track.disc_number {
        tag.set_disk(n);
    }
    if let Some(n) = track.disc_count {
        tag.set_disk_total(n);
    }
    if let Some(year) = track.year {
        tag.set_date(Timestamp {
            year,
            ..Timestamp::default()
        });
    }

    file.save_to_path(path, WriteOptions::default())
        .with_context(|| format!("writing tags to {}", path.display()))
}
