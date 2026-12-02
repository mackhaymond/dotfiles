# cast2.py HOST URL CREDFILE: AirPlay video v2 (queue on a remote-control stream), the way
# macOS hands a URL to a third-party receiver (Roku, LG, Samsung). Sequence after castor's
# video2.go (stupside/castor PR #86). Holds the session until killed.
import asyncio, logging, os, plistlib, sys, uuid
import pyatv
from pyatv.const import Protocol
from pyatv.protocols.airplay import player as ap_player
from pyatv.protocols.raop.protocols import airplayv2
from pyatv.support.http import decode_bplist_from_body

logging.basicConfig(level=logging.DEBUG if os.environ.get("V") else logging.INFO,
                    format="%(asctime)s %(name)s %(message)s")
log = logging.getLogger("cast2")
RECEIVER_ID = None

def command_body(command):
    return plistlib.dumps({"params": {"data": plistlib.dumps(command, fmt=plistlib.FMT_BINARY)}},
                          fmt=plistlib.FMT_BINARY)

async def play_v2(self, timing_server_port, url, position=0.0):
    await self._setup_base(timing_server_port)
    await self.start_feedback()
    await self.rtsp.record()
    resp = await self.rtsp.setup(body={"streams": [{
        "type": 130, "controlType": 1,
        "channelID": f"{RECEIVER_ID.upper()}-RCS-2",
        "clientUUID": str(uuid.uuid4()).upper(),
        "clientTypeUUID": "A6B27562-B43A-4F2D-B75F-82391E250194",
    }]})
    streams = decode_bplist_from_body(resp).get("streams") or [{}]
    stream_id = streams[0].get("streamID")
    log.info("remote-control stream %s", stream_id)
    invalid = {"flags": 0, "value": 0, "epoch": 0, "timescale": 0}
    item = {"uuid": str(uuid.uuid4()).upper(), "Content-Location": url, "mediaType": "streaming",
            "timeToPausePlayback": invalid, "timeToPauseBuffering": invalid,
            "playbackRestrictions": 0, "referenceRestrictions": 3, "supportsIntegratedTimeline": False,
            "allowedCommonMediaClientDataKeys": 0, "snapTimeToPausePlayback": False,
            "clientBundleID": "co.mackhaymond.tv"}
    last = None
    for command in ({"type": "insertPlayQueueItem", "item": item},
                    {"type": "setProperty", "property": "actionAtItemEnd", "value": 1},
                    {"type": "setRate", "rate": 1.0}):
        last = await self.rtsp.exchange("POST", uri="/command", content_type="application/x-apple-binary-plist",
                                        headers={"X-Apple-StreamID": stream_id}, body=command_body(command),
                                        allow_error=True)
        log.info("%s -> %s", command["type"], last.code)
    return last

async def hold(self):
    log.info("casting; holding the session (Ctrl-C to stop)")
    while True:
        await asyncio.sleep(3600)

airplayv2.AirPlayV2.play_url = play_v2
ap_player.AirPlayPlayer._wait_for_media_to_end = hold

async def main():
    global RECEIVER_ID
    loop = asyncio.get_running_loop()
    conf = (await pyatv.scan(loop, hosts=[sys.argv[1]], timeout=5))[0]
    service = conf.get_service(Protocol.AirPlay)
    RECEIVER_ID = service.properties.get("deviceid")
    conf.set_credentials(Protocol.AirPlay, open(sys.argv[3]).read().strip())
    atv = await pyatv.connect(conf, loop)
    try:
        await atv.stream.play_url(sys.argv[2])
    finally:
        atv.close()

asyncio.run(main())
