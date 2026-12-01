# Safe Browser — build, run, install and control remotely.
# Run `make` (or `make help`) for instructions.

# Yossi's machine, e.g. you@yossi-pc. Set it here once so you can skip HOST=… on
# every command. Empty = the commands below change this machine's config/policy.json.
HOST     ?=
PREFIX   ?= /opt/safe-browser
BINDIR   ?= /usr/local/bin
ETC      ?= /etc/safe-browser
APPS     ?= /usr/share/applications
DIST     ?= target/dist/safe-browser
# Staging folder on the remote machine, inside YOUR home there: never /tmp, where
# the child could plant files that `sudo make install` would then run as root.
REMOTE_DIR ?= safe-browser-dist
# Full path: a personal `install` script earlier in PATH must not be picked up.
INSTALL  ?= /usr/bin/install

# The admin tool: on Yossi's machine over SSH when HOST is set, otherwise on the
# development settings here.
ifeq ($(strip $(HOST)),)
ADMIN = @cargo build -q -p safe-browser-admin && target/debug/safe-browser-admin --policy config/policy.json
WHERE = this machine (config/policy.json)
# Each value in single quotes, so URLs with & or ? reach the tool intact.
quote = $(foreach v,$(1),'$(v)')
else
ADMIN = ssh -t $(HOST) sudo safe-browser-admin
WHERE = $(HOST)
# ssh hands the arguments to a second shell on the remote machine, so they are
# quoted twice: the outer "…" for this shell, the inner '…' for the remote one.
quote = $(foreach v,$(1),"'$(v)'")
endif
# $(call need,VAR,usage) — stop with a usage line when VAR is empty.
need = @test -n "$($(1))" || { echo "Usage: $(2)"; exit 1; }

define HELP
Safe Browser
============

SITES, CHANNELS AND TIME
  Changes apply within 15 seconds, no restart. Add HOST=you@yossi-pc to change
  Yossi's machine (or set HOST at the top of this file); without it they change
  this machine's config/policy.json. Several values at once: SITE="a.org b.org".

  make status                           time used/left today, top sites, what's allowed
  make show                             print the settings file
  make edit                             edit the settings file (checked before saving)

  make allow SITE=brilliant.org         allow a website (a full URL works too)
  make block SITE=somesite.com          block a website (only with "default_policy": "allow")
  make remove-site SITE=kolel.org       take a website off the lists

  make channel-add CHANNEL=@nasa        allow a YouTube channel (@handle, UC… ID or URL)
  make channel-own CHANNEL=@name        his own channel: sign-in, Studio, comments
  make channel-remove CHANNEL=@nasa     take a channel off the lists

  make addtime MIN=30                   extra minutes for today only (MIN=-15 takes away)
  make limit MIN=90                     daily limit in minutes (MIN=off = unlimited)

  A change that does not pass the checks is refused and nothing is saved.
  If the file is broken anyway, the browser keeps the last good settings.
  Changing the YouTube API key needs a browser restart.
  Over SSH it asks for your sudo password there. Directly on his machine:
  sudo safe-browser-admin help

DEVELOPMENT (this machine)
  make run                              build and start the browser (settings: config/policy.json)
  make test                             run all tests
  make check                            clippy lints

