<p align="center">
  <img src="packaging/windows/identity/Assets/Square150x150Logo.png" width="88" height="88" alt="">
</p>

<h1 align="center">Ondaero for Windows</h1>

<p align="center">
  Tasks, focus timers and media controls at the top of your Windows desktop.
</p>

<p align="center">
  <a href="https://ondaero.com/#product">Try the demo</a> ·
  <a href="https://github.com/ondaero/ondaero-windows/releases/latest">Download for Windows</a> ·
  <a href="docs/CODE_SIGNING.md">Code signing policy</a> ·
  <a href="docs/PRIVACY.md">Privacy</a> ·
  <a href="README.ru.md">Русский</a>
</p>

Ondaero is an independently developed, cross-platform project for managing tasks, working together and connecting devices. This repository contains the Windows desktop client. Its small panel, the **Island**, keeps controls in reach while you work in another window.

- **Plan your day.** Open Tasks from the tray or run `ondaero.exe --tasks`. Organize lists, add subtasks and set a due date and a separate reminder.
- **Share a board.** Connect to [Ondaero Hub](https://github.com/ondaero/ondaero-hub) to assign tasks, discuss them in comments and attach files. Changes made offline sync when the connection returns.
- **Connect devices.** Send a file from the Shelf, control playback, or see calls and notifications from a paired [Android phone](https://github.com/ondaero/ondaero-android). Other clients include [Linux](https://github.com/ondaero/ondaero-linux) and [Ondaero Web](https://ondaero.com/).

## Install and verify

Windows 10 version 2004 or later, or Windows 11, on x64. Download the setup executable and its matching `.sha256` file from the [same GitHub release](https://github.com/ondaero/ondaero-windows/releases).

> [!IMPORTANT]
> **The v0.7.12 installer is unsigned.** Windows may show “Unknown publisher”. A checksum checks file integrity. It cannot establish publisher identity. Keep Windows security protections enabled. See the [Code signing policy](https://ondaero.com/code-signing).

For [v0.7.12](https://github.com/ondaero/ondaero-windows/releases/tag/v0.7.12), open PowerShell in the download folder and run

```powershell
$file = '.\ondaero-0.7.12-windows-x64-setup.exe'
$expected = ((Get-Content -Raw "$file.sha256").Trim() -split '\s+')[0]
$actual = (Get-FileHash -Algorithm SHA256 -LiteralPath $file).Hash
if ($actual -ne $expected) { throw 'Checksum mismatch. Do not run the installer.' }
$actual
```

For a different version, change the filename. Stop if either file is missing or the hashes differ. [Report a problem privately](https://ondaero.com/contact).

**Moving from Isle?** Back up `%APPDATA%\Isle` and `%LOCALAPPDATA%\Isle` before starting Ondaero. First launch can move Isle settings to Ondaero and replace its startup entry. You can remove Isle separately from Windows Settings.

Setup installs for the current user in `%LOCALAPPDATA%\Programs\Ondaero`. An upgrade can close the running app. Automatic checks for GitHub releases are enabled by default and can be disabled in settings. To uninstall, use **Windows Settings → Apps → Ondaero**. Choose whether to remove local data when prompted. Uninstalling leaves your remote account intact.

## Choose where to work

| Mode | Getting started |
| --- | --- |
| Local | Use the Island, focus timer and local tasks without pairing a Hub. Review online features below. |
| Hosted | Sign in with your email to use the hosted Hub. Read the [cloud privacy notice](https://ondaero.com/privacy) before syncing. |
| Self-hosted | [Run your own Hub](https://ondaero.com/self-host). Open **Settings → Devices**, select the discovered Hub or enter its address, and follow the pairing prompts. |

For a self-hosted Hub, use the setup code for the first device. For another device, use an invitation from a paired device and confirm the displayed number. Protocol 2 uses TLS and pins the Hub certificate. The Windows client protects the device token with DPAPI. See the [Hub protocol](https://github.com/ondaero/ondaero-hub/blob/main/docs/protocol.md) for connection details.

Online features can make requests even without Hub pairing. In v0.7.12, update checks, online lyrics and agent usage checks are enabled by default. Review these settings and the [Windows privacy policy](docs/PRIVACY.md) for services, data sent and opt-out controls.

## Build from source

Use Windows x64, Rust 1.88 or newer with the MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. From the repository root run

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --release --locked --target x86_64-pc-windows-msvc
cargo test --release --locked --target x86_64-pc-windows-msvc
cargo clippy --release --locked --target x86_64-pc-windows-msvc
```

The output is `target\x86_64-pc-windows-msvc\release\ondaero.exe`. Cargo resolves shared Rust code from [ondaero-core](https://github.com/ondaero/ondaero-core) at the revision in [Cargo.lock](Cargo.lock). The [installer script](packaging/windows/ondaero.iss) uses Inno Setup 6.6 or later.

The optional [local install script](install-local.ps1) builds, **stops running Ondaero and Isle processes**, replaces the installed executable and starts Ondaero. Save your work first.

## Project history and license

Ondaero for Windows is an independently maintained derivative of [Isle](https://github.com/zickrian/isle) by zickrian and contributors. It retains substantial upstream code, including the Island and rendering engine. Ondaero adds Hub-backed collaboration, device pairing and transfers between people. The Windows repository was extracted from the original combined Ondaero repository. The projects have separate maintainers and release histories.

[Project origin](docs/PROJECT_ORIGIN.md) · [Comparison with Isle](docs/ISLE_COMPARISON.md) · [Architecture](docs/ARCHITECTURE.md) · [Upstream review policy](docs/UPSTREAM_POLICY.md)

Distributed under [GNU GPL version 3 or later](LICENSE). See [third-party notices](packaging/windows/notices) for bundled assets.

## Contributing and support

[Open an issue](https://github.com/ondaero/ondaero-windows/issues) with the Windows and Ondaero versions, steps to reproduce, and expected and actual behavior. Keep credentials, invitation codes, private files and personal logs out of public reports. For sensitive issues, contact the maintainer through [ondaero.com/contact](https://ondaero.com/contact) or [info@ondaero.com](mailto:info@ondaero.com).

[@J0kerTrup](https://github.com/J0kerTrup) maintains the Windows client, reviews contributions and approves releases. The [Code signing policy](docs/CODE_SIGNING.md) describes the proposed controls for future signed releases.
