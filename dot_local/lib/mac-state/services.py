"""Services: the list in services.tsv against ~/Library/LaunchAgents, launchctl
and the repos the services are built from. Read-only; installs.py installs."""
import glob
import os
import plistlib

import repos
from common import CheckError, read_text, run, tilde, warn

AGENT_GLOBS = ("com.mackhaymond.*.plist", "co.mackhaymond.*.plist")

# `launchctl print` for a label the domain does not have.
LAUNCHCTL_NOT_FOUND = 113


# ── the list ────────────────────────────────────────────────────────────────

class Service:
    """A row of services.tsv. `folder`: the source folder, None for `chezmoi`.
    `artifact`: a path, or None. `manual`: what to do by hand, or None."""

    def __init__(self, label, source, install, remote, artifact="-"):
        self.label, self.source, self.install, self.remote = label, source, install, remote
        self.folder = None if source == "chezmoi" else os.path.normpath(os.path.expanduser(source))
        self.artifact = None if artifact == "-" else os.path.expanduser(artifact)
        self.manual = install[len("manual:"):].strip() if install.startswith("manual:") else None


def parse_services(text):
    services = []
    for n, line in enumerate(text.splitlines(), 1):
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        cols = [c.strip() for c in line.split("\t")]
        where = "services list, line %d: " % n
        if len(cols) not in (4, 5) or not all(cols):
            raise CheckError(where + "want 5 tab-separated columns (or 4), none empty; found %d"
                             % len([c for c in cols if c]))
        service = Service(*cols)
        if service.source != "chezmoi" and not service.source.startswith("~/"):
            raise CheckError(where + "source must be `chezmoi` or start with ~/")
        if len(cols) == 5 and cols[4] != "-" and not cols[4].startswith("~/"):
            raise CheckError(where + "artifact must be `-` or start with ~/")
        if service.manual == "":
            raise CheckError(where + "`manual:` needs the instruction after it")
        if any(s.label == service.label for s in services):
            raise CheckError(where + service.label + " is listed twice")
        services.append(service)
    return services


def read_services():
    path = os.environ.get("MAC_STATE_SERVICES") or os.path.expanduser("~/.config/mac-state/services.tsv")
    return parse_services(read_text(path))


# ── what is here ────────────────────────────────────────────────────────────

def plist_path(label):
    return os.path.expanduser("~/Library/LaunchAgents/%s.plist" % label)


def has_plist(label):
    return os.path.exists(plist_path(label))


def live_labels():
    paths = [p for g in AGENT_GLOBS for p in glob.glob(os.path.expanduser("~/Library/LaunchAgents/" + g))]
    return sorted(os.path.basename(p)[:-len(".plist")] for p in paths)


def is_loaded(label):
    code, _, err = run(["launchctl", "print", "gui/%d/%s" % (os.getuid(), label)])
    if code in (0, LAUNCHCTL_NOT_FOUND):
        return code == 0
    raise CheckError("`launchctl print` for %s failed (%d): %s" % (label, code, err.strip()))


def missing_program(plist):
    """The program a parsed plist starts, when it is an absolute path to nothing."""
    program = plist.get("Program") or (plist.get("ProgramArguments") or [""])[0]
    return program if program.startswith("/") and not os.path.exists(program) else None


def agent_issues(label):
    if not has_plist(label):
        return ["no plist"]
    try:
        with open(plist_path(label), "rb") as f:
            missing = missing_program(plistlib.load(f))
    except Exception as e:  # plistlib raises expat, value and type errors alike
        return ["unreadable plist: %s" % e]
    issues = [] if is_loaded(label) else ["not loaded"]
    return issues + (["its program is gone: " + tilde(missing)] if missing else [])


# ── the check and the table ─────────────────────────────────────────────────

def source_folders(services):
    """Each once: one repo can hold several services."""
    return list(dict.fromkeys(s.folder for s in services if s.folder))


def look(services):
    """({label: what is wrong with its LaunchAgent}, {folder: what is wrong
    with the repo, or None}, errors). The labels are the listed ones, then
    those of plists that are not in the list."""
    agents, folders, errors = {}, {}, []
    for s in services:
        try:
            agents[s.label] = agent_issues(s.label)
        except CheckError as e:
            agents[s.label] = []
            errors.append(str(e))
    for label in live_labels():
        agents.setdefault(label, ["not in the services list"])
    for folder in source_folders(services):
        try:
            folders[folder] = repos.issue(folder)
        except CheckError as e:
            folders[folder] = None
            errors.append(str(e))
    return agents, folders, errors


def check(section):
    services = read_services()
    agents, folders, errors = look(services)
    section.errors += errors
    for label, issues in agents.items():
        for issue in issues:
            section.add("LaunchAgents", "%s: %s" % (label, issue))
    for folder, issue in folders.items():
        if issue:
            section.add("source repos", "%s: %s" % (tilde(folder), issue))
    # Work in progress is normal: a note, never drift. So is a look that fails.
    for folder in folders:
        try:
            work = repos.work_in_progress(folder)
        except CheckError as e:
            work = "could not look (%s)" % e
        if work:
            section.notes.append("only on this Mac: %s: %s" % (tilde(folder), work))


def print_table():
    """Each service and its state. Returns whether all of it could be read."""
    services = read_services()
    agents, folders, errors = look(services)
    listed = {s.label: s for s in services}
    table = [("LABEL", "SOURCE", "STATE")]
    for label, issues in agents.items():
        service = listed.get(label)
        repo_issue = folders.get(service.folder) if service else None
        state = ", ".join(issues + ([repo_issue] if repo_issue else []))
        table.append((label, service.source if service else "?", state or "ok"))
    widths = [max(len(row[c]) for row in table) for c in (0, 1)]
    for label, source, state in table:
        print("%-*s  %-*s  %s" % (widths[0], label, widths[1], source, state))
    for e in errors:
        warn(e)
    return not errors
