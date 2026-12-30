"""`services install`: runs the installers of services whose plist is missing,
and refuses whenever that could stop, replace or rebuild something that is here.

A step is (shell command, the folder it runs in, or None for ~).
"""
import glob
import os
import re
import shlex
import subprocess
import sys

from common import CheckError, chezmoi_source, read_text, tilde, warn
from services import has_plist, is_loaded


# ── what an install consists of ─────────────────────────────────────────────

def chezmoi_script_for(label, scripts):
    """The one script of {path: text} that installs `label`, by a mention
    outside a comment."""
    word = re.compile(r"(?<![\w.-])%s(?![\w-])" % re.escape(label))
    hits = [path for path, text in sorted(scripts.items())
            if any(word.search(l) for l in text.splitlines() if not l.lstrip().startswith("#"))]
    if len(hits) != 1:
        raise CheckError("%s: %s chezmoi script names it, so there is nothing to run; if something "
                         "else installs it, its row should say `manual: ...`"
                         % (label, "more than one" if hits else "no"))
    return hits[0]


def chezmoi_scripts(services):
    """({label: script path}, {label: why there is none}) for the services
    whose install is `chezmoi`."""
    found, unfound = {}, {}
    wanted = [s.label for s in services if s.install == "chezmoi"]
    if wanted:
        paths = glob.glob(os.path.join(chezmoi_source(), ".chezmoiscripts/*"))
        texts = {p: read_text(p) for p in paths}
        for label in wanted:
            try:
                found[label] = chezmoi_script_for(label, texts)
            except CheckError as e:
                unfound[label] = str(e)
    return found, unfound


def install_steps(service, script):
    """`script`: its chezmoi script, for a row whose install is `chezmoi`."""
    steps = []
    if service.folder and not os.path.isdir(service.folder):
        if service.remote == "-":
            raise CheckError("%s: %s is missing and has no remote to clone" % (service.label, service.source))
        steps.append(("git clone -- %s %s" % (shlex.quote(service.remote), shlex.quote(service.folder)), None))
    if service.install == "chezmoi":
        # `chezmoi apply` would not re-run an unchanged run_onchange script.
        steps.append(("set -o pipefail; chezmoi execute-template < %s | bash" % shlex.quote(script), None))
    else:
        steps.append((service.install, service.folder))
    return steps


def by_hand(steps):
    return " && ".join("(cd %s && %s)" % (shlex.quote(folder), c) if folder else "(%s)" % c
                       for c, folder in steps)


# ── what must not be installed ──────────────────────────────────────────────

def same_installer(services, scripts):
    """{label: the other services its installer also handles}: the same source
    folder, the same chezmoi script or the same command run from ~."""
    keys = {}
    for s in services:
        keys[s.label] = {s.folder, scripts.get(s.label)} - {None}
        if s.folder is None and s.install != "chezmoi" and s.manual is None:
            keys[s.label].add(("command", s.install))
    return {s.label: [o for o in services if o is not s and keys[o.label] & keys[s.label]]
            for s in services}


def refusal(service, siblings):
    """Why running the installer could harm something that is here, or None."""
    if is_loaded(service.label):
        return "it is running although its plist is gone; installing could restart it"
    for s in [service] + siblings:
        if s.artifact and os.path.lexists(s.artifact):
            return "%s exists, and rebuilding it could lose its macOS permissions" % tilde(s.artifact)
    present = [s.label for s in siblings if has_plist(s.label) or is_loaded(s.label)]
    if present:
        return "its installer also handles %s, which could be stopped or replaced" % ", ".join(present)
    return None


def plan_install(service, siblings, script):
    """The steps that install a missing service. Raises CheckError, with the
    reason and the command to run by hand, when it must not be installed."""
    if has_plist(service.label):
        raise CheckError("%s: already installed (its plist exists); nothing run" % service.label)
    if service.manual is not None:
        raise CheckError("%s: to be done by hand: %s" % (service.label, service.manual))
    steps = install_steps(service, script)
    reason = refusal(service, siblings)
    if reason:
        raise CheckError("%s: not installed: %s. By hand, when that is fine:\n    %s"
                         % (service.label, reason, by_hand(steps)))
    return steps


# ── doing it ────────────────────────────────────────────────────────────────

def plan_all(services, chosen):
    """([(label, steps)], whether every one of `chosen` got a plan)."""
    scripts, unfound = chezmoi_scripts(services)
    siblings = same_installer(services, scripts)
    plans = []
    for s in chosen:
        try:
            if s.label in unfound:
                raise CheckError(unfound[s.label])
            plans.append((s.label, plan_install(s, siblings[s.label], scripts.get(s.label))))
        except CheckError as e:
            warn(e)
    return plans, len(plans) == len(chosen)


def run_step(step):
    command, folder = step
    try:
        return subprocess.run(["/bin/bash", "-c", command], cwd=folder or os.path.expanduser("~")).returncode
    except OSError as e:
        warn(e)
        return 1


def run_plans(plans):
    """Whether every plan worked. Services that share a folder or an installer
    share its one run."""
    codes = {}

    def works(step):
        if step not in codes:
            codes[step] = run_step(step)
        return codes[step] == 0

    # All the clones first: a shared chezmoi script needs every one of them.
    for _, steps in plans:
        for clone in steps[:-1]:
            works(clone)
    all_worked = True
    for label, steps in plans:
        failed = next((step for step in steps if not works(step)), None)
        if failed:
            warn("%s: `%s` failed (%d)" % (label, failed[0], codes[failed]))
        elif not has_plist(label):
            warn("%s: the install ran, but there is still no plist" % label)
        else:
            print("%s: installed" % label, flush=True)
            continue
        all_worked = False
    return all_worked


def install(services, label=None):
    """Install one service, or with no label every missing one. Returns
    whether all of them are installed now."""
    if label is None:
        chosen = [s for s in services if not has_plist(s.label)]
    else:
        chosen = [s for s in services if s.label == label]
        if not chosen:
            raise CheckError("%s is not in the services list" % label)
    if not chosen:
        print("Nothing is missing.")
        return True

    # Everything is planned before anything runs, so "already here" means here
    # before this command, not installed by it a moment ago.
    plans, all_planned = plan_all(services, chosen)
    for name, steps in plans:
        for command, folder in steps:
            print("%s: %s%s" % (name, command, "   (in %s)" % tilde(folder) if folder else ""))
    sys.stdout.flush()
    return run_plans(plans) and all_planned
