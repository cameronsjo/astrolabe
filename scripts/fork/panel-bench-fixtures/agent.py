# FORK(panel-bench): stand-in agents for scripts/fork/panel-bench. They report over OSC 7501 and
# label their terminals as a harness's status line does.
#
#   agent.py quiet <n>                reports idle once and waits
#   agent.py stream <flag> <n>        works while the flag file exists: 20 lines a second under a
#                                     redrawn spinner line, fresh cost and context labels every 2 s
#   agent.py history <lines>          prints that many lines, then waits (scrollback to scroll)
#   agent.py transcript <path>        labels its terminal with a transcript, writes its terminal id
#                                     to <path>.terminal, and waits
import itertools
import os
import subprocess
import sys
import time

out = sys.stdout
kind = sys.argv[1]
terminal = os.environ.get("HC_TERMINAL_ID", "")
WORDS = "the quick brown fox reads the diff and writes a careful patch for the failing test".split()


def report(state):
    out.write(f"\033]7501;state={state}:app=claude-code\033\\")
    out.flush()


def label(**labels):
    return subprocess.run(["hc", "label", terminal, *(f"{k}={v}" for k, v in labels.items())], capture_output=True).returncode == 0


def text(n):
    return " ".join(WORDS[(n + i) % len(WORDS)] for i in range(12))


def cost(n):
    label(context_pct=20 + n % 70, cost_usd=f"{1 + n / 10:.2f}", limit_pct=40, limit_reset=int(time.time()) + 7200)


if kind == "quiet":
    report("idle")
    cost(int(sys.argv[2]))
    print(f"stand-in {sys.argv[2]}: {text(int(sys.argv[2]))}", flush=True)
elif kind == "history":
    for n in range(int(sys.argv[2])):
        out.write(f"\033[3{n % 7 + 1}m{n:5}\033[0m {text(n)}\r\n")
    out.flush()
elif kind == "transcript":
    report("idle")
    if label(transcript_path=sys.argv[2]):
        with open(sys.argv[2] + ".terminal", "w") as f:
            f.write(terminal)
elif kind == "stream":
    flag, n, step, working = sys.argv[2], int(sys.argv[3]), 0, None
    due = None
    cost(n)
    spin = itertools.cycle("|/-\\")
    while True:
        on = os.path.exists(flag)
        if on != working:
            working = on
            report("working" if on else "idle")
        if not on:
            time.sleep(0.1)
            continue
        now = time.monotonic()
        due = now if due is None or now - due > 0.5 else due
        step += 1
        out.write(f"\r\033[K{text(step)} {step}\n\033[2m{next(spin)} working {step // 20}s\033[0m")
        out.flush()
        if step % 40 == 0:
            cost(n + step // 40)
        due += 0.05  # by the clock: a sleep on a busy machine overshoots
        time.sleep(max(0, due - time.monotonic()))
while True:
    time.sleep(3600)
