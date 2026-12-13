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
