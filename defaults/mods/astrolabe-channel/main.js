// FORK(astrolabe): Space-as-Project-Channel (Coordinator/Threads)
// and WebKit URL-open safety gate (scheme allowlist, loopback/RFC1918/CGNAT block,
// IDN/punycode homograph detection, tool/server attribution, profile: "agent" isolation).

import { View, div } from "gpui-kit";
import { exec, notify, readTextFile, run, spaces, writeTextFile } from "herdr";

const COORDINATOR_DISABLED_TOOLS = Object.freeze(["write", "edit", "bash", "bg_run"]);
const THREAD_CHILD_TTL_MS = 15 * 60 * 1000;
const STANDARD_TTL_MS = 60 * 60 * 1000;

function defaultChannel(spaceId, name, folder) {
  return {
    version: 1,
    spaceId,
    name: name || spaceId,
    foldersAllow: folder ? [folder] : [],
    linearProject: null,
    linearIssue: null,
    statusMdPath: folder ? `${folder}/status.md` : null,
    coordinator: {
      sessionId: null,
      readOnly: true,
      sandboxMode: "read-only",
      disabledTools: [...COORDINATOR_DISABLED_TOOLS],
    },
    threads: [],
    networkPosture: "pkg_mgrs",
    allowedDomains: [],
  };
}

/**
 * Compile the effective runtime policy for a Space's pinned Coordinator.
 * Always enforces `readOnly: true`, Seatbelt `read-only` mode, and disabled write/exec tools
 * regardless of what was written in `astrolabe-channel.json`.
 */
function compileCoordinatorPolicy(channel) {
  return {
    sessionId: channel?.coordinator?.sessionId ?? null,
    readOnly: true,
    sandboxMode: "read-only",
    disabledTools: [...COORDINATOR_DISABLED_TOOLS],
    foldersAllow: Array.isArray(channel?.foldersAllow) ? [...channel.foldersAllow] : [],
  };
}

/**
 * Create a child-thread record tagged `threadChild: true` with shorter 15-min awake TTL.
 */
function createThreadRecord({ threadId, harness, threadChild = true }) {
  return {
    threadId,
    harness,
    threadChild: Boolean(threadChild),
    approvalTtlMs: threadChild ? THREAD_CHILD_TTL_MS : STANDARD_TTL_MS,
    status: "active",
  };
}

function isBlockedIpv4Host(host) {
  const parts = host.split(".");
  if (parts.length !== 4) return false;
  const nums = parts.map((p) => Number(p));
  if (nums.some((n) => !Number.isInteger(n) || n < 0 || n > 255)) return false;
  const [a, b] = nums;
  if (a === 0 || a === 10 || a === 127) return true;
  if (a === 100 && b >= 64 && b <= 127) return true; // CGNAT / Tailscale
  if (a === 169 && b === 254) return true; // link-local / cloud metadata
  if (a === 172 && b >= 16 && b <= 31) return true;
  if (a === 192 && b === 168) return true;
  if (a >= 224) return true;
  return false;
}

function isBlockedHostname(rawHost) {
  let host = (rawHost || "").trim().toLowerCase();
  if (host.startsWith("[") && host.endsWith("]")) host = host.slice(1, -1);
  while (host.endsWith(".")) host = host.slice(0, -1);
  if (!host) return true;
  if (host === "localhost" || host.endsWith(".localhost")) return true;
  if (host === "::" || host === "::1") return true;
  if (host.startsWith("::ffff:")) {
    const tail = host.slice("::ffff:".length);
    return isBlockedIpv4Host(tail) || true;
  }
  if (/^(?:fc|fd|fe8|fe9|fea|feb)/i.test(host) && host.includes(":")) return true;
  // Numeric shorthand IPv4 literals (e.g. 2130706433, 0x7f000001)
  if (/^(?:0x[0-9a-f]+|0[0-7]+|\d+)$/i.test(host)) return true;
  if (isBlockedIpv4Host(host)) return true;
  return false;
}

