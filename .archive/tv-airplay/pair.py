# pair.py HOST OUTFILE: pair with an AirPlay receiver (it shows a PIN); reads the PIN from stdin.
import asyncio, os, sys, pyatv
from pyatv.const import Protocol

async def main():
    loop = asyncio.get_running_loop()
    conf = (await pyatv.scan(loop, hosts=[sys.argv[1]], timeout=5))[0]
    pairing = await pyatv.pair(conf, Protocol.AirPlay, loop)
    await pairing.begin()
    print("PIN is on the TV; type it:", flush=True)
    pin = (await loop.run_in_executor(None, sys.stdin.readline)).strip()
    pairing.pin(pin)
    await pairing.finish()
    print("paired:", pairing.has_paired)
    if pairing.has_paired:
        fd = os.open(sys.argv[2], os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
        os.write(fd, pairing.service.credentials.encode())
        os.close(fd)
    await pairing.close()

asyncio.run(main())
