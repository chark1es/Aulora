"""Build LiveKit's libwebrtc without H.264, and prove that it is gone.

`prepare` pins the sources that LiveKit's scripts leave open and turns H.264 off
in the script for this system. `finish` checks what came out, packs it like
LiveKit's own archives and records how it was made. The workflow
webrtc-without-h264.yml runs the build in between.

    python webrtc_build.py prepare SCRIPTS
    python webrtc_build.py finish SCRIPTS TARGET OUTPUT

`program` checks a finished app: calls are in it, and nothing of what was left out.

    python webrtc_build.py program FILE
"""

import argparse
import hashlib
import json
import mmap
import os
import re
import subprocess
import sys
import tomllib
import zipfile
from pathlib import Path

INVENTORY = tomllib.loads(
    (Path(__file__).parent / "licenses/inventory.toml").read_text(encoding="utf-8")
)["libwebrtc-without-h264"]

# What libwebrtc's `rtc_use_h264` adds, by name. LiveKit's archives with H.264
# have all of these. Its phone archives, built without it, have none.
FORBIDDEN = (
    b"avcodec_",
    b"avutil_",
    b"av_frame_alloc",
    b"ff_h264_",
    b"libavcodec",
    b"WelsCreateSVCEncoder",
    b"WelsEnc",
    b"openh264",
    b"H264DecoderImpl",
    b"H264EncoderImpl",
)
# What a whole library certainly has, so that an empty or truncated file can't
# pass for a clean one.
REQUIRED = (b"vpx_codec_", b"aom_codec_", b"dav1d_", b"opus_encode")
# The name of a setting, which is in every program that has libwebrtc in it, whatever the
# system, and also after its symbols were taken away.
IN_PROGRAMS = b"WebRTC-Bwe-TrendlineEstimatorSettings"


class Refused(Exception):
    pass


def replace_once(path: Path, pattern: str, new: str) -> None:
    # Bytes, because Git may have given this system its own line ends.
    text, count = re.subn(pattern, new, path.read_bytes().decode("utf-8"))
    if count != 1:
        raise Refused(f"{path.name} has {count} matches of {pattern}, not one")
    path.write_bytes(text.encode("utf-8"))


def prepare(scripts: Path) -> None:
    """The only changes to LiveKit's scripts."""
    for name in ("build_linux.sh", "build_macos.sh", "build_windows.cmd"):
        replace_once(scripts / name, "rtc_use_h264=true", "rtc_use_h264=false")
    # It only chooses FFmpeg's codecs, and there is no FFmpeg now.
    replace_once(scripts / "build_linux.sh", r'  ffmpeg_branding=\\"Chrome\\" \\\r?\n', "")
    replace_once(scripts / "build_windows.cmd", r' ffmpeg_branding=\\"Chrome\\"', "")


def check_arguments(text: str) -> None:
    values = dict(re.findall(r"(?m)^\s*(\w+)\s*=\s*(.+?)\s*$", text))
    if values.get("rtc_use_h264") != "false":
        raise Refused(f"args.gn has rtc_use_h264 = {values.get('rtc_use_h264')}")


def check_absent(path: Path) -> None:
    """Looks for names anywhere in the file: defined, needed or left in text. It is
    for a library, and for a program that has one in it."""
    with (
        path.open("rb") as file,
        mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data,
    ):
        found = [name.decode() for name in FORBIDDEN if data.find(name) >= 0]
    if found:
        raise Refused(f"{path.name} still has {', '.join(found)}")


def check_library(path: Path) -> None:
    check_absent(path)
    with (
        path.open("rb") as file,
        mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as data,
    ):
        missing = [name.decode() for name in REQUIRED if data.find(name) < 0]
    if missing:
        raise Refused(f"{path.name} lacks {', '.join(missing)}")


def check_program(path: Path) -> None:
    """For an app that people get, or that is tried like one."""
    check_absent(path)
    if IN_PROGRAMS not in path.read_bytes():
        raise Refused(f"{path.name} has no libwebrtc in it")


