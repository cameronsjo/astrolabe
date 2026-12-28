// FORK(no-telemetry): the Privacy page. It takes the place of upstream's
// pages/privacy.js, whose switch and report view have nothing to act on here:
// upstream's usage reports never run (src/fork/no_telemetry.rs).
export const privacyPage = {
  privacy(t) {
    return this.group(t, "Usage data", [
      this.row(t, "Never sent", "Astrolabe never reports how you use it to anyone. There's nothing to turn off."),
    ]);
  },
};
