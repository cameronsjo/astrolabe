// FORK(no-telemetry): the Privacy page. It takes the place of upstream's
// pages/privacy.js, whose switch and report view have nothing to act on here:
// Astrolabe never collects usage data (src/fork/no_telemetry.rs).
export const privacyPage = {
  privacy(t) {
    return this.group(t, "Usage data", [
      this.row(t, "Never collected or sent", "Astrolabe doesn't count what you use, and there's nothing to turn off."),
    ]);
  },
};
