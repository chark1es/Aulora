"""The reporter runs while a role is still launching."""
import tempfile
import unittest
from pathlib import Path

from . import roles


class Launching(unittest.IsolatedAsyncioTestCase):
    async def test_a_role_reports_nothing_until_its_process_exists(self):
        with tempfile.TemporaryDirectory() as directory:
            for name in ("sender", "observer"):
                message = {"role": name, "attempt": "mac-linux-r1-a1"}
                await roles.role(None, message, Path(directory)).reports()


if __name__ == "__main__":
    unittest.main()
