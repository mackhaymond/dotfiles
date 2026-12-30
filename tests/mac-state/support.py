"""Shared by the mac-state tests: makes the library importable, and a Brewfile
template with the dump that matches it.

  cd ~/.local/share/chezmoi && /usr/bin/python3 -m unittest discover -s tests/mac-state

No test runs brew, launchctl, defaults or the real chezmoi.
"""
import contextlib
import io
import os
import sys

sys.dont_write_bytecode = True  # no __pycache__ among the sources
REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(REPO, "dot_local/lib/mac-state"))

import brewfile

OWNER = "someone"
TEMPLATE = """{{ if eq .chezmoi.os "darwin" -}}
tap "a/tap"
tap "{{ .github_username | lower }}/formulae"
# Alpha tool
brew "alpha"
# Beta tool (kept for its odd flags,
# see the wiki)
brew "beta", args: ["HEAD"]
# Hotkeys
brew "koekeishiya/formulae/skhd"
# mac-state-ignore: brew yabai
# yabai is not here on purpose: a patched keg.
# Modular tool
brew "modular"
brew "{{ .github_username | lower }}/formulae/macblock"
# Broken upstream:
# cask "x/y/broken"
# Drawing
cask "inkscape"
vscode "ms.python"
go "example.com/tool"
{{- end }}
"""
SAME_DUMP = """tap "a/tap"
tap "someone/formulae"
# Alpha tool
brew "alpha"
# Beta
brew "beta", args: ["HEAD"]
# Hotkeys
brew "koekeishiya/formulae/skhd"
# Modular tool
brew "modular"
brew "someone/formulae/macblock"
# Drawing
cask "inkscape"
vscode "ms.python"
"""


def entries(text):
    return brewfile.parse_brewfile(text)[0]


def installed(dump="", listed=(), unchecked=()):
    return brewfile.Installed(entries(dump), list(listed), dict.fromkeys(unchecked, "why"))


@contextlib.contextmanager
def captured():
    """Everything printed, stdout and stderr together."""
    out = io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
        yield out
