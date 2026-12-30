"""macOS settings: the `defaults write` lines of the repo's script against
`defaults read`."""
import os
import re
import shlex

from common import CheckError, chezmoi_source, read_text, run

SCRIPT = ".chezmoiscripts/run_once_after_set-macos-defaults.sh.tmpl"
DIFFERENT = "different from the repo"

TYPES = {"-bool": "bool", "-boolean": "bool", "-int": "number", "-integer": "number",
         "-float": "number", "-string": "string"}
BOOLS = {"1": True, "true": True, "yes": True, "0": False, "false": False, "no": False}


def parse_script(text, home):
    """({(domain, key): (type, value)}, the `defaults write` lines it could
    not read)."""
    wanted, unread = {}, []
    for line in text.splitlines():
        line = line.strip()
        if not re.match(r"defaults\s+write\s", line):
            continue
        try:
            words = shlex.split(line, comments=True)
        except ValueError:
            words = []
        if len(words) == 6 and words[4] in TYPES:
            _, _, domain, key, flag, value = words
            value = value.replace("${HOME}", home).replace("$HOME", home)
            if "$" not in value and "{{" not in value:
                wanted[(domain, key)] = (TYPES[flag], value)
                continue
        unread.append(line)
    return wanted, unread


def matches(kind, want, have, home):
    """`want` as the script writes it, `have` as `defaults read` prints it."""
    if kind == "bool":
        want, have = (BOOLS.get(v.strip().lower()) for v in (want, have))
        return have is not None and have == want
    if kind == "number":
        try:
            return float(have) == float(want)
        except ValueError:
            return False
    want, have = (home + v[1:] if v.startswith("~/") else v for v in (want, have))
    return have == want


def read_default(domain, key):
    """The live value as text, None when it is not set."""
    code, out, err = run(["defaults", "read", domain, key])
    if code == 0:
        return out[:-1] if out.endswith("\n") else out
    if "does not exist" in err:
        return None
    raise CheckError("`defaults read %s %s` failed: %s" % (domain, key, err.strip()))


def check(section):
    home = os.path.expanduser("~")
    wanted, unread = parse_script(read_text(os.path.join(chezmoi_source(), SCRIPT)), home)
    section.errors += ["cannot read this line of the defaults script: " + l for l in unread]
    if not wanted:
        raise CheckError("no `defaults write` lines in " + SCRIPT)
    for (domain, key), (kind, want) in wanted.items():
        try:
            have = read_default(domain, key)
        except CheckError as e:
            section.errors.append(str(e))
            continue
        if have is None:
            section.add(DIFFERENT, "%s %s: not set, repo says %s" % (domain, key, want))
        elif not matches(kind, want, have, home):
            section.add(DIFFERENT, "%s %s: is %s, repo says %s" % (domain, key, have, want))
