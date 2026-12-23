"""Only frames our stop cut off may turn a missing presentation into invalid."""
import unittest

from . import cutoff, foreground, harness  # noqa: F401  harness sets sys.path

IDS = ["a", "b"]
SHOWN = ("conversion,0,9,10,11\nsubmit,0,12\nvisible,1,1,0,a\npresent,0,20,0,16666667\n"
         "conversion,1,29,30,31\nsubmit,1,32\nvisible,1,1,1,b\npresent,1,40,0,16666667\n")


def cut(log):
    return cutoff.cut_off(log.encode(), IDS)


class CutOff(unittest.TestCase):
    def test_a_complete_log_is_left_to_the_reducer(self):
        self.assertIsNone(cut(SHOWN))

    def test_frames_after_everything_was_on_screen_were_cut_by_us(self):
        for tail in ("conversion,2,49,50,51\nsubmit,2,52\n", "conversion,2,49,50,51\n"):
            self.assertIn("1 frame(s)", cut(SHOWN + tail), tail)

    def test_a_frame_missing_before_that_point_stays_the_products(self):
        missing = SHOWN.replace("present,0,20,0,16666667\n", "") + "present,2,50,0,16666667\n"
        self.assertIsNone(cut(missing))
        early = "conversion,7,1,2,3\nsubmit,7,4\n" + SHOWN
        self.assertIsNone(cut(early + "conversion,2,49,50,51\nsubmit,2,52\n"))

    def test_an_id_never_presented_is_never_excused(self):
        self.assertIsNone(cutoff.cut_off((SHOWN + "submit,2,52\n").encode(), [*IDS, "c"]))

    def test_a_record_cut_mid_line_was_cut_by_the_stop(self):
        self.assertIn("middle of a record", cut(SHOWN + "present,2,5"))


class Foreground(unittest.TestCase):
    def reader(self, command):
        answers = {"front": "ASN:0x0-0x12:", "info": '"pid"=42', "ps": "/Apps/aulora-desktop"}
        return answers["ps"] if command[0] == "ps" else answers[command[1]]

    def test_mac_reports_the_front_process_or_that_it_cannot(self):
        self.assertEqual(foreground.mac_front("aulora-desktop", self.reader), "yes")
        self.assertEqual(foreground.mac_front("Terminal", self.reader), "no")
        self.assertEqual(foreground.mac_front("aulora-desktop", lambda _: None), "unreadable")


if __name__ == "__main__":
    unittest.main()
