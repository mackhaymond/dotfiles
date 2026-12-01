"""ecp.py STEP... — run ECP steps on the TV, logging active-app + media-player.

STEP: post:<path>   POST /<path>
      poll:<secs>   poll 1/s until playing (state=play in 837 with position moving) or secs
      watch:<secs>  poll the full secs
      sleep:<secs>
"""
import sys, time, urllib.request, xml.etree.ElementTree as ET

HOST = "192.168.3.19"
T0 = time.monotonic()


def req(path, method="GET"):
    r = urllib.request.Request(f"http://{HOST}:8060/{path}", method=method, data=b"" if method == "POST" else None)
    with urllib.request.urlopen(r, timeout=5) as resp:
        return resp.status, resp.read()


def snap():
    try:
        a = ET.fromstring(req("query/active-app")[1]).find("app")
        m = ET.fromstring(req("query/media-player")[1])
    except Exception as e:
        return f"err {e}", None
    p = m.find("plugin")
    s = (f"app={a.get('id')}:{(a.text or '').strip()[:12]} sub={a.get('ui-location') or ''} "
         f"player={m.get('state')} plugin={p.get('id') if p is not None else '-'} "
         f"live={(m.findtext('is_live') or '').strip()} pos={(m.findtext('position') or '').strip()} "
         f"dur={(m.findtext('duration') or '').strip()} err={m.get('error')}")
    return s, (m.get("state"), p.get("id") if p is not None else None, m.findtext("position"))


def log(msg):
    print(f"[{time.monotonic()-T0:5.1f}s] {msg}", flush=True)


def poll(secs, stop_on_play):
    end = time.monotonic() + secs
    last, first_play = None, None
    while time.monotonic() < end:
        s, st = snap()
        if s != last:
            log(s)
            last = s
        if st and st[0] == "play" and st[1] == "837":
            if first_play is None:
                first_play = st[2]
            elif stop_on_play and st[2] != first_play:
                log("PLAYING (position advancing)")
                return
        time.sleep(1)
    log("poll end")


for step in sys.argv[1:]:
    kind, _, arg = step.partition(":")
    if kind == "post":
        try:
            log(f"POST /{arg} -> {req(arg, 'POST')[0]}")
        except Exception as e:
            log(f"POST /{arg} -> {e}")
    elif kind == "poll":
        poll(float(arg), True)
    elif kind == "watch":
        poll(float(arg), False)
    elif kind == "sleep":
        time.sleep(float(arg))
    elif kind == "snap":
        log(snap()[0])
