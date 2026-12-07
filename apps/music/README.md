# musicsync

Downloads the songs listed in an Apple Music library export (`Library.xml`) with
[yt-dlp](https://github.com/yt-dlp/yt-dlp), tags them with your library's metadata, and
uploads them to a Cloudflare R2 bucket, several tracks at a time.

## Setup

Requires Rust, [uv](https://docs.astral.sh/uv/) and ffmpeg (`brew install ffmpeg`).
yt-dlp and deno (which yt-dlp needs for YouTube) are installed by uv from `uv.lock`.

```bash
make setup                 # uv sync + cargo build --release
cp .env.example .env       # fill in the R2 credentials
```

Export the library from Music: **File → Library → Export Library…** and save it as `Library.xml`.

## Usage

```bash
make playlists                            # playlists and their sizes
make list PLAYLIST="Fresh Blood"          # what a sync would process
make download LIMIT=10                    # try it locally (./downloads), no upload
make sync                                 # everything → R2, 5 in parallel
make sync JOBS=8 PLAYLIST="Kodesh" PREFIX=music
make sync YTDLP_ARGS="--cookies-from-browser chrome"   # if YouTube asks to sign in
```

Run `make help` to see every target and variable, or `target/release/musicsync sync --help` for the CLI flags.

- **Stop and continue any time:** every run picks up where the last one stopped (see the track list below).
- **Local copy:** `make sync` keeps every download in `downloads/` and uploads from there, so a failed upload never costs a second download.
- **Ctrl-C:** the first stops new work and lets in-flight tracks finish. A second Ctrl-C aborts.
- **YouTube changes break yt-dlp often:** run `make update-tools`.

Files are stored with ASCII lower-case kebab-case names, `album-artist/album/nn-title.mp3`
(e.g. `ac-dc/back-in-black/06-back-in-black.mp3`), optionally under `PREFIX/`.
Hebrew names use the hand-written spellings in `transliterations.tsv`
(`לכה דודי` → `lecha-dodi`). Edit that file to change a spelling. Anything not listed there is
transliterated automatically (`2 сердечка` → `2-serdechka`). Tags inside the files keep
the original names.

## Track list

`musicsync-state.json` lists every song in the library with its status:

| Status | Meaning |
|---|---|
| `pending` | Not done yet |
| `downloaded` | In `downloads/`, not yet in the bucket |
| `uploaded` | In the bucket |
| `not-found` | No search result matched the song's length; skipped unless `RETRY=1` |
| `failed` | The last attempt failed; `error` says why |

Each entry also has the file `path`, `downloaded_at`, `uploaded_at`, `bytes`, `source`
(the YouTube page the audio came from, useful for spotting a wrong match) and `error`.

```bash
make status                  # totals per status
make status SHOW=not-found   # the tracks with one status
make scan                    # rebuild the list from the library, bucket and folder (no downloads)
```

The list is checked against reality at the start of every sync: one listing of the bucket
plus the local folder. Tracks already in the bucket are never redone, even if the list is
deleted. During a run it is saved every 10 tracks, on Ctrl-C and at the end.

```json
{
  "id": 3072,
  "artist": "Avishai Cohen",
  "title": "Variations in G Minor",
  "album": "Gently Disturbed",
  "duration_secs": 333,
  "path": "avishai-cohen/gently-disturbed/09-variations-in-g-minor.mp3",
  "status": "uploaded",
  "downloaded_at": "2026-12-06T01:12:40Z",
  "uploaded_at": "2026-12-06T01:12:52Z",
  "bytes": 11204006,
  "source": "https://music.youtube.com/watch?v=UIX_MnXH_CI"
}
```

## How it works

```
Library.xml ─► Library::select ─► Coordinator (ractor) ─┬─► Worker ─► Pipeline ─┐
                                   queue + supervision  ├─► Worker ─► Pipeline ─┤
                                                        └─► … JOBS workers      │
                                                                                ▼
                               exists in storage? → yt-dlp search+download → lofty tags → upload
```

| Module | Role |
|---|---|
| `library.rs` | Parses the plist and filters out videos, podcasts and radio; picks a playlist; removes duplicates |
| `actors/coordinator.rs` | Owns the queue, hands one track to each idle worker, replaces crashed workers, builds the report |
| `actors/worker.rs` | One track at a time, so `JOBS` workers mean `JOBS` parallel yt-dlp processes |
| `pipeline.rs` | Per track: skip if stored → reuse a local copy, or download → tag → keep a local copy → upload |
| `manifest.rs` | The track list: built from the library, checked against bucket and folder, updated by the coordinator |
| `naming.rs` | File names: transliteration table, then `deunicode`, then a kebab-case slug |
| `downloader.rs` | yt-dlp from the uv environment. Searches YouTube Music songs first, then YouTube, and only accepts results within ±15 s of the library duration |
| `tagger.rs` | Writes title, artist, album, track/disc numbers, year and genre from the library, keeping the cover art |
| `storage.rs` | R2 (S3 API) or a local directory, both through `object_store` |
