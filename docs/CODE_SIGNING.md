# Code signing policy

**Current status.** Ondaero for Windows v0.7.12 is unsigned. The project has no approved SignPath Foundation signing service at this stage. A checksum can detect corruption but cannot authenticate a publisher.

## Scope and roles

[Ondaero for Windows](https://github.com/ondaero/ondaero-windows) is independently maintained and derived from [Isle](https://github.com/zickrian/isle). The project must obtain Foundation clearance for that provenance before using its certificate. Only approved Windows artifacts built from reviewed public sources may be submitted. No standalone upstream binaries, third-party DLLs or test builds are eligible under this policy.

* Author and committer — [@J0kerTrup](https://github.com/J0kerTrup)
* Reviewer for external contributions, build scripts and workflow changes — [@J0kerTrup](https://github.com/J0kerTrup)
* Release and signing approver — [@J0kerTrup](https://github.com/J0kerTrup)

The same maintainer currently holds all roles. Every external change requires review. All team members must use MFA for GitHub and SignPath. An automated submitter may request signing but cannot approve it. Every production signing request requires explicit human approval.

## Required controls for future signed releases

Build from a reviewed release tag on GitHub-hosted runners using Cargo.lock. Require verified origin, product name Ondaero and matching product and file versions. Sign the application first and package the verified result. Sign the resulting installer separately. Require trusted timestamps, Windows trust validation and the expected certificate subject for both files. Generate SHA-256 from the final installer only. A failed check blocks release. Retain the source tag, workflow run and signing request records.

If a release appears compromised, stop distribution and signing, preserve evidence, cooperate with Foundation inquiries and investigate the source, build and approvals before resuming.

[Report a concern privately](https://ondaero.com/contact) · [Privacy policy](PRIVACY.md) · [Release history](https://github.com/ondaero/ondaero-windows/releases) · [Foundation requirements](https://signpath.org/terms.html)

## Attribution reserved for approved releases

The following credit applies only once Foundation signing has been approved and enabled for a release.

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org/)
