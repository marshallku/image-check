# image-check

Flags **outdated third-party container images** across Kubernetes / docker-compose
manifests — and is robust to the wildly inconsistent tag schemes real images use.

Use it as a **GitHub Action** in your GitOps repo, or as a standalone **CLI**.

```
$ image-check ./manifests
STATUS   IMAGE                            CURRENT             LATEST              BUMP
OUTDATED postgres:16-alpine               16-alpine           18-alpine           MAJOR
OUTDATED wordpress:6.9.0-php8.5-apache    6.9.0-php8.5-apache 7.0.0-php8.5-apache MAJOR
OUTDATED quay.io/argoproj/argocd:v3.3.5   v3.3.5              v3.4.3              minor
ok       gcr.io/cadvisor/cadvisor:v0.55.1 v0.55.1             v0.55.1             -

28 images checked · 27 outdated (6 major) · 0 errors
```

## Why

Homelab / GitOps manifests pin images with every tag convention under the sun —
`v0.107.71`, CalVer `2025.4.2`, `2.7.11-alpine`, `31.0.13-apache`, `16-alpine`
vs `18.1-alpine` vs `18.3-alpine3.23`, `6.9.0-php8.5-apache`, `7-alpine`. A plain
"is there a `:latest`?" check is useless, and it's easy to miss a new **major**
hiding behind an odd tag. `image-check` understands these schemes and tells you
exactly what moved and by how much.

It talks to every registry through the standard Docker Registry v2 API with
`WWW-Authenticate` token negotiation, so Docker Hub, GHCR, Quay, GCR,
`public.ecr.aws`, and custom registries (e.g. `docker.n8n.io`) all work out of
the box, anonymously.

## Use as a GitHub Action

```yaml
# .github/workflows/image-updates.yml
name: image-updates
on:
  schedule:
    - cron: "0 23 * * 0" # Mon 08:00 KST
  workflow_dispatch:

permissions:
  contents: read
  issues: write

jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4

      - id: ic
        uses: marshallku/image-check@v1
        with:
          path: .
          # ignore: |          # optional extra prefixes (added to first-party defaults)
          #   ghcr.io/myorg/

      - name: Upsert tracking issue
        if: steps.ic.outputs.outdated-count != '0'
        env:
          GH_TOKEN: ${{ secrets.GITHUB_TOKEN }}
          REPORT: ${{ steps.ic.outputs.report }}
        run: |
          gh label create image-updates --color FFA500 --force
          num=$(gh issue list --label image-updates --state open --json number --jq '.[0].number // empty')
          if [ -n "$num" ]; then printf '%s' "$REPORT" | gh issue edit "$num" --body-file -
          else printf '%s' "$REPORT" | gh issue create --title "🔔 Outdated third-party container images" --label image-updates --body-file -
          fi
```

> The action writes the Markdown report to the job summary automatically, so you
> get a readable result even without wiring up the Issue step.

### Inputs

| Input | Default | Description |
|---|---|---|
| `path` | `.` | Directory to scan for `image:` references |
| `ignore` | `""` | Newline-separated extra ref prefixes to skip (added to first-party defaults) |
| `fail-on-outdated` | `false` | Fail the step (exit 1) when any outdated image is found |
| `args` | `""` | Extra raw flags passed to the binary (e.g. `--jobs 4`) |
| `mode` | `report` | `report` (just outputs) or `pr` (open/update one bump PR per image) |
| `base` | _current branch_ | Base branch for PRs (`pr` mode) |
| `token` | `github.token` | Token for git push + PR ops (`pr` mode) |
| `max-prs` | `0` | Cap on NEW PRs per run, `0` = unlimited (`pr` mode) |
| `pr-label` | `image-check` | Label for opened PRs / used to find stale ones |

### Outputs

| Output | Description |
|---|---|
| `outdated-count` | Images with a newer comparable tag |
| `major-count` | Of those, how many changed major version |
| `error-count` | Images that could not be checked (registry errors) |
| `report` | Markdown report body |
| `json-path` / `report-path` | Paths to the JSON / Markdown reports on disk |
| `prs-created` / `prs-updated` / `prs-closed` | PR counts (`pr` mode) |

## Open PRs instead of an Issue (`mode: pr`)

In `pr` mode the action opens **one pull request per outdated image** that bumps
the tag in your manifests, on a stable branch `image-check/<slug>`:

