#!/opt/homebrew/bin/python3
"""Builds ~/.local/share/tv/TV Picker.app from the Swift sources beside this file.

    ensure_built() -> Path   the .app bundle, rebuilt only when the sources, this file
                             or the signing certificate changed; the executable inside
                             is Contents/MacOS/tv-picker. After a rebuild the resident
                             copy is restarted so it runs the new binary.
    build.py [--force]       the same from a shell; prints the bundle path
    build.py --test          compiles and runs the model's tests (tests/), builds nothing

Modeled on seasnet-vpn's build_signin(): swiftc -O -wmo into a private temp dir,
signed with Mack's Apple Development identity when there is one (so the designated
requirement, and with it macOS's Local Network permission, survives rebuilds), else
ad hoc with a requirement naming only the bundle id; then swapped in, the old bundle
kept until the new one is in place.

A build that fails is remembered (by source hash) in picker-build-failed.json with
the compiler's output, and not retried for that same source unless forced: a broken
source costs one compile, not one per hotkey press.
"""
import fcntl
import hashlib
import json
import os
import plistlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
STATE = Path.home() / ".local/share/tv"
APP = STATE / "TV Picker.app"
NAME = "tv-picker"
BUNDLE = "co.mackhaymond.tv-picker"
AGENT = "co.mackhaymond.tv-picker"
RECORD = STATE / "picker-build.json"
FAILED = STATE / "picker-build-failed.json"
SWIFTC_FLAGS = ["-O", "-wmo"]
UNKNOWN = "unknown"  # `security` couldn't say which identities there are.
# The app writes BUSY ("<pid> <epoch>") while a launch is out; a restart then would
# cut a preset's key sequence short. RESTART asks it to restart itself once idle.
RUNSTATE = Path.home() / ".local/state/tv"
BUSY = RUNSTATE / "picker.busy"
RESTART = RUNSTATE / "picker.restart"


class BuildError(Exception):
    pass


def sources():
    """The Info.plist and sources, read once so what is hashed is what is built."""
    info = {"CFBundleIdentifier": BUNDLE, "CFBundleName": "TV Picker", "CFBundleDisplayName": "TV Picker",
            "CFBundleExecutable": NAME, "CFBundlePackageType": "APPL", "CFBundleVersion": "1",
            "CFBundleShortVersionString": "1.0", "LSMinimumSystemVersion": "15.0", "LSUIElement": True,
            "NSHighResolutionCapable": True,
            "NSLocalNetworkUsageDescription": "TV Picker finds the Roku TVs on this network and controls them.",
            # Icons come over plain HTTP from the TV (by IP, on the local network).
            "NSAppTransportSecurity": {"NSAllowsLocalNetworking": True}}
    files = {path.name: path.read_bytes() for path in sorted(SOURCE.glob("*.swift"))}
    if "main.swift" not in files:
        raise FileNotFoundError(SOURCE / "main.swift")
    digest = hashlib.sha256(json.dumps(info, sort_keys=True).encode())
    digest.update(json.dumps(SWIFTC_FLAGS).encode())
    digest.update(Path(__file__).resolve().read_bytes())  # How it is built counts too.
    for name, text in files.items():
        digest.update(f"{name} {len(text)}\n".encode() + text)
    info["TVPickerSource"] = digest.hexdigest()
    return info, files


def signing_identity():
    """The SHA-1 of the first valid Apple Development identity, None when there is
    none, or UNKNOWN when `security` itself failed."""
    try:
        listed = subprocess.run(["/usr/bin/security", "find-identity", "-v", "-p", "codesigning"],
                                capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=15)
    except (OSError, subprocess.SubprocessError):
        return UNKNOWN
    if listed.returncode != 0:
        return UNKNOWN
    match = re.search(r'^\s*\d+\)\s+([0-9A-F]{40})\s+"Apple Development: ', listed.stdout, re.M)
    return match.group(1) if match else None


