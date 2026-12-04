# Maintainer runbook: CanvasTTY Homebrew tap

The tap distributes the existing stable Apple Silicon DMG. It does not rebuild,
re-sign or notarize the app, or change Sparkle. The Homebrew cask verifies the
DMG's SHA-256. macOS independently decides whether to allow the first launch.
The v1.8.7 bundle declares macOS 12 as its minimum; verify that the supported
minimum stays aligned with the cask if build requirements change.

## 1. Set up GitHub (maintainer, no Mac required)

- Coordinate ownership with the author of #122. Create the public
  `howdeploy/homebrew-tap` repository with a default branch (initialize it with a
  README). The publisher updates only `Casks/canvastty.rb` on that branch.
- Use a fine-grained PAT whose resource owner is `howdeploy`, repository selection
  is only `homebrew-tap`, and repository permission is **Contents: Read and write**.
  Use a short expiry, record the date (not the credential) for rotation, and
  obtain organization approval if the token is pending. The token owner's
  access and tap branch rules must allow the update. If direct API commits are
  not permitted by policy, leave publication disabled until a PR-based path
  is agreed. Do not disable branch protections to make the workflow work.
- In **CanvasTTY → Settings → Environments**, create `homebrew-tap`, add the
  token as the environment secret `CANVASTTY_HOMEBREW_TAP_TOKEN`, and restrict
  deployments to trusted release tags (select a **Tag** policy, e.g. `v*`;
  apply additional organization controls as appropriate). Only authorized
  release operators should be able to create matching tags.
- In **CanvasTTY → Settings → Secrets and variables → Actions → Variables**,
  leave `CANVASTTY_HOMEBREW_PUBLISH` **unset** until the pre-merge checklist
  passes and the maintainer is ready to activate promotion.

### Render and seed the tap (maintainer, Linux or Mac)

Use Bash, Node.js 22+, Git, and GitHub CLI (`gh`, authenticated for reading the
public release). From the CanvasTTY checkout containing this draft:

```bash
node --test tests/homebrew-cask.test.mjs

render_release() {
  local tag="$1" out="$2" dmg tmp
  dmg="CanvasTTY-${tag#v}-mac-arm64.dmg"
  tmp="$(mktemp -d)" || return 1
  if ! gh release download "$tag" --repo howdeploy/CanvasTTY --pattern "$dmg" --dir "$tmp" ||
     ! node scripts/render-homebrew-cask.mjs "$tag" "$tmp/$dmg" > "$out.tmp"; then
    rm -rf -- "$tmp"
    return 1
  fi
  rm -rf -- "$tmp"
  mv -- "$out.tmp" "$out"
}
new="$(gh api repos/howdeploy/CanvasTTY/releases/latest --jq .tag_name)"
render_release "$new" /tmp/canvastty-new.rb
```

Review the tag, URL, package name and SHA-256. Seed the default branch by adding
the contents of `/tmp/canvastty-new.rb` at `Casks/canvastty.rb`. To prove the
scoped publisher credential can write **before merge**, it can be used for this
one real, reviewed seed commit via GitHub's Contents API. Run the following
instead of seeding via the UI (requires `jq`); it should only be used if the
file does not already exist. It intentionally supplies no existing blob SHA,
so a pre-existing file is not overwritten.

```bash
(
  set -euo pipefail
  read -rsp 'Tap token: ' TAP_TOKEN
  printf '\n'
  jq -n --arg message "canvastty: seed ${new#v}" \
    --arg content "$(base64 < /tmp/canvastty-new.rb | tr -d '\r\n')" \
    '{message: $message, content: $content}' \
    | GH_TOKEN="$TAP_TOKEN" gh api --method PUT \
        repos/howdeploy/homebrew-tap/contents/Casks/canvastty.rb --input - \
        --jq .commit.html_url
)
```

Record only the seed commit URL. If the tap was already seeded by someone else,
do not overwrite it just to prove access: verify the responsible maintainer's
permission and exercise the same scoped credential on the next reviewed cask
change or a maintainer-approved test branch. If the default branch rules still
make the direct update impossible, do not turn on the publisher.

## 2. Record a macOS acceptance run before merge

