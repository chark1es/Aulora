"""Unpacks qpdf's release archive, keeping its links and the programs' mode,
which `zipfile` alone would lose. Run while the image is built, on an archive
already checked against its hash."""

import os
import stat
import sys
import zipfile

with zipfile.ZipFile(sys.argv[1]) as archive:
    for entry in archive.infolist():
        target = os.path.join(sys.argv[2], entry.filename)
        mode = entry.external_attr >> 16
        os.makedirs(os.path.dirname(target), exist_ok=True)
        if stat.S_ISLNK(mode):
            os.symlink(archive.read(entry).decode(), target)
        elif not entry.is_dir():
            with open(target, "wb") as made:
                made.write(archive.read(entry))
            os.chmod(target, mode & 0o777 or 0o644)
