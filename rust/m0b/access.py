"""Exercise resume and active revocation after the measured capture has ended."""
import ssl

import aiohttp

from proxy import ORIGIN, require


async def policy_checks(cert, sql, token):
    headers = {"Authorization": f"Bearer {token}"}
    tls = ssl.create_default_context(cafile=str(cert))
    async with aiohttp.ClientSession(headers=headers) as client:
        async with client.ws_connect(ORIGIN + "/v2/sync", ssl=tls) as ws:
            welcome = await ws.receive_json(timeout=3)
            require(welcome["author"] == "theo", "bad principal")
            await ws.send_json({"type": "Subscribe", "cursor": 999})
            event = await ws.receive_json(timeout=3)
            require(event == {"type": "Event", "id": "m0b-v12-1000", "body": "m0b-v12-1000",
                              "seq": 1000, "author": "mira"}, "bad resume")
            ready = await ws.receive_json(timeout=3)
            require(ready == {"type": "Ready", "cursor": 1000}, "bad resume boundary")
            await ws.send_json({"type": "Replay", "cursor": -1})
            require(await ws.receive_json(timeout=3) == {"type": "Invalid"}, "negative cursor")
            sql("DELETE FROM grants WHERE member='theo' AND channel='design'")
            try:
                require(await ws.receive_json(timeout=3) == {"type": "Denied"}, "stale grant")
                await ws.send_json({"type": "Replay", "cursor": 999})
                require(await ws.receive_json(timeout=3) == {"type": "Denied"}, "revoked replay")
            finally:
                sql("INSERT INTO grants VALUES ('theo','design')")
