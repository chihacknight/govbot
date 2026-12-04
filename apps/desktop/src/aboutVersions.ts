// The "About" lines on Home: which version each part of Govbot is, and whether the
// govbot command on this computer is the one that came with the app.

export type Versions = {
  app: string;
  bundled_cli: string | null;
  installed_cli: string | null;
  installed_exists: boolean;
  installed_path: string;
  installed_is_ours: boolean;
};

/** The numbers only (`0.2.19`), so a nightly stamp doesn't make equal releases look different. */
function core(v: string): string {
  return v.split(/[-+]/)[0];
}

export function aboutLines(v: Versions): string[] {
  const lines = [`Govbot ${v.app}`];
  const bundled = v.bundled_cli;
  const installed = v.installed_cli;
  if (!installed) {
    if (v.installed_exists) {
      lines.push(`govbot command: installed at ${v.installed_path}, version unknown`);
    } else {
      lines.push(bundled ? `govbot command: ${bundled} (in the app, not installed yet)` : "govbot command: not found");
    }
  } else if (v.installed_is_ours) {
    lines.push(`govbot command: ${installed}, from this app`);
  } else if (bundled && core(bundled) === core(installed)) {
    lines.push(`govbot command: ${installed} at ${v.installed_path}, same version as this app, installed separately`);
  } else if (bundled && compare(bundled, installed) > 0) {
    lines.push(`govbot command: ${installed} at ${v.installed_path} (older than this app's ${bundled}; the app updates it on the next start)`);
  } else {
    lines.push(`govbot command: ${installed} at ${v.installed_path}, yours, not changed${bundled ? ` (this app has ${bundled})` : ""}`);
  }
  return lines;
}

function compare(a: string, b: string): number {
  const x = core(a).split(".").map(Number);
  const y = core(b).split(".").map(Number);
  for (let i = 0; i < 3; i++) if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) - (y[i] ?? 0);
  return 0;
}
