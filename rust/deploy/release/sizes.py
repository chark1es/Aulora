#!/usr/bin/env python3
"""Says how large the packages for phones are, as a table in Markdown.

Usage: rust/deploy/release/sizes.py <apk, aab or ipa>...
A store sends each phone only its own part, so the APK's row for each kind of processor is
close to what someone downloads from Google Play.
"""

import pathlib
import sys
import zipfile


def rows(path):
    entries = zipfile.ZipFile(path).infolist()
    file = path.stat().st_size
    installed = sum(one.file_size for one in entries)
    yield path.name, file, installed
    if path.suffix != ".apk":
        return
    native = [one for one in entries if one.filename.startswith("lib/")]
    for abi in sorted({one.filename.split("/")[1] for one in native}):
        others = [one for one in native if one.filename.split("/")[1] != abi]
        # The libraries lie in an APK as they are, but the store compresses what it sends.
        yield (
            f"only {abi}",
            file - sum(one.compress_size for one in others),
            installed - sum(one.file_size for one in others),
        )


def main():
    print("| Package | File | Unpacked |\n| --- | --- | --- |")
    for path in map(pathlib.Path, sys.argv[1:]):
        for name, file, installed in rows(path):
            print(f"| {name} | {file / 1e6:.1f} MB | {installed / 1e6:.1f} MB |")


if __name__ == "__main__":
    main()
