# Upstream change review policy

**Proposed procedure · Pending maintainer adoption.** This document applies to the Windows repository, the shared code it builds and the resources and scripts used to package it. It does not certify past reviews. The current [baseline record](signpath/BASELINE_REVIEW.md) is open.

## Who is responsible?

[@J0kerTrup](https://github.com/J0kerTrup) is the sole maintainer. The same person currently proposes changes, reviews imported contributions and would approve releases. Records must identify when one person performs more than one role. A self-review must never be labeled independent. If the Foundation requires another reviewer or approver, obtain one before proceeding. Require MFA for every participant with GitHub or SignPath access.

## Import and review

1. **Identify the source.** Record the upstream repository, old and new immutable revisions, tag, branch and reason for importing. For a modified upstream release line, retain evidence of the upstream Windows signature and the line on which it was published. Keep the original author and license notices.
2. **Record the full change.** Use a dedicated pull request or a documented series of commits. List the affected repositories, paths and upstream commits. Identify omitted hunks, local adaptations, moved files, generated outputs and any conflict resolutions. Map every imported change to its review record. Avoid silently replacing a source tree with an untraceable snapshot.
3. **Review the diff.** Examine code and tests, dependencies and lockfiles, build scripts, workflows, installer actions, update channels, network destinations, permissions and data handling. Review assets and their redistribution terms. Exclude third-party executables from signing requests. Record findings and their resolution. A similarity report or successful compilation alone cannot complete this step.
4. **Check the consumer.** For shared-code updates, review the exact old-to-new shared diff and the Cargo.lock change in Windows together. Regenerate the [file inventory](signpath/README.md) for the new fixed revisions, retain prior evidence in Git history and explain unmatched paths.
5. **Test and record.** Run the locked Windows build and tests. Record immutable workflow links, the tested commit and any skipped tests. Exercise affected pairing, data migration, update and uninstall paths in an isolated environment. Record exceptions explicitly.
6. **Decide.** Attribute the review to a real reviewer with date, scope and outcome. Resolve outstanding questions before approving a release. Never infer review or approval from commit authorship or a green CI run.

## Signing gate

Keep production signing disabled while Foundation classification or an applicable upstream requirement is unresolved. Under the [Foundation rules](https://signpath.org/terms.html), a visible relationship to upstream addresses only one of the conditions for modified upstream software. Document the decision on eligibility and verify the relevant signed release branch if required.

After approval, restrict requests to protected release tags and verified CI origin. Compare the release commit, version, inputs, scope and run evidence with each request. Require manual approval for every request, including the app and installer separately. Follow the [code signing policy](CODE_SIGNING.md). Stop on a failed check, an unexpected binary, a missing approval or a material discrepancy. Preserve records, notify the maintainer and cooperate with Foundation investigations.

## Review record template

Copy this section into the change review. Fill it with evidence for the actual change. Do not put tokens, private reports or personal credentials in public records.

| Field | Evidence to record |
|---|---|
| Scope | Affected repositories, release and target platform |
| Provenance | Upstream URLs, exact revisions, release branch, signature status and applicable Foundation decision |
| Changes | Full diff, imported commits, file mapping, local adaptations and omissions |
| Rights | License identifiers, notices, assets and dependency changes |
| Behavior | Data flows, system changes, build and updater effects |
| Validation | CI URLs, VM results, skipped checks and unresolved issues |
| Review | Actual reviewer, date, review URL, findings and disposition |
| Release | Protected tag, build commit, signing request references, actual approvals and final checksum when available |
