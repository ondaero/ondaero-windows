# Ondaero for Windows — architecture and signing scope

The Windows desktop app runs locally. A user can work with local tasks, connect to a self-hosted hub or use a hosted Ondaero account. The proposed signing request covers the Windows app and the Windows setup executable built from the [Windows source](https://github.com/ondaero/ondaero-windows/tree/a39c371a43ce50230aff280a5da22bdc8ef23f57) and [locked Rust dependencies](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/Cargo.lock).

## Runtime relationships

```mermaid
flowchart LR
  Local["Per-user files and DPAPI"] <--> App["ondaero.exe"]
  App <--> OS["Windows APIs"]
  App <--> Hub["Selected Ondaero Hub"]
  Hub <--> Peers["Android, Linux and other clients"]
  App --> GH["GitHub Releases"]
  App <--> Optional["Calendar, lyrics and AI services"]
```

The diagram shows principal relationships. Additional paths include local phone sharing, legacy Hub compatibility and ADB integration. Network behavior depends on the settings and installed tools. See the [privacy notice](PRIVACY.md).

| Boundary | Behavior and source |
|---|---|
| Local app | [Window and event handling](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/mod.rs) connects the inherited rendering layer with the planner and device integrations. [Local tasks](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/local_tasks.rs) use a per-user JSON file. Local and synchronized lists have distinct storage paths. |
| Shared code | The two [shared crates](https://github.com/ondaero/ondaero-core/tree/b3d6529dececbbbe7ac261d757bc3c4fff9bef41/crates) provide common logic, resources and assistant behavior. Cargo builds them into the application. They include Isle-derived code. |
| Pairing and credentials | [Joining](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/joining.rs) establishes membership. The [transport](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/line.rs) distinguishes self-hosted certificate pinning from hosted certificate validation. [Windows DPAPI](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/secret.rs) protects stored device secrets. This does not encrypt all local files. |
| Synchronization | [Protocol 2](https://github.com/ondaero/ondaero-hub/blob/f0c1480575f75b986e71a4267567a3f7f3fe3af1/docs/protocol.md) uses a WebSocket over TLS. [Task changes](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/tasks_hub.rs) are coordinated with the planner, with separate file requests. Legacy protocol 1 can still be used in older configurations. Do not assume every connection uses protocol 2. |
| External services | [Update checks](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/updates.rs), [lyrics](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/lyrics.rs), [quota requests](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/usage.rs) and [calendar subscriptions](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/gcal.rs) have separate destinations. The account service, hub, other clients and external AI tools are outside the proposed signing scope. |

[Hub](https://github.com/ondaero/ondaero-hub/tree/f0c1480575f75b986e71a4267567a3f7f3fe3af1), [Android](https://github.com/ondaero/ondaero-android/tree/44d0529e214ae7bdf90b7c9c81395a9d1654dc7f) and [Linux](https://github.com/ondaero/ondaero-linux/tree/298e1291797cb2d0129b5093956e6b89b319df65) are related repositories. These links identify the companion sources inspected for context, without asserting a tested compatibility matrix.

## Build and distribution

| Item | Current role | Proposed signing decision |
|---|---|---|
| `ondaero.exe` | Rust Windows x64 app, including its own updater. | Request Authenticode signing first, subject to the Foundation’s decision on upstream code. |
| `ondaero-<version>-windows-x64-setup.exe` | Inno Setup package containing the app, license and notices. | Package the verified signed application, then request a separate signature for the installer. |
| `.exe.sha256` | Sidecar consumed by the updater. | Generate after final verification. Preserve filenames and the two-space checksum format. |
| DLLs, standalone updater, MSIX | No separate project DLL or updater in this build. Optional identity packaging is outside this profile. | No wildcard rules or additional signing requests. Review any future addition separately. |
| Inno uninstaller and third-party tools | Generated uninstaller or separately maintained upstream binaries. | No separate signing request under this proposal. |

The [preparation workflow](https://github.com/ondaero/ondaero-windows/blob/b7abbdf4971c3414ab7151efef508593f2b9dfe5/.github/workflows/windows-check.yml) [built the unsigned app and installer](https://github.com/ondaero/ondaero-windows/actions/runs/50416229648) at `b7abbdf`. The [diff from v0.7.7](https://github.com/ondaero/ondaero-windows/compare/a39c371a43ce50230aff280a5da22bdc8ef23f57...b7abbdf4971c3414ab7151efef508593f2b9dfe5) adds the check and three PowerShell scripts. The run demonstrates an automated build from public source. It cannot establish the origin of previously published installers or substitute for SignPath origin verification.

## Update transition

[The updater](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/crates/ondaero-windows/src/win/updates.rs) checks a SHA-256 sidecar. When the installed executable is unsigned, its publisher check permits an unsigned-to-signed transition. A signed installation requires a Windows-trusted setup with a matching certificate subject. Foundation certificates may share a subject across projects. A matching subject alone cannot uniquely identify Ondaero.

Before moving users to signed updates, verify signing origin and both approvals, inspect timestamps, test upgrades in isolated Windows environments, exercise rejection of corrupted and wrong-publisher installers, and confirm settings survive. Keep a plan for certificate subject changes. See the [signing policy](CODE_SIGNING.md).
