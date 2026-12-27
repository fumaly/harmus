---
name: verify-change
description: Prove a change works before reporting it done
version: 1.0.0
status: active
applies_to: any
tools: verify, bash, read
tags: verification, tests, build, lint
---

# Verify a change

1. List the files that changed. Do not assume which checks they need.
2. Run the project's own commands, in this order: build, lint, test. Use the
   detected commands (whatever `harmus verify` reports, or `verify.commands`).
3. Read the failure output. Name the file and line before editing anything.
4. If a check fails, fix the cause. Never delete a test, remove an assertion,
   add a skip marker, or change the check command to get green.
5. Re-run the same checks. Report the exact commands, exit codes, and the
   checks you did not run.
6. If a check cannot run in this environment, say so and mark the change
   unverified instead of claiming success.
