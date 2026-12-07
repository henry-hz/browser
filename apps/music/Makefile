# musicsync: download an Apple Music library export with yt-dlp and upload it to Cloudflare R2.
#
#   make setup                          # once: Python tools (uv) + release build
#   make list PLAYLIST="Fresh Blood"    # preview
#   make download LIMIT=10              # test locally, no upload
#   make sync JOBS=8                    # the real thing (needs .env); resumable
#   make status SHOW=not-found          # the track list: totals, or tracks by status

JOBS      ?= 5
LIBRARY   ?= Library.xml
FORMAT    ?= mp3
OUT       ?= downloads
PLAYLIST  ?=
LIMIT     ?=
PREFIX    ?=
# Extra yt-dlp flags, e.g. YTDLP_ARGS="--cookies-from-browser chrome"
YTDLP_ARGS ?=
# status: pending | downloaded | uploaded | not-found | failed
SHOW      ?=

BIN   := target/release/musicsync
VENV  := .venv/.synced
RUN   := $(BIN) --library "$(LIBRARY)"

SELECT := $(if $(PLAYLIST),--playlist "$(PLAYLIST)") $(if $(LIMIT),--limit $(LIMIT))
SYNC   := $(RUN) sync $(SELECT) --jobs $(JOBS) --format $(FORMAT) \
          $(if $(PREFIX),--prefix "$(PREFIX)") \
          $(if $(RETRY),--retry-not-found) \
          $(foreach a,$(YTDLP_ARGS),--yt-dlp-arg=$(a))

.DEFAULT_GOAL := help
.PHONY: help setup build sync download scan status list playlists test lint fmt check update-tools clean

help: ## Show this help
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | \
		awk 'BEGIN {FS = ":.*## "} {printf "  \033[36m%-13s\033[0m %s\n", $$1, $$2}'
	@echo
	@echo "  Variables: JOBS=$(JOBS) FORMAT=$(FORMAT) LIBRARY=$(LIBRARY) OUT=$(OUT)"
	@echo "             PLAYLIST=<name> LIMIT=<n> PREFIX=<key prefix> YTDLP_ARGS=<flags>"
	@echo "             SHOW=<status> (status)  RETRY=1 (sync: search not-found tracks again)"

setup: $(VENV) build ## Install Python tools with uv and build the binary

$(VENV): pyproject.toml uv.lock
	uv sync --locked
	@touch $@

build: ## Build the release binary
	cargo build --release

sync: $(VENV) build ## Upload to Cloudflare R2 (.env); keeps a copy in OUT, resumes from it
	$(SYNC) --dest r2 --out-dir "$(OUT)"

download: $(VENV) build ## Download into a local folder (OUT) only, no upload
	$(SYNC) --dest local --out-dir "$(OUT)"

scan: build ## Rebuild the track list from library, bucket and local folder (no downloads)
	$(RUN) scan --out-dir "$(OUT)" --format $(FORMAT) $(if $(PREFIX),--prefix "$(PREFIX)")

status: build ## Track list totals, or SHOW=<status> to list those tracks
	$(RUN) status $(if $(SHOW),--show $(SHOW))

list: build ## List the tracks a sync would process
	$(RUN) list $(SELECT)

playlists: build ## List playlists in the library
	$(RUN) playlists

test: ## Run unit tests
	cargo test

lint: ## Clippy with warnings as errors
	cargo clippy --all-targets -- -D warnings

fmt: ## Format the code
	cargo fmt

check: lint test ## Format check, lint and test
	cargo fmt --check

update-tools: ## Upgrade yt-dlp (YouTube changes often)
	uv lock --upgrade-package yt-dlp --upgrade-package yt-dlp-ejs
	uv sync --locked
	@touch $(VENV)

clean: ## Remove build output and the Python env
	cargo clean
	rm -rf .venv
