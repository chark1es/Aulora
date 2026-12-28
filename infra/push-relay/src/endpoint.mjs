/**
 * Where a UnifiedPush wake may go. The endpoint is a URL that a member's app
 * registered, so it is untrusted: without these checks a member could make the
 * relay send requests into its own network.
 *
 * The relay resolves the name itself and connects to exactly the addresses it
 * checked, so a second lookup can't lead elsewhere. It never follows a redirect
 * and never reads the answer's body.
 */

import { lookup } from "node:dns/promises";
import { request as httpRequest } from "node:http";
import { request as httpsRequest } from "node:https";
import { BlockList, isIP } from "node:net";

/** The caller learns only that the endpoint was refused, never why. */
export class EndpointRefused extends Error {}

function blockList(family, subnets) {
  const list = new BlockList();
  for (const subnet of subnets) {
    const [address, prefix] = subnet.split("/");
    list.addSubnet(address, Number(prefix), family);
  }
  return list;
}

// IANA special-purpose registries. "Local" ones are fine for a listed host.
const LOCAL_V4 = blockList("ipv4", [
  "10.0.0.0/8",
  "100.64.0.0/10",
  "127.0.0.0/8",
  "172.16.0.0/12",
  "192.168.0.0/16",
]);
const REFUSED_V4 = blockList("ipv4", [
  "0.0.0.0/8",
  "169.254.0.0/16", // link-local, and the metadata service of cloud hosts
  "192.0.0.0/24",
  "192.0.2.0/24",
  "192.88.99.0/24",
  "198.18.0.0/15",
  "198.51.100.0/24",
  "203.0.113.0/24",
  "224.0.0.0/3", // multicast, reserved and broadcast
]);
const LOCAL_V6 = blockList("ipv6", ["::1/128", "fc00::/7"]);
/** Global unicast. Everything outside it is refused unless it is local. */
const GLOBAL_V6 = blockList("ipv6", ["2000::/3"]);
const REFUSED_V6 = blockList("ipv6", [
  "2001::/23", // protocol assignments, including Teredo
  "2001:db8::/32",
  "2002::/16", // 6to4, which embeds an IPv4 address
  "3fff::/20",
]);

/** `public`, `local` or `refused`. Unknown forms are refused. */
export function addressKind(address) {
  if (isIP(address) === 4) {
    if (LOCAL_V4.check(address, "ipv4")) return "local";
    return REFUSED_V4.check(address, "ipv4") ? "refused" : "public";
  }
  let canonical;
  try {
    canonical = new URL(`http://[${address}]/`).hostname.slice(1, -1);
  } catch {
    return "refused"; // Also a zone, as in `fe80::1%eth0`.
  }
  // IPv4-mapped, and NAT64 on hosts that only have IPv6: judge the IPv4 address.
  const embedded = /^(?:::ffff:|64:ff9b::)([0-9a-f]{1,4}):([0-9a-f]{1,4})$/.exec(canonical);
  if (embedded !== null) {
    const [high, low] = embedded.slice(1).map((group) => Number.parseInt(group, 16));
    return addressKind([high >> 8, high & 255, low >> 8, low & 255].join("."));
  }
  if (LOCAL_V6.check(canonical, "ipv6")) return "local";
  if (REFUSED_V6.check(canonical, "ipv6")) return "refused";
  return GLOBAL_V6.check(canonical, "ipv6") ? "public" : "refused";
}

const DEFAULT_PORTS = new Map([
  ["http:", 80],
  ["https:", 443],
]);

/**
 * Reads `UNIFIEDPUSH_ALLOWED_HOSTS`: `host` or `host:port`, separated by commas.
 * Without a port, only 80 and 443 are allowed, so that listing one service
 * doesn't open every other one on that machine.
 */
export function parseAllowedHosts(text = "") {
  const hosts = new Set();
  const invalid = [];
  for (const entry of text.split(/[\s,]+/).filter((part) => part.length > 0)) {
    // eslint-disable-next-line security/detect-unsafe-regex -- Anchored, without nested repetition, and it only reads the operator's own setting.
    const match = /^(\[[0-9a-f:.]+\]|[a-z0-9_.-]+)(?::(\d{1,5}))?$/i.exec(entry);
    let hostname;
    try {
      hostname = plainHostname(new URL(`http://${match[1]}/`));
    } catch {
      invalid.push(entry);
      continue;
    }
    const ports = match[2] === undefined ? DEFAULT_PORTS.values() : [Number(match[2])];
    for (const port of ports) hosts.add(`${hostname} ${port}`);
  }
  return { hosts, invalid };
}

function plainHostname(url) {
  return url.hostname.replace(/^\[|\]$/g, "").replace(/\.$/, "");
}

export async function resolveAll(hostname) {
  return await lookup(hostname, { all: true, verbatim: true });
}

/** The URL and the addresses to connect to, or `EndpointRefused`. */
export async function checkEndpoint(token, { allowedHosts = new Set(), resolve = resolveAll }) {
  let url;
  try {
    url = new URL(token);
  } catch {
    throw new EndpointRefused();
  }
  const defaultPort = DEFAULT_PORTS.get(url.protocol);
  if (defaultPort === undefined || url.username !== "" || url.password !== "") {
    throw new EndpointRefused();
  }
  const hostname = plainHostname(url);
  const listed = allowedHosts.has(`${hostname} ${url.port === "" ? defaultPort : url.port}`);
  if (url.protocol !== "https:" && !listed) {
    throw new EndpointRefused();
  }
  const family = isIP(hostname);
  let addresses;
  try {
    addresses = family === 0 ? await resolve(hostname) : [{ address: hostname, family }];
  } catch {
    throw new EndpointRefused();
  }
  // One bad address refuses the name: it could be the one that is used.
  const accepted = addresses.every(({ address }) => {
    const kind = addressKind(address);
    return kind === "public" || (listed && kind === "local");
  });
  if (addresses.length === 0 || !accepted) {
    throw new EndpointRefused();
  }
  return { url, addresses };
}

/** Posts once to one of `addresses` and resolves to the status alone. */
export function postOnce({ url, addresses, headers, body, signal }) {
  const send = url.protocol === "https:" ? httpsRequest : httpRequest;
  return new Promise((resolve, reject) => {
    const request = send(url, {
      method: "POST",
      headers: { ...headers, "content-length": Buffer.byteLength(body) },
      // No shared connections: each one belongs to the addresses checked for it.
      agent: false,
      maxHeaderSize: 8 * 1024,
      signal,
      // TLS and the Host header still use the name.
      lookup: (_hostname, options, callback) => {
        if (options.all) callback(null, addresses);
        else callback(null, addresses[0].address, addresses[0].family);
      },
    });
    request.on("error", reject);
    request.on("response", (response) => {
      response.on("error", () => undefined);
      resolve(response.statusCode ?? 0);
      response.destroy();
    });
    request.end(body);
  });
}
