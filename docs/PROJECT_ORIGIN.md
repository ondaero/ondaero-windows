# Ondaero for Windows — project origin

**Review snapshot · 19 December 2026 · Windows v0.7.7**

Ondaero for Windows is a separately maintained GPL-3.0-or-later derivative of Isle. It retains substantial Isle code in the desktop application and its shared Rust libraries. Ondaero maintains its own release process, Hub integration and collaboration features. SignPath Foundation has been asked to assess this history. Production signing has not been approved.

[Product comparison](ISLE_COMPARISON.md) · [Architecture](ARCHITECTURE.md) · [File inventory](signpath/source-map.csv) · [Review procedure](UPSTREAM_POLICY.md)

## Traceable history

| Milestone | What the record establishes |
|---|---|
| [Isle v1.8.6](https://github.com/zickrian/isle/releases/tag/v1.8.6) | The tag resolves to [6d86c17](https://github.com/zickrian/isle/commit/6d86c1755d3e33ee14f47f5c823ce18f2c953779). The original author and contributors are credited in the source. |
| [First Ondaero change](https://github.com/ondaero/ondaero/commit/c231ab6b798a63d701806316bd3053ae2c493883) | The sole parent of `c231ab6` is the exact Isle commit above. This is direct Git ancestry in the original combined repository. The change documents additions including Android, a server, shared state, file transfers and phone integration. |
| [Windows extraction](https://github.com/ondaero/ondaero-windows/commit/db1136142ff44afcd1ca984101aa854e92fb622d) | The Windows repository starts at `db11361`. Its import message explicitly credits Isle, describes Windows changes and identifies the shared code. It starts a separate Git history. |
| [Shared libraries](https://github.com/ondaero/ondaero-core/commit/b3d6529dececbbbe7ac261d757bc3c4fff9bef41) | The shared repository identifies the extraction of `isle-core` and `isle-assistant`, including resources. The [Windows lockfile](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/Cargo.lock) pins this commit for both crates. |
| [Windows v0.7.7](https://github.com/ondaero/ondaero-windows/tree/a39c371a43ce50230aff280a5da22bdc8ef23f57) | The public Windows release points to `a39c371`. Its installer and checksum are listed on the [release page](https://github.com/ondaero/ondaero-windows/releases/tag/v0.7.7). |

The two extracted repositories are outside Isle’s GitHub fork network. The original parent relationship, import messages and content comparisons provide different kinds of evidence. The comparison does not establish which exact intermediate working tree was used for either extraction. No reconstructed parent relationship is asserted.

## How much code was retained?

The [comparison script](signpath/source_map.py) reads the Git objects for every tracked path in Windows v0.7.7 and the locked shared repository. These figures count **files**, including tests and build scripts. They do not measure authorship, lines written, code executed or the percentage of the binary that originated in Isle.

| Rust files by repository | Byte-identical to mapped Isle file | Only crate text substitutions | Other differences at mapped path | No mapped path | Total |
|---|---:|---:|---:|---:|---:|
| Windows | 55 | 20 | 75 | 31 | 181 |
| Shared core and assistant | 17 | 0 | 6 | 2 | 25 |
| Total | 72 | 20 | 81 | 33 | 206 |

Twenty Windows files match after replacing only the strings `isle_core` and `isle_assistant` with their Ondaero equivalents, allowing line-ending normalization. A differing file can contain formatting edits or large blocks inherited from Isle. A missing path can reflect a move, split or rewrite. Reviewers should inspect the actual diffs before attributing a change.

Across all file types the inventory covers 222 Windows paths and 144 shared paths. Both LICENSE files match the Isle license byte for byte. The shared repository has 130 exact file matches including resources. [Reproduce the inventory](signpath/README.md).

## Licensing and responsibility

The [Windows manifest](https://github.com/ondaero/ondaero-windows/blob/a39c371a43ce50230aff280a5da22bdc8ef23f57/Cargo.toml), [shared manifest](https://github.com/ondaero/ondaero-core/blob/b3d6529dececbbbe7ac261d757bc3c4fff9bef41/Cargo.toml) and source headers identify GPL-3.0-or-later. Ondaero credits zickrian and the Isle contributors. Individual artwork retains its own notices, including [Hairline Icons, Lucide, bloub and open-bot-avatar](https://github.com/ondaero/ondaero-windows/tree/a39c371a43ce50230aff280a5da22bdc8ef23f57/packaging/windows/notices). Existing attributions must remain with the corresponding material. Third-party packages retain their licenses.

[@J0kerTrup](https://github.com/J0kerTrup) maintains the Windows project and is the proposed release approver. This role does not imply ownership of all underlying copyrights or endorsement from Isle. See the [proposed signing policy](CODE_SIGNING.md) and [Windows privacy notice](PRIVACY.md).

## Open eligibility question

The [Foundation conditions](https://signpath.org/terms.html) address modified upstream software, including visibility of the fork, signed upstream builds, the release branch used and review of upstream changes. [Isle’s README](https://github.com/zickrian/isle/blob/6d86c1755d3e33ee14f47f5c823ce18f2c953779/README.md) states its releases are unsigned. The Windows installer for v1.8.6 returned `NotSigned` in a Windows Authenticode check. The project cannot currently demonstrate a normally signed Isle base.

Independent maintenance and product differences are grounds for requesting guidance. Only the Foundation can decide whether they affect classification. The [historical review record](signpath/BASELINE_REVIEW.md) identifies outstanding work. No production signing authorization has been granted.
