#!/usr/bin/env python3
# FORK(astrolabe-xray): a small made-up project of skills for the Skill editor pane: one skill, and files
# that say its rules word for word, in their own words, in a test, and by a link to a heading.
#
#   xray.py <project folder>
import os, sys

FILES = {
    "plugins/desk/skills/wrap-up/SKILL.md": """---
name: wrap-up
description: Use when the session is ending, or when asked to wrap it up.
license: MIT
---

# Wrap up

Small jobs skip the plan and go straight to a **pull request**.
Bigger jobs need a plan the person has read.

## Before you stop

- Save every open thread to the journal before you stop.
- Never merge your own pull request, even a small one.
- Run the checks one more time, then push the branch.

## What to say

End with what changed, what is left to do, and one next step.
""",
    "plugins/desk/skills/size-the-job/SKILL.md": """---
name: size-the-job
description: Use at the start of a job, to decide how much process it needs.
---

# Size the job

- Small jobs skip the plan and go straight to a pull
  request.
- A job that touches a database is never small.

When the work is done, follow `desk:wrap-up`.
""",
    "plugins/desk/skills/plan-first/SKILL.md": """---
name: plan-first
description: Use before any job that needs a plan.
---

# Plan first

No plan is needed when small jobs go straight to a pull request.

Then see `desk:wrap-up` \u00a7 Before you stop.
""",
    "plugins/desk/rules/git.md": """# Git habits

Never merge your own pull request, even a small one.

Push the branch only after you run the checks one more time.
""",
    "plugins/desk/agents/closer.md": """# Closer

Save every open thread to the journal before you stop.
""",
    "plugins/desk/tests/test_wrap_up.py": """SKILL = "skills/wrap-up/SKILL.md"

def test_it_never_merges(text):
    assert "Never merge your own pull request, even a small one." in text
""",
    "docs/plans/old.md": "Small jobs skip the plan and go straight to a pull request.\n",
}
for path, text in FILES.items():
    file = os.path.join(sys.argv[1], path)
    os.makedirs(os.path.dirname(file), exist_ok=True)
    with open(file, "w") as f:
        f.write(text)
