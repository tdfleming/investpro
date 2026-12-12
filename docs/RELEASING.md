# Releasing InvestPro

Releases are built by `.github/workflows/release.yml` when a `v*` tag is pushed (or by
hand from the Actions tab). It builds the **prod** profile (`--features prod`:
`api.clearstreet.com`, single instance, updater) for:

- macOS Apple Silicon (`aarch64-apple-darwin`): `.dmg` and `.app.tar.gz` (+ `.sig`)
- Windows x64: NSIS `-setup.exe` and `.msi` (+ `.sig`)

and uploads them with `latest.json` to a **draft** GitHub release named
"InvestPro vX.Y.Z". Nothing is published until you publish the draft. The in-app updater
(Settings → Updates) reads
`https://github.com/Maetek-Technologies/investpro/releases/latest/download/latest.json`, which only
points at **published** releases.

The proprietary `docs/clearstreet-openapi.yaml` is not needed to build (it is gitignored;
`pnpm install` skips type generation without it, as in CI).

## One-time setup: the updater signing key

Update packages are signed with a Tauri updater key; the app refuses any package whose
signature doesn't match the public key built into it. This is separate from OS code
signing (not done yet, see below).

1. Generate the keypair (choose a password; keep both files out of the repo):

   ```sh
   pnpm tauri signer generate -w ~/.tauri/investpro.key
   ```

   This writes `~/.tauri/investpro.key` (private) and `~/.tauri/investpro.key.pub`
   (public). Back up the private key and its password somewhere safe: if you lose them,
   installed copies can never be updated again (users would have to reinstall by hand).

2. Store the private key and password as repo secrets (GitHub CLI, from the repo folder):

   ```sh
   gh secret set TAURI_SIGNING_PRIVATE_KEY < ~/.tauri/investpro.key
   gh secret set TAURI_SIGNING_PRIVATE_KEY_PASSWORD
   ```

   (The second command prompts for the password, so it doesn't land in your shell
   history.)

3. Put the public key in `src-tauri/tauri.conf.json`, replacing the placeholder:

   ```json
   "plugins": {
     "updater": {
       "pubkey": "<the whole contents of ~/.tauri/investpro.key.pub>",
       ...
   ```

   Commit that change. The release workflow fails while the placeholder
   `REPLACE_WITH_UPDATER_PUBKEY` is still there, and a prod build with the placeholder
   says "Updates aren't set up in this build."

## Each release

1. Bump the version in **all three** files to the same value (the workflow checks):
   `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` (then run
   `cargo check` in `src-tauri` so `Cargo.lock` updates). For 0.1.0 they are already set.
2. Add a section to `CHANGELOG.md`.
3. Commit, make sure CI is green, then tag and push the tag:

   ```sh
   git tag v0.1.0
   git push origin v0.1.0
   ```

   The tag must be `v` + the version, or the workflow stops.
4. Wait for the "Release" workflow (both jobs). Open the draft release on GitHub and
   check it has, for each platform, the installer(s), the updater package and its `.sig`,
   plus `latest.json` (with `darwin-aarch64` and `windows-x86_64` entries pointing at
   this tag).
5. Install the draft's builds on a Mac and a Windows PC. They are prod builds (they talk
   to api.clearstreet.com, not the mock), so only check that the app starts, shows the
   right version in Settings → Updates, and connects. Place no orders for this check.
6. Edit the release notes if you like, then **Publish release**. From then on, older
   installs see the update the next time they start (one quiet check at launch shows
   "Update available" in the status bar, P8-04) or when the user presses "Check for
   updates".

The app never installs by itself. Its only automatic step is that one quiet check at
launch (errors and offline are ignored). Installing asks in a native dialog, turns live
trading off, waits until no order change is being sent, then restarts.

## Unsigned builds (no OS code signing yet)

Task P7-02 (Apple notarisation, Windows Authenticode) is deferred, so the OS warns on
first launch:

- **macOS** (Gatekeeper): "InvestPro can't be opened because Apple cannot check it for
  malicious software" (or "is damaged"). Open it anyway: in Finder, Control-click
  InvestPro.app → **Open** → **Open**; or System Settings → Privacy & Security → "InvestPro
  was blocked…" → **Open Anyway**. If macOS says the app "is damaged", remove the download
  quarantine flag: `xattr -dr com.apple.quarantine /Applications/InvestPro.app`.
  Updates installed by the app itself don't need this again.
- **Windows** (SmartScreen): "Windows protected your PC". Click **More info** → **Run
  anyway**. The installer may also show "Unknown publisher".

Only install builds you downloaded from this repo's Releases page.
