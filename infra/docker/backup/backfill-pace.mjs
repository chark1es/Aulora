// How long a backfill still takes. Nobody has counted its rows, and counting them would take
// as long as the backfill. But each row has a time, and they are read in that order.

/** How much of the time between the first row and the last one is done, from 0 to 1. */
export function shareDone({ first, next, last }) {
  if (first === null || next === null || last === null || last <= first) return null;
  return Math.min(1, Math.max(0, (next - first) / (last - first)));
}

/** In words, or nothing while it can't be said. Rough: a workspace doesn't write evenly. */
export function timeLeft(from, share, elapsedMs) {
  if (from === null || share === null || share <= from) return "";
  const minutes = Math.round((((1 - share) / (share - from)) * elapsedMs) / 60_000);
  if (minutes < 1) return "less than a minute left";
  if (minutes === 1) return "about a minute left";
  if (minutes < 90) return `about ${minutes} minutes left`;
  return `about ${Math.round(minutes / 60)} hours left`;
}
