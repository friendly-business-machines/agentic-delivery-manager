# Workflow starting-trigger example

This version-3 factory declares tracker connections in `.adm/project.toml` and
starting triggers in `.adm/workflows/*.py`:

- `delivery`: explicit manual invocation plus GitHub and Linear issue triggers.
  The GitHub criterion is `open AND (ready OR urgent)`, all within one trigger.
- `manual`: a manual-only workflow. It does not require or poll a tracker.

Both use terminal-only graphs so the example does not prescribe delivery actions,
claiming, completion rules, or an initial/subsequent-work policy.

Validate without credentials, tools, state or network access:

```sh
cargo run -- factory validate --project examples/trigger-workflow
```

Run the disposable foreground demonstration:

```sh
cargo run --example trigger-runner
```

The demonstration uses real GitHub/Linear request builders with explicitly fake HTTP
backends, fake credentials and side-effect-free execution. It covers manual starts,
ignored startup backlog, new matches, re-entry, default restart handling and included
backlog. No real account is contacted. Do not use its temporary-state cleanup for
live effects; retain recovery evidence and supply conformant execution authority.

See [workflow-trigger documentation](../../docs/workflow-triggers.md) for configuration,
starting input, foreground composition, bounds and evidence limitations. There is
no `adm run` command or detached delivery service.
