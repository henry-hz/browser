#!/usr/bin/python3 -I
"""Lock internet apps for the child's account, from config/lockdown.yaml.

Each listed program (or snap folder) gets a file ACL that gives the child's user
no permission at all; everyone else keeps theirs. Run through the Makefile:

  install CONFIG   (root) copy this tool and CONFIG into place, add the apt hook, apply
  apply            (root) apply /etc/safe-browser/lockdown.yaml; the apt hook runs this
  status [CONFIG]  what is blocked now
  clean            (root) unblock everything and remove the tool, its file and the hook
  check CONFIG     validate a file
  add CONFIG APP   add APP (name, path, or snap) to CONFIG
  remove CONFIG APP  take APP off CONFIG
"""

import json
import os
import pwd
import re
import shutil
import subprocess
import sys

import yaml

INSTALLED = "/usr/local/sbin/safe-browser-lockdown"
ETC_CONFIG = "/etc/safe-browser/lockdown.yaml"
STATE = "/var/lib/safe-browser/lockdown-state.json"
APT_HOOK = "/etc/apt/apt.conf.d/99safe-browser-lockdown"
APT_HOOK_TEXT = (
    "// Safe Browser lockdown: upgrades replace programs and drop their block,\n"
    "// so it is applied again after every apt/dpkg run.\n"
    'DPkg::Post-Invoke { "if [ -x ' + INSTALLED + " ]; then " + INSTALLED
    + ' apply >/dev/null || true; fi"; };\n'
)
KEYS = {"users", "default_browser", "snaps", "programs"}
# Never blocked, whatever the file says: the system and the safe browser need them.
NEVER = {
    "/usr/bin/snap", "/usr/bin/python3", "/usr/bin/sudo", "/usr/bin/pkexec",
    "/usr/bin/bash", "/usr/bin/dash", "/usr/bin/sh", "/usr/bin/env",
    "/usr/bin/runuser", "/usr/bin/su", "/usr/bin/dbus-daemon", "/usr/bin/gnome-shell",
}
NEVER_UNDER = ("/opt/safe-browser/", "/usr/lib/systemd/", "/usr/lib/snapd/")


class Error(Exception):
    pass


# ---- the file -------------------------------------------------------------------

def load(path):
    try:
        with open(path) as f:
            cfg = yaml.safe_load(f) or {}
    except FileNotFoundError:
        raise Error(f"{path} not found")
    except yaml.YAMLError as e:
        raise Error(f"{path} is not valid YAML: {e}")
    if not isinstance(cfg, dict):
        raise Error(f"{path}: expected the keys {', '.join(sorted(KEYS))}")
    unknown = set(cfg) - KEYS
    if unknown:
        raise Error(f"{path}: unknown key(s) {', '.join(sorted(unknown))}")
    cfg = {
        "users": cfg.get("users") or [],
        "default_browser": cfg.get("default_browser") or None,
        "snaps": cfg.get("snaps") or [],
        "programs": cfg.get("programs") or [],
    }
    for key in ("users", "snaps", "programs"):
        if not isinstance(cfg[key], list) or not all(isinstance(v, str) and v for v in cfg[key]):
            raise Error(f"{path}: '{key}' must be a list of names")
    for p in cfg["programs"]:
        if not p.startswith("/"):
            raise Error(f"{path}: program '{p}' must be a full path, like /usr/bin/{p}")
    for s in cfg["snaps"]:
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", s):
            raise Error(f"{path}: '{s}' is not a snap name")
    for u in cfg["users"]:
        if u == "root" or (u.isdigit() and int(u) == 0):
            raise Error(f"{path}: never lock root")
    b = cfg["default_browser"]
    if b is not None and (not isinstance(b, str) or not b.endswith(".desktop") or "/" in b):
        raise Error(f"{path}: default_browser must be a .desktop name, like safe-browser.desktop")
    return cfg


def protected(real):
    return real in NEVER or real.startswith(NEVER_UNDER)


def targets(cfg):
    """Installed paths to block: [(what the file says, real path)]."""
    out = []
    for s in cfg["snaps"]:
        d = f"/snap/{s}"
        if os.path.isdir(d):
            out.append((f"snap {s}", d))
    for p in cfg["programs"]:
        if os.path.lexists(p):
            real = os.path.realpath(p)
            if protected(real):
                print(f"skipping {p}: {real} is needed by the system", file=sys.stderr)
            elif os.path.exists(real):
                out.append((p, real))
    return out


def users(cfg, must_exist=True):
    found = []
    for u in cfg["users"]:
        try:
            pw = pwd.getpwnam(u)
        except KeyError:
            if must_exist:
                raise Error(f"user {u} does not exist")
            continue
        if pw.pw_uid == 0:
            raise Error("never lock root")
        found.append(pw)
    return found


# ---- ACLs -------------------------------------------------------------------------

def run(*cmd, check=True, **kw):
    return subprocess.run(cmd, check=check, text=True, capture_output=True, **kw)


def block(user, path):
    run("/usr/bin/setfacl", "-m", f"u:{user}:---", path)


