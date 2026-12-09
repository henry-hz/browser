//! File names: every path segment is an ASCII, lower-case kebab-case slug,
//! `album-artist/album/nn-title`.
//!
//! Hebrew is written without vowels, so letter-by-letter transliteration is
//! unreadable ("לכה דודי" → "lkh dvdy"). Names found in the transliterations file
//! use its hand-written spelling ("Lecha Dodi"); everything else goes through
//! `deunicode` (Cyrillic, Greek, accents, and Hebrew not in the file).

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::track::Track;

const UNKNOWN_ALBUM: &str = "Unknown Album";
const COMPILATIONS: &str = "Compilations";
/// Slug for a segment with no letters or digits at all (e.g. a title of "????").
const EMPTY_SLUG: &str = "unknown";
/// Keeps every path segment well below common filesystem limits (255 bytes).
const MAX_SEGMENT_LEN: usize = 120;

#[derive(Debug, Default)]
pub struct Naming {
    /// Original name → Latin spelling.
    transliterations: HashMap<String, String>,
}

impl Naming {
    /// Reads `original<TAB>latin` lines (`#` comments and blank lines ignored).
    /// A missing file just means there are no hand-written spellings.
    pub fn load(path: &Path) -> Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).with_context(|| format!("in {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let mut transliterations = HashMap::new();
        for (n, line) in text.lines().enumerate() {
            if line.trim().is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((original, latin)) = line.split_once('\t') else {
                bail!("line {}: expected `original<TAB>latin`", n + 1);
            };
            let (original, latin) = (original.trim(), latin.trim());
            if original.is_empty() || latin.is_empty() {
                bail!("line {}: empty name", n + 1);
            }
            transliterations.insert(original.to_owned(), latin.to_owned());
        }
        Ok(Self { transliterations })
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.transliterations.len()
    }

    /// `album-artist/album/[disc-]nn-title`, without extension.
    pub fn path_stem(&self, track: &Track) -> String {
        let folder_artist = match (&track.album_artist, track.compilation) {
            (Some(album_artist), _) => album_artist.as_str(),
            (None, true) => COMPILATIONS,
            (None, false) => track.artist(),
        };
        let album = track.album.as_deref().unwrap_or(UNKNOWN_ALBUM);
        let number = match (track.track_number, track.disc_number, track.disc_count) {
            (Some(n), Some(disc), Some(discs)) if discs > 1 => format!("{disc}-{n:02} "),
            (Some(n), _, _) => format!("{n:02} "),
            _ => String::new(),
        };

        format!(
            "{}/{}/{}",
            slug(self.latin(folder_artist)),
            slug(self.latin(album)),
            slug(&format!("{number}{}", self.latin(&track.title))),
        )
    }

    fn latin<'a>(&'a self, name: &'a str) -> &'a str {
        self.transliterations
            .get(name.trim())
            .map_or(name, String::as_str)
    }
}

