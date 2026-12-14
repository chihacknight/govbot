// A failed step in plain words: what did not finish, and "Try again". The tool's own last line
// ("🔁 Syncing 1 repos") tells a person nothing, so it goes in a "Details" fold beside the sentence.

/** "Downloading Illinois" -> "Illinois didn't finish downloading. Try again." */
export function plainFailure(label: string, stopped = false): string {
  if (stopped) return `${label.replace(/^Downloading /, "The download of ")} was stopped. Try again.`;
  const dl = /^Downloading (.+)$/.exec(label);
  if (dl) return `${dl[1]} didn't finish downloading. Try again.`;
  return `${label} didn't finish. Try again.`;
}
