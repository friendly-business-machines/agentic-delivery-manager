# Factory configuration

The experimental version-1 layout is convention-based:

```text
.adm/
  project.toml
  agents/developer.yaml
  agents/reviewer.yaml
  prompts/reviewer.md
  skills/code-review/SKILL.md
  workflows/delivery.py
  workflows/lib/helpers.py
```

Minimal settings:

```toml
schema_version = 1
name = "example-project"
```

There are no per-file registries. YAML agents are discovered recursively (`.yaml` and `.yml`). Python workflows are discovered recursively except for `__init__.py` and the `workflows/lib/` helper subtree. Helpers are importable as `lib.helpers`; the supplied `adm` declaration API cannot be shadowed. Paths and evaluation order are deterministic. Duplicate IDs are errors, not overrides.

Optional `agents_dir`, `workflows_dir`, and `skills_dir` relocate roots relative to the manifest directory. The helper subtree remains `<workflows_dir>/lib`. Absent default agents/skills directories are allowed; an explicitly configured directory must exist. At least one workflow entrypoint is required.

## Version-2 issue declarations

The same discovery layout also supports `schema_version = 2` with optional named
`[issue_trackers.<name>]` settings and first-class `issue(...)` workflow declarations.
These validate offline without tools, credentials, tracker stores, or runtime request
files. Settings and declarations are captured in the factory fingerprint; runtime
credential references are captured but their values are not resolved during loading.
Version-1 manifests reject tracker settings and issue nodes rather than silently
changing their contract. Existing saved version-1 snapshots retain their original
canonical bytes and fingerprints.

See [issue-tracker operations](issue-tracker-operations.md) for exact settings and
input schemas and [the version-2 example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/issue-workflow/README.md).
Direct issue execution and all six provider adapters pass fake conformance and
integrated runner checks. See [provider support](issue-provider-support.md) and
[evidence boundaries](issue-verification.md); validation itself still performs no
native execution, credential resolution, or harness configuration.

## Version-3 workflow starting triggers

Version 3 adds explicitly declared manual and issue-tracker starting triggers in
Python workflows, grouped AND/OR criteria, project backlog defaults and workflow
overrides. Each new-format workflow needs a declared starting point; manual
invocation is not implicitly added. Connections remain named manifest settings.

The earlier declaration API and canonical wire formats remain available for
version-1/version-2 sources and snapshots. Loading them does not insert triggers
or enable polling. Adopting version 3 is an explicit source-format change, not
an automatic migration of captured workflows.

See [workflow starting triggers](workflow-triggers.md), the
[definition example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/trigger-workflow/README.md), and the
[foreground library example](https://github.com/friendly-business-machines/agentic-delivery-manager/blob/main/examples/trigger-runner.rs). Validation remains
offline; live integrations are composed explicitly by an embedding.

## Agents and prompts

```yaml
id: reviewer
harness: pi
instructions_file: ../prompts/reviewer.md
skills:
  - code-review
```

One agent per YAML file. `instructions` supplies nonempty inline text instead of `instructions_file`; exactly one is required. Prompt references resolve relative to the declaring agent file. IDs and harness identifiers are nonempty. Structural validation does not require an installed harness, credentials, or a Pi-only identifier.

## Skills

Each discovered bundle has `SKILL.md`, optionally with scripts, references, and assets:

```markdown
---
name: code-review
description: Review implementation correctness and tests.
---
Inspect the task and relevant repository changes. Record findings durably.
```

Names use lowercase letters/digits and single interior hyphens, at most 64 characters. Duplicate names and malformed metadata fail validation. Optional metadata is retained as data; `allowed-tools` does not grant permissions.

**Each agent explicitly lists available skills.** Omission means none. Discovery never grants access, and availability never forces invocation. Supporting files are resources, not Python workflow imports. Only selected bundles' resources are captured, once per bundle, with a separate aggregate 64 MiB file-byte bound. Validation never executes bundled scripts.

## Boundaries and snapshots

All sources must remain inside the selected project. Manifest/prompt/directory references cannot be absolute. Canonical containment includes the manifest, symlinks, discovery directories, helper sources, and prompts. Directory cycles and special files fail. Every discovered `SKILL.md` must remain inside its bundle and is checked before reading or parsing, even for unselected bundles and cached text. Selected skill resources must also remain inside their bundle.

Captured project-relative and bundle-relative paths must be valid UTF-8; unsupported path encodings fail explicitly. Identities normalize actual path separators, not filename characters: on Unix, literal `a\b.py` and nested `a/b.py` remain distinct.

Sources and prompts are bounded UTF-8 text; skill resources may contain binary files. Returned definitions own their captured contents. Editing or adding files affects a new load, not an existing resolved factory. A canonical content fingerprint includes the definition API, sources, instructions, explicit availability, selected skills, and graphs; it is not authorization or proof of successful delivery.

See [workflow definitions](workflow-definitions.md) for the Python capability boundary and deliberately uncapped interpreter memory. Loading definitions does not contact Beads, execute commands, open a harness session, or begin delivery.
