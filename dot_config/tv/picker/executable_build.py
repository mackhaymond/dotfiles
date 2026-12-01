#!/opt/homebrew/bin/python3
"""Builds ~/.local/share/tv/TV Picker.app from the Swift sources beside this file.

    ensure_built() -> Path   the .app bundle, rebuilt only when the sources (or the
                             signing certificate) changed; the executable inside is
                             Contents/MacOS/tv-picker
    build.py [--force]       the same from a shell; prints the bundle path

Modeled on seasnet-vpn's build_signin(): swiftc -O -wmo into a private temp dir,
signed with Mack's Apple Development identity when there is one (so the designated
requirement, and with it macOS's Local Network permission, survives rebuilds), else
ad hoc with a requirement naming only the bundle id; then swapped in atomically.
"""
import fcntl
import hashlib
import json
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SOURCE = Path(__file__).resolve().parent
STATE = Path.home() / ".local/share/tv"
APP = STATE / "TV Picker.app"
NAME = "tv-picker"
BUNDLE = "co.mackhaymond.tv-picker"
RECORD = STATE / "picker-build.json"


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
    for name, text in files.items():
        digest.update(f"{name} {len(text)}\n".encode() + text)
    info["TVPickerSource"] = digest.hexdigest()
    return info, files


def signing_identity():
    """The SHA-1 of the first valid Apple Development identity, or None."""
    try:
        listed = subprocess.run(["/usr/bin/security", "find-identity", "-v", "-p", "codesigning"],
                                capture_output=True, text=True, stdin=subprocess.DEVNULL, timeout=15).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    match = re.search(r'^\s*\d+\)\s+([0-9A-F]{40})\s+"Apple Development: ', listed, re.M)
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
        ["/usr/bin/xcrun", "swiftc", "-O", "-wmo", *(str(work / "source" / name) for name in files),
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


def ensure_built(force=False, verbose=False) -> Path:
    """The app bundle, compiled once per version of its source. It must be the very
    file we built: anything else in its place is rebuilt, never run."""
    info, files = sources()
    binary = APP / "Contents/MacOS" / NAME
    signer = signing_identity()  # A new or expired certificate means a re-sign.

    def current():
        try:
            record = json.loads(RECORD.read_text())
        except (OSError, ValueError):
            return False
        return (isinstance(record, dict) and record.get("source") == info["TVPickerSource"]
                and record.get("signer") == signer
                and record.get("binary") is not None and record["binary"] == binary_record(binary))

    if not force and current():
        return APP
    STATE.mkdir(parents=True, exist_ok=True, mode=0o700)
    with (STATE / ".picker-build.lock").open("w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not force and current():
            return APP
        print("Building TV Picker (first use of this version)...", file=sys.stderr, flush=True)
        work = Path(tempfile.mkdtemp(prefix=".build-", dir=STATE))
        try:
            bundle, output = compile_app(info, files, work, signer)
            if verbose and output.strip():
                print(output.strip(), file=sys.stderr)
            record = {"source": info["TVPickerSource"], "signer": signer,
                      "binary": binary_record(bundle / "Contents/MacOS" / NAME)}
            if APP.is_symlink() or APP.exists():
                APP.rename(work / "old.app")
            bundle.rename(APP)
            tmp = RECORD.with_suffix(".tmp")
            tmp.write_text(json.dumps(record))
            tmp.replace(RECORD)
        finally:
            shutil.rmtree(work, ignore_errors=True)
    if not current():
        raise BuildError("the TV Picker app is not the one just built")
    return APP


if __name__ == "__main__":
    try:
        print(ensure_built(force="--force" in sys.argv[1:], verbose=True))
    except (BuildError, OSError, subprocess.SubprocessError) as error:
        print(f"build.py: {error}", file=sys.stderr)
        sys.exit(1)
