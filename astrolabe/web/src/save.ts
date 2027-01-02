/** What one write came to: the saved file's hash, or the words for the status pill ("conflict": another version is on disk). */
export type SaveOutcome = { sha256: string } | { error: string };

export interface SaveDeps {
  /** The document as it is now, in the file's own line endings. */
  content(): string;
  /** Writes `content` over the version whose hash is `expectedSha256`. */
  send(content: string, expectedSha256: string): Promise<SaveOutcome>;
  /** The file as it is on disk now. */
  read(): Promise<{ content: string; sha256: string }>;
  status(tone: "ok" | "warn" | "err", label: string): void;
}

/**
 * Saves one document, one write at a time. "saved" shows only when the text on screen is the text
 * that was written. A save asked for while another is being written runs after it, on the hash that
 * one gives back: sent at once, it would name the old version and be refused as a conflict.
 *
 * A save that got no answer may still have been written. When a later one is refused and the file
 * holds the text of such a save, that is this editor's own version, so it writes over it.
 */
export function createSaver(deps: SaveDeps): { opened(sha256: string): void; save(): Promise<void> } {
  let sha256 = "";
  let busy = false;
  let again = false;
  let unanswered: string[] = [];
  const write = async (): Promise<void> => {
    for (;;) {
      again = false;
      deps.status("warn", "saving");
      const sent = deps.content();
      const outcome = await deps.send(sent, sha256).catch((): SaveOutcome => {
        unanswered.push(sent);
        return { error: "offline" };
      });
      if ("error" in outcome) {
        if (outcome.error === "conflict" && unanswered.length > 0) {
          const disk = await deps.read().catch(() => null);
          if (disk && unanswered.includes(disk.content)) {
            sha256 = disk.sha256;
            unanswered = [];
            continue;
          }
        }
        deps.status("err", outcome.error);
        if (again) continue;
        return;
      }
      // Once the version has moved on, a save still on its way names an old one and is refused.
      if (outcome.sha256 !== sha256) unanswered = [];
      sha256 = outcome.sha256;
      if (deps.content() === sent) {
        deps.status("ok", "saved");
        return;
      }
      if (!again) {
        deps.status("warn", "modified");
        return;
      }
    }
  };
  return {
    opened(hash) {
      sha256 = hash;
    },
    async save() {
      if (busy) {
        again = true;
        return;
      }
      busy = true;
      try {
        await write();
      } finally {
        busy = false;
      }
    },
  };
}

/**
 * The line ending to save with. The editor splits lines at any kind and joins them with "\n" unless
 * told, so saving a file made on Windows rewrote every line. A file that mixes kinds still gets "\n".
 */
export function lineEnding(text: string): "\r\n" | "\n" {
  const windows = text.includes("\r\n") && !/\r(?!\n)|(?<!\r)\n/.test(text);
  return windows ? "\r\n" : "\n";
}
