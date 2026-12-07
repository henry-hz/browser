# Two apps, one entry point. Each keeps its own Makefile in apps/<name>/.
#
#   make browser-<target>     e.g. make browser-run, make browser-allow SITE=example.org
#   make music-<target>       e.g. make music-sync JOBS=8, make music-list PLAYLIST="Fresh Blood"
#
# Variables given on the command line are passed on to the app's Makefile.

APPS := browser music

.DEFAULT_GOAL := help
.PHONY: help $(APPS) build test check clean

help:
	@echo "make browser-<target>   Safe Browser   (all targets: make browser)"
	@echo "make music-<target>     musicsync      (all targets: make music)"
	@echo
	@echo "Both apps:  make build | test | check | clean"

# `make browser` / `make music`: that app's own help.
$(APPS):
	@$(MAKE) --no-print-directory -C apps/$@ help

# Runs in both even if one fails, then reports the failure.
build test check clean:
	@status=0; for app in $(APPS); do $(MAKE) -C apps/$$app $@ || status=1; done; exit $$status

browser-%:
	@$(MAKE) --no-print-directory -C apps/browser $*

music-%:
	@$(MAKE) --no-print-directory -C apps/music $*
