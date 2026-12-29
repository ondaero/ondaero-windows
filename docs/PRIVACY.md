# Ondaero for Windows privacy policy

Scope: Windows desktop client, reviewed against [v0.7.7](https://github.com/ondaero/ondaero-windows/tree/v0.7.7). This notice describes the client. A hub operator or an account provider controls data held on its servers.

## On your computer

Ondaero can display media, notifications, calendar entries, device status and calls. It stores settings and local data such as reminders, clipboard history, cached lyrics and files under `%APPDATA%\Ondaero` and `%LOCALAPPDATA%\Ondaero`. Other people with access to your Windows session may be able to read this data. Windows permissions control access to protected OS features. The camera and microphone indicators read Windows activity records.

The installer offers to start Ondaero at sign-in. An upgrade can close the running app. On first launch, existing Isle data folders can be migrated and the old startup entry removed. Back up data before switching. Agent integrations can modify local agent hook settings.

## Network activity and choices

* **Updates.** Automatic checks are enabled by default. GitHub receives network information including your IP address and a client identifier containing the app version. Checks read public release metadata. An update downloads the installer and its SHA-256 file. Disable automatic checks in settings or check manually. [GitHub privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
* **Lyrics.** Online lyrics are enabled by default. Requests to [LRCLIB](https://lrclib.net/) can include title, artist, album and duration. Optional [NetEase Cloud Music](https://music.163.com/) fallback sends search terms including title and artist. It is off by default. Turn off online lyrics to prevent these lookups. These services see your IP address. Review their terms before use.
* **Agent accounts.** Usage monitoring is enabled by default. With compatible local sign-ins the client can use existing account credentials to request quota information from ChatGPT and Claude. Disable usage monitoring in settings to prevent those checks. If you use an assistant, prompts and context such as selected text, files or notifications you allow may go to the configured agent and its service. Review agent permissions and disable unused integrations. A task you give to Claude Code or Codex ([how](give-to-agent.md)) is sent to it by title, description and steps; you see that text before you press Start. See [OpenAI](https://openai.com/policies/privacy-policy/), [Anthropic](https://www.anthropic.com/legal/privacy) and [Google](https://policies.google.com/privacy).
* **Hub and collaboration.** Local discovery can exchange network information on your LAN. When you pair a hub or sign in to the hosted service at hub.ondaero.com, the hub can receive device identification, account email for email sign-in, tasks, notes, comments, attachments, files, reminders, media state, timers, notifications and phone events according to your activity and settings. Shared items may be visible to other participants. Check recipients and permissions. You can use your own hub, disconnect a device or leave it unpaired. Protocol 2 uses TLS. Self-hosted pairing pins the server certificate. Legacy protocol 1 may use an unencrypted connection. Avoid it on untrusted networks. The protocol 2 device token is protected using Windows DPAPI.

## Removal and questions

Use Windows Settings → Apps → Installed apps → Ondaero → Uninstall. Choose whether to remove local data when prompted. A silent uninstall keeps personal data by default. Uninstalling does not delete remote accounts, data received by other people or copies on the hub. Ask your hub operator about access, export, retention and deletion. Review the [hosted service notice](https://ondaero.com/privacy) before signing in. It covers the US-hosted Hub, retention in the active database, export and account deletion. For private questions, [contact the project](https://ondaero.com/contact).

Report documentation issues via [GitHub](https://github.com/ondaero/ondaero-windows/issues). Do not post private data, credentials, invitation codes or logs with personal content in public issues.

Implementation references: [defaults](../crates/ondaero-windows/src/settings.rs), [lyrics](../crates/ondaero-windows/src/lyrics.rs), [usage checks](../crates/ondaero-windows/src/win/usage.rs), [updates](../crates/ondaero-windows/src/win/updates.rs), [cloud sign-in](../crates/ondaero-windows/src/cloud.rs) and [setup](../packaging/windows/ondaero.iss).
