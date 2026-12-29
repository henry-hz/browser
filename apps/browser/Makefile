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
# Where `make log-html` saves the history page on this machine.
LOG_HTML ?= target/browsing-history.html
# What is locked for his account (other browsers, torrents, download tools…).
LOCK_FILE ?= config/lockdown.yaml
# How root commands run on this machine (pkexec shows a password window instead).
SUDO     ?= sudo
UNAME    := $(shell uname)
ifeq ($(UNAME),Darwin)
# CEF's C++ wrapper needs Apple's compiler, not a gcc earlier in PATH.
export CC := /usr/bin/clang
export CXX := /usr/bin/clang++
PREFIX   := /Applications/Safe Browser.app
BINDIR   := /usr/local/bin
endif
LOCKDOWN  = /usr/bin/python3 -I $(CURDIR)/tools/lockdown.py
# `make dns-lock`: the NextDNS profile every lookup goes to; the accounts that
# cannot change DNS or take the machine offline (`make tailscale-lock`).
NEXTDNS_PROFILE ?= 73984a
LOCKED_USERS    ?= yossi
NETLOCK_ENV = env NEXTDNS_PROFILE=$(NEXTDNS_PROFILE) LOCKED_USERS='$(LOCKED_USERS)'
# Private settings for this machine, never in git: YOUTUBE_API_KEY=AIza… in the
# repository root's .env (shared with musicsync) reaches `make run` and the admin
# commands here. Yossi's machine does not read it: there the key is saved with
# `make apikey KEY=… HOST=…`.
-include ../../.env
export YOUTUBE_API_KEY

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

macOS (this Mac; HOST=… and the Linux-only targets below do not apply)
  make dist                             release build in $(DIST) (as yourself)
  sudo make install                     /Applications/Safe Browser.app, the admin tool,
                                        settings in $(ETC) (root-owned)
  make lock / lock-status / lock-clean  block the apps in config/lockdown-macos.txt
                                        for $(LOCKED_USERS) (bin/mac-lock)
  sudo make uninstall                   remove the browser (PURGE=1: settings too)
  By hand, for $(LOCKED_USERS): Screen Time, "Allowed Websites Only", for Safari
  (it does not filter Safe Browser, which has its own list), and Safe Browser in
  "Always Allowed"; keep the account without admin rights.

SITES, CHANNELS AND TIME
  Changes apply within 15 seconds, no restart. Add HOST=you@yossi-pc to change
  Yossi's machine (or set HOST at the top of this file); without it they change
  this machine's config/policy.json. Several values at once: SITE="a.org b.org".

  make status                           time used/left today, top sites, what's allowed
  make show                             print the settings file
  make edit                             edit the settings file (checked before saving)

  make log                              every page he opened or was stopped from, today
  make log DAY=yesterday                also DAY=week, month, all, 3 (days) or 2026-12-01
  make log-html DAY=week                the same as a web page, saved and opened here
                                        ($(LOG_HTML)); search box, "Blocked" filter

  make allow SITE=brilliant.org         allow a website all day (a full URL works too)
  make allow SITE=bhol.co.il CAT=entertainment
                                        allow it only during that category's hours
  make hours CAT=entertainment HOURS=14:00-22:00
                                        set a category's hours (creates it if new)
  make block SITE=somesite.com          block a website (only with "default_policy": "allow")
  make remove-site SITE=kolel.org       take a website off the lists

  Categories (in the settings file): educational 07:00-22:00, entertainment
  14:00-22:00. Outside its hours a site is blocked ("Opens at 14:00") and shown
  dimmed on the start page; open pages are closed when the time ends.

  make channel-add CHANNEL=@nasa        allow a YouTube channel (@handle, UC… ID or URL)
  make channel-own CHANNEL=@name        his own channel: sign-in, Studio, comments
  make channel-remove CHANNEL=@nasa     take a channel off the lists
  make channel-ids                      switch @handle entries to channel IDs (needs the key below)

  make addtime MIN=30                   extra minutes for today only (MIN=-15 takes away)
  make limit MIN=90                     daily limit in minutes (MIN=off = unlimited)

  make apikey KEY=AIza…                 set the YouTube API key (tested before saving)
  make apikey KEY=off                   remove it

  A change that does not pass the checks is refused and nothing is saved.
  If the file is broken anyway, the browser keeps the last good settings.
  Over SSH it asks for your sudo password there. Directly on his machine:
  sudo safe-browser-admin help