- **Re-runs update the existing PR** (same branch) — if the latest moves again
  (`18` → `18.1`) the PR follows; if nothing changed, it's left untouched (no
  churn).
- **When an image is no longer outdated** (you merged the PR, or bumped it by
  hand) the stale PR is **closed and its branch deleted** automatically.
- Each PR is always "base + this one bump" (branch recreated from base each run),
  so there are no accumulating diffs or conflicts.

```yaml
name: image-prs
on:
  schedule:
    - cron: "0 23 * * 0"
  workflow_dispatch:

permissions:
  contents: write
  pull-requests: write

jobs:
  bump:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0 # needed so the action can branch off base / inspect PR branches
      - uses: marshallku/image-check@v1
        with:
          mode: pr
          path: .
          # max-prs: 5            # optional: cap the first-run avalanche, majors first
          # token: ${{ secrets.IMAGE_CHECK_PAT }}  # see caveat below
```

**Caveats**

- **Let Actions open PRs**: enable _Settings → Actions → General → "Allow GitHub
  Actions to create and approve pull requests"_ (off by default), or pass a
  `token` that can — otherwise `gh pr create` fails with _"GitHub Actions is not
  permitted to create or approve pull requests"_.
- **CI on the bump PRs**: PRs opened with the default `GITHUB_TOKEN` do **not**
  trigger other workflows (GitHub's anti-recursion rule). If you want your
  `on: pull_request` checks to run on these PRs, pass a **PAT or GitHub App
  token** via `token`.
- **`fetch-depth: 0`** on `actions/checkout` is recommended so the action can
  branch off the base and compare existing PR branches.
- Only `image: repo:tag` style refs are rewritten. Split `repository:` + `tag:`
  fields (some Helm charts) or Kustomize `newTag:` are **not** bumped.

## Use as a CLI

```bash
cargo install --git https://github.com/marshallku/image-check
# or: cargo build --release  (binary at target/release/image-check)

image-check ./manifests              # table
image-check ./manifests --json       # JSON array to stdout
image-check ./manifests --markdown   # GitHub-issue-ready Markdown
image-check ./manifests --json-out report.json --markdown-out report.md  # both, one pass
image-check ./manifests --only argocd                  # filter while iterating
image-check ./manifests --ignore ghcr.io/myorg/        # skip a prefix
```

By default it ignores first-party CI-deployed images (git-SHA / `latest` tags;
`ghcr.io/80rian/` and `ghcr.io/marshallku/` out of the box) — extend with
`--ignore`.

Exit codes: `0` all current · `10` some outdated · `20` registry errors and
nothing outdated · `1` no images found · `2` bad usage.

## How comparison works

Each tag is tokenized into a **template** (every digit run → `#`) plus its numeric
values:

| tag | template | numbers |
|---|---|---|
| `v0.107.71` | `v#.#.#` | `[0,107,71]` |
| `2025.4.2` | `#.#.#` | `[2025,4,2]` |
| `16-alpine` | `#-alpine` | `[16]` |
| `18.3-alpine3.23` | `#.#-alpine#.#` | `[18,3,3,23]` |
| `6.9.0-php8.5-apache` | `#.#.#-php#.#-apache` | `[6,9,0,8,5]` |

Two tags are **comparable only if their templates match**. That keeps `-alpine`
apart from `-apache`, a major-only `16-alpine` apart from `18.1-alpine`, and a
`v`-prefixed scheme apart from a bare one. The newest comparable tag wins by
numeric ordering; the first numeric field changing ⇒ `major`. Pre-release
channels (`-rc`, `-beta`, …) are skipped unless the current tag is itself a
pre-release.

This deliberately prefers **false-negatives (stay quiet) over false-positives
(noise)**: a base-flavor change such as `alpine3.23 → alpine` is treated as a
different lineage rather than mis-reported as an update.

## Development

```bash
cargo test                 # offline unit tests
cargo test -- --ignored    # e2e against tests/fixtures + live registries
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
```

## Releasing

`image-check@v1` consumers download prebuilt binaries from a GitHub Release.

1. Bump `version` in `Cargo.toml` and `IC_VERSION` in `action.yml` to `vX.Y.Z`.
2. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. `release.yml` cross-compiles linux/macOS (x64/arm64) and uploads
   `image-check-<target>.tar.gz` to the release.
4. Move the floating major tag so `@v1` resolves to the new release:
   `git tag -f v1 vX.Y.Z && git push -f origin v1`.

## License

MIT © Marshall Ku
