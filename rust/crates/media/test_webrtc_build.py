import tempfile
import unittest
from pathlib import Path

import webrtc_build as build

CLEAN = b"!<arch>\n" + b"\0".join(build.REQUIRED)


class Checks(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)

    def file(self, name, data):
        path = self.directory / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_each_trace_of_the_codecs_is_refused(self):
        build.check_library(self.file("clean.a", CLEAN))
        for name in build.FORBIDDEN:
            with self.subTest(name), self.assertRaises(build.Refused):
                build.check_library(self.file("dirty.a", CLEAN + b"\0LK_" + name))
            # Also in what isn't a whole library, such as an app.
            with self.subTest(name), self.assertRaises(build.Refused):
                build.check_absent(self.file("app", b"app" + name))

    def test_a_truncated_library_is_not_a_clean_one(self):
        with self.assertRaises(build.Refused):
            build.check_library(self.file("short.a", CLEAN[:20]))

    def test_the_argument_must_be_off_not_absent(self):
        build.check_arguments("is_debug = false\nrtc_use_h264 = false\n")
        for text in ("rtc_use_h264 = true\n", "is_debug = false\n", ""):
            with self.subTest(text), self.assertRaises(build.Refused):
                build.check_arguments(text)

    def test_only_reviewed_libraries_pass(self):
        notices = "# webrtc\n```\nx\n```\n# libvpx\n```\n# not a heading\n```\n"
        self.assertEqual(
            build.linked_libraries(notices),
            {"webrtc": "BSD-3-Clause", "libvpx": "BSD-3-Clause"},
        )
        for name in ("ffmpeg", "openh264", "something-new"):
            with self.subTest(name), self.assertRaises(build.Refused):
                build.linked_libraries(f"{notices}# {name}\n")
        with self.assertRaises(build.Refused):
            build.linked_libraries("")

    def test_prepare_changes_each_script_once_and_notices_a_new_one(self):
        linux = b'args="rtc_x=1 \\\n  ffmpeg_branding=\\"Chrome\\" \\\n  rtc_use_h264=true \\\n  y=2"\n'
        windows = b'--args="rtc_use_h264=true ffmpeg_branding=\\"Chrome\\" z=3"\r\n'
        self.file("build_linux.sh", linux)
        self.file("build_macos.sh", b"rtc_use_h264=true\n")
        self.file("build_windows.cmd", windows)
        build.prepare(self.directory)

        def read(name):
            return (self.directory / name).read_bytes()

        self.assertEqual(
            read("build_linux.sh"),
            b'args="rtc_x=1 \\\n  rtc_use_h264=false \\\n  y=2"\n',
        )
        self.assertEqual(
            read("build_windows.cmd"), b'--args="rtc_use_h264=false z=3"\r\n'
        )
        with self.assertRaises(build.Refused):
            build.prepare(self.directory)

    def test_packing_depends_only_on_the_files(self):
        self.file("t-release/lib/b", b"2")
        self.file("t-release/a", b"1")
        digests = {
            build.pack(self.directory / "t-release", self.directory / f"{n}.zip")
            for n in range(2)
        }
        self.assertEqual(len(digests), 1)


if __name__ == "__main__":
    unittest.main()
