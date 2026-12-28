import {
  findMovedServer,
  MOVED_SERVER_FIRST_LOOK_MS,
  MOVED_SERVER_NEXT_LOOK_MS,
  type MovedServer,
} from "@aulora/core";
import { useEffect, useState } from "react";
import { MOBILE_CLIENT_VERSION } from "./client-version";

/**
 * Finds out whether a workspace has moved to a newer major version while its
 * server gives no answer, or says that it is still moving. See
 * `findMovedServer`.
 */
export function useMovedServer(baseUrl: string, inDoubt: boolean): MovedServer | null {
  const [moved, setMoved] = useState<MovedServer | null>(null);
  useEffect(() => {
    if (!inDoubt) {
      setMoved(null);
      return undefined;
    }
    const request = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const look = async () => {
      const found = await findMovedServer(baseUrl, MOBILE_CLIENT_VERSION, {
        signal: request.signal,
      }).catch(() => null);
      if (request.signal.aborted) return;
      if (found === null) lookAfter(MOVED_SERVER_NEXT_LOOK_MS);
      else setMoved(found);
    };
    const lookAfter = (delay: number) => {
      timer = setTimeout(() => void look(), delay);
    };
    lookAfter(MOVED_SERVER_FIRST_LOOK_MS);
    return () => {
      request.abort();
      clearTimeout(timer);
    };
  }, [baseUrl, inDoubt]);
  return moved;
}