def unblock(user, path):
    run("/usr/bin/setfacl", "-x", f"u:{user}", path, check=False)


def is_blocked(user, path):
    r = run("/usr/bin/getfacl", "-cp", path, check=False)
    return f"user:{user}:---" in r.stdout.splitlines()


def load_state():
    try:
        with open(STATE) as f:
            return {tuple(x) for x in json.load(f)}
    except (FileNotFoundError, ValueError):
        return set()


def save_state(pairs):
    os.makedirs(os.path.dirname(STATE), mode=0o755, exist_ok=True)
    with open(STATE + ".new", "w") as f:
        json.dump(sorted(pairs), f, indent=1)
    os.replace(STATE + ".new", STATE)


# ---- default browser (run as the user: never write into his home as root) --------

def as_user(pw, *cmd):
    env = ["/usr/bin/env", "-i", f"HOME={pw.pw_dir}", f"USER={pw.pw_name}",
           "PATH=/usr/bin:/bin", f"XDG_CONFIG_HOME={pw.pw_dir}/.config",
           f"XDG_DATA_DIRS=/usr/local/share:/usr/share:/var/lib/snapd/desktop"]
    return run("/usr/sbin/runuser", "-u", pw.pw_name, "--", *env, *cmd, check=False)


MIME = ["x-scheme-handler/http", "x-scheme-handler/https", "text/html", "application/xhtml+xml"]


def set_browser(pw, desktop):
    as_user(pw, "/usr/bin/mkdir", "-p", f"{pw.pw_dir}/.config")
    as_user(pw, "/usr/bin/xdg-mime", "default", desktop, *MIME)


def unset_browser(pw, desktop):
    f = f"{pw.pw_dir}/.config/mimeapps.list"
    name = re.escape(desktop)
    as_user(pw, "/usr/bin/sed", "-i", "-e", f"s/{name};\\?//g", "-e", "/^[^=[]*=$/d", f)


def browser_of(pw):
    r = as_user(pw, "/usr/bin/xdg-mime", "query", "default", "x-scheme-handler/https")
    return r.stdout.strip() or "(none)"


# ---- commands ---------------------------------------------------------------------

def need_root():
    if os.geteuid() != 0:
        raise Error("run as root (the Makefile uses sudo)")


def apply(path=ETC_CONFIG, quiet=False):
    need_root()
    cfg = load(path)
    pws = users(cfg)
    want = {(pw.pw_name, real) for pw in pws for _, real in targets(cfg)}
    old = load_state()
    for user, p in old - want:
        if os.path.exists(p):
            unblock(user, p)
    for user, p in sorted(want):
        block(user, p)
    save_state(want)
    if not os.path.exists(APT_HOOK) or open(APT_HOOK).read() != APT_HOOK_TEXT:
        with open(APT_HOOK, "w") as f:
            f.write(APT_HOOK_TEXT)
    gone = {u for u, _ in old} - {pw.pw_name for pw in pws}
    for u in gone:  # a user taken off the list gets their default browser back too
        try:
            unset_browser(pwd.getpwnam(u), cfg["default_browser"] or "safe-browser.desktop")
        except KeyError:
            pass
    if cfg["default_browser"]:
        for pw in pws:
            set_browser(pw, cfg["default_browser"])
    if not quiet:
        names = ", ".join(pw.pw_name for pw in pws) or "nobody"
        print(f"Locked for {names}: {len(want) // max(len(pws), 1)} programs/snaps blocked"
              + (f", {len(old - want)} unblocked" if old - want else "") + ".")


def install(src):
    need_root()
    load(src)  # refuse a broken file before touching anything
    os.makedirs(os.path.dirname(ETC_CONFIG), mode=0o755, exist_ok=True)
    shutil.copyfile(os.path.abspath(__file__), INSTALLED + ".new")
    os.chmod(INSTALLED + ".new", 0o755)
    os.replace(INSTALLED + ".new", INSTALLED)
    shutil.copyfile(src, ETC_CONFIG + ".new")
    os.chmod(ETC_CONFIG + ".new", 0o644)
    os.replace(ETC_CONFIG + ".new", ETC_CONFIG)
    apply(ETC_CONFIG)


def status(path=ETC_CONFIG):
    if path == ETC_CONFIG and not os.path.exists(path):
        print(f"Nothing is locked on this machine ({path} does not exist). Run: make lock")
        return
    cfg = load(path)
    pws = users(cfg, must_exist=False)
    if not pws:
        print("No locked users.")
        return
    for pw in pws:
        print(f"== {pw.pw_name}")
        if cfg["default_browser"] and os.geteuid() == 0:
            print(f"default browser: {browser_of(pw)}")
        rows = [(f"snap {s}", f"/snap/{s}") for s in cfg["snaps"]] + [(p, p) for p in cfg["programs"]]
        missing = []
        for label, p in rows:
            if not os.path.lexists(p):
                missing.append(label)
                continue
            real = os.path.realpath(p)
            state = "blocked" if is_blocked(pw.pw_name, real) else "OPEN   "
            print(f"  {state}  {label}" + (f"  ({real})" if real != p else ""))
        if missing:
            print(f"  not installed (blocked if installed): {len(missing)}")
    if not os.path.exists(APT_HOOK):
        print("note: the apt hook is missing; upgrades will drop blocks. Run: make lock")


