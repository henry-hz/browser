# apps

| Folder | App |
|---|---|
| `apps/browser` | Safe Browser: a restricted browser and its admin and lockdown tools (`make browser`) |
| `apps/music` | musicsync: Cloudflare R2 → `~/Music`, and Apple Music library → yt-dlp → R2 ([README](apps/music/README.md)) |

Run any app target from here with the app name as prefix:

```bash
make browser-run
make browser-allow SITE=example.org
make music-sync        # R2 → ~/Music
make music-upload JOBS=8
make test          # both apps
```

Safe Browser runs on Linux and macOS. On a Mac: `make browser-dist`, `sudo make browser-install`, `make browser-lock` (details: `make browser`).

Each app also works on its own: `cd apps/music && make help`.

Not in git: `.env` (musicsync reads the one in this folder, see `.env.example`), and `apps/music/Library.xml` (export it from Music).