def linked_libraries(notices: str) -> dict[str, str]:
    """The libraries in LICENSE.md, which LiveKit's build writes from what the
    targets depend on, with the licence that was reviewed for each."""
    names = re.findall(r"(?m)^# (\S+)$", notices)
    known = INVENTORY["libraries"]
    unknown = [name for name in names if name not in known]
    if unknown:
        raise Refused(f"nobody has reviewed {', '.join(unknown)}")
    if "webrtc" not in names:
        raise Refused("LICENSE.md doesn't list what was linked")
    return {name: known[name] for name in names}


def pack(directory: Path, archive: Path) -> str:
    """The same files always make the same archive."""
    with zipfile.ZipFile(
        archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9
    ) as contents:
        for path in sorted(directory.rglob("*")):
            if not path.is_file():
                continue
            name = path.relative_to(directory.parent).as_posix()
            entry = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            entry.compress_type = zipfile.ZIP_DEFLATED
            entry.external_attr = 0o644 << 16
            with path.open("rb") as file, contents.open(entry, "w", force_zip64=True) as to:
                while block := file.read(1 << 20):
                    to.write(block)
    with archive.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def output_of(*command: str, cwd: Path | None = None) -> str:
    """One line about a tool, or a note that this system doesn't have it."""
    try:
        result = subprocess.run(
            command, cwd=cwd, capture_output=True, text=True, check=True
        )
    except (OSError, subprocess.CalledProcessError) as error:
        return f"not available: {type(error).__name__}"
    return result.stdout.strip()


def finish(scripts: Path, target: str, output: Path) -> None:
    built = scripts / f"{target}-release"
    arguments = (built / "args.gn").read_text(encoding="utf-8")
    check_arguments(arguments)
    windows = target.startswith("win-")
    check_library(built / "lib" / ("webrtc.lib" if windows else "libwebrtc.a"))
    libraries = linked_libraries((built / "LICENSE.md").read_text(encoding="utf-8"))

    head = output_of("git", "rev-parse", "HEAD", cwd=scripts / "src")
    if head != INVENTORY["source"]["webrtc"]:
        raise Refused(f"built {head}, not the pinned revision")
    clang = scripts / "src/third_party/llvm-build/Release+Asserts/cr_build_revision"
    dependencies = (scripts / "dependencies.txt").read_text(encoding="utf-8")

    output.mkdir(parents=True, exist_ok=True)
    archive = output / f"webrtc-{target}-release.zip"
    digest = pack(built, archive)
    record = {
        "target": target,
        "archive": archive.name,
        "sha256": digest,
        "source": INVENTORY["source"],
        "arguments": arguments.splitlines(),
        "libraries": libraries,
        "toolchain": {
            "clang": clang.read_text(encoding="utf-8").strip()
            if clang.exists()
            else "the system's",
            "xcode": output_of("xcodebuild", "-version"),
            "ninja": output_of("ninja", "--version"),
            "runner": f"{os.environ.get('ImageOS')} {os.environ.get('ImageVersion')}",
        },
        "dependencies": dependencies.splitlines(),
    }
    (output / f"webrtc-{target}-release.json").write_text(
        json.dumps(record, indent=2) + "\n", encoding="utf-8"
    )
    print(f'{target} = "{digest}"')


def main() -> None:
    parser = argparse.ArgumentParser()
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("prepare", "finish"):
        command = commands.add_parser(name)
        command.add_argument("scripts", type=Path)
    command.add_argument("target")
    command.add_argument("output", type=Path)
    commands.add_parser("program").add_argument("file", type=Path)
    args = parser.parse_args()
    try:
        if args.command == "prepare":
            prepare(args.scripts)
        elif args.command == "program":
            check_program(args.file)
        else:
            finish(args.scripts, args.target, args.output)
    except Refused as error:
        sys.exit(f"refused: {error}")


if __name__ == "__main__":
    main()
