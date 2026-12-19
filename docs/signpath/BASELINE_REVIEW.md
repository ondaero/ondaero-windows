# Windows v0.7.7 — upstream evidence record

**Status on 19 December 2026 — open.** This is a source inventory and a record of technical checks. The historical import has no complete maintainer review attestation in this packet. There is no signing approval.

## Evidence available

| Question | Finding |
|---|---|
| Which upstream? | [Isle 1.8.6](https://github.com/zickrian/isle/tree/6d86c1755d3e33ee14f47f5c823ce18f2c953779). The first combined [Ondaero commit](https://github.com/ondaero/ondaero/commit/c231ab6b798a63d701806316bd3053ae2c493883) has this exact parent. |
| Where did the code move? | The [Windows import](https://github.com/ondaero/ondaero-windows/commit/db1136142ff44afcd1ca984101aa854e92fb622d) and [shared code import](https://github.com/ondaero/ondaero-core/commit/b3d6529dececbbbe7ac261d757bc3c4fff9bef41) document extractions. [The file map](source-map.csv) compares current files with upstream, the original change and the Windows import. |
| What changed? | See the [feature comparison](../ISLE_COMPARISON.md) and [Windows history since extraction](https://github.com/ondaero/ondaero-windows/compare/db1136142ff44afcd1ca984101aa854e92fb622d...a39c371a43ce50230aff280a5da22bdc8ef23f57). This range excludes the initial import itself. |
| Which build was checked? | [GitHub Actions run 50416229648](https://github.com/ondaero/ondaero-windows/actions/runs/50416229648) at [b7abbdf](https://github.com/ondaero/ondaero-windows/commit/b7abbdf4971c3414ab7151efef508593f2b9dfe5) built the unsigned EXE and installer and checked their metadata. 644 tests passed, 6 were ignored. Live Hub, calendar feed and interactive desktop cases are outside that result. |
| What remains uncertain? | Signed upstream lineage, the exact intermediate extraction tree, human review of all imported changes, eligibility and independent evidence of project reputation. |

## Binary checks

The installers were inspected as files without executing them. Each SHA-256 matched the corresponding published sidecar. A checksum comparison does not verify publisher identity.

| Public Windows x64 installer | Authenticode | SHA-256 |
|---|---|---|
| [Isle v1.8.6](https://github.com/zickrian/isle/releases/tag/v1.8.6) | NotSigned | `46b76c6fdd9d1dbeda93e0c9c4ae62d6661c2564185354c4e245281e430c512a` |
| [Ondaero v0.7.7](https://github.com/ondaero/ondaero-windows/releases/tag/v0.7.7) | NotSigned | `6c5408884bbf892465647ecef72c8a13f90255ce47b1ffacfd4c8ecd3f4248f2` |

To repeat on Windows, download the named public assets and run these read-only commands from their directory.

```powershell
$files = 'isle-1.8.6-windows-x64-setup.exe', 'ondaero-0.7.7-windows-x64-setup.exe'
foreach ($file in $files) {
    Get-FileHash -LiteralPath $file -Algorithm SHA256
    Get-AuthenticodeSignature -LiteralPath $file | Select-Object Path, Status, SignerCertificate
}
```

## Before deciding to sign

- [ ] Record the Foundation’s answer on separate maintenance, visible fork evidence, signed upstream builds and any required release baseline.
- [ ] Review the original combined change, both extraction commits and subsequent imported changes. Document the reviewer and result for each range. Include renamed resources and the installer.
- [ ] Confirm commercial licensing arrangements, dependency and asset notices, and treatment of the linked Windows runtime.
- [ ] Verify installer privacy choices, public policy placement, update continuity, and MFA and approval requirements. Keep prior unsigned releases clearly labeled.
- [ ] Attach the reviewed tag, verified build and approval records only after they exist.

[Review procedure](../UPSTREAM_POLICY.md) · [Architecture](../ARCHITECTURE.md) · [Foundation conditions](https://signpath.org/terms.html)
