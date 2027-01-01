# Ondaero for Windows: for AI agents

The Windows app (Rust). Shared code is in ondaero-core.

**Tasks are in Ondaero.** Before any work read [docs/ai-collaboration.md](docs/ai-collaboration.md): take the task from
Ondaero, claim it, write the result back, and mark it done only when its acceptance criteria are met.

## Checks

```sh
cargo test --locked --release --target x86_64-pc-windows-msvc
```

Before a release: `packaging/windows/Gate.ps1`, and [docs/release-check.md](docs/release-check.md).

## Rules here

- A change in how a window looks: [docs/design.md](docs/design.md) first, then `packaging/windows/Looks.ps1`.
- docs/UPSTREAM_POLICY.md and docs/PROJECT_ORIGIN.md say where the code comes from: keep its notices.
- Keep what works: reuse what is there, change only what the task is about, follow the code around it.
- What a person may see is decided by the hub, never by the app. Its protocol is `docs/protocol.md` of ondaero-hub.
- No tokens, codes or keys in Git, prompts, tasks or logs.
- Pushing, releasing and deploying need a person's yes.
