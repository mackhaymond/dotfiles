"""The Brewfile: reading one, comparing it with what is installed, and editing
Brewfile.tmpl to match. Pure: nothing here runs a command or touches a file.

A package is a (kind, name) pair: ("brew", "koekeishiya/formulae/skhd").
"""
import re
from typing import NamedTuple

from common import CheckError

OWNER_TEMPLATE = "{{ .github_username | lower }}"
WRAPPER_TOP = '{{ if eq .chezmoi.os "darwin" -}}'
WRAPPER_END = "{{- end }}"

ENTRY = re.compile(r"""^([a-z_]+)\s+(["'])(.+?)\2(.*?)(\s+\#.*)?$""")
OPTION = re.compile(r"""^(?::?["']?(\w+)["']?\s*=>|(\w+):)\s*(.*)$""", re.S)
IGNORE = re.compile(r"^#\s*mac-state-ignore:(.*)$")

# The options `brew bundle dump` writes, per kind ("url" is a tap's unnamed
# second argument). Any other option is the user's own: the dump says nothing
# about it either way.
DUMPED_OPTIONS = {"tap": {"url", "trusted", "formulae", "casks", "commands"},
                  "brew": {"args", "restart_service", "link", "pin", "trusted"},
                  "cask": {"args", "pin", "trusted"},
                  "cargo": {"source"}, "uv": {"with", "source"}, "mas": {"id"}}
# Dumped, but not a difference worth reporting: `trusted` is this Mac's own
# trust record (for a tap also `formulae`, `casks`, `commands`), and
# `restart_service` whether the service happens to be running.
NOT_COMPARED = {"trusted", "formulae", "casks", "commands", "restart_service"}


class Installed(NamedTuple):
    """What Homebrew says is on this Mac."""
    dumped: list     # the entries of `brew bundle dump`
    listed: list     # the packages of `brew list`: also those that are only a dependency,
                     # which the dump leaves out. Empty when the dump has all that is declared
    unchecked: dict  # {kind: why}, the kinds the dump says nothing about


# ── reading ─────────────────────────────────────────────────────────────────

class Entry:
    """One Brewfile line, with the comment lines right above it.
    `options`: {key: (value, the text as written)}."""

    def __init__(self, kind, name, line, options, trailing):
        self.kind, self.name, self.line = kind, name, line
        self.options, self.trailing, self.comments = options, trailing, []

    @property
    def package(self):
        return self.kind, self.name


def split_options(text):
    """The comma-separated options after a name; commas inside quotes or
    brackets do not split."""
    parts, depth, quote, start = [], 0, None, 0
    for i, c in enumerate(text):
        if quote:
            quote = None if c == quote else quote
        elif c in "\"'":
            quote = c
        elif c in "[{(":
            depth += 1
        elif c in "]})":
            depth -= 1
        elif c == "," and depth == 0:
            parts.append(text[start:i])
            start = i + 1
    parts.append(text[start:])
    return [p.strip() for p in parts if p.strip()]


def parse_entry(line):
    m = ENTRY.match(line)
    if not m:
        return None
    options = {}
    for part in split_options(m.group(4)):
        o = OPTION.match(part)
        key, value = (o.group(1) or o.group(2), o.group(3)) if o else ("url", part)
        options[key] = (value, part)
    trailing = m.group(5) or ""
    return Entry(m.group(1), m.group(3), line[:len(line) - len(trailing)], options, trailing)


def parse_ignore(line):
    """The package of a mac-state-ignore line, None for any other line."""
    m = IGNORE.match(line)
    if not m:
        return None
    parts = m.group(1).split(None, 1)
    if len(parts) != 2:
        raise CheckError("bad line in the Brewfile: %r (want `# mac-state-ignore: <kind> <name>`)" % line)
    return parts[0], parts[1].strip().strip("\"'")


def parse_brewfile(text):
    """(entries, ignored packages)."""
    entries, ignored, comments = [], [], []
    for line in text.splitlines():
        if line.startswith("#"):
            package = parse_ignore(line)
            if package:
                ignored.append(package)
            comments.append(line)
            continue
        entry = parse_entry(line)
        if entry:
            entry.comments = comments
            entries.append(entry)
        comments = []
    return entries, ignored


# ── comparing ───────────────────────────────────────────────────────────────

