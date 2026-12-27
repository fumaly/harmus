---
name: fix-failing-test
description: Diagnose and repair a failing test without weakening it
version: 1.0.0
status: active
dependencies: [verify-change]
applies_to: rust, typescript, python
tools: read, grep, bash, test, verify
tags: debugging, tests, regression
---

# Fix a failing test

Start from `verify-change`: reproduce the failure before changing code.

1. Read the test and the code it exercises.
2. Reproduce with the narrowest command (`cargo test name`, `bun test -t name`,
   `pytest path::test`). A failure that does not reproduce is not yet understood.
3. Decide whether the test or the code is wrong. If the test encodes the
   intended behavior, fix the code; do not rewrite the expectation to match a
   bug.
4. Change one thing, then re-run the narrow command.
5. Run the full suite for that module, then the project checks.
6. Add a regression test when the bug was not covered.
7. Report the failing command, the cause, the fix, and the final results.
