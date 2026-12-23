"""Every process this package starts goes through here.

Commands are argument lists, never a shell string. Anything that came over the
wire is checked before it gets near one (messages.py), and secrets travel in
the environment, not in the arguments.
"""
import asyncio
import subprocess  # nosec B404
from subprocess import DEVNULL, PIPE, STDOUT, CalledProcessError, TimeoutExpired  # nosec B404

__all__ = ["DEVNULL", "PIPE", "STDOUT", "CalledProcessError", "TimeoutExpired", "NEW_GROUP",
           "run", "start", "spawn"]

NEW_GROUP = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0)


def arguments_only(arguments, options):
    if isinstance(arguments, (str, bytes)) or options.get("shell"):
        raise TypeError("pass an argument list, never a shell command")
    return [str(argument) for argument in arguments]


def run(arguments, **options):
    # A validated argument list without a shell.
    command = arguments_only(arguments, options)
    # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
    return subprocess.run(command, **options)  # nosec B603


def start(arguments, **options):
    # A validated argument list without a shell.
    command = arguments_only(arguments, options)
    # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit.dangerous-subprocess-use-audit, python.lang.security.audit.dangerous-subprocess-use-tainted-env-args.dangerous-subprocess-use-tainted-env-args
    return subprocess.Popen(command, **options)  # nosec B603


async def spawn(arguments, **options):
    # create_subprocess_exec takes a program and arguments and never uses a shell.
    command = arguments_only(arguments, options)
    # nosemgrep: python.lang.security.audit.dangerous-asyncio-create-exec-audit.dangerous-asyncio-create-exec-audit
    return await asyncio.create_subprocess_exec(*command, **options)