def means(written, real):
    """Whether a package as the Brewfile writes it is the installed one `real`.
    For brew and cask a bare name means that package from any tap (skhd =
    koekeishiya/formulae/skhd); a full name means that tap's only."""
    (kind, name), (real_kind, real_name) = written, real
    if kind != real_kind:
        return False
    name, real_name = name.lower(), real_name.lower()
    return name == real_name or (kind in ("brew", "cask") and "/" not in name
                                 and real_name.endswith("/" + name))


def any_means(packages, real):
    return any(means(p, real) for p in packages)


def option_value(entry, key):
    """An option in a form that compares, None when it is not set."""
    value = entry.options.get(key, (None,))[0]
    if key == "url":
        # brew writes a tap's URL only when it is not GitHub's usual one.
        value = value or '"https://github.com/%s"' % entry.name.replace("/", "/homebrew-", 1)
        return re.sub(r"(\.git)?/*$", "", value.strip("\"'").lower())
    if value is None:
        return None
    if value.startswith("["):
        return sorted(re.sub("^--", "", a or b) for a, b in re.findall(r""""([^"]*)"|'([^']*)'""", value))
    return re.sub(r"\s+", "", value).replace("'", '"')


def is_instruction(entry, key):
    """A symbol (`link: :overwrite`) says how to install, not what is here."""
    return entry.options.get(key, ("",))[0].startswith(":")


def option_drift(want, have):
    """One line per option that the package here has and its entry does not
    say, or the reverse."""
    lines = []
    for key in sorted(DUMPED_OPTIONS.get(want.kind, set()) - NOT_COMPARED):
        if not is_instruction(want, key) and option_value(want, key) != option_value(have, key):
            declared, live = (e.options.get(key, ("not set",))[0] for e in (want, have))
            lines.append("%s %s: %s is %s, declared %s" % (want.kind, want.name, key, live, declared))
    return lines


def uncheckable_kinds(declared, dumped, have_mas):
    """{kind: why} for the kinds this dump says nothing about. A kind that is
    declared but wholly absent from the dump counts: brew leaves a kind out
    without a word when its tool is not found."""
    why = {} if have_mas else {"mas": "`mas` is not installed"}
    for kind in {e.kind for e in declared} - {e.kind for e in dumped} - set(why):
        why[kind] = "the dump has none at all; is its tool installed?"
    return why


def compare(declared, ignored, here):
    """(packages installed but not declared, packages declared but not
    installed, a line for each thing declared differently)."""
    present = [e.package for e in here.dumped] + here.listed
    missing, different, other_source = [], [], []
    for want in declared:
        if any_means(ignored, want.package):
            continue
        if any(means(want.package, p) for p in present):
            matches = [e for e in here.dumped if means(want.package, e.package)]
            if matches:
                same_name_first = max(matches, key=lambda e: e.name == want.name)
                different += option_drift(want, same_name_first)
            continue
        # A tap's package is declared, and the one here has only the bare name.
        plain = next((p for p in present if means(p, want.package)), None)
        if plain:
            other_source.append(plain)
            different.append("%s %s: the one installed is plain %s, from another source"
                             % (want.kind, want.name, plain[1]))
        elif want.kind not in here.unchecked:
            missing.append(want.package)
    accounted_for = [e.package for e in declared] + other_source + ignored
    undeclared = [e.package for e in here.dumped if not any_means(accounted_for, e.package)]
    return undeclared, missing, different


# ── editing the template ────────────────────────────────────────────────────

class Row:
    """A line of the template, and the entry it holds, if any."""

    def __init__(self, line, entry=None):
        self.line, self.entry = line, entry


def templated(line, owner):
    """The user's own tap in a Brewfile line, written as the template has it."""
    return re.sub(r"""(["']|github\.com[/:])%s/""" % re.escape(owner),
                  lambda m: m.group(1) + OWNER_TEMPLATE + "/", line, flags=re.I)


def merged_line(old, new):
    """`old` brought up to the dump's `new`, with the options kept that the
    dump would never have written."""
    options = {k: text for k, (_, text) in new.options.items()}
    for key, (_, text) in old.options.items():
        if (key not in DUMPED_OPTIONS.get(old.kind, set()) or key == "restart_service"
                or is_instruction(old, key)):
            options[key] = text
    line = ", ".join(['%s "%s"' % new.package] + list(options.values()))
    merged = parse_entry(line)
    keys = set(old.options) | set(merged.options)
    if old.name == new.name and all(option_value(old, k) == option_value(merged, k) for k in keys):
        return old.line
    return line


