# Proposal

## Why

The project has substantial Markdown documentation but no navigable documentation site, and its README is dense for new visitors.

## What Changes

- Add a Zensical configuration and a welcoming site landing page, organizing the existing documentation into navigation.
- Document reproducible local installation, preview, and build; keep generated artifacts out of version control.
- Build and deploy the site to GitHub Pages through GitHub Actions, with setup guidance for repository administrators.
- Refresh the README's presentation and entry points while preserving the current product status, safety limitations, and working quick start.
- Check links and site generation, including links from docs to repository files outside the docs directory.

## Capabilities

### New Capabilities

None; this is documentation and tooling only.

### Modified Capabilities

None; product behavior is unchanged. Acceptance scenarios are recorded in the design.

## Impact

README, docs, site configuration, documentation tooling and ignore rules. No Rust API or CLI changes. Deployment requires GitHub Pages to be configured to use GitHub Actions.
