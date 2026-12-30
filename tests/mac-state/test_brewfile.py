"""Reading a Brewfile, comparing it, and editing the template."""
import unittest

from support import OWNER, SAME_DUMP, TEMPLATE, entries, installed

import brewfile
from common import CheckError


def rewrite(dump, template=TEMPLATE, listed=(), unchecked=("go", "mas")):
    return brewfile.rewrite_template(template, OWNER, installed(dump, listed, unchecked))


class Names(unittest.TestCase):
    def means(self, kind, written, real):
        return brewfile.means((kind, written), (kind, real))

    def test_a_bare_name_means_any_tap_a_full_one_only_its_own(self):
        for kind in ("brew", "cask"):
            self.assertTrue(self.means(kind, "skhd", "koekeishiya/formulae/skhd"))
            self.assertFalse(self.means(kind, "koekeishiya/formulae/skhd", "skhd"))

    def test_different_packages(self):
        self.assertFalse(self.means("brew", "skhd", "yabai"))
        self.assertFalse(self.means("brew", "a/tap/x", "b/tap/x"))
        self.assertFalse(self.means("brew", "python@3.12", "python@3.13"))
        self.assertFalse(brewfile.means(("brew", "x"), ("cask", "x")))

    def test_other_kinds_need_the_whole_name(self):
        self.assertFalse(self.means("tap", "tap", "a/tap"))
        self.assertFalse(self.means("npm", "pkg", "@scope/pkg"))

    def test_case_is_ignored(self):
        self.assertTrue(self.means("vscode", "MS.Python", "ms.python"))


class Parse(unittest.TestCase):
    def test_entries(self):
        got = entries('tap "a/b", "https://x.y/z.git", trusted: true\n# One\nbrew "c", link: true  # why\n'
                      '\nmas "Some App", id: 12\n# brew "off"\n')
        self.assertEqual([e.package for e in got], [("tap", "a/b"), ("brew", "c"), ("mas", "Some App")])
        self.assertEqual(got[1].comments, ["# One"])
        self.assertEqual((got[1].line, got[1].trailing), ('brew "c", link: true', "  # why"))

    def test_ignore_lines(self):
        _, ignored = brewfile.parse_brewfile('# mac-state-ignore: brew yabai\n#mac-state-ignore: mas "Some App"\n')
        self.assertEqual(ignored, [("brew", "yabai"), ("mas", "Some App")])

    def test_a_malformed_ignore_line_is_an_error(self):
        with self.assertRaises(CheckError):
            brewfile.parse_brewfile("# mac-state-ignore: yabai\n")


class Compare(unittest.TestCase):
    def compare(self, declared, dump="", **here):
        return brewfile.compare(*brewfile.parse_brewfile(declared), installed(dump, **here))

    def test_drift_in_both_directions(self):
        self.assertEqual(self.compare('brew "a"\nbrew "b"\n', 'brew "b"\ncask "c"\n'),
                         ([("cask", "c")], [("brew", "a")], []))

    def test_no_drift(self):
        for declared, dump, here in (
                ('brew "a"\n', 'brew "t/t/a"\n', {}),
                # Ignored: neither missing nor undeclared.
                ("# mac-state-ignore: brew yabai\n", 'brew "k/f/yabai"\n', {}),
                ('# mac-state-ignore: brew yabai\nbrew "k/f/yabai"\n', "", {}),
                # A declared formula that is only a dependency now.
                ('brew "zlib"\n', "", {"listed": [("brew", "zlib")]}),
                ('go "x"\nmas "Y", id: 1\n', "", {"unchecked": ["go", "mas"]})):
            self.assertEqual(self.compare(declared, dump, **here), ([], [], []), declared)

    def test_a_tap_name_against_a_bare_one_is_declared_differently(self):
        for kind in ("brew", "cask"):
            for here in ({"dump": '%s "A"\n' % kind}, {"listed": [(kind, "A")]}):
                self.assertEqual(self.compare('%s "t/t/a", args: ["x"]\n' % kind, **here),
                                 ([], [], [kind + " t/t/a: the one installed is plain A, from another source"]))

    def test_uncheckable_kinds(self):
        got = brewfile.uncheckable_kinds(entries('vscode "a.b"\nbrew "c"\n'), entries('brew "c"\n'), have_mas=False)
        self.assertEqual(set(got), {"go", "mas", "vscode"})
        self.assertNotIn("mas", brewfile.uncheckable_kinds([], [], have_mas=True))