/**
 * Inspect an agent- or MCP-supplied URL before opening it in Herdr's WebKit pane.
 * - Allows only `http:` and `https:` schemes.
 * - Rejects loopback, RFC1918, link-local, CGNAT (`100.64.0.0/10`), and IPv4-mapped IPv6.
 * - Flags IDN / punycode (`xn--` labels or non-ASCII hostnames) for homograph review.
 * - Always specifies `profile: "agent"` to isolate from Cameron's personal browser profile.
 */
function inspectAgentUrl(rawUrl, attribution = {}) {
  const toolName = attribution.toolName || "unknown_tool";
  const serverName = attribution.serverName || "local";
  let parsed;
  try {
    parsed = new URL(String(rawUrl));
  } catch {
    return {
      allowed: false,
      reason: "invalid_url",
      toolName,
      serverName,
      profile: "agent",
    };
  }

  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return {
      allowed: false,
      reason: "disallowed_scheme",
      scheme: parsed.protocol,
      toolName,
      serverName,
      profile: "agent",
    };
  }

  if (isBlockedHostname(parsed.hostname)) {
    return {
      allowed: false,
      reason: "blocked_host",
      hostname: parsed.hostname,
      toolName,
      serverName,
      profile: "agent",
    };
  }

  const labels = parsed.hostname.toLowerCase().split(".");
  const hasPunycode = labels.some((l) => l.startsWith("xn--"));
  const hasNonAscii = /[^\x20-\x7e]/.test(String(rawUrl));
  const punycodeWarning =
    hasPunycode || hasNonAscii
      ? `IDN/punycode hostname detected (${parsed.hostname}) via ${toolName}/${serverName}`
      : null;

  return {
    allowed: true,
    reason: "ok",
    url: parsed.href,
    hostname: parsed.hostname,
    toolName,
    serverName,
    punycodeWarning,
    requiresConfirmation: Boolean(punycodeWarning),
    profile: "agent",
  };
}

function openAgentUrl(rawUrl, attribution, deps = {}) {
  const openFn = deps.open ?? ((payload) => run("browser.open", payload));
  const notifyFn = deps.notify ?? ((n) => notify(n));
  const verdict = inspectAgentUrl(rawUrl, attribution);

  if (!verdict.allowed) {
    notifyFn({
      title: "Astrolabe blocked URL",
      body: `${verdict.toolName}/${verdict.serverName} tried to open blocked URL (${verdict.reason})`,
    });
    return { opened: false, verdict };
  }

  if (verdict.requiresConfirmation && !deps.confirmed) {
    notifyFn({
      title: "Astrolabe URL confirmation required",
      body: verdict.punycodeWarning,
    });
    return { opened: false, verdict };
  }

  openFn({ url: verdict.url, profile: "agent" });
  return { opened: true, verdict };
}

export default class AstrolabeChannel extends View {
  async onCommand(command, args) {
    if (command === "astrolabe.init_channel") {
      const active = spaces().find((s) => s.active);
      if (!active || !active.folder) {
        notify({ title: "Channel file", body: "This space has no folder on this computer." });
        return;
      }
      const channelPath = `${active.folder}/astrolabe-channel.json`;
      const existing = await readTextFile(channelPath);
      if (existing) {
        notify({ title: "Channel file", body: `It is already there: ${channelPath}` });
        return;
      }
      const doc = defaultChannel(active.id, active.name, active.folder);
      await writeTextFile(channelPath, `${JSON.stringify(doc, null, 2)}\n`, null);
      notify({ title: "Channel file", body: `Created ${channelPath}` });
      return;
    }

    if (command === "astrolabe.open_url_safe") {
      const targetUrl = typeof args === "string" ? args.trim() : args?.url;
      if (!targetUrl) return;
      openAgentUrl(targetUrl, {
        toolName: typeof args === "object" ? args?.toolName : "palette",
        serverName: typeof args === "object" ? args?.serverName : "astrolabe",
      });
    }
  }

  render() {
    return div();
  }
}
