// Plain size and age text for the Data list (Settings).

export function size(bytes: number) {
  if (bytes < 1e6) return `${Math.max(1, Math.round(bytes / 1e3))} KB`;
  if (bytes < 1e9) return `${Math.round(bytes / 1e6)} MB`;
  return `${(bytes / 1e9).toFixed(1)} GB`;
}

export function when(secs: number | null | undefined) {
  if (!secs) return "";
  const days = Math.floor((Date.now() / 1000 - secs) / 86400);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  return `${days} days ago`;
}

/** "84" -> "84th", "1" -> "1st", "112" -> "112th"; anything that isn't a whole number is left as it is. */
export function ordinal(label: string): string {
  if (!/^\d+$/.test(label)) return label;
  const n = Number(label);
  const r = n % 100;
  const sfx = r >= 11 && r <= 13 ? "th" : ({ 1: "st", 2: "nd", 3: "rd" } as Record<number, string>)[n % 10] ?? "th";
  return `${n}${sfx}`;
}
