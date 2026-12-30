"""What every mac-state module needs: running a command, reading a file, saying
what went wrong."""
import os
import subprocess
import sys


class CheckError(Exception):
    """Something could not be done. The message is what the user reads."""


def run(cmd, timeout=60, env=None):
    """(exit code, stdout, stderr). A command that cannot run is a CheckError."""
    try:
        p = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.PIPE, timeout=timeout, env=env)
    except FileNotFoundError:
        raise CheckError("%s is not on PATH" % cmd[0])
    except subprocess.TimeoutExpired:
        raise CheckError("`%s` took over %d s" % (" ".join(cmd[:3]), timeout))
    return p.returncode, p.stdout.decode("utf-8", "replace"), p.stderr.decode("utf-8", "replace")


def read_text(path):
    try:
        with open(path, encoding="utf-8") as f:
            return f.read()
    except (OSError, UnicodeDecodeError) as e:
        raise CheckError("cannot read %s: %s" % (tilde(path), e))


def tilde(path):
    home = os.path.expanduser("~")
    return "~" + path[len(home):] if path.startswith(home + "/") else path


def warn(message):
    print("mac-state: %s" % message, file=sys.stderr)


def chezmoi_source():
    code, out, err = run(["chezmoi", "source-path"])
    if code != 0 or not out.strip():
        raise CheckError("`chezmoi source-path` failed: " + err.strip())
    return out.strip()
