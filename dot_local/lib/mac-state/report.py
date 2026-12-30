"""The report: one section per check, and the forms it is told in."""
import textwrap

from common import CheckError


class Section:
    """One check's result.
      drift   {heading: [line, ...]}: counts, and is worth a notification
      errors  what could not be checked
      notes   good to know, never counted"""

    def __init__(self, name):
        self.name, self.drift, self.errors, self.notes = name, {}, [], []
        self.package_headings = set()

    def add(self, heading, line):
        self.drift.setdefault(heading, []).append(line)

    def add_package(self, heading, package):
        """A line that is only a (kind, name): these print as a list per kind."""
        self.package_headings.add(heading)
        self.add(heading, "%s %s" % package)

    @property
    def count(self):
        return sum(len(lines) for lines in self.drift.values())


def run_checks(checks):
    """The sections of [(name, function that fills one in)]."""
    sections = []
    for name, check in checks:
        section = Section(name)
        try:
            check(section)
        except CheckError as e:
            section.errors.append(str(e))
        except Exception as e:  # a bug in one section must not hide the others
            section.errors.append("%s: %s" % (type(e).__name__, e))
        sections.append(section)
    return sections


def exit_code(sections):
    if any(s.errors for s in sections):
        return 2
    return 1 if any(s.count for s in sections) else 0


def summary(sections):
    """One line for the notification: counts, and what could not be checked."""
    drift = ", ".join("%s %d" % (s.name, s.count) for s in sections if s.count)
    failed = ", ".join(s.name for s in sections if s.errors)
    parts = ["Drift from the repo: %s." % drift] if drift else []
    parts += ["Could not fully check: %s." % failed] if failed else []
    return " ".join(parts + ["Run `mac-state check`."])


def as_json(sections):
    return {"exit": exit_code(sections), "sections": [
        {"name": s.name, "drift": s.drift, "errors": s.errors, "notes": s.notes} for s in sections]}


def render(sections):
    out = []
    for s in sections:
        state = ["%d drift" % s.count] if s.count else []
        state += ["could not check everything"] if s.errors else []
        out.append("%s: %s" % (s.name, ", ".join(state) or "ok"))
        out += ["  ! " + e for e in s.errors]
        for heading, lines in s.drift.items():
            out.append("  %s (%d)" % (heading, len(lines)))
            out += ["    " + l for l in (by_kind(lines) if heading in s.package_headings else lines)]
        out += ["  (%s)" % n for n in s.notes]
    return "\n".join(out)


def by_kind(lines):
    """`kind name` lines as wrapped `kind: a, b, c` ones."""
    kinds = {}
    for line in lines:
        kind, name = line.split(" ", 1)
        kinds.setdefault(kind, []).append(name)
    out = []
    for kind, names in kinds.items():
        out += textwrap.wrap("%s: %s" % (kind, ", ".join(names)), 96, subsequent_indent="  ",
                             break_long_words=False, break_on_hyphens=False)
    return out
