"""Packages: asks Homebrew what is installed, for the check and for `snapshot`.
What the answers mean is decided in brewfile.py."""
import difflib
import glob
import os
import re
import shutil
import sys
import tempfile

import brewfile
from common import CheckError, chezmoi_source, read_text, run, tilde, warn

# `brew bundle` finds each package manager (code, cargo, uv, npm) on PATH, and
# without `code` it tries `cursor`, which fails the dump. launchd's PATH is
# short, so the places they live are always added.
BREW_PATH = ("/opt/homebrew/bin", "/usr/local/bin", "~/.local/bin", "~/.cargo/bin",
             "/usr/bin", "/bin", "/usr/sbin", "/sbin")

UNDECLARED = "installed, not declared"
MISSING = "declared, not installed"
DIFFERENT = "declared differently"

UV_RECEIPTS = "~/.local/share/uv/tools/*/uv-receipt.toml"
FROM_FOLDER = re.compile(r'name = "([^"]+)"[^}]*?\b(?:directory|editable|path) = "([^"]+)"')


def brew_env():
    # HOMEBREW_BUNDLE_* can switch kinds off; the dump must be complete.
    env = {k: v for k, v in os.environ.items() if not k.startswith("HOMEBREW_BUNDLE_")}
    env["HOMEBREW_NO_AUTO_UPDATE"] = "1"
    # brew keeps the trusted taps under XDG_CONFIG_HOME; without it (launchd)
    # the dump loses every `trusted: true`.
    env.setdefault("XDG_CONFIG_HOME", os.path.expanduser("~/.config"))
    path = [p for p in env.get("PATH", "").split(":") if p]
    path += [p for p in map(os.path.expanduser, BREW_PATH) if p not in path]
    env["PATH"] = ":".join(path)
    return env


def brew(args, timeout, env):
    """The output of a brew command."""
    code, out, err = run(["brew"] + args, timeout=timeout, env=env)
    if code != 0:
        lines = [l.strip() for l in err.splitlines() if l.strip()]
        errors = [l for l in lines if l.startswith("Error:")]
        why = errors[0] if errors else lines[-1] if lines else "no message"
        raise CheckError("`brew %s` failed: %s" % (" ".join(args[:2]), why))
    return out


def read_installed(declared):
    env = brew_env()
    with tempfile.TemporaryDirectory(prefix="mac-state-") as tmp:
        path = os.path.join(tmp, "Brewfile")
        brew(["bundle", "dump", "--force", "--file=" + path], 300, env)
        dumped, _ = brewfile.parse_brewfile(read_text(path))
    # Asked only when something declared is not in the dump: it takes a while.
    listed = []
    for kind, flag in (("brew", "--formula"), ("cask", "--cask")):
        if any(e.kind == kind and not any(brewfile.means(e.package, d.package) for d in dumped)
               for e in declared):
            names = brew(["list", flag, "--full-name", "-1"], 120, env).split()
            listed += [(kind, n) for n in names]
    have_mas = shutil.which("mas", path=env["PATH"]) is not None
    return brewfile.Installed(dumped, listed, brewfile.uncheckable_kinds(declared, dumped, have_mas))


def uv_tools_from_folders():
    """[(tool, folder)]: uv tools built from a folder on this Mac. The dump
    lists them like any other, so a new Mac would get the public version."""
    found = []
    for receipt in sorted(glob.glob(os.path.expanduser(UV_RECEIPTS))):
        tool = os.path.basename(os.path.dirname(receipt))
        found += [(name, folder) for name, folder in FROM_FOLDER.findall(read_text(receipt)) if name == tool]
    return found


def check(section):
    declared, ignored = brewfile.parse_brewfile(read_text(os.path.expanduser("~/Brewfile")))
    here = read_installed(declared)
    declared_kinds = {e.kind for e in declared}
    for kind, why in sorted(here.unchecked.items()):
        # A gap matters only when the Brewfile has something in it.
        (section.errors if kind in declared_kinds else section.notes).append(
            "%s not checked: %s" % (kind, why))
    undeclared, missing, different = brewfile.compare(declared, ignored, here)
    for package in undeclared:
        section.add_package(UNDECLARED, package)
    for package in missing:
        section.add_package(MISSING, package)
    for line in different:
        section.add(DIFFERENT, line)
    for tool, folder in uv_tools_from_folders():
        if ("uv", tool) not in ignored:
            section.add(DIFFERENT, "uv %s: installed from %s, which a Brewfile cannot say" % (tool, tilde(folder)))


def replace_unless_changed(path, old, new):
    """Write `new` over a file that still says `old`."""
    # A dot name: chezmoi ignores it if it ever looks at this moment.
    tmp = os.path.join(os.path.dirname(path), ".%s.%d" % (os.path.basename(path), os.getpid()))
    try:
        with open(tmp, "w", encoding="utf-8") as f:
            f.write(new)
        os.chmod(tmp, os.stat(path).st_mode & 0o777)
        # Asking brew takes a while, and others edit this file too.
        if read_text(path) != old:
            raise CheckError("%s changed while this ran; nothing written. Run it again."
                             % os.path.basename(path))
        os.replace(tmp, path)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)


def snapshot(write):
    """Print Brewfile.tmpl's diff to what this Mac has, or write it."""
    path = os.path.join(chezmoi_source(), "Brewfile.tmpl")
    old = read_text(path)
    code, owner, err = run(["chezmoi", "execute-template", brewfile.OWNER_TEMPLATE])
    owner = owner.strip()
    if code != 0 or not owner:
        raise CheckError("cannot render %s: %s" % (brewfile.OWNER_TEMPLATE, err.strip()))
    declared, _ = brewfile.parse_brewfile(old.replace(brewfile.OWNER_TEMPLATE, owner))
    here = read_installed(declared)
    new, notes = brewfile.rewrite_template(old, owner, here)
    declared_kinds = {e.kind for e in declared}
    notes += ["%s entries kept as they are: %s" % (kind, why)
              for kind, why in sorted(here.unchecked.items()) if kind in declared_kinds]
    for note in notes:
        warn(note)
    if new == old:
        print("Brewfile.tmpl already matches this Mac.")
    elif write:
        replace_unless_changed(path, old, new)
        print("Wrote %s. Review it with git diff, then commit." % tilde(path))
    else:
        sys.stdout.writelines(difflib.unified_diff(
            old.splitlines(True), new.splitlines(True), "Brewfile.tmpl", "Brewfile.tmpl (this Mac)"))
