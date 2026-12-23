"""`hardware.py observer`, unchanged, noting what its final receive got.

The harness raises "observer received unsolicited data" for a data frame and
for a closed connection alike. This wrapper records the message type on stderr,
so the two can be told apart, then runs the harness script itself.
"""
import runpy
import sys

from . import harness


def record_final_message():
    import observer

    finish = observer.Observer.finish

    async def recorded_finish(self, out):
        receive = self.ws.receive

        async def recorded(*arguments, **options):
            message = await receive(*arguments, **options)
            print(f"M0B_FINAL_MESSAGE {message.type.name}", file=sys.stderr, flush=True)
            return message

        self.ws.receive = recorded
        await finish(self, out)

    observer.Observer.finish = recorded_finish


if __name__ == "__main__":
    record_final_message()
    script = str(harness.RUST / "m0b/hardware.py")
    sys.argv = [script, "observer", *sys.argv[1:]]
    runpy.run_path(script, run_name="__main__")
