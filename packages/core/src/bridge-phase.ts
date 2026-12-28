/**
 * How far an operator has moved a server to Aulora 2.0, from
 * `server.publicConfig.bridge`. `draining` pauses calls; `frozen` refuses every
 * change. Servers from before the field read as `open`.
 */
export type BridgePhase = "open" | "draining" | "frozen";

export function bridgePhase(config: unknown): BridgePhase {
  const phase = (config as { bridge?: { phase?: unknown } | null } | null | undefined)?.bridge
    ?.phase;
  return phase === "draining" || phase === "frozen" ? phase : "open";
}