class Options(unittest.TestCase):
    def drift(self, declared, dump):
        return brewfile.compare(*brewfile.parse_brewfile(declared), installed(dump))[2]

    def test_no_drift(self):
        for declared, dump in (
                ('brew "a", args: ["HEAD", "with-x"]', "brew 'a', args: ['with-x','HEAD']"),
                ('brew "a"', 'brew "a", restart_service: :changed, trusted: true'),
                ('brew "a", link: :overwrite, postinstall: "x"', 'brew "a"'),
                ('cask "a", greedy: true', 'cask "a"'),
                ('tap "a/b", "https://github.com/A/homebrew-b.git"', 'tap "a/b", trusted: true'),
                ('uv "a", with: ["b"], source: "x"', 'uv "a", with: ["b"], source: "x"'),
                ('brew "only-declared", pin: true', ""),
                ('# mac-state-ignore: brew a\nbrew "a"', 'brew "a", pin: true')):
            self.assertEqual(self.drift(declared, dump), [], declared)

    def test_drift(self):
        for declared, dump, want in (
                ('tap "a/b"', 'tap "a/b", "https://x.y/z.git"',
                 ['tap a/b: url is "https://x.y/z.git", declared not set']),
                ('brew "a", args: ["HEAD"]', 'brew "t/t/a", pin: true',
                 ['brew a: args is not set, declared ["HEAD"]', "brew a: pin is true, declared not set"]),
                ('brew "a", link: true', 'brew "a", link: false', ["brew a: link is false, declared true"]),
                ('cargo "c", source: "s"', 'cargo "c"', ['cargo c: source is not set, declared "s"']),
                # brew's bundle/extensions/uv/packages.rb dumps `source:`.
                ('uv "a", source: "x"', 'uv "a"', ['uv a: source is not set, declared "x"']),
                ('uv "b"', 'uv "b", source: "y"', ['uv b: source is "y", declared not set'])):
            self.assertEqual(self.drift(declared, dump), want)