/// ASCII lower-case kebab-case: non-Latin text is transliterated, accents dropped,
/// apostrophes removed, any other run of non-alphanumerics becomes one `-`.
///
/// `"AC/DC: Live [1992]"` → `"ac-dc-live-1992"`, `"I've Made"` → `"ive-made"`,
/// `"Café"` → `"cafe"`, `"2 сердечка"` → `"2-serdechka"`.
pub fn slug(raw: &str) -> String {
    let ascii = deunicode::deunicode_with_tofu(raw, " ");
    let mut out = String::with_capacity(ascii.len());
    let mut in_word = false;

    for c in ascii.chars() {
        if c.is_ascii_alphanumeric() {
            if !in_word && !out.is_empty() {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            in_word = true;
        } else if c != '\'' && c != '`' {
            in_word = false;
        }
    }

    out.truncate(MAX_SEGMENT_LEN); // ASCII only, so any byte index is a char boundary
    match out.trim_end_matches('-') {
        "" => EMPTY_SLUG.to_owned(),
        slug => slug.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn track() -> Track {
        Track {
            id: 1,
            title: "Variations in G Minor".into(),
            artist: Some("Avishai Cohen".into()),
            album_artist: Some("Avishai Cohen".into()),
            album: Some("Gently Disturbed".into()),
            genre: Some("Jazz".into()),
            duration: Some(Duration::from_millis(333_133)),
            track_number: Some(9),
            track_count: Some(11),
            disc_number: Some(1),
            disc_count: Some(1),
            year: Some(2008),
            compilation: false,
            path_stem: String::new(),
        }
    }

    fn hebrew_track() -> Track {
        Track {
            title: "לכה דודי".into(),
            artist: Some("Aaron Razel".into()),
            album_artist: None,
            album: Some("להיות מחובר".into()),
            track_number: Some(4),
            ..track()
        }
    }

    const TABLE: &str = "# original\tlatin\n\nלכה דודי\tLecha Dodi\nלהיות מחובר\tLihyot Mechubar\n";

    #[test]
    fn path_stem_uses_album_layout() {
        assert_eq!(
            Naming::default().path_stem(&track()),
            "avishai-cohen/gently-disturbed/09-variations-in-g-minor"
        );
    }

    #[test]
    fn path_stem_prefixes_disc_for_multi_disc_albums() {
        let t = Track {
            disc_number: Some(2),
            disc_count: Some(2),
            ..track()
        };
        assert!(
            Naming::default()
                .path_stem(&t)
                .ends_with("/2-09-variations-in-g-minor")
        );
    }

    #[test]
    fn path_stem_falls_back_for_missing_metadata() {
        let t = Track {
            artist: None,
            album_artist: None,
            album: None,
            track_number: None,
            ..track()
        };
        assert_eq!(
            Naming::default().path_stem(&t),
            "unknown-artist/unknown-album/variations-in-g-minor"
        );
        let compilation = Track {
            album_artist: None,
            compilation: true,
            ..track()
        };
        assert!(
            Naming::default()
                .path_stem(&compilation)
                .starts_with("compilations/")
        );
    }

    #[test]
    fn path_stem_uses_hand_written_transliterations() {
        let naming = Naming::parse(TABLE).unwrap();
        assert_eq!(naming.len(), 2);
        assert_eq!(
            naming.path_stem(&hebrew_track()),
            "aaron-razel/lihyot-mechubar/04-lecha-dodi"
        );
    }

    #[test]
    fn path_stem_is_ascii_even_without_transliteration() {
        let stem = Naming::default().path_stem(&hebrew_track());
        assert!(stem.is_ascii(), "{stem}");
        assert!(stem.starts_with("aaron-razel/"));
    }

    #[test]
    fn parse_rejects_malformed_lines() {
        assert!(Naming::parse("no tab here").is_err());
        assert!(Naming::parse("name\t   ").is_err());
    }

    #[test]
    fn slug_is_ascii_lower_kebab_case() {
        assert_eq!(slug("AC/DC: Live [1992]?"), "ac-dc-live-1992");
        assert_eq!(slug("Mood (feat. iann dior)"), "mood-feat-iann-dior");
        assert_eq!(slug("09 Wounds I've Made"), "09-wounds-ive-made");
        assert_eq!(slug("Don’t Stop"), "dont-stop");
        assert_eq!(slug("rock 'n' roll"), "rock-n-roll");
        assert_eq!(slug("  --THE DARK.FM--  "), "the-dark-fm");
    }

    #[test]
    fn slug_transliterates_other_scripts() {
        assert_eq!(slug("Café Del Mar — Ñoño"), "cafe-del-mar-nono");
        assert_eq!(slug("2 Сердечка - Single"), "2-serdechka-single");
        assert!(slug("שירים לטיול").is_ascii());
    }

    #[test]
    fn slug_falls_back_and_bounds_length() {
        assert_eq!(slug("????"), "unknown");
        assert_eq!(slug(""), "unknown");
        assert_eq!(slug(&"é".repeat(500)), "e".repeat(MAX_SEGMENT_LEN));
        let long = format!("{} b", "a".repeat(MAX_SEGMENT_LEN - 1));
        assert!(!slug(&long).ends_with('-'));
    }
}
