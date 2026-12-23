// FORK(panel-bench): real wheel events over a place in the app's window, on macOS.
// Built by scripts/fork/panel-bench.
//
//   mac-scroll <pid> <x> <y> <seconds> <events per second> <px per event>
//
// x and y are fractions of the window, or points when above 1. Scrolls down for two seconds, up
// for two, and so on; up first when the px are below 0. Prints "ready <x> <y> <width> <height>"
// once the pointer is there, and "sent <events> <seconds>" at the end. Exits 3
// when this terminal may not post events (System Settings > Privacy & Security > Accessibility).
#include <ApplicationServices/ApplicationServices.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static CGRect window_of(pid_t pid) {
  CGRect best = CGRectNull;
  CFArrayRef all = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
  if (!all) return best;
  for (CFIndex i = 0; i < CFArrayGetCount(all); i++) {
    CFDictionaryRef w = CFArrayGetValueAtIndex(all, i);
    int owner = 0;
    CGRect r;
    CFNumberRef n = CFDictionaryGetValue(w, kCGWindowOwnerPID);
    CFDictionaryRef b = CFDictionaryGetValue(w, kCGWindowBounds);
    if (!n || !b || !CFNumberGetValue(n, kCFNumberIntType, &owner) || owner != pid || !CGRectMakeWithDictionaryRepresentation(b, &r)) continue;
    if (CGRectIsNull(best) || r.size.width * r.size.height > best.size.width * best.size.height) best = r;
  }
  CFRelease(all);
  return best;
}

int main(int argc, char **argv) {
  if (argc != 7) return 2;
  double x = atof(argv[2]), y = atof(argv[3]), seconds = atof(argv[4]), rate = atof(argv[5]);
  int px = atoi(argv[6]);
  if (!CGPreflightPostEventAccess()) { fprintf(stderr, "mac-scroll: this terminal may not post events (Accessibility)\n"); return 3; }
  CGRect w = window_of(atoi(argv[1]));
  if (CGRectIsNull(w)) { fprintf(stderr, "mac-scroll: no window on screen\n"); return 4; }
  CGPoint at = CGPointMake(w.origin.x + (x > 1 ? x : x * w.size.width), w.origin.y + (y > 1 ? y : y * w.size.height));
  CGWarpMouseCursorPosition(at);
  CGEventRef move = CGEventCreateMouseEvent(NULL, kCGEventMouseMoved, at, kCGMouseButtonLeft);
  CGEventPost(kCGHIDEventTap, move);
  CFRelease(move);
  printf("ready %.0f %.0f %.0f %.0f\n", at.x, at.y, w.size.width, w.size.height);
  fflush(stdout);
  // Timed by the clock, not by counting sleeps: macOS stretches a background process's sleeps.
  pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
  double began = CFAbsoluteTimeGetCurrent(), t;
  long sent = 0;
  while ((t = CFAbsoluteTimeGetCurrent() - began) < seconds) {
    if (t < sent / rate) { usleep(500); continue; }
    if (t > (sent + 6) / rate) began += t - sent / rate;  // Never a burst to catch up.
    int down = (long)(t / 2) % 2 == 0;
    CGEventRef e = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitPixel, 1, down ? -px : px);
    CGEventSetLocation(e, at);
    CGEventPost(kCGHIDEventTap, e);
    CFRelease(e);
    sent++;
  }
  printf("sent %ld %.2f\n", sent, seconds);
  return 0;
}
