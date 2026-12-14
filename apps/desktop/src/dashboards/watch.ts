// The app's side of a dashboard tab: `dashboard-changed` from the folder watch (dashboards.rs),
// so a tab reloads when Claude saves a file, and the dashboard check behind the Draft badge.
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

/** `govbot dash check --json`'s answer (findings as dash check prints them). `ran` is false when this govbot has no dash check. */
export type Check = {
  ran: boolean;
  ok: boolean;
  errors: number;
  warnings: number;
  findings: Array<{ level: "error" | "warning"; rule?: string; file?: string; line?: number; message: string }>;
  message: string;
};

export function checkDashboard(id: string): Promise<Check> {
  return invoke<Check>("dashboard_check", { id });
}

/** Calls `fn(id)` each time a dashboard folder changes (or appears, or goes); returns the unsubscribe. */
export function onDashboardChanged(fn: (id: string) => void): () => void {
  let stop: (() => void) | null = null;
  let stopped = false;
  void listen<{ id: string }>("dashboard-changed", (e) => fn(e.payload.id)).then((un) => {
    if (stopped) un();
    else stop = un;
  });
  return () => {
    stopped = true;
    stop?.();
  };
}