PUT IT ON YOSSI'S MACHINE (once, and again after every update)
  1. On his machine: create his account WITHOUT admin rights, enable SSH for
     yours, and make sure `make` exists there:  sudo apt install make
  2. From this machine:
       make deploy HOST=you@yossi-pc
     Builds a release, copies it to ~/$(REMOTE_DIR) in your home there and runs
     `sudo make install` (asks for your password there). Installs:
       - the browser in $(PREFIX) (root-owned, he can't change it)
       - the admin tool: $(BINDIR)/safe-browser-admin
       - the settings: $(ETC)/policy.json (an existing one is kept)
       - a "Safe Browser" menu entry
  Without SSH: `make dist`, copy $(DIST) to his machine, then there:
       cd safe-browser && sudo make install DIST=.

LOCK IT DOWN ON HIS MACHINE
  - Remove or block other browsers (Firefox, Chromium) for his account.
  - Keep NextDNS (or similar) on the network as a second layer.
  - His time counter lives in his home folder (~/.local/share/safe-browser/usage.json),
    so he could reset it by editing it.

OTHER TARGETS
  make dist                       release build packed into $(DIST)
  sudo make install               install on THIS machine from $(DIST)
  sudo make uninstall             remove it (keeps $(ETC); add PURGE=1 to delete it)
  make clean                      remove build output
endef
export HELP

.PHONY: help run build test check admin dist install uninstall deploy remote clean \
	status show edit allow block remove-site channel-add channel-own channel-remove addtime limit

help:
	@echo "$$HELP"

# ---- development ---------------------------------------------------------------

build:
	cargo run -q -p bundle
	cargo build -q -p safe-browser-admin

run: build
	target/bundle/safe-browser

test:
	cargo test --workspace

check:
	cargo clippy --workspace --all-targets

# Any admin command: make admin ARGS="status" [HOST=…]
admin:
	$(ADMIN) $(ARGS)

# ---- sites, channels and time (here, or on $(HOST)) ----------------------------

status show edit:
	@echo "→ $(WHERE)"
	$(ADMIN) $@

allow block:
	$(call need,SITE,make $@ SITE=example.org)
	@echo "→ $(WHERE)"
	$(ADMIN) $@ $(call quote,$(SITE))

remove-site:
	$(call need,SITE,make $@ SITE=example.org)
	@echo "→ $(WHERE)"
	$(ADMIN) remove $(call quote,$(SITE))

channel-add:
	$(call need,CHANNEL,make $@ CHANNEL=@name)
	@echo "→ $(WHERE)"
	$(ADMIN) channel add $(call quote,$(CHANNEL))

channel-own:
	$(call need,CHANNEL,make $@ CHANNEL=@name)
	@echo "→ $(WHERE)"
	$(ADMIN) channel manage $(call quote,$(CHANNEL))

channel-remove:
	$(call need,CHANNEL,make $@ CHANNEL=@name)
	@echo "→ $(WHERE)"
	$(ADMIN) channel remove $(call quote,$(CHANNEL))

addtime limit:
	$(call need,MIN,make $@ MIN=30)
	@echo "→ $(WHERE)"
	$(ADMIN) $@ $(call quote,$(MIN))

# ---- release package -----------------------------------------------------------

# Release builds read only $(ETC)/policy.json (never config/policy.json).
dist:
	cargo run -q -p bundle -- --release
	cargo build -q --release -p safe-browser-admin
	rm -rf $(DIST)
	mkdir -p $(DIST)/browser
	cp -a target/bundle-release/. $(DIST)/browser/
	# CEF ships libcef.so with debug symbols (1.4 GB); stripped it is ~285 MB.
	strip --strip-unneeded $(DIST)/browser/*.so*
	cp target/release/safe-browser-admin config/policy.json Makefile $(DIST)/
	@echo "Package ready: $(DIST)"

# ---- install (run as root on the target machine; does not build) --------------

install:
	@test "$$(id -u)" = 0 || { echo "Run as root: sudo make install"; exit 1; }
	@test -x "$(DIST)/browser/safe-browser" || { echo "No package in $(DIST). Run 'make dist' first (as yourself, not root)."; exit 1; }
	rm -rf "$(PREFIX).new"
	mkdir -p "$(PREFIX).new"
	cp -a "$(DIST)/browser/." "$(PREFIX).new/"
	chown -R root:root "$(PREFIX).new"
	chmod -R go-w "$(PREFIX).new"
	chmod 4755 "$(PREFIX).new/chrome-sandbox"
	rm -rf "$(PREFIX)"
	mv "$(PREFIX).new" "$(PREFIX)"
	$(INSTALL) -o root -g root -m 755 "$(DIST)/safe-browser-admin" "$(BINDIR)/safe-browser-admin"
	ln -sf "$(PREFIX)/safe-browser" "$(BINDIR)/safe-browser"
	$(INSTALL) -d -o root -g root -m 755 "$(ETC)"
	@if [ -f "$(ETC)/policy.json" ]; then \
		echo "Keeping the existing $(ETC)/policy.json"; \
	else \
		$(INSTALL) -o root -g root -m 644 "$(DIST)/policy.json" "$(ETC)/policy.json"; \
		echo "Installed starter settings: $(ETC)/policy.json"; \
	fi
	printf '%s\n' '[Desktop Entry]' 'Type=Application' 'Name=Safe Browser' \
		'Comment=Browse the web safely' 'Exec=$(PREFIX)/safe-browser' \
		'Icon=web-browser' 'Categories=Network;WebBrowser;' > "$(APPS)/safe-browser.desktop"
	@echo "Installed. Check the settings with: sudo safe-browser-admin status"

uninstall:
	@test "$$(id -u)" = 0 || { echo "Run as root: sudo make uninstall"; exit 1; }
	rm -rf "$(PREFIX)" "$(PREFIX).new"
	rm -f "$(BINDIR)/safe-browser" "$(BINDIR)/safe-browser-admin" "$(APPS)/safe-browser.desktop"
	@if [ "$(PURGE)" = 1 ]; then rm -rf "$(ETC)"; echo "Removed $(ETC)"; \
	else echo "Kept $(ETC) (add PURGE=1 to remove it)"; fi

# ---- remote (Yossi's machine over SSH) -------------------------------------------

deploy: dist
	@test -n "$(HOST)" || { echo "Usage: make deploy HOST=you@yossi-pc"; exit 1; }
	ssh $(HOST) 'command -v make >/dev/null || { echo "Install make there first: sudo apt install make"; exit 1; }; rm -rf $(REMOTE_DIR)'
	scp -rq $(DIST) $(HOST):$(REMOTE_DIR)
	ssh -t $(HOST) 'cd $(REMOTE_DIR) && sudo make install DIST=.'

remote:
	@test -n "$(HOST)" || { echo 'Usage: make remote HOST=you@yossi-pc ARGS="status"'; exit 1; }
	$(ADMIN) $(ARGS)

clean:
	cargo clean
