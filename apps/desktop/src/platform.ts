// Words and behaviour that differ by OS, read once from the window's user agent.
// WebView2 (Windows) says "Windows NT", WKWebView (Mac) "Macintosh".

export type Os = "mac" | "windows" | "linux";

export function osOf(userAgent: string): Os {
  if (userAgent.includes("Mac")) return "mac";
  if (userAgent.includes("Windows")) return "windows";
  return "linux";
}

/** The button that shows a file or folder in the OS's file manager, named the OS's way. */
export function revealLabelFor(os: Os): string {
  return os === "mac" ? "Show in Finder" : os === "windows" ? "Show in File Explorer" : "Show in folder";
}

/** How to restart Claude Desktop so it loads Govbot. On Windows, closing its window leaves it
 *  running by the clock, so "quit and reopen" alone didn't load the new connection. */
export function restartClaudeFor(os: Os): string {
  return os === "windows"
    ? "Quit Claude Desktop fully (from its icon next to the clock), then open it again"
    : "Quit and reopen Claude Desktop";
}

export const os: Os = typeof navigator === "undefined" ? "linux" : osOf(navigator.userAgent);
export const isMac = os === "mac";
export const revealLabel = revealLabelFor(os);
export const restartClaude = restartClaudeFor(os);
