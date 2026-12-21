"""usage-events-sync.py: finding one-off usage events. No network, no model."""
import http.client
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
import urllib.error

SCRIPTS = Path(__file__).resolve().parents[1] / 'scripts'
PATH = next(p for p in (SCRIPTS / 'usage-events-sync.py', SCRIPTS / 'executable_usage-events-sync.py') if p.exists())
spec = importlib.util.spec_from_file_location('usage_events_sync', PATH)
sync = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sync)

NOW = sync.epoch('2026-12-22T00:00:00Z')
SLUG = '/en/articles/1-holiday-usage-promotion'
URL = sync.HELP + SLUG
GOOD = {'from': '2026-12-21T19:00:00Z', 'until': '2027-01-04T00:00:00Z', 'usage_multiplier': 2,
        'applies_to_plan': True, 'all_hours': True, 'all_limits': True}


class SyncTests(unittest.TestCase):
    def setUp(self):
        self.search = f'<a href="{SLUG}">x</a><a href="/en/articles/2-coupon-promotion">y</a>'
        self.article = 'Updated today Usage goes twice as far'
        self.answer = [GOOD]
        self.notes = 'x' * 6000
        self.calls, self.logs = [], []
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        for name, value in (('fetch', self.fetch), ('extract', self.extract),
                            ('HOME', Path(tmp.name)), ('CACHE', Path(tmp.name))):
            self.addCleanup(setattr, sync, name, getattr(sync, name))
            setattr(sync, name, value)

    def fetch(self, url):
        page = self.search if '?q=' in url else self.article if url == URL else self.notes
        if isinstance(page, Exception):
            raise page
        return page

    def extract(self, product, plan, text):
        self.calls.append(product)
        if isinstance(self.answer, Exception):
            raise self.answer
        return self.answer

    def run_sync(self, old=None, now=NOW):
        return sync.sync(old or {}, now, self.logs.append)

    def test_found_and_read_once(self):
        new, complete = self.run_sync()
        self.assertTrue(complete)
        self.assertEqual(new['events'], [{'provider': 'claude', 'from': GOOD['from'], 'until': GOOD['until'],
                                          'source': URL, 'cost': 0.5, 'label': '2× usage'}])
        self.assertEqual(self.calls, ['Claude'])          # nothing about offers in the Codex notes
        self.article = 'Updated yesterday Usage goes twice as far'
        self.assertEqual(self.run_sync(json.loads(json.dumps(new))), (new, True))
        self.assertEqual(self.calls, ['Claude'])          # unchanged page: no model
        self.article = 'Extended to January 10'
        self.answer = [dict(GOOD, until='2027-01-11T00:00:00Z')]
        self.assertEqual(self.run_sync(new)[0]['events'][0]['until'], '2027-01-11T00:00:00Z')

    def test_failures_keep_what_was_known(self):
        new, _ = self.run_sync()
        for attr, broken in (('search', urllib.error.URLError('down')), ('search', '<html>blocked</html>'),
                             ('search', http.client.IncompleteRead(b'')),
                             ('article', urllib.error.HTTPError(URL, 503, 'x', {}, None))):
            good = getattr(self, attr)
            setattr(self, attr, broken)
            again, complete = self.run_sync(new)
            self.assertEqual((again['events'], complete), (new['events'], False), attr)
            setattr(self, attr, good)
        self.article, self.answer = 'changed', ValueError('no answer')
        again, complete = self.run_sync(new)
        self.assertEqual((again['events'], complete), (new['events'], False))

    def test_gone_unlisted_and_expired(self):
        new, _ = self.run_sync()
        self.search = '<a href="/en/articles/3-something">x</a>'
        self.assertEqual(self.run_sync(new)[0]['events'], new['events'])   # still running, just unlisted
        self.article = urllib.error.HTTPError(URL, 404, 'x', {}, None)
        self.assertEqual(self.run_sync(new)[0]['events'], [])
        self.setUp()
        # Over, but a week it partly covered is still open: kept 8 days, even
        # when its page is gone or no longer lists it.
        end = sync.epoch(GOOD['until'])
        for article, answer in (('Updated today Usage goes twice as far', [GOOD]), ('offer over', []),
                                (urllib.error.HTTPError(URL, 404, 'x', {}, None), [])):
            self.article, self.answer = article, answer
            self.assertEqual(self.run_sync(new, now=end + 7 * 86400)[0]['events'], new['events'])
            self.assertEqual(self.run_sync(new, now=end + 8 * 86400)[0]['events'], [])

    def test_answers_are_checked(self):
        for change, why in (({'usage_multiplier': 1}, 'not a plausible multiplier'),
                            ({'usage_multiplier': 500}, 'not a plausible multiplier'),
                            ({'until': '2030-01-01T00:00:00Z'}, 'not a plausible length'),
                            ({'from': 'soon'}, 'unreadable'), ({'until': None}, 'unreadable'),
                            ({'applies_to_plan': False}, 'not for this plan'),
                            ({'all_hours': False}, 'only some hours'),
                            ({'all_limits': False}, 'only some limits')):
            self.answer = [dict(GOOD, **change)]
            new, complete = self.run_sync()
            self.assertEqual((new['events'], [s['why'] for s in new['skipped']], complete), ([], [why], True))

    def test_offer_passages(self):
        text = 'a' * 900 + ' double usage limits until May 31 ' + 'b' * 900 + ' runs 2x faster ' + 'c' * 900
        found = sync.offers_in(text)
        self.assertIn('double usage limits until May 31', found)
        self.assertNotIn('faster', found)


if __name__ == '__main__':
    unittest.main()
