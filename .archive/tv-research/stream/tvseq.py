#!/opt/homebrew/bin/python3
"""Run one short on-TV test, observe, then ALWAYS Home + restore Bloomberg live.
Run under: lockf -k ~/.local/state/tv/research.lock tvseq.py <label> <step>...
Steps: "POST:<path>"  "SLEEP:<s>"  "OBS:<s>" (poll active-app + media-player each 1 s)
"""
import subprocess
import sys
import time
import urllib.request
import xml.etree.ElementTree as ET

H = "http://192.168.3.19:8060/"
T0 = time.monotonic()


def req(path, method="GET"):
    r = urllib.request.Request(H + path, data=b"" if method == "POST" else None, method=method)
    try:
        with urllib.request.urlopen(r, timeout=5) as resp:
            return resp.status, resp.read().decode(errors="replace")
    except urllib.error.HTTPError as e:
        return e.code, ""
    except Exception as e:  # noqa
        return None, str(e)


def snap():
    _, a = req("query/active-app")
    _, m = req("query/media-player")
    try:
        app = ET.fromstring(a).find("app")
        aa = f"{app.get('id')}:{(app.text or '').strip()}" + (f"@{app.get('ui-location')}" if app.get("ui-location") else "")
    except Exception:
        aa = "?"
    try:
        mp = ET.fromstring(m)
        pl = mp.find("plugin")
        ms = (f"{mp.get('state')} plugin={pl.get('id') if pl is not None else None} "
              f"pos={(mp.findtext('position') or '').strip()} dur={(mp.findtext('duration') or '').strip()} "
              f"live={(mp.findtext('is_live') or '').strip()}")
    except Exception:
        ms = "?"
    st, te = req("query/textedit-state")
    te = " ".join(te.split())[-160:] if st == 200 and te.strip() else f"te={st}"
    return f"{aa} | {ms} | {te}"


def log(msg):
    print(f"[{time.monotonic() - T0:5.1f}] {msg}", flush=True)


label, steps = sys.argv[1], sys.argv[2:]
log(f"== {label} :: start {snap()}")
try:
    for s in steps:
        kind, _, arg = s.partition(":")
        if kind == "POST":
            st, body = req(arg, "POST")
            log(f"POST {arg[:140]} -> {st} {body.strip()[:120]}")
        elif kind == "SLEEP":
            time.sleep(float(arg))
        elif kind == "OBS":
            end = time.monotonic() + float(arg)
            last = None
            while time.monotonic() < end:
                cur = snap()
                if cur != last:
                    log(cur)
                    last = cur
                time.sleep(1)
finally:
    log(f"end-state {snap()}")
    req("keypress/Home", "POST")
    time.sleep(2)
    out = subprocess.run([str(__import__("pathlib").Path.home() / ".local/bin/tv"), "--json", "--tv", "192.168.3.19", "b"],
                         capture_output=True, text=True, timeout=60)
    log(f"restore: {out.stdout.strip()} {out.stderr.strip()}")