YOUTUBE API KEY (recommended)
  Without a key, channels are matched by @handle, which a channel can rename and
  someone else can later claim. With a key they are stored by channel ID, which
  never changes (the start page still shows the @handle).
  1. Go to https://console.cloud.google.com/ and create a project (any name).
  2. "APIs & Services" → "Library" → "YouTube Data API v3" → Enable.
  3. "APIs & Services" → "Credentials" → "Create credentials" → "API key".
  4. Edit the key → "API restrictions" → "Restrict key" → YouTube Data API v3 → Save.
  5. make apikey KEY=AIza… [HOST=…]     tests the key, saves it next to the settings
     make channel-ids [HOST=…]          switches the existing channels to IDs
  It is free: the daily quota (10,000 lookups) is far more than one browser needs,
  and lookups are cached for a day.
  The key is stored in youtube-api-key next to the settings file (never in git).
  Yossi can read it (the browser runs as him); with step 4 it only works for YouTube
  lookups. If the key stops working, unchecked videos are blocked, not let through.

DEVELOPMENT (this machine)
  make run                              build and start the browser (settings: config/policy.json)
  make test                             run all tests
  make check                            clippy lints

SITE FILES (when a site changes its pages)
  How YouTube works is described in config/sites/youtube.yaml: its page types,
  the rules for each, the lookups and what to hide. When YouTube changes, edit
  that file, not the program. Any other site can get a file the same way.
  make site-check                       check config/sites/*.yaml: their test cases
                                        against the rules, then the real pages in a
                                        hidden browser (needs xvfb-run and internet)
  The files are built in. To change one on Yossi's machine without a new build,
  copy it to $(ETC)/sites/ there (root-owned); it replaces the built-in one
  within 15 seconds. A file that does not pass the checks is not used.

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
  Other browsers, email, torrents, remote desktop and download tools are blocked
  for his account only (yours keeps them). The list is $(LOCK_FILE): who is
  locked, the snaps and the programs, each with a comment. Programs that are not
  installed are blocked as soon as they are; blocks are re-applied after every
  apt run (upgrades replace programs). Add HOST=you@yossi-pc for his machine.

  make lock-all                         everything below in one go, on this machine: install
                                        Safe Browser, app-lock, lock, fix the mac-theme dock,
                                        then check it all (bin/lock-all; safe to run again)
  make lock                             apply $(LOCK_FILE) (installs the lockdown the first time)
  make lock-status                      what is blocked right now
  make lock-add APP=steam               block a program too (name, /full/path or snap:name)
  make lock-remove APP=ssh              unblock it and take it off the list
  make lock-edit                        edit the list, checked, then applied
  make lock-clean                       unblock everything and remove the lockdown

  It also makes Safe Browser his default browser (default_browser in the file).
  Not covered: a program he downloads into his own folder; `make dns-lock`
  below adds NextDNS as a second layer.

  DNS and remote access (for $(LOCKED_USERS); safe to run again; HOST=… works too):
  make dns-lock                         every lookup on the machine goes to NextDNS
                                        ($(NEXTDNS_PROFILE)) over TLS; on any network
                                        he can't change it or go around it (firewall)
  make dns-status                       check it, with a live NextDNS test
  make dns-unlock                       undo it
  make tailscale-lock                   Tailscale always on, with Tailscale SSH: from
                                        your devices `tailscale ssh you@<machine>`;
                                        he can't turn networking, Wi-Fi or Tailscale
                                        off, or switch networks; it never sleeps
  make tailscale-status                 check it
  make tailscale-unlock                 undo it (Tailscale keeps running)
  Once, by hand: NextDNS dashboard → "Block Bypass Methods" on, dns.nextdns.io
  on the Denylist, tailscale.com and tailscale.io on the Allowlist; Tailscale
  admin console → this machine → "Disable key expiry".
  The scripts are bin/nextdns-lock and bin/tailscale-lock (each explains itself).

  Software and admin rights (for $(LOCKED_USERS); safe to run again; HOST=… works too):
  make app-lock                         he cannot install or remove software (App
                                        Center, apt, snap, .deb), cannot run sudo, su
                                        or pkexec, and is taken out of admin groups;
                                        no password prompt appears in his account, so
                                        even your password typed there does nothing
  make app-status                       check it (`sudo bin/app-lock status` tests each action)
  make app-unlock                       undo it
  The script is bin/app-lock.
  - Where things are:
      /etc/safe-browser/            settings and YouTube key (root only: he can't change them)
      ~/.local/share/safe-browser/  everything the browser writes, in his account:
          history/                  the log (one file per day, kept 90 days)
          usage.json                today's screen time
          browser/                  Chromium's data: logins, cookies, cache, chrome_debug.log
    He could edit or delete his own files; a day missing from `make log` is a sign.

OTHER TARGETS
  make dist                       release build packed into $(DIST)
  sudo make install               install on THIS machine from $(DIST)
  sudo make uninstall             remove it (keeps $(ETC); add PURGE=1 to delete it)
  make clean                      remove build output
endef
export HELP

.PHONY: help run build test check admin dist install uninstall deploy remote clean \
	status show edit log log-html allow block remove-site channel-add channel-own channel-remove channel-ids \
	addtime limit apikey site-check hours lock lock-status lock-add lock-remove lock-edit lock-clean \
	dns-lock dns-status dns-unlock tailscale-lock tailscale-status tailscale-unlock \
	app-lock app-status app-unlock lock-all

help:
	@echo "$$HELP"

# ---- development ---------------------------------------------------------------

# `make run` needs target/bundle/chrome-sandbox owned by root with the setuid bit
# (sudo chown root:root …; sudo chmod 4755 …, once). The bundler can't overwrite
# that file, so it is set aside while bundling and put back if CEF's copy is the same.
SANDBOX := target/bundle/chrome-sandbox
SANDBOX_KEPT := target/chrome-sandbox.root

build:
	@if [ -u $(SANDBOX) ]; then mv -f $(SANDBOX) $(SANDBOX_KEPT); fi
	@cargo run -q -p bundle; status=$$?; \
	if [ -f $(SANDBOX_KEPT) ]; then \
		if [ $$status -ne 0 ] || cmp -s $(SANDBOX_KEPT) $(SANDBOX); then \
			mv -f $(SANDBOX_KEPT) $(SANDBOX); \
		else \
			rm -f $(SANDBOX_KEPT); \
			echo "CEF's chrome-sandbox changed; for make run: sudo chown root:root $(SANDBOX) && sudo chmod 4755 $(SANDBOX)"; \
		fi; \
	fi; \
	exit $$status
	cargo build -q -p safe-browser-admin

ifeq ($(UNAME),Darwin)
run: build
	target/bundle/safe-browser.app/Contents/MacOS/safe-browser
else
run: build
	target/bundle/safe-browser
endif

test:
	cargo test --workspace

check:
	cargo clippy --workspace --all-targets

# The debug browser checks config/sites/*.yaml, in a hidden display, with its own
# test data folder (your browsing data and policy are not touched).
site-check:
	cargo run -q -p bundle
	rm -rf target/site-check
	XDG_DATA_HOME=$(CURDIR)/target/site-check SAFE_BROWSER_SITE_CHECK=1 \
		xvfb-run -a -s "-screen 0 1280x900x24" target/bundle/safe-browser 2>/dev/null

# Any admin command: make admin ARGS="status" [HOST=…]
admin:
	$(ADMIN) $(ARGS)

# ---- sites, channels and time (here, or on $(HOST)) ----------------------------

status show edit:
	@echo "→ $(WHERE)"
	$(ADMIN) $@

# DAY: today (default), yesterday, week, month, all, a number of days, or YYYY-MM-DD.
log:
	@echo "→ $(WHERE)"
	$(ADMIN) log $(call quote,$(DAY))

# Over SSH the page is written in your home there (by you, not root), then copied here.
log-html:
	@mkdir -p $(dir $(LOG_HTML))
ifeq ($(strip $(HOST)),)
	@cargo build -q -p safe-browser-admin
	target/debug/safe-browser-admin log --html $(call quote,$(DAY)) > $(LOG_HTML)
else
	ssh -t $(HOST) "sudo safe-browser-admin log --html $(if $(DAY),'$(DAY)') > safe-browser-history.html"
	scp -q $(HOST):safe-browser-history.html $(LOG_HTML)
endif
	@echo "Saved $(LOG_HTML)"
	@xdg-open $(LOG_HTML) >/dev/null 2>&1 & true

allow block:
	$(call need,SITE,make $@ SITE=example.org)
	@echo "→ $(WHERE)"
	$(ADMIN) $@ $(call quote,$(SITE)) $(if $(CAT),--category $(call quote,$(CAT)))

hours:
	$(call need,CAT,make $@ CAT=entertainment HOURS=14:00-22:00)
	$(call need,HOURS,make $@ CAT=entertainment HOURS=14:00-22:00)
	@echo "→ $(WHERE)"
	$(ADMIN) hours $(call quote,$(CAT) $(HOURS))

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

channel-ids:
	@echo "→ $(WHERE)"
	$(ADMIN) channel ids

apikey:
	$(call need,KEY,make $@ KEY=AIza…)
	@echo "→ $(WHERE)"
	$(ADMIN) apikey $(call quote,$(KEY))

addtime limit:
	$(call need,MIN,make $@ MIN=30)
	@echo "→ $(WHERE)"
	$(ADMIN) $@ $(call quote,$(MIN))

# ---- lockdown: other internet apps blocked for his account ---------------------

ifeq ($(UNAME),Darwin)
lock:
	$(SUDO) LOCKED_USERS='$(LOCKED_USERS)' $(CURDIR)/bin/mac-lock install $(CURDIR)/config/lockdown-macos.txt

lock-status:
	@$(CURDIR)/bin/mac-lock status

lock-clean:
	$(SUDO) $(CURDIR)/bin/mac-lock remove

lock-edit:
	$${EDITOR:-nano} config/lockdown-macos.txt
	@$(MAKE) --no-print-directory lock

lock-add lock-remove lock-all dns-lock dns-status dns-unlock tailscale-lock tailscale-status tailscale-unlock app-lock app-status app-unlock:
	@echo "$@ is Linux only. On macOS: make lock, lock-status, lock-clean, lock-edit."; exit 1
else
# The list lives in $(LOCK_FILE) here; `make lock` copies it (with the tool) to
# /etc/safe-browser/lockdown.yaml there and applies it.
ifeq ($(strip $(HOST)),)
lock:
	@$(LOCKDOWN) check $(LOCK_FILE)
	$(SUDO) $(LOCKDOWN) install $(CURDIR)/$(LOCK_FILE)

lock-status:
	@$(LOCKDOWN) status

lock-clean:
	$(SUDO) $(LOCKDOWN) clean
else
lock:
	@$(LOCKDOWN) check $(LOCK_FILE)
	ssh $(HOST) 'mkdir -p $(REMOTE_DIR)-lockdown'
	scp -q tools/lockdown.py $(LOCK_FILE) $(HOST):$(REMOTE_DIR)-lockdown/
	ssh -t $(HOST) 'sudo /usr/bin/python3 -I $(REMOTE_DIR)-lockdown/lockdown.py install $(REMOTE_DIR)-lockdown/lockdown.yaml'

lock-status:
	ssh $(HOST) /usr/local/sbin/safe-browser-lockdown status

lock-clean:
	ssh -t $(HOST) sudo /usr/local/sbin/safe-browser-lockdown clean
endif

# ---- DNS through NextDNS, Tailscale always on, no software or admin rights
# ---- (bin/nextdns-lock, bin/tailscale-lock, bin/app-lock)

# dns-* runs bin/nextdns-lock, tailscale-* bin/tailscale-lock, app-* bin/app-lock;
# lock = install, unlock = remove. Over SSH the script is copied into your home there first.
netlock_script = $(if $(filter dns-%,$(1)),nextdns-lock,$(if $(filter app-%,$(1)),app-lock,tailscale-lock))
netlock_cmd    = $(patsubst lock,install,$(patsubst unlock,remove,$(lastword $(subst -, ,$(1)))))
netlock_sudo   = $(if $(filter %-status,$(1)),,$(2))

dns-lock dns-status dns-unlock tailscale-lock tailscale-status tailscale-unlock app-lock app-status app-unlock:
ifeq ($(strip $(HOST)),)
	$(call netlock_sudo,$@,$(SUDO)) $(NETLOCK_ENV) $(CURDIR)/bin/$(call netlock_script,$@) $(call netlock_cmd,$@)
else
	ssh $(HOST) 'mkdir -p $(REMOTE_DIR)-lockdown'
	scp -q bin/$(call netlock_script,$@) $(HOST):$(REMOTE_DIR)-lockdown/
	ssh -t $(HOST) "$(call netlock_sudo,$@,sudo) $(NETLOCK_ENV) /bin/bash $(REMOTE_DIR)-lockdown/$(call netlock_script,$@) $(call netlock_cmd,$@)"
endif

# Install, app-lock, lock, theme fix and checks, here (see bin/lock-all).
lock-all:
	$(CURDIR)/bin/lock-all

lock-add lock-remove:
	$(call need,APP,make $@ APP=name)
	@for a in $(APP); do $(LOCKDOWN) $(subst lock-,,$@) $(LOCK_FILE) "$$a" || exit 1; done
	@$(MAKE) --no-print-directory lock

lock-edit:
	$${EDITOR:-nano} $(LOCK_FILE)
	@$(MAKE) --no-print-directory lock

endif

# ---- release package -----------------------------------------------------------

ifeq ($(UNAME),Darwin)
APP_NAME := Safe Browser.app

dist:
	# The site files are built in: never package a broken one.
	cargo test -q -p policy --test sites
	rm -rf target/bundle-release
	cargo run -q -p bundle -- --release
	cargo build -q --release -p safe-browser-admin
	rm -rf $(DIST)
	mkdir -p $(DIST)
	ditto target/bundle-release/safe-browser.app "$(DIST)/$(APP_NAME)"
	cp target/release/safe-browser-admin config/policy.json Makefile $(DIST)/
	# A libiconv from Homebrew or Nix may be linked in: use the system's, which
	# every account has.
	@for f in "$(DIST)/$(APP_NAME)/Contents/MacOS/safe-browser" "$(DIST)/$(APP_NAME)"/Contents/Frameworks/*.app/Contents/MacOS/* "$(DIST)/safe-browser-admin"; do \
		old=$$(otool -m -L "$$f" | awk '/libiconv/ {print $$1}'); \
		[ -z "$$old" ] || install_name_tool -change "$$old" /usr/lib/libiconv.2.dylib "$$f"; \
	done
	codesign --force --deep --sign - "$(DIST)/$(APP_NAME)"
	codesign --force --sign - "$(DIST)/safe-browser-admin"
	@echo "Package ready: $(DIST)"

install:
	@test "$$(id -u)" = 0 || { echo "Run as root: sudo make install"; exit 1; }
	@test -d "$(DIST)/$(APP_NAME)" || { echo "No package in $(DIST). Run 'make dist' first (as yourself, not root)."; exit 1; }
	rm -rf "$(PREFIX).new"
	ditto "$(DIST)/$(APP_NAME)" "$(PREFIX).new"
	chown -R root:wheel "$(PREFIX).new"
	chmod -R go-w "$(PREFIX).new"
	chmod -R a+rX "$(PREFIX).new"
	rm -rf "$(PREFIX)"
	mv "$(PREFIX).new" "$(PREFIX)"
	mkdir -p "$(BINDIR)"
	$(INSTALL) -o root -g wheel -m 755 "$(DIST)/safe-browser-admin" "$(BINDIR)/safe-browser-admin"
	$(INSTALL) -d -o root -g wheel -m 755 "$(ETC)"
	@if [ -f "$(ETC)/policy.json" ]; then \
		echo "Keeping the existing $(ETC)/policy.json"; \
	else \
		$(INSTALL) -o root -g wheel -m 644 "$(DIST)/policy.json" "$(ETC)/policy.json"; \
		echo "Installed starter settings: $(ETC)/policy.json"; \
	fi
	@echo "Installed. Check the settings with: sudo safe-browser-admin status"

uninstall:
	@test "$$(id -u)" = 0 || { echo "Run as root: sudo make uninstall"; exit 1; }
	rm -rf "$(PREFIX)" "$(PREFIX).new"
	rm -f "$(BINDIR)/safe-browser-admin"
	@if [ "$(PURGE)" = 1 ]; then rm -rf "$(ETC)"; echo "Removed $(ETC)"; \
	else echo "Kept $(ETC) (add PURGE=1 to remove it)"; fi
else
# Release builds read only $(ETC)/policy.json (never config/policy.json).
dist:
	# The site files are built in: never package a broken one.
	cargo test -q -p policy --test sites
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

endif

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
