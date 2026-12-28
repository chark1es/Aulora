"""Makes the server work as hard as a team of about fifty at a bad moment: everybody
opens the web client and signs in, several people save and open files of 90 MB, and
others read documents."""
import concurrent.futures
import os
import pathlib
import re
import sys
import time
import urllib.error
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from client import Client, Refused  # noqa: E402

site = sys.argv[1]
# measure.py reads here what goes on when a service needs the most.
STEP = pathlib.Path(sys.argv[2]) if len(sys.argv) > 2 else None
PART = 4 * 1024 * 1024
PDF = b"%PDF-1.7\n" + os.urandom(90 * 1024 * 1024) + b"\n%%EOF\n"


def together(name, threads, jobs):
    if STEP:
        STEP.write_text(name)
    start, refused = time.monotonic(), 0
    with concurrent.futures.ThreadPoolExecutor(threads) as pool:
        results = []
        for job in [pool.submit(*job) for job in jobs]:
            try:
                results.append(job.result())
            except Refused as error:
                # Being told to wait is an answer, and a broken server isn't.
                if error.status not in (409, 429, 503):
                    raise
                refused += 1
    print(f"{name}: {len(results)} done, {refused} told to wait, {time.monotonic() - start:.0f} s", flush=True)
    return results


def visit():
    """A first visit, after which the service worker fetches every file of the client."""
    with send(f"{site}/", 60) as page, send(f"{site}/sw.js", 60) as worker:
        named = re.findall(r"/assets/[\w.-]+", page.read().decode() + worker.read().decode())
    assert any("/part-" in name for name in named), "this isn't the web client"
    for name in sorted(set(named)):
        with send(urllib.request.Request(site + name, headers={"accept-encoding": "br"}), 60) as answer:
            assert answer.headers["content-encoding"] == "br", name
            answer.read()


def once(name):
    return {"save": name, "epoch": int(time.time() * 1000)}


def send(request, timeout):
    """An answer such as "later" is one here too, and no server that has gone."""
    try:
        return urllib.request.urlopen(request, timeout=timeout)
    except urllib.error.HTTPError as error:
        raise Refused(error.code, error.read().decode(errors="replace")) from None


def upload(client, name, content):
    start = {"place": {"kind": "own"}, "name": name, "mime": "application/pdf", "size": len(content)}
    made = client.command("attachments.start", start)
    for part in range(made["parts"]):
        request = urllib.request.Request(
            f"{site}/v2/attachments/{made['id']}/original/{part}",
            content[part * PART : (part + 1) * PART],
            {"authorization": f"Bearer {client.token}"},
            method="PUT",
        )
        send(request, 120).close()
    return client.command("attachments.finish", {"id": made["id"]})


def save(client, number, stored):
    file = f"{number:032x}"
    new = {"file": file, "once": once(f"load-{number}"), "name": "Large.pdf", "format": "pdf",
           "place": {"kind": "private"}, "upload": stored}
    client.post("/v2/files/create", new)
    return file


def read(client, file):
    opened = client.query("files.open", {"file": file})
    with send(site + opened["url"], 300) as answer:
        size = 0
        while chunk := answer.read(1 << 20):
            size += len(chunk)
            time.sleep(0.01)  # A slow reader keeps the whole file in the server's memory.
    assert size == len(PDF), size


def document(client, number):
    file = f"{number:032x}"
    made = client.post("/v2/files/new", {
        "file": file, "once": once(f"load-{number}"), "name": "Notes.docx", "format": "docx",
        "place": {"kind": "private"},
    })
    for _ in range(5):
        client.post("/v2/files/view", {"file": file, "revision": made["head"], "part": 0})


def main():
    together("50 first visits", 50, [(visit,) for _ in range(50)])
    client = Client(site)
    client.sign_in()
    together("40 sign-ins", 40, [(Client(site).sign_in,) for _ in range(40)])
    stored = together("4 uploads of 90 MB", 4, [(upload, client, "Large.pdf", PDF) for _ in range(4)])
    files = together("4 saves of 90 MB at once", 4,
                     [(save, client, 100 + n, one) for n, one in enumerate(stored)])
    if not files:
        sys.exit("no large file was saved, so this measures nothing")
    together("16 slow downloads of 90 MB at once", 16, [(read, client, files[n % len(files)]) for n in range(16)])
    together("12 documents that are read", 12, [(document, client, 200 + n) for n in range(12)])


try:
    main()
except urllib.error.URLError as error:
    sys.exit(f"the server stopped answering: {error}")
