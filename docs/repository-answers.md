# Repository answers

`harmus answer` answers a question about the code in front of you and cites the
files and lines it used. It runs locally against the repository index and the
source text — no model call, no network, nothing uploaded.

```sh
harmus answer "where is authentication implemented?"
harmus answer "which modules depend on the Cache interface?"
harmus answer "which tests cover branch_session?"
harmus answer "what could break if ModePolicy changes?"
harmus answer "what happens when run_turn is called?"
```

In the TUI: `/answer where is the session lock taken?`

## What it can answer

| Question shape | Kind | Answer contains |
| --- | --- | --- |
| "where is X implemented/defined?" | `where` | the declaration first, then the code that references it |
| "which modules depend on X?" | `dependents` | files that import or reference X, minus X's own definition |
| "which tests cover X?" | `tests` | test files, and inline test modules in the defining file, citing the test function |
| "what could break if X changes?" | `impact` | the files that define X, plus their dependents |
| "what happens when X is called?" | `call-flow` | the call sites in order of appearance |

Anything else is treated as `where`.

## How a citation is produced

1. The question is reduced to identifiers: backticked names, CamelCase and
   `snake_case` words, file paths, and quoted names. Stopwords are dropped.
2. The repository index supplies symbol definitions and the import graph.
3. If no declaration exists, the source is scanned for whole-word references
   (bounded: at most 4,000 indexed files per question).
4. Citations are ranked: declaration, then code reference, then a mention in a
   comment or doc string.
5. Every citation is resolved to a real line by reading the file. A line number
   is never guessed: if the name cannot be found in the file, the answer says
   so.

`_` and `-` count as word characters, so `auth` does not match `author` and
`run` does not match `runner`.

## When it does not know

The answer says what is missing instead of inventing a source:

```
Question: where is teleport implemented?
Kind: where · teleport
Sources: none found
Note: no source mentions teleport; the name may be spelled differently
```

```
Question: where is authentication implemented?
Kind: where · authentication
Sources: 7
  ...
Note: no declaration of authentication was found; the citations are references, not definitions
```

```
Question: which tests cover legacy_loader?
Kind: tests · legacy_loader
Sources: none found
Note: no test file references legacy_loader; the behaviour may be untested
```

## Output

Human-readable (default):

```
Question: which tests cover ModePolicy?
Kind: tests · ModePolicy
Sources: 1
  crates/harmus-core/src/mode.rs:493 — fn policy(mode: Mode) -> ModePolicy {
Related: crates/harmus-core/src/mode.rs
```

`--json` prints the same facts as data:

```json
{
  "question": "which tests cover ModePolicy?",
  "kind": "tests",
  "subjects": ["ModePolicy"],
  "citations": [
    {
      "path": "crates/harmus-core/src/mode.rs",
      "line": 493,
      "snippet": "fn policy(mode: Mode) -> ModePolicy {",
      "reason": "inline-test"
    }
  ],
  "related": ["crates/harmus-core/src/mode.rs"],
  "notes": []
}
```

`reason` is one of `symbol` (index definition), `reference` (source scan),
`path` (the file name matches), or `inline-test` (a test module in the file that
defines the subject).

## In the agent loop

The same code backs the `project` and `find_symbol` tools and the context
builder, so an agent that is asked "which tests cover this" gets the same
grounded answer instead of a guess. Research mode requires reading real files
before it reports, and its citations come from this path.

## Limits

These are known and intentional for v1.1.0:

- **Heuristic symbols.** The index recognises declarations by language-aware
  patterns, not a full parser. A symbol built by a macro or a dynamic
  assignment may be missed. Tree-sitter was evaluated and deferred (see
  `docs/releases/v1.1.0-audit.md`).
- **No type resolution.** "Dependents" means "files that import or mention the
  name", not "call sites of this exact method".
- **Markdown and data files are not indexed.** A name that only appears in docs
  is not cited; the scan covers indexed source files.
- **Bounded scanning.** At most 4,000 files are read per question. In a
  repository larger than that, run `harmus index` first so definitions come
  from the index instead of the scan.
- **One language per question.** The identifier extraction is
  language-agnostic; language-specific semantics (traits, generics, protocols)
  are not modelled.

## Related commands

| Command | Use |
| --- | --- |
| `harmus map` | repository overview: languages, build, tests, entry points |
| `harmus index --inspect` | the index itself: files, symbols, imports |
| `harmus index --diagnose` | why the index is stale or partial |
| `harmus context` | what the agent's context will contain, and why |
