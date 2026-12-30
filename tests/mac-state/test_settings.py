"""The `defaults write` lines of the repo's script, read and compared."""
import os
import unittest

from support import REPO

import settings


class Settings(unittest.TestCase):
    def test_parse(self):
        wanted, unread = settings.parse_script(
            '# defaults write no no -int 1\n'
            'defaults write NSGlobalDomain KeyRepeat -int 2\n'
            'defaults write com.apple.dock autohide-delay -float 0.0  # now\n'
            'defaults write com.apple.finder ShowPathbar -bool true\n'
            'defaults write com.apple.screencapture location -string "$HOME/My Pictures"\n'
            'mkdir -p "$HOME/x"\n', "/Users/x")
        self.assertEqual(unread, [])
        self.assertEqual(wanted, {
            ("NSGlobalDomain", "KeyRepeat"): ("number", "2"),
            ("com.apple.dock", "autohide-delay"): ("number", "0.0"),
            ("com.apple.finder", "ShowPathbar"): ("bool", "true"),
            ("com.apple.screencapture", "location"): ("string", "/Users/x/My Pictures")})

    def test_lines_it_cannot_read_are_named(self):
        lines = ["defaults write d k -array a b", 'defaults write d k -string "$OTHER"',
                 "defaults write d k v", 'defaults write d k -string "open']
        self.assertEqual(settings.parse_script("\n".join(lines), "/Users/x"), ({}, lines))

    def test_the_repos_own_script_parses_completely(self):
        with open(os.path.join(REPO, settings.SCRIPT), encoding="utf-8") as f:
            text = f.read()
        wanted, unread = settings.parse_script(text, "/Users/x")
        self.assertEqual(unread, [])
        self.assertEqual(len(wanted), sum(l.startswith("defaults write") for l in text.splitlines()))

    def test_matches(self):
        same = [("bool", "true", "1"), ("bool", "false", "0"), ("bool", "true", "YES"),
                ("number", "0.0", "0"), ("number", "0.5", "0.50"), ("number", "64", "64"),
                ("string", "Dark", "Dark"), ("string", "/Users/x/P", "~/P")]
        differs = [("bool", "true", "0"), ("bool", "false", "junk"), ("number", "2", "3"),
                   ("number", "0", "off"), ("string", "Dark", "dark"), ("string", "1", "1.0")]
        for case in same:
            self.assertTrue(settings.matches(*case, home="/Users/x"), case)
        for case in differs:
            self.assertFalse(settings.matches(*case, home="/Users/x"), case)


if __name__ == "__main__":
    unittest.main()
