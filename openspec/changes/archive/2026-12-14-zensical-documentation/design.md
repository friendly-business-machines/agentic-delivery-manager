# Design

## Context

The existing `docs/` contains detailed Markdown pages, including relative links to repository examples outside the documentation tree. The README accurately distinguishes the offline validator from library capabilities and incomplete production features. Zensical uses `zensical.toml` with a `[project]` section and supports local `build` and `serve` commands.

## Goals / Non-Goals

**Goals:** A coherent locally browsable site published to GitHub Pages, and a concise, attractive README without overstating maturity.

**Non-Goals:** Changing product behavior, rewriting the technical documentation, or requiring Python to build the Rust project.

## Decisions

- Use Zensical's native TOML configuration and curated navigation over existing `docs/` pages. A new `docs/index.md` provides a site entry point; avoid duplicating all README content.
- Pin the documentation tool in a dedicated dependency file and document isolated installation and local preview/build. This keeps Python tooling optional for Rust users. Ignore generated output and virtual environments.
- Retain repository-friendly README links. Audit existing links that leave `docs/` and choose working site links without assuming a public site URL; verify both rendered output and source links. Avoid silently dropping existing technical content.
- Deploy via a GitHub Actions workflow on pushes to the repository's default branch and manual dispatch, using the official Pages artifact and deployment actions with least-privilege permissions and deployment concurrency. Configure the project-site URL for `friendly-business-machines.github.io/agentic-delivery-manager/` and document the GitHub Pages Actions source setting. Validate changes with a build on pull requests without deploying them.
- Restructure README around a clear introduction, current status, quick start, and links to deeper guidance, retaining safety and scope caveats. Link to the Pages site, but do not add speculative badges or features.

## Acceptance scenarios

- Given a clean checkout and the documented docs dependencies installed, when a contributor runs the documented build command, then the site builds and its home page and existing guides appear in the generated output and navigation.
- Given the documented preview command, when it is started, then it serves the documentation locally.
- Given a reader of the README, when they follow the validator quick start and documentation links, then the commands and destinations remain valid and limitations are clear.
- Given a site reader, when they follow links to other documentation or referenced repository examples, then destinations resolve; links requiring a repository host must use the actual project location rather than an invented URL.
- Given generated docs and a local virtual environment, when checking Git status, then those artifacts are not tracked.
- Given Pages is configured for GitHub Actions, when the default branch is updated or the workflow is manually dispatched, then the built site is deployed to the project Pages URL with working navigation under its repository path; pull requests build without deploying.

## Risks / Trade-offs

- [Links outside `docs/` may break in generated HTML] → Audit and test them; select a solution that also works in source Markdown.
- [A separate landing page may drift from README] → Keep it short and link to canonical detail.
- [Dependency availability or platform constraints] → Pin a tested version and report any verification limitations.
- [Repository Pages settings or permissions cannot be changed locally] → Document the required administrator setup and distinguish workflow validation from a confirmed live deployment.
