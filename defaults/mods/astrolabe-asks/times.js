// FORK(astrolabe-times): the one way Astrolabe writes a time, so "4 min", "4m" and "16:05" never sit
// side by side. A mod can't import another's file, so each that needs it carries a byte-for-byte copy
// (canonical: astrolabe-asks; scripts/fork/astrolabe-times.test.ts keeps them equal).

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// How long something has been, in its largest unit: "4m", "2h", "3d"; "" under a minute.
export function age(ms) {
  const m = Math.max(0, Math.floor((Number(ms) || 0) / 60000));
  if (m < 60) return m ? `${m}m` : "";
  return m < 1440 ? `${Math.floor(m / 60)}h` : `${Math.floor(m / 1440)}d`;
}

// When something was, in a sentence or at a row's end: "just now", "4m ago", then its day past a
// week: "Dec 3", with the year when it isn't this one. "" with no time.
// `at` and `now` in epoch ms.
export function ago(at, now) {
  if (!(at > 0)) return "";
  if (now - at >= 7 * 86400000) {
    const d = new Date(at), year = d.getFullYear();
    return `${MONTHS[d.getMonth()]} ${d.getDate()}${year === new Date(now).getFullYear() ? "" : `, ${year}`}`;
  }
  const span = age(now - at);
  return span ? `${span} ago` : "just now";
}
