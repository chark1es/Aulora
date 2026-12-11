/**
 * ICE server assembly for the peer mesh. The merge and refresh logic is shared
 * with mobile in `@aulora/core`; this module keeps the web import path.
 */
export {
  baseIceServers,
  DEFAULT_STUN_SERVERS,
  type IceServerConfig,
  IceServerSource,
  type IceServerSourceOptions,
  mergeIceServers,
  TURN_REFRESH_MARGIN_SECONDS,
  TURN_RETRY_SECONDS,
} from "@aulora/core";
