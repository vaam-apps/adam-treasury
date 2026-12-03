# How releases work

Versions come from the commits: release-please keeps a release pull request open on `main` with the next version and
its changelog, and merging it tags `vX.Y.Z`. The release workflow then builds the image and the chart (see the
[building blocks](architecture/05-building-block-view.md)).

## What a release publishes

| Ref | Image `ghcr.io/vaam-apps/openbilling-rs` | Chart `oci://ghcr.io/vaam-apps/charts/openbilling` |
|---|---|---|
| tag `vX.Y.Z` | `X.Y.Z`, `X.Y` | `X.Y.Z`, whose default image is `X.Y.Z` by tag and digest |
| push to `main` | `sha-<7>`, `edge` (development only) | none |

Images are built for amd64 and arm64 and carry their provenance and an SBOM. Images and charts are signed with cosign
keyless, by `release.yml`'s identity. [The chart's README](../deploy/openbilling/README.md) has the `cosign verify`
lines.

```sh
docker build -f docker/openbilling/Dockerfile --target smoke .   # the static musl build and the image's smoke test, as CI runs it
sh deploy/openbilling/tests/check.sh                            # the chart's checks (helm v4, kubeconform)
```

## Limits and gotchas

- Nobody edits a version line by hand. `Cargo.toml`'s workspace version and the chart's `version` and `appVersion`
  carry `x-release-please-version` and move together.
- There is no `latest`. Production runs fixed versions only, and the chart refuses `latest` and any floating tag
  without a digest.
- `release-check.yml` checks a published version: an anonymous pull, `cosign verify`, an install in kind, `/readyz`.
  Run it with `workflow_dispatch`, or after a release.

## Related

- [Run what CI runs](run-the-checks.md) · [The chart](../deploy/openbilling/README.md)
- [Architecture decisions](architecture/09-architecture-decisions.md): ADR 0005 and ADR 0006.