class Rewrite(unittest.TestCase):
    def test_no_drift_changes_nothing(self):
        self.assertEqual(rewrite(SAME_DUMP), (TEMPLATE, []))

    def test_new_entries_follow_their_predecessor(self):
        dump = SAME_DUMP.replace("# Beta\n", '# New tool\nbrew "new"\n# Beta\n') + 'npm "@s/p"\n'
        got, _ = rewrite(dump)
        self.assertEqual(got, TEMPLATE.replace("# Beta tool", '# New tool\nbrew "new"\n# Beta tool')
                         .replace("{{- end }}", 'npm "@s/p"\n{{- end }}'))

    def test_new_first_entry_goes_above_the_next_ones_comment(self):
        got, _ = rewrite(SAME_DUMP.replace("# Alpha tool\n", 'brew "aaa"\n# Alpha tool\n'))
        self.assertIn('brew "aaa"\n# Alpha tool\nbrew "alpha"\n', got)

    def test_an_empty_template_is_filled(self):
        empty = "%s\n%s\n" % (brewfile.WRAPPER_TOP, brewfile.WRAPPER_END)
        got, _ = rewrite('# One\nbrew "a"\nbrew "b"\n', template=empty)
        self.assertEqual(got, empty.replace("{{- end", '# One\nbrew "a"\nbrew "b"\n{{- end'))

    def test_removed_entry_takes_its_comment(self):
        got, notes = rewrite(SAME_DUMP.replace('brew "alpha"\n', ""))
        self.assertEqual(got, TEMPLATE.replace('# Alpha tool\nbrew "alpha"\n', ""))
        self.assertEqual(notes, [])

    def test_a_longer_comment_stays_whole_and_is_named(self):
        got, notes = rewrite(SAME_DUMP.replace('brew "modular"\n', "").replace('cask "inkscape"\n', ""))
        self.assertEqual(got, TEMPLATE.replace('brew "modular"\n', "").replace('cask "inkscape"\n', ""))
        self.assertEqual(len(notes), 2)
        self.assertIn("brew modular", notes[0])

    def test_a_lone_special_comment_stays(self):
        for comment in ("# mac-state-ignore: brew yabai\n", '# cask "off"\n'):
            template = TEMPLATE.replace("# Alpha tool\n", comment)
            got, _ = rewrite(SAME_DUMP.replace('brew "alpha"\n', ""), template=template)
            self.assertEqual(got, template.replace('brew "alpha"\n', ""))

    def test_removals_side_by_side_are_judged_on_the_original(self):
        # Once beta is gone its two lines touch alpha2's one: still one.
        template = TEMPLATE.replace("# Hotkeys\n", '# Second\nbrew "alpha2"\n# Hotkeys\n')
        got, notes = rewrite(SAME_DUMP.replace('brew "beta", args: ["HEAD"]\n', ""), template=template)
        self.assertEqual(got, TEMPLATE.replace('brew "beta", args: ["HEAD"]\n', ""))
        self.assertEqual(len(notes), 1)

    def test_options_the_dump_never_writes_survive(self):
        old = ('brew "alpha", restart_service: :always, link: :overwrite, conflicts_with: ["a", "b"], '
               'postinstall: "x, y"  # why\n')
        template = TEMPLATE.replace('brew "alpha"\n', old).replace(
            'cask "inkscape"\n', 'cask "inkscape", greedy: true\n')
        self.assertEqual(rewrite(SAME_DUMP, template=template)[0], template)
        got, _ = rewrite(SAME_DUMP.replace('brew "alpha"\n', 'brew "alpha", args: ["HEAD"], trusted: true\n')
                         .replace('cask "inkscape"\n', 'cask "inkscape", pin: true\n'), template=template)
        line = next(l for l in got.splitlines() if l.startswith('brew "alpha"'))
        for part in ('args: ["HEAD"]', "trusted: true", "restart_service: :always", "link: :overwrite",
                     'conflicts_with: ["a", "b"]', 'postinstall: "x, y"', "  # why"):
            self.assertIn(part, line)
        self.assertIn('cask "inkscape", pin: true, greedy: true\n', got)

    def test_an_option_that_is_gone_from_this_mac_goes(self):
        got, _ = rewrite(SAME_DUMP.replace(', args: ["HEAD"]', ""))
        self.assertEqual(got, TEMPLATE.replace(', args: ["HEAD"]', ""))

    def test_an_ignored_package_is_never_added(self):
        self.assertEqual(rewrite(SAME_DUMP + 'brew "k/formulae/yabai"\n')[0], TEMPLATE)

    def test_unchecked_kinds_are_kept(self):
        self.assertIn('go "example.com/tool"', rewrite(SAME_DUMP)[0])
        got, _ = rewrite(SAME_DUMP.replace('vscode "ms.python"\n', ""), unchecked=("go", "mas", "vscode"))
        self.assertEqual(got, TEMPLATE)

    def test_a_declared_dependency_is_kept(self):
        dump = SAME_DUMP.replace('brew "alpha"\n', "")
        self.assertEqual(rewrite(dump, listed=[("brew", "alpha")])[0], TEMPLATE)

    def test_a_tap_entry_goes_when_only_a_bare_dependency_is_here(self):
        dump = SAME_DUMP.replace('brew "koekeishiya/formulae/skhd"\n', "")
        got, _ = rewrite(dump, listed=[("brew", "skhd")])
        self.assertEqual(got, TEMPLATE.replace('# Hotkeys\nbrew "koekeishiya/formulae/skhd"\n', ""))

    def test_changed_names_and_options_follow_the_dump(self):
        got, _ = rewrite(SAME_DUMP.replace('tap "someone/formulae"', 'tap "someone/formulae", trusted: true')
                         .replace('"koekeishiya/formulae/skhd"', '"skhd"'))
        self.assertIn('tap "{{ .github_username | lower }}/formulae", trusted: true\n', got)
        self.assertIn('# Hotkeys\nbrew "skhd"\n', got)

    def test_own_tap_is_templated_in_new_entries(self):
        got, _ = rewrite(SAME_DUMP + 'cask "someone/formulae/awake"\n'
                         'tap "z/z", "https://github.com/Someone/homebrew-z"\n')
        self.assertIn('cask "{{ .github_username | lower }}/formulae/awake"\n', got)
        self.assertIn('"https://github.com/{{ .github_username | lower }}/homebrew-z"', got)
        self.assertNotIn("someone", got.lower())

    def test_another_name_that_starts_like_the_owner_is_not_templated(self):
        self.assertEqual(brewfile.templated('brew "someone-else/x/y"', OWNER), 'brew "someone-else/x/y"')

    def test_a_second_rewrite_changes_nothing(self):
        dump = SAME_DUMP.replace('brew "alpha"\n', 'brew "zed"\n') + 'npm "p"\n'
        once, _ = rewrite(dump)
        self.assertEqual(rewrite(dump, template=once), (once, []))

    def test_refuses_a_template_it_does_not_understand(self):
        for bad in (TEMPLATE.replace("{{- end }}\n", ""), 'brew "a"\n', "",
                    TEMPLATE.replace('"alpha"', '"{{ .other }}"')):
            with self.assertRaises(CheckError):
                rewrite(SAME_DUMP, template=bad)


if __name__ == "__main__":
    unittest.main()
