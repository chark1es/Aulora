// The same rule as mask_secrets in ../helpers.sh, for logs of the updater.
import { decodeEnvValue } from "./env-value.mjs";

const SECRET_NAME = /TOKEN|SECRET|PASSWORD|KEY|JWK/i;
const SECRET_LINE = /token|secret|password|key/i;

function secretValues(envText) {
  const values = [];
  for (const line of envText.split("\n")) {
    const eq = line.indexOf("=");
    if (eq === -1 || line.trimStart().startsWith("#")) continue;
    if (!SECRET_NAME.test(line.slice(0, eq))) continue;
    const written = line.slice(eq + 1);
    // As it is written, too: Compose quotes a line that it cannot read.
    values.push(decodeEnvValue(written), written.trim().replace(/^(["'])(.*)\1$/, "$2"));
  }
  return values.filter((value) => value.length >= 8);
}

/**
 * Hides the values of secrets in the `.env` text, and long values on every line
 * that mentions a secret. The line itself stays, because it may be the reason.
 */
export function maskSecrets(log, envText) {
  let text = log;
  for (const value of secretValues(envText)) text = text.replaceAll(value, "***");
  return text
    .split("\n")
    .map((line) =>
      SECRET_LINE.test(line) ? line.replace(/[A-Za-z0-9_+/=-]{20,}/g, "***") : line,
    )
    .join("\n");
}