def clean():
    need_root()
    cfg = None
    if os.path.exists(ETC_CONFIG):
        try:
            cfg = load(ETC_CONFIG)
        except Error as e:
            print(f"warning: {e}", file=sys.stderr)
    pairs = load_state()
    if cfg:
        for pw in users(cfg, must_exist=False):
            pairs |= {(pw.pw_name, real) for _, real in targets(cfg)}
    for user, p in pairs:
        if os.path.exists(p):
            unblock(user, p)
    browser = (cfg or {}).get("default_browser") or "safe-browser.desktop"
    for u in {u for u, _ in pairs} | set((cfg or {}).get("users", [])):
        try:
            unset_browser(pwd.getpwnam(u), browser)
        except KeyError:
            pass
    for f in (APT_HOOK, STATE, ETC_CONFIG, INSTALLED):
        try:
            os.remove(f)
        except FileNotFoundError:
            pass
    print(f"Lockdown removed: {len(pairs)} blocks undone, apt hook and {ETC_CONFIG} deleted.")


# ---- editing the file (keeps its comments) -----------------------------------------

def section_bounds(lines, key):
    head = next((i for i, l in enumerate(lines) if re.match(rf"{key}:\s*(#.*)?$", l)), None)
    if head is None:
        raise Error(f"no '{key}:' section in the file")
    end = head + 1
    last_item = head
    while end < len(lines) and (not lines[end].strip() or lines[end][0] in " \t#"):
        if re.match(r"\s+-\s", lines[end]):
            last_item = end
        end += 1
    return head, last_item, end


def resolve_app(app):
    if app.startswith("snap:"):
        return "snaps", app[5:]
    if app.startswith("/"):
        return "programs", app
    if os.path.isdir(f"/snap/{app}"):
        return "snaps", app
    found = shutil.which(app, path="/usr/local/bin:/usr/bin:/bin:/usr/games")
    return "programs", found or f"/usr/bin/{app}"


def add(path, app):
    cfg = load(path)
    key, value = resolve_app(app)
    if value in cfg[key]:
        print(f"{value} is already on the list.")
        return
    with open(path) as f:
        lines = f.read().splitlines()
    head, last, _ = section_bounds(lines, key)
    indent = re.match(r"\s*", lines[last]).group(0) if last != head else "  "
    lines.insert(last + 1, f"{indent}- {value}")
    write_checked(path, lines)
    where = "snap" if key == "snaps" else "program"
    note = "" if os.path.lexists(f"/snap/{value}" if key == "snaps" else value) else " (not installed now; blocked if it is)"
    print(f"Added {where} {value}{note}.")


def remove(path, app):
    cfg = load(path)
    candidates = {app, f"/usr/bin/{app}", app.removeprefix("snap:")}
    hits = [(k, v) for k in ("snaps", "programs") for v in cfg[k] if v in candidates]
    if not hits:
        raise Error(f"{app} is not on the list")
    with open(path) as f:
        lines = f.read().splitlines()
    for key, value in hits:
        head, _, end = section_bounds(lines, key)
        pat = re.compile(rf"\s+-\s+['\"]?{re.escape(value)}['\"]?\s*(#.*)?$")
        lines = lines[:head] + [l for l in lines[head:end] if not pat.match(l)] + lines[end:]
        print(f"Removed {value}.")
    write_checked(path, lines)


def write_checked(path, lines):
    tmp = path + ".new"
    with open(tmp, "w") as f:
        f.write("\n".join(lines) + "\n")
    try:
        load(tmp)
    except Error:
        os.remove(tmp)
        raise
    os.replace(tmp, path)


def main(argv):
    cmd, args = (argv[0], argv[1:]) if argv else ("help", [])
    if cmd == "install" and len(args) == 1:
        install(args[0])
    elif cmd == "apply" and len(args) <= 1:
        apply(*args, quiet=False)
    elif cmd == "status" and len(args) <= 1:
        status(*args)
    elif cmd == "clean" and not args:
        clean()
    elif cmd == "check" and len(args) == 1:
        cfg = load(args[0])
        print(f"{args[0]} is fine: {len(cfg['users'])} user(s), {len(cfg['snaps'])} snaps, "
              f"{len(cfg['programs'])} programs.")
    elif cmd == "add" and len(args) == 2:
        add(*args)
    elif cmd == "remove" and len(args) == 2:
        remove(*args)
    else:
        print(__doc__.strip())
        return 0 if cmd == "help" else 2
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main(sys.argv[1:]))
    except Error as e:
        print(f"lockdown: {e}", file=sys.stderr)
        sys.exit(1)
    except subprocess.CalledProcessError as e:
        print(f"lockdown: {' '.join(e.cmd)} failed: {e.stderr.strip()}", file=sys.stderr)
        sys.exit(1)
