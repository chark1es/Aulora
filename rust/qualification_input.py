import csv
import io
import sys
import threading
import unittest
from contextlib import redirect_stderr, redirect_stdout
from unittest.mock import Mock, call, patch

import os_replay


class NativeInput(unittest.TestCase):
    def test_fixture_and_timing_bounds(self):
        steps = list(os_replay.script())
        self.assertEqual(len(steps), 611)
        self.assertEqual(steps[3], (0, 16, "move", "divider", 904, 333))
        self.assertEqual(steps[9], (1, 16, "move", "divider", 872, 333))
        self.assertEqual([s[2] for s in steps[-3:]], ["board", "alt-shift-left", "ctrl-w"])
        self.assertEqual([s[3] for s in steps[-11:-3]],
                         ["paper", "find-document", "copy-document", "paper",
                          "copy-document", "find-document", "paper", "composer"])
        row = {"cycle": "0", "delay_ms": "16", "action": "move", "expected": "divider", "focus": "divider",
               "x": "904", "y": "333", "ok": "true", "timing_ok": "true", "actual_us": "16230"}
        os_replay.check(row, steps[3], 16000)
        for actual, sent in [(85281, 16000), (16230, 85281), (7999, 16000)]:
            with self.assertRaisesRegex(ValueError, "timing deviation"):
                os_replay.check(dict(row, actual_us=actual), steps[3], sent)

        os_replay.check(dict(row, x="903.5", y="333.5"), steps[3], 16000)
        for change in ({"x": "903.49"}, {"action": "down"}, {"focus": "paper"}):
            with self.assertRaises(ValueError):
                os_replay.check(dict(row, **change), steps[3], 16000)

    def test_layout_and_scale(self):
        for platform, layout, scale in (("linux", "English (US)", 1), ("win32", "00000409", 1),
                                        ("darwin", "com.apple.keylayout.US", 2),
                                        ("darwin", "com.apple.keylayout.ABC", 2)):
            source = layout if platform == "darwin" else ""
            os_replay.check_desktop(platform, layout, scale, source)
            with self.assertRaisesRegex(ValueError, "US keyboard"):
                os_replay.check_desktop(platform, "French", scale)
            with self.assertRaisesRegex(ValueError, "scale"):
                os_replay.check_desktop(platform, layout, 1.5, source)

    def test_mac_input_source(self):
        layout = "com.apple.keylayout.US"
        for source in ("", "com.apple.inputmethod.Kotoeri.Japanese", "com.apple.inputmethod.SCIM.ITABC"):
            app = Mock(stdout=[f"ready,2,573,513,{layout},{source}"])
            driver = Mock()
            with (patch.object(sys, "platform", "darwin"),
                  self.assertRaisesRegex(ValueError, "active input source")):
                os_replay.replay(app, driver, (240, 90))
            driver.send.assert_not_called()
        rows = self.run_protocol(Mock(), platform="darwin", ready=f"ready,2,573,513,{layout},{layout}")
        self.assertTrue(all(row["input_source"] == row["layout"] == layout for row in rows))

    def test_windows_click_and_dpi(self):
        driver = os_replay.Windows.__new__(os_replay.Windows)
        driver.size = (1920, 1080)
        driver.api = Mock()
        driver.api.GetWindowThreadProcessId.side_effect = lambda _, owner: setattr(owner._obj, "value", 42)
        driver.api.GetDpiForSystem.return_value = 96
        driver.api.GetDpiForWindow.return_value = 96
        driver.emit = Mock()
        driver.mouse = lambda *args: args
        driver.send(42, "board", 504, 160)
        move, down, up = driver.emit.call_args.args[0]
        self.assertEqual((move[2], down[2], up[2]), (0x8001, 2, 4))
        self.assertEqual(tuple(v * n // 65536 for v, n in zip(move, driver.size)), (504, 160))
        for n in driver.size:
            for v in range(n):
                self.assertEqual(os_replay.windows_axis(v, n) * n // 65536, v)
        driver.key = lambda *args: args
        for action, chord in (("shift-tab", [16, 9]), ("tab", [9]), ("left", [37]), ("right", [39])):
            driver.send(42, action, 0, 0)
            driver.emit.assert_called_with([(k, 0) for k in chord] + [(k, 2) for k in reversed(chord)])
        driver.emit.reset_mock()
        for system, window in ((96, 144), (144, 96)):
            driver.api.GetDpiForSystem.return_value = system
            driver.api.GetDpiForWindow.return_value = window
            with self.assertRaisesRegex(RuntimeError, "96 DPI"):
                driver.send(42, "probe", 813, 603)
        driver.emit.assert_not_called()

    def test_mac_points_and_click(self):
        driver = os_replay.Mac.__new__(os_replay.Mac)
        driver.workspace = Mock()
        driver.workspace.frontmostApplication().processIdentifier.return_value = 42
        driver.q = Mock(kCGEventFlagMaskAlternate=1, kCGEventFlagMaskShift=2,
                        kCGEventMouseMoved=5, kCGEventLeftMouseDown=1, kCGEventLeftMouseUp=2)
        driver.send(42, "board", *os_replay.screen_point((240, 90), 264, 70))
        self.assertEqual(driver.q.CGEventCreateMouseEvent.call_args_list,
                         [call(None, kind, (504, 160), 0) for kind in (5, 1, 2)])
        self.assertEqual(driver.q.CGEventPost.call_count, 3)
        driver.send(42, "probe", 813, 603)
        driver.q.CGEventCreateMouseEvent.assert_called_with(None, 5, (813, 603), 0)

        driver.q.CGEventCreateKeyboardEvent.return_value = None
        with self.assertRaisesRegex(RuntimeError, "failed to create CGEvent"):
            driver.send(42, "f6", 0, 0)
        driver.q.CGEventSetFlags.assert_not_called()
        self.assertEqual(driver.q.CGEventPost.call_count, 4)
        driver.q.CGEventCreateKeyboardEvent.return_value = event = Mock()
        driver.q.kCGEventFlagMaskSecondaryFn = 4
        for action, key, flags in (("shift-tab", 48, 2), ("tab", 48, 0), ("left", 123, 4), ("right", 124, 4)):
            driver.send(42, action, 0, 0)
            driver.q.CGEventCreateKeyboardEvent.assert_called_with(None, key, False)
            driver.q.CGEventSetFlags.assert_called_with(event, flags)

    def test_wayland_mapping_and_click(self):
        evdev = Mock()
        evdev.ecodes = e = Mock(KEY_ESC=1, KEY_COMPOSE=127, EV_ABS=3, EV_KEY=1, ABS_X=0, ABS_Y=1)
        evdev.AbsInfo.side_effect = lambda *args: args
        with patch.dict(sys.modules, evdev=evdev):
            driver = os_replay.Wayland(1920, 1080)
        self.assertEqual(driver.keys["shift-tab"], [e.KEY_LEFTSHIFT, e.KEY_TAB])
        self.assertEqual(driver.keys["tab"], [e.KEY_TAB])
        self.assertEqual(driver.keys["left"], [e.KEY_LEFT])
        self.assertEqual(driver.keys["right"], [e.KEY_RIGHT])
        axes = evdev.UInput.call_args.args[0][e.EV_ABS]
        for (_, (_, low, high, *_)), extent in zip(axes, (1920, 1080), strict=True):
            for v in (0, 504, extent - 1):
                self.assertEqual((v - low) * extent / (high - low + 1), v)
        driver.send(42, "board", 504, 160)
        self.assertEqual(driver.pointer.method_calls, [
            call.write(3, 0, 504), call.write(3, 1, 160), call.syn(),
            call.write(1, e.BTN_LEFT, 1), call.syn(), call.write(1, e.BTN_LEFT, 0), call.syn()])

    def test_failed_preflight(self):
        sent = threading.Event()

        def observations():
            yield "ready,1,573,513,English (US)"
            if sent.wait(timeout=2):
                yield "probe,573,512.49"

        app = Mock(pid=42, stdout=observations())
        driver = Mock()
        driver.send.side_effect = lambda *args: sent.set()
        with patch.object(sys, "platform", "linux"), self.assertRaisesRegex(ValueError, "pointer preflight expected"):
            os_replay.replay(app, driver, (240, 90))
        driver.send.assert_called_once_with(42, "probe", 813, 603)

    def run_protocol(self, driver, fail=None, platform="linux", ready="ready,1,573,513,English (US)",
                     output=None, trailing=()):
        done = threading.Event()

        def observations():
            yield ready
            yield "probe,573.25,512.5"
            yield "cycle,delay_ms,actual_us,action,x,y,expected,focus,left,tabs,active,ok,timing_ok"
            left = 808
            tabs = "0/1/2/3"
            for i, (cycle, delay, action, expected, x, y) in enumerate(os_replay.script()):
                # Withhold all timed observations until the last injection.
                if i == 1 and not done.wait(timeout=2):
                    return
                if action == "move":
                    left = x - 64
                elif action == "alt-shift-left":
                    tabs = "1/0/2/3"
                elif action == "ctrl-w":
                    tabs = "0/2/3"
                active = int(expected == "tab.1")
                yield (f"{cycle},{delay},{delay * 1000},{action},{x},{y},{expected},{expected},"
                       f"{left},{tabs},{active},true,true")
            yield from trailing

        app = Mock(pid=42, stdout=observations())
        app.poll.return_value = None
        app.wait.return_value = 0
        output = output or io.StringIO()
        lines = os_replay.queue.Queue()
        with (patch.object(sys, "platform", platform), patch.object(os_replay, "time") as clock,
              patch.object(os_replay.queue, "Queue", return_value=lines), redirect_stdout(output)):
            clock.now = 0
            clock.perf_counter_ns.side_effect = lambda: clock.now
            # No queue checks or process polling between waking up and sending.
            empty = lines.empty
            awake = False

            def check_queue():
                self.assertFalse(awake)
                return empty()

            lines.empty = check_queue
            app.poll.side_effect = lambda: self.assertFalse(awake)

            def sleep(t):
                nonlocal awake
                awake = True
                clock.now += round(t * 1e9)
                if clock.now == 50_000_000:
                    clock.now += 4_000_000

            def send(pid, action, x, y):
                nonlocal awake
                awake = False
                if action == fail:
                    raise RuntimeError("partial send")
                if action == "ctrl-w":
                    done.set()

            clock.sleep.side_effect = sleep
            driver.send.side_effect = send
            try:
                os_replay.replay(app, driver, (240, 90))
            finally:
                done.set()
        return list(csv.DictReader(io.StringIO(output.getvalue())))

    def test_external_protocol(self):
        driver = Mock()
        rows = self.run_protocol(driver)
        self.assertEqual(len(rows), 611)
        self.assertEqual(driver.send.call_count, 512)
        self.assertEqual(driver.send.call_args_list[3].args, (42, "move", 1144, 423))
        self.assertEqual(driver.send.call_args_list[-1].args[1], "ctrl-w")
        driver.release.assert_not_called()
        self.assertEqual(rows[0]["layout"], "English (US)")
        self.assertEqual(rows[0]["probe_y"], "512.5")
        self.assertEqual([row["send_jitter_us"] for row in rows[1:4]], ["4000", "-4000", "0"])
        self.assertGreater(int(rows[1]["round_trip_us"]), 20_000_000)

    def test_blank_line_is_not_eof(self):
        for trailing in (("\n",), (" \r\n", "unexpected observation\n")):
            with self.subTest(trailing=trailing), self.assertRaisesRegex(ValueError, "extra observations"):
                self.run_protocol(Mock(), trailing=trailing)

    def test_blank_line_during_observations(self):
        app = Mock(stdout=["first\n", " \r\n", "next\n"])
        _, _, receive = os_replay.observation_stream(app)
        self.assertEqual(receive("app observation")[0], "first")
        with self.assertRaisesRegex(ValueError, "blank line during app observation"):
            receive("app observation")
        self.assertEqual(receive("app observation")[0], "next")

    def test_failed_release_preserves_observations_and_send_error(self):
        driver = Mock()
        driver.release.side_effect = RuntimeError("release failure")
        output, errors = io.StringIO(), io.StringIO()
        with redirect_stderr(errors), self.assertRaisesRegex(RuntimeError, "partial send"):
            self.run_protocol(driver, fail="down", output=output)
        self.assertIn("release failure", errors.getvalue())
        self.assertEqual([row["action"] for row in csv.DictReader(io.StringIO(output.getvalue()))], ["start"])

    def test_release_after_partial_send(self):
        for action in ("board", "down", "move", "up", "ctrl-w"):
            driver = Mock()
            with self.subTest(action=action), self.assertRaisesRegex(RuntimeError, "partial send"):
                self.run_protocol(driver, fail=action)
            if action == "ctrl-w":  # board already released
                driver.release.assert_not_called()
            else:
                driver.release.assert_called_once_with(*driver.send.call_args.args[-2:])