def compile_app(info, files, work, identity):
    """A signed bundle in `work`, a private directory. Returns (bundle, compiler output)."""
    bundle = work / APP.name
    (bundle / "Contents/MacOS").mkdir(parents=True)
    (bundle / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
    (work / "source").mkdir()
    for name, text in files.items():
        (work / "source" / name).write_bytes(text)
    compiled = subprocess.run(
        ["/usr/bin/xcrun", "swiftc", *SWIFTC_FLAGS, *(str(work / "source" / name) for name in files),
         "-o", str(bundle / "Contents/MacOS" / NAME)],
        capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=300)
    if compiled.returncode != 0:
        raise BuildError(f"swiftc failed:\n{compiled.stderr.strip()}")
    if identity:
        signed = subprocess.run(["/usr/bin/codesign", "--force", "--sign", identity, "--timestamp=none", str(bundle)],
                                capture_output=True, stdin=subprocess.DEVNULL, timeout=60)
        if signed.returncode == 0:
            return bundle, compiled.stderr
        print(f"TV Picker: Apple Development signing failed, ad hoc instead "
              f"({signed.stderr.decode(errors='replace').strip()[:200]})", file=sys.stderr)
    subprocess.run(["/usr/bin/codesign", "--force", "--sign", "-",
                    f'--requirements==designated => identifier "{BUNDLE}"', str(bundle)],
                   check=True, capture_output=True, stdin=subprocess.DEVNULL, timeout=30)
    return bundle, compiled.stderr


def binary_record(binary):
    """What identifies this very executable, or None when it isn't a private file of ours."""
    try:
        if any(path.is_symlink() for path in (binary, binary.parent, binary.parents[1], binary.parents[2])):
            return None
        info = binary.stat()
        if not binary.is_file() or info.st_uid != os.getuid() or info.st_mode & 0o022 or not info.st_mode & 0o100:
            return None
        return hashlib.sha256(binary.read_bytes()).hexdigest()
    except OSError:
        return None


def read_json(path):
    try:
        value = json.loads(path.read_text())
        return value if isinstance(value, dict) else {}
    except (OSError, ValueError):
        return {}


def write_json(path, value):
    tmp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    tmp.write_text(json.dumps(value))
    tmp.replace(path)


def swap_in(bundle):
    """Puts `bundle` at APP. The old one is moved aside (a sibling of APP, not inside
    the build dir) and only deleted once the new one is in place; put back on failure."""
    backup = STATE / f".{APP.name}.old-{os.getpid()}"
    had_old = APP.is_symlink() or APP.exists()
    if had_old:
        APP.rename(backup)
    try:
        bundle.rename(APP)
    except OSError:
        if had_old:
            backup.rename(APP)
        raise
    if had_old:
        if backup.is_symlink() or backup.is_file():
            backup.unlink()
        else:
            shutil.rmtree(backup, ignore_errors=True)


def launch_in_flight():
    """True while the app reports a launch out: its pid alive, the mark under 3 minutes."""
    try:
        pid, stamp = BUSY.read_text().split()[:2]
        if time.time() - int(stamp) > 180:
            return False
        os.kill(int(pid), 0)
        return True
    except (OSError, ValueError):
        return False


def restart_resident(wait=10):
    """The resident copy still runs the old binary: have launchd restart it, or (a copy
    opened by hand, no agent loaded) stop it so the next open starts the new one. Not
    in the middle of a launch: wait a little, else leave RESTART for the app, which
    restarts itself (exit non-zero; launchd's KeepAlive starts the new binary) the
    next time it hides with nothing out."""
    deadline = time.monotonic() + wait
    while launch_in_flight() and time.monotonic() < deadline:
        time.sleep(0.5)
    if launch_in_flight():
        RUNSTATE.mkdir(parents=True, exist_ok=True)
        RESTART.touch()
        print("TV Picker: a launch is in progress; the new build takes over when it is done.", file=sys.stderr)
        return
    RESTART.unlink(missing_ok=True)
    target = f"gui/{os.getuid()}/{AGENT}"
    try:
        loaded = subprocess.run(["/bin/launchctl", "print", target], capture_output=True,
                                stdin=subprocess.DEVNULL, timeout=10).returncode == 0
        if loaded:
            subprocess.run(["/bin/launchctl", "kickstart", "-k", target], capture_output=True,
                           stdin=subprocess.DEVNULL, timeout=15)
            return
        found = subprocess.run(["/usr/bin/pgrep", "-x", NAME], capture_output=True, text=True,
                               stdin=subprocess.DEVNULL, timeout=10).stdout.split()
        for pid in found:
            try:
                os.kill(int(pid), signal.SIGTERM)
            except (ValueError, OSError):
                pass
    except (OSError, subprocess.SubprocessError):
        pass


def ensure_built(force=False, verbose=False) -> Path:
    """The app bundle, compiled once per version of its source. It must be the very
    file we built: anything else in its place is rebuilt, never run."""
    info, files = sources()
    source = info["TVPickerSource"]
    binary = APP / "Contents/MacOS" / NAME
    signer = signing_identity()  # A new or expired certificate means a re-sign.

    def current():
        record = read_json(RECORD)
        # When `security` can't answer, the signer is not known to have changed.
        signed_ok = signer == UNKNOWN or record.get("signer") == signer
        return (record.get("source") == source and signed_ok
                and record.get("binary") is not None and record["binary"] == binary_record(binary))

    def known_broken():
        failed = read_json(FAILED)
        return not force and failed.get("source") == source

    if not force and current():
        return APP
    if known_broken():
        raise BuildError(f"this version of the source failed to build before; see {FAILED} "
                         f"(build.py --force retries)")
    STATE.mkdir(parents=True, exist_ok=True, mode=0o700)
    with (STATE / ".picker-build.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not force and current():
            return APP
        if known_broken():
            raise BuildError(f"this version of the source failed to build before; see {FAILED}")
        identity = signer if signer != UNKNOWN else read_json(RECORD).get("signer")
        print("Building TV Picker (first use of this version)...", file=sys.stderr, flush=True)
        work = Path(tempfile.mkdtemp(prefix=".build-", dir=STATE))
        try:
            try:
                bundle, output = compile_app(info, files, work, identity)
            except (BuildError, subprocess.SubprocessError, OSError) as error:
                write_json(FAILED, {"source": source, "error": str(error)[-8000:]})
                raise
            if verbose and output.strip():
                print(output.strip(), file=sys.stderr)
            record = {"source": source, "signer": identity,
                      "binary": binary_record(bundle / "Contents/MacOS" / NAME)}
            swap_in(bundle)
            write_json(RECORD, record)
            FAILED.unlink(missing_ok=True)
        finally:
            shutil.rmtree(work, ignore_errors=True)
    if not current():
        raise BuildError("the TV Picker app is not the one just built")
    restart_resident()
    return APP


def run_tests():
    """The model's tests (tests/*.swift against Backend.swift and Model.swift): no
    window, no `tv`, no TVs. Returns the exit status."""
    files = [SOURCE / "Backend.swift", SOURCE / "Model.swift", *sorted((SOURCE / "tests").glob("*.swift"))]
    with tempfile.TemporaryDirectory(prefix="tv-picker-tests-") as work:
        binary = Path(work) / "model-tests"
        compiled = subprocess.run(["/usr/bin/xcrun", "swiftc", "-Onone", *map(str, files), "-o", str(binary)],
                                  stdin=subprocess.DEVNULL, timeout=300)
        if compiled.returncode != 0:
            return compiled.returncode
        return subprocess.run([str(binary)], stdin=subprocess.DEVNULL, timeout=60).returncode


if __name__ == "__main__":
    if "--test" in sys.argv[1:]:
        sys.exit(run_tests())
    try:
        print(ensure_built(force="--force" in sys.argv[1:], verbose=True))
    except (BuildError, OSError, subprocess.SubprocessError) as error:
        print(f"build.py: {error}", file=sys.stderr)
        sys.exit(1)