Use a clean Apple Silicon Mac or a disposable Apple Silicon macOS VM with a
current Homebrew from [brew.sh](https://brew.sh/). Do not test over an existing
CanvasTTY installation or real user data. The maintainer does not need to own
a Mac. Anyone with access to a suitable Mac or VM can run the checks and
record the results on the Draft PR.

### Public tap: first install and first launch

```bash
uname -m                      # arm64
sw_vers -productVersion
brew --version
brew tap howdeploy/tap
brew install --cask howdeploy/tap/canvastty
brew list --cask --versions canvastty
/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' \
  /Applications/CanvasTTY.app/Contents/Info.plist
open -a CanvasTTY
```

Use the fully qualified cask name: on Homebrew 6+ this explicitly trusts only
that cask, not the whole tap ([Tap Trust](https://docs.brew.sh/Tap-Trust)).
Check that the window opens with Gatekeeper enabled. With ad-hoc signing and
no Apple notarization, macOS may ask for per-app confirmation in **System
Settings → Privacy & Security → Open Anyway**. Document whether it was needed.
Do not disable Gatekeeper or remove quarantine attributes. If the verified app
still cannot be opened, do not mark the draft ready.

### Staged tap: prove an actual Brew upgrade

Use generated cask files from **two published stable versions with different
version numbers** (an older and a newer one).
The release renderer above generates both by calling it once for each tag
into separate files, e.g. `/tmp/canvastty-old.rb` and `/tmp/canvastty-new.rb`.
At the time of this draft, `v1.8.6` and `v1.8.7` were a consecutive stable pair
with published Apple Silicon DMGs. Use the latest pair when practical.
On the disposable Mac, quit CanvasTTY and uninstall the public tap's copy
before testing the staged one. Use `bash` for the following:

```bash
brew uninstall --cask howdeploy/tap/canvastty
stage="$(mktemp -d)"
git init -q -b main "$stage"
mkdir -p "$stage/Casks"
cp /tmp/canvastty-old.rb "$stage/Casks/canvastty.rb"
git -C "$stage" add Casks/canvastty.rb
git -C "$stage" -c user.name=Tester -c user.email=tester@example.invalid commit -qm old
brew tap canvas-preview/tap "file://$stage"
brew install --cask canvas-preview/tap/canvastty
/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' \
  /Applications/CanvasTTY.app/Contents/Info.plist

# Do not launch the older app: Sparkle must not perform this test's upgrade.
cp /tmp/canvastty-new.rb "$stage/Casks/canvastty.rb"
git -C "$stage" add Casks/canvastty.rb
git -C "$stage" -c user.name=Tester -c user.email=tester@example.invalid commit -qm new
brew update
brew upgrade --cask canvas-preview/tap/canvastty
brew list --cask --versions canvastty
/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' \
  /Applications/CanvasTTY.app/Contents/Info.plist
```

The installed bundle must change from the older version to the newer one.
Record hardware architecture, macOS and Brew versions, the seed commit,
the old/new bundle versions, and the result of first launch and upgrade on
the Draft PR. If promoting a hotfix, also verify base-to-hotfix ordering with
real releases before activating that path. To clean up the disposable test:
`brew uninstall --cask canvas-preview/tap/canvastty`, then
`brew untap canvas-preview/tap`. Do not delete a real user's app settings.

## 3. Activate after merge and monitor the first stable tag

Set the repository variable `CANVASTTY_HOMEBREW_PUBLISH=true` only after the
above checks are recorded. The next successful stable tag publish downloads
its published DMG and checks it against GitHub's asset digest. It then updates
the existing cask. Beta, fork and manual build runs never submit a tap write.

For the first automatic promotion, verify the **Update Homebrew tap** job,
the cask commit on the tap's default branch, and the tag, checksum and version
shown by Brew. An already-current recipe is a no-op. Removing the variable
pauses future runs; cancel any already-running or waiting publication separately.
A failed tap write does not roll back the GitHub release. Fix the credential,
rules, asset or file path first, then rerun only the failed job if its release
is still latest. If the job was skipped or canceled, manually render the
latest published stable DMG and review the tap diff before committing it.
Do not replace artifacts under an already-published release tag.

### Troubleshooting

- **Brew will not load the recipe:** verify the tap URL and use a fully
  qualified cask name. Do not disable tap trust globally.
- **Brew will not upgrade:** first check that `brew update` fetched the new
  recipe, then compare the installed bundle version against the cask version.
  Sparkle may already have installed that version. For a valid rehearsal,
  capture the old bundle version before starting Brew and verify it changes.
- **Tap job skipped:** check that this was an upstream stable tag push, the
  release job succeeded, and the opt-in variable was set before it was queued.
- **403, 404, 409 or 422 from the Contents API:** check token expiry and
  organization approval, repository selection, the exact seeded path, and
  default branch rules. A conflict may be a concurrent edit; inspect the live
  recipe, then rerun if the release is still current. Do not force the write.
