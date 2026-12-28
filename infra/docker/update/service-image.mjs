// The one way the updater asks which image a Compose service uses. The work is in
// service-image.sh, because deploy.sh needs it on hosts without Bun or Node.js.
import { resolve } from "node:path";

export async function serviceImage({ service, dockerDir, execute, env = {} }) {
  const script = resolve(dockerDir, "update/service-image.sh");
  return (await execute("bash", [script, service], dockerDir, env)).trim();
}
