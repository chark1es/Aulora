/**
 * Reads what stands after `KEY=` in `.env`, as Docker Compose does. `env_quote`
 * in ../helpers.sh writes it. `$NAME` is left alone: only Compose knows its value.
 */
export function decodeEnvValue(written) {
  const value = written.trim();
  const [quote] = value;
  if (quote !== '"' && quote !== "'") {
    return value
      .split(" #", 1)[0]
      .trimEnd()
      .replaceAll("$$", () => "$");
  }
  let text = "";
  for (let i = 1; i < value.length; i++) {
    const pair = value.slice(i, i + 2);
    if (value.charAt(i) === quote) return text;
    if (pair === `\\${quote}`) text += quote;
    else if (pair === "\\\\") text += quote === '"' ? "\\" : pair;
    else if (quote === '"' && (pair === "$$" || pair === "\\$")) text += "$";
    else {
      text += value.charAt(i);
      continue;
    }
    i += 1;
  }
  return text;
}
