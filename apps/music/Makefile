# musicsync: keep ~/Music in step with Cloudflare R2, and fill R2 from an Apple Music export.
#
#   make setup                          # once: Python tools (uv) + release build
#   make sync                           # R2 → ~/Music (needs ../../.env)
#   make list PLAYLIST="Fresh Blood"    # preview an upload
#   make download LIMIT=10              # test locally, no upload
#   make upload JOBS=8                  # library → YouTube → R2; resumable
#   make status SHOW=not-found          # the track list: totals, or tracks by status

JOBS      ?= 5
LIBRARY   ?= Library.xml
FORMAT    ?= mp3
OUT       ?= $(HOME)/Music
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
UPLOAD := $(RUN) upload $(SELECT) --jobs $(JOBS) --format $(FORMAT) \
          $(if $(PREFIX),--prefix "$(PREFIX)") \
          $(if $(RETRY),--retry-not-found) \
          $(if $(RESTORE),--retry-removed) \
          $(foreach a,$(YTDLP_ARGS),--yt-dlp-arg=$(a))

.DEFAULT_GOAL := help
.PHONY: help setup build sync upload download scan status list playlists test lint fmt check update-tools clean

help: ## Show this help
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | \
		awk 'BEGIN {FS = ":.*## "} {printf "  \033[36m%-13s\033[0m %s\n", $$1, $$2}'
	@echo
	@echo "  Variables: JOBS=$(JOBS) FORMAT=$(FORMAT) LIBRARY=$(LIBRARY) OUT=$(OUT)"
	@echo "             PLAYLIST=<name> LIMIT=<n> PREFIX=<key prefix> YTDLP_ARGS=<flags>"
	@echo "             SHOW=<status> (status)  DRY=1 (sync: only show changes)"
	@echo "             RETRY=1 (upload: search not-found again)  RESTORE=1 (upload: re-add removed)"

setup: $(VENV) build ## Install Python tools with uv and build the binary

$(VENV): pyproject.toml uv.lock
	uv sync --locked
	@touch $@

build: ## Build the release binary
	cargo build --release

sync: build ## Make OUT match Cloudflare R2 (../../.env); never changes the bucket
	$(BIN) sync --out-dir "$(OUT)" --jobs $(JOBS) $(if $(PREFIX),--prefix "$(PREFIX)") $(if $(DRY),--dry-run)

upload: $(VENV) build ## Library → YouTube → R2; keeps a copy in OUT, resumes from it
	$(UPLOAD) --dest r2 --out-dir "$(OUT)"

download: $(VENV) build ## Download into a local folder (OUT) only, no upload
	$(UPLOAD) --dest local --out-dir "$(OUT)"

scan: build ## Rebuild the track list from library, bucket and local folder (no downloads)
	$(RUN) scan --out-dir "$(OUT)" --format $(FORMAT) $(if $(PREFIX),--prefix "$(PREFIX)")

status: build ## Track list totals, or SHOW=<status> to list those tracks
	$(RUN) status $(if $(SHOW),--show $(SHOW))

list: build ## List the tracks an upload would process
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