def same_package(a, b):
    """Whether two names can be one package, whichever of them is the bare one."""
    return means(a, b) or means(b, a)


def parse_template(template, owner):
    """(rows, ignored packages). Refuses a template it does not understand."""
    lines = template.splitlines()
    filled = [l.strip() for l in lines if l.strip()]
    if not filled or filled[0] != WRAPPER_TOP or filled[-1] != WRAPPER_END:
        raise CheckError("Brewfile.tmpl does not start with `%s` and end with `%s`; not touching it"
                         % (WRAPPER_TOP, WRAPPER_END))
    rows, ignored = [], []
    for line in lines:
        rendered = line.replace(OWNER_TEMPLATE, owner)
        entry = parse_entry(rendered)
        if entry and "{{" in rendered:
            raise CheckError("Brewfile.tmpl has a template directive I do not know: " + line)
        package = parse_ignore(rendered)
        if package:
            ignored.append(package)
        rows.append(Row(line, entry))
    return rows, ignored


def comment_start(rows, i):
    """The index of the first of the comment lines right above row `i`."""
    while i > 0 and rows[i - 1].line.startswith("#"):
        i -= 1
    return i


def is_gone(entry, ignored, here):
    return not (entry.kind in here.unchecked
                or any_means(ignored, entry.package)
                or any(means(entry.package, p) for p in here.listed)
                or any(same_package(entry.package, e.package) for e in here.dumped))


def without_gone(rows, ignored, here):
    """(the rows less what is no longer installed, notes)."""
    # Decided on the template as it was, then removed at once: an earlier
    # removal must not change which comments a later entry has.
    gone, notes = set(), []
    for i, row in enumerate(rows):
        if not row.entry or not is_gone(row.entry, ignored, here):
            continue
        gone.add(i)
        comments = [r.line for r in rows[comment_start(rows, i):i]]
        # A lone ignore line or commented-out entry is not a description.
        if len(comments) == 1 and not parse_ignore(comments[0]) and not parse_entry(comments[0].lstrip("# ")):
            gone.add(i - 1)
        elif comments:
            notes.append("removed %s %s; kept the comment above it" % row.entry.package)
    return [r for i, r in enumerate(rows) if i not in gone], notes


def insertion_index(rows, kind, predecessor):
    """Where a new entry goes: after its predecessor in the dump, else before
    the first of its kind, else last."""
    if predecessor:
        return rows.index(predecessor) + 1
    entries = [r for r in rows if r.entry]
    first = next((r for r in entries if r.entry.kind == kind), None)
    if first:
        return comment_start(rows, rows.index(first))
    if entries:
        return rows.index(entries[-1]) + 1
    return next(i for i, r in enumerate(rows) if r.line.strip() == WRAPPER_TOP) + 1


def follow_dump(rows, ignored, dumped, owner):
    """Bring the rows' options up to the dump, and add what is new in it."""
    predecessors = {}
    for new in dumped:
        matches = [r for r in rows if r.entry and same_package(r.entry.package, new.package)]
        for row in matches:
            line = merged_line(row.entry, new)
            if line != row.entry.line:
                row.line = templated(line, owner) + row.entry.trailing
        if matches:
            predecessors[new.kind] = matches[-1]
        elif not any_means(ignored, new.package):
            at = insertion_index(rows, new.kind, predecessors.get(new.kind))
            row = Row(templated(new.line, owner), new)
            rows[at:at] = [Row(c) for c in new.comments] + [row]
            predecessors[new.kind] = row


def rewrite_template(template, owner, here):
    """(new template text, notes): the template with this Mac's packages.

    An edit in place, not a fresh dump, so the wrapper, mac-state-ignore lines
    and the order stay. An entry that is no longer installed goes, and with it
    a comment of exactly one line above (brew's description); a longer one was
    written by hand and stays whole. Options follow the dump where it has a
    say. Kinds the dump says nothing about are left alone."""
    rows, ignored = parse_template(template, owner)
    rows, notes = without_gone(rows, ignored, here)
    follow_dump(rows, ignored, here.dumped, owner)
    return "\n".join(r.line for r in rows) + "\n", notes
