import type { Snapshot } from "./api";
import { formatBytes } from "./api";

export type Pill = { kind: "ok" | "warn" | "err" | "busy" | ""; text: string };

export function voicePill(s: Snapshot): Pill {
  if (s.voice.vanillaMode) return { kind: "warn", text: "Vanilla" };
  if (!s.settings.syncplay.enabled) return { kind: "", text: "Syncplay off" };
  if (!s.voice.settingOn) return { kind: "", text: "Off" };
  if (!s.voice.relayUp) return { kind: "busy", text: "Starting" };
  const n = s.voice.activeUsers;
  return { kind: "ok", text: n === 0 ? "On" : n === 1 ? "1 talking" : `${n} talking` };
}

export function syncplayPill(s: Snapshot): Pill {
  if (s.syncplay.running) {
    const n = s.syncplay.users;
    return { kind: "ok", text: n === 0 ? "Running" : n === 1 ? "1 user" : `${n} users` };
  }
  if (s.syncplay.error) return { kind: "err", text: "Error" };
  return { kind: "", text: "Off" };
}

export function jellyfinPill(s: Snapshot): Pill {
  const j = s.jellyfin;
  switch (j.phase) {
    case "running":
      return { kind: "ok", text: "Running" };
    case "downloading": {
      const p = j.progress;
      const pct = p && p.total ? Math.floor((p.downloaded / p.total) * 100) : 0;
      return { kind: "busy", text: p ? `Downloading ${pct}% of ${formatBytes(p.total)}` : "Downloading" };
    }
    case "installing":
      return { kind: "busy", text: "Installing" };
    case "starting":
      return { kind: "busy", text: "Starting" };
    case "stopping":
      return { kind: "busy", text: "Stopping" };
    case "error":
      return { kind: "err", text: "Error" };
    default:
      return { kind: "", text: "Off" };
  }
}

export function plexPill(s: Snapshot): Pill {
  switch (s.plex.phase) {
    case "running":
      if (s.plexAccount.ownsServer === false) return { kind: "err", text: "Another account's server" };
      return s.plexAccount.signedIn ? { kind: "ok", text: "Running" } : { kind: "warn", text: "Link your account" };
    case "unclaimed":
      return { kind: "warn", text: "Needs setup in Plex" };
    case "notRunning":
      return { kind: "warn", text: "Not running" };
    case "notInstalled":
      return { kind: "warn", text: "Not installed" };
    default:
      return { kind: "", text: "Off" };
  }
}

export function tlsPill(s: Snapshot): Pill {
  const t = s.tls;
  switch (t.phase) {
    case "ready":
      return t.error
        ? { kind: "warn", text: "Needs attention" }
        : { kind: t.staging ? "warn" : "ok", text: t.staging ? "Test certificate" : "Certificate active" };
    case "issuing":
      return { kind: "busy", text: "Getting certificate" };
    case "incomplete":
      return { kind: "warn", text: "Needs setup" };
    case "error":
      return { kind: "err", text: "Error" };
    default:
      return { kind: "", text: "Off" };
  }
}

export function upnpPill(s: Snapshot): Pill {
  const u = s.upnp;
  if (!u.active) return { kind: "", text: "Off" };
  if (u.error || u.mappings.some((m) => m.state === "error")) return { kind: "err", text: "Not forwarded" };
  if (u.doubleNat) return { kind: "warn", text: "Double NAT" };
  return { kind: "ok", text: "Forwarded" };
}

/** The Network page's worst news: the certificate or the port forwarding. */
export function networkPill(s: Snapshot): Pill {
  const rank = ["", "ok", "busy", "warn", "err"];
  const [tls, upnp] = [tlsPill(s), upnpPill(s)];
  return rank.indexOf(upnp.kind) > rank.indexOf(tls.kind) ? upnp : tls;
}

/** A UPnP port mapping's state, as a pill. */
export const mappingLabel = { ok: "Forwarded", manual: "Already forwarded", error: "Failed" } as const;
export const mappingKind = { ok: "ok", manual: "ok", error: "err" } as const;

/** "Updated by …" for copies a store or package manager updates. */
export function updatedBy(managedBy: string): string {
  switch (managedBy) {
    case "microsoft-store":
      return "Updated by the Microsoft Store";
    case "snap":
      return "Updated by the Snap Store";
    default:
      return "Updated by your package manager";
  }
}

export function updatePill(s: Snapshot): Pill {
  const u = s.update;
  if (u.managedBy === "microsoft-store") return { kind: "", text: "Microsoft Store" };
  if (u.managedBy === "snap") return { kind: "", text: "Snap Store" };
  if (u.managedBy) return { kind: "", text: "Package manager" };
  if (!u.supported) return { kind: "", text: "Development build" };
  switch (u.phase) {
    case "checking":
      return { kind: "busy", text: "Checking" };
    case "downloading":
      return { kind: "busy", text: u.total ? `Downloading ${Math.floor((u.downloaded / u.total) * 100)}%` : "Downloading" };
    case "ready":
      return { kind: "warn", text: `Update ${u.version} ready` };
    case "installing":
      return { kind: "busy", text: "Installing" };
    case "upToDate":
      return { kind: "ok", text: "Up to date" };
    case "error":
      return { kind: "err", text: "Update failed" };
    default:
      return { kind: "", text: "Not checked yet" };
  }
}
