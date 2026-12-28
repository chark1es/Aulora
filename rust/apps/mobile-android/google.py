#!/usr/bin/env python3
"""Writes the Firebase project of the released app as resources, which Firebase reads by itself.

Usage: apps/mobile-android/google.py <output folder>
The project's google-services.json comes in ANDROID_GOOGLE_SERVICES_JSON, as in 1.x. Nothing
of it is printed. Google's own Gradle plugin does the same, and would be one more plugin.
"""

import json
import os
import pathlib
import sys
from xml.sax.saxutils import escape

PACKAGE = "dev.spwnd.aulora"


def values(config):
    client = next(
        (
            one
            for one in config["client"]
            if one["client_info"]["android_client_info"]["package_name"] == PACKAGE
        ),
        None,
    )
    if client is None:
        sys.exit(f"google.py: the Firebase project has no app {PACKAGE}")
    project = config["project_info"]
    return {
        "gcm_defaultSenderId": project["project_number"],
        "google_api_key": client["api_key"][0]["current_key"],
        "google_app_id": client["client_info"]["mobilesdk_app_id"],
        "project_id": project["project_id"],
    }


def main():
    given = os.environ.get("ANDROID_GOOGLE_SERVICES_JSON")
    if not given:
        sys.exit("google.py: ANDROID_GOOGLE_SERVICES_JSON is missing")
    try:
        found = values(json.loads(given))
    except (ValueError, LookupError, TypeError):
        # The error itself could quote the file.
        sys.exit("google.py: ANDROID_GOOGLE_SERVICES_JSON isn't a google-services.json")
    lines = [
        f'    <string name="{name}" translatable="false">{escape(value)}</string>'
        for name, value in found.items()
    ]
    folder = pathlib.Path(sys.argv[1]) / "values"
    folder.mkdir(parents=True, exist_ok=True)
    text = "\n".join(['<?xml version="1.0" encoding="utf-8"?>', "<resources>", *lines, "</resources>", ""])
    (folder / "google.xml").write_text(text, encoding="utf-8")


if __name__ == "__main__":
    main()
