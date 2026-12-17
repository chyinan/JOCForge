# Contributing to JOCForge

JOCForge is an independent implementation of public ADM, BW64, E-AC-3, and
JOC requirements. Contributions must stay within that public provenance
boundary.

## Clean-room expectations

Migration gate: `IMPLEMENTATION_READY=NO`. Algorithm implementation is paused
until the human approves the architecture and supplies the approved specification
package, including its GTC owner projection. During this migration, that package
is the only authorized behavioral source. The general provenance guidance below
does not authorize choosing additional algorithm references or using historical
code, Git history, audit exports, research tools, vectors or outputs. A fresh
implementation agent must receive only the isolated baseline and approved package.

- Use public standards, public documentation, and legitimately redistributable
  open-source references.
- Do not submit proprietary encoder code, disassembly, private symbol/table
  dumps, copyrighted source media, or material copied from restricted work.
- Explain the public source or specification basis for non-obvious behavior.
- Keep external validators and decoders in the documented validation boundary;
  do not copy their serialization or decoder internals into JOCForge.

## Before opening a change

Run the same checks used by CI:

```powershell
rtk cargo fmt --all -- --check
rtk cargo check --workspace --locked
rtk cargo clippy --workspace --all-targets --locked -- -D warnings
rtk cargo test --workspace --locked
rtk git diff --check
```

Tests should cover changed behavior, malformed input, and any public profile or
carriage contract affected by the change. Do not include generated audio,
private audit output, or local validator binaries in a change.

## License for contributions

Contributions must be original work or based on publicly available
specifications and legitimately redistributable references. By intentionally
submitting a contribution for inclusion in JOCForge, you submit it under the
Apache License, Version 2.0, unless you clearly state otherwise. No separate
CLA or DCO sign-off is required for this first release.

## Publishing a release to crates.io

One-time setup for a maintainer:

1. Create the GitHub environment `crates-io`, restricted to release tags (`v*`).
2. In **Settings → Trusted Publishing** for each existing crate (`jocforge-domain`,
   `jocforge-application`, `jocforge-io`, `jocforge-pipeline`, `jocforge`), register
   GitHub owner `chyinan`, repository `JOCForge`, workflow filename `release.yml`
   and environment `crates-io`. [Trusted Publishing](https://crates.io/docs/trusted-publishing)
   requires an initial publication for any new crate; no long-lived secret is needed here.
3. Set the GitHub repository **Actions variable** `PUBLISH_CRATES_IO=true` last.
   Until enabled, GitHub Releases continue without registry uploads.

Bump the workspace version, internal dependency versions and lockfile together.
Push a new stable `vX.Y.Z` tag on a commit reachable from `main`. After all four
builds and the public GitHub Release succeed, the tag job verifies the five
packages and publishes missing versions in dependency order. Manual asset rebuilds
and prerelease tags never publish crates. To recover from a partial upload, rerun
the failed job **on the same tag push**. Matching archives are skipped; a yanked
or different archive stops publication. Never move the tag to reuse a version.
