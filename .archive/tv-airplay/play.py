# play.py HOST URL [CREDFILE]: hand URL to the AirPlay receiver and keep the session up.
import asyncio, logging, os, sys, pyatv
from pyatv.const import Protocol
from pyatv import exceptions
from pyatv.support import rtsp

# Third-party receivers (Roku) refuse the optional /setProperty calls pyatv makes after
# /play with 501; that isn't a failure of the cast.
_exchange = rtsp.RtspSession.exchange
async def _lenient(self, method, uri=None, *args, **kwargs):
    try:
        return await _exchange(self, method, uri, *args, **kwargs)
    except exceptions.HttpError as error:
        if uri and uri.startswith(("/setProperty", "/rate")):
            logging.warning("receiver refused %s %s: %s (ignored)", method, uri, error)
            return None
        raise
rtsp.RtspSession.exchange = _lenient

logging.basicConfig(level=logging.DEBUG if os.environ.get("V") else logging.WARNING, format="%(asctime)s %(name)s %(message)s")

async def main():
    loop = asyncio.get_running_loop()
    conf = (await pyatv.scan(loop, hosts=[sys.argv[1]], timeout=5))[0]
    if len(sys.argv) > 3 and os.path.exists(sys.argv[3]):
        conf.set_credentials(Protocol.AirPlay, open(sys.argv[3]).read().strip())
    atv = await pyatv.connect(conf, loop)
    print("connected; playing", flush=True)
    try:
        await atv.stream.play_url(sys.argv[2])
        print("play_url returned (playback ended)", flush=True)
    finally:
        atv.close()

asyncio.run(main())
