// The same rule as mask_secrets in ../helpers.sh, for logs of the updater.

const SECRET_NAME = /TOKEN|SECRET|PASSWORD|KEY|JWK/i;
const SECRET_LINE = /token|secret|password|key/i;

function secretValues(envText) {
  const values = [];
  for (const line of envText.split("\n")) {
    const eq = line.indexOf("=");
    if (eq === -1 || line.trimStart().startsWith("#")) continue;
    const value = line.slice(eq + 1).replace(/^[\s"']+|[\s"']+$/g, "");
    if (SECRET_NAME.test(line.slice(0, eq)) && value.length >= 8) values.push(value);
  }
  return values;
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
