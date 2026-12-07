# apps

| Folder | App |
|---|---|
| `apps/browser` | Safe Browser: a restricted browser and its admin and lockdown tools (`make browser`) |
| `apps/music` | musicsync: Apple Music library → yt-dlp → Cloudflare R2 ([README](apps/music/README.md)) |

Run any app target from here with the app name as prefix:

```bash
make browser-run
make browser-allow SITE=example.org
make music-setup
make music-sync JOBS=8
make test          # both apps
```

Each app also works on its own: `cd apps/music && make help`.

Not in git: each app's `.env`, and `apps/music/Library.xml` (export it from Music).
