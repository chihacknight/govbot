// A download's progress, read from the govbot clone line the app passes on
// ("Receiving objects: 12/400 (  3%)", git's own wording), for the Data list's bar.

export type DownloadProgress = { percent: number; label: string };

export function downloadProgress(line: string): DownloadProgress | null {
  const m = /^Receiving objects:\s*(\d+)\/(\d+)\s*\(\s*(\d+)%\)/.exec(line.trim());
  if (!m) return null;
  const percent = Math.min(100, Number(m[3]));
  return percent >= 100
    ? { percent: 100, label: "Downloaded. Setting up the files…" }
    : { percent, label: `Downloading… ${percent}%` };
}
