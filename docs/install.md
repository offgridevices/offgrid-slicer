# Installing OffGrid Slicer from offgridevices.com/slicer

Anyone with a Mac installs OffGrid Slicer by pasting one line into Terminal:

```
curl -fsSL https://offgridevices.com/slicer/install.sh | sh
```

It always gets the newest build of `main`, puts the app in Applications and
opens it. The page people visit is **offgridevices.com/slicer** (in the
OffGrid website's own repository). The app itself lives on this repository's **GitHub
Releases** page: a release is built there and published when someone
starts it by hand or pushes a version tag (not on every merge, so the
Windows build stays within its free minutes), with nothing else to run
or pay for. The website
only forwards `/slicer/install.sh` to the newest release's copy.

(`make install` still builds the app from this folder, for working on the
code.)

## How the pieces fit

```
 You start "Release main" by hand, or push a tag such as v0.2.0
        │
        ▼
 GitHub Actions (.github/workflows/release-main.yml), on a Mac build machine
   make release              builds the app for
                             Apple silicon + Intel, zips it, writes its
                             SHA-256 and latest.json (target/dist)
   make test-installer       installs that zip into a test folder to prove it
   scripts/publish-github.sh publishes it as release v0.1.0-57
        │
        ▼
 github.com/offgridevices/offgrid-slicer/releases/tag/v0.1.0-57
   OffGrid-Slicer-macos-universal.zip (+ .sha256)
   latest.json   manifest.json   install.sh
        │   releases/latest/download/<file> always means the newest one
        ▼
 offgridevices.com/slicer/install.sh  ──redirect──►  .../releases/latest/download/install.sh
        │
        ▼
 Someone runs the one line → install.sh:
   checks the Mac → reads latest.json → downloads the zip → checks size and
   SHA-256 → unzips → puts it in Applications (never over another app; asks
   before replacing an older OffGrid Slicer) → opens it
```

The repository's public home is `offgridevices/offgrid-slicer`, which
`site/install.sh` names; `publish-github.sh` writes the real address
into the published copy, so a moved or forked repository installs its own
builds without editing anything.

| File | What it is |
|---|---|
| `site/install.ps1` | The same for Windows (PowerShell 5.1, all in `Install-OffGridSlicer`, called on the last line). See [windows.md](windows.md). |
| `site/install.sh` | The installer people run. POSIX sh, all in `main()` (a cut-short download runs nothing). `--help` lists the options: `--yes`, `--prefix`, `--version`, `--no-open`, `--wait-for`, `--base-url`. |
| `scripts/release-macos.sh` | `make release`. Universal when Rust's `x86_64-apple-darwin` library is installed, Apple silicon only otherwise. Has the marked spot for Apple signing later. Uploads nothing. |
| `scripts/package-macos.sh` | Zips an app and writes its fingerprint and `latest.json`, laid out as GitHub Releases serves them. |
| `scripts/publish-github.sh` | Publishes `target/dist` as a GitHub release: a draft with every file first, then published and marked latest, so "latest" never points at a half-made release. `DRY_RUN=1` shows what it would do. |
| `scripts/test-installer.sh` | `make test-installer`: about 40 checks of the installer against a pretend GitHub Releases on 127.0.0.1, into test folders only. `OFFGRID_SLICER_REAL=1` also installs the real `target/dist` release into a test folder. |
| `.github/workflows/release-main.yml` | Builds the Macs (GitHub's Mac machine) and Windows (Blacksmith, 60 minutes at most), checks each by installing it, and publishes them as one release. Starts only by hand (Actions › Release main › Run workflow) or from a pushed `v*` tag. In a private repository a tag doesn't start it, and a run by hand doesn't publish. |

### Release names

Each build of `main` is named `<Cargo.toml version>-<build number>`, for
example `0.1.0-57`, and tagged `v0.1.0-57`. The name is the app's
`CFBundleVersion` and `version` in `latest.json`. A published release never
changes; a new one gets the next number. `install.sh --version 0.1.0-57`
installs an older one again.

The zip's name has no version in it, so this link is always the newest:
`https://github.com/offgridevices/offgrid-slicer/releases/latest/download/OffGrid-Slicer-macos-universal.zip`.

### latest.json

```json
{
  "name": "OffGrid Slicer",
  "version": "0.1.0-57",
  "tag": "v0.1.0-57",
  "released": "2026-12-12",
  "commit": "a256e4d",
  "minimum_macos": "13.0",
  "files": {
    "macos-arm64": {"file": "OffGrid-Slicer-macos-universal.zip", "sha256": "…", "size": 25165824, "chips": "universal"},
    "macos-x86_64": {"file": "OffGrid-Slicer-macos-universal.zip", "sha256": "…", "size": 25165824, "chips": "universal"}
  }
}
```

Each kind of Mac stays on one line: the installer reads it with `sed`, so
a fresh Mac needs nothing extra. `file` is a file in the same release (or a
full `https://` address).

## Setting it up (once)

No storage, keys or secrets: GitHub Releases holds the files, and the build
uses the workflow's own token. Public repositories get GitHub's Mac build
machines and release storage free.

1. **Move the repository to `offgridevices/offgrid-slicer` and make it public**
   (the fresh, history-free copy). Actions › allow workflows if GitHub asks.
2. **On the website** (the website chat does this): one redirect,
   `/slicer/install.sh` → `https://github.com/offgridevices/offgrid-slicer/releases/latest/download/install.sh`,
   not permanent (307). Deploy the website as usual.
3. Run the workflow by hand (Actions › Release main › Run workflow, on
   `main`), or push a tag: `git tag v0.2.0 && git push origin v0.2.0`.
   About 15 minutes later the release is up and the command works. Merges
   into `main` alone publish nothing.

A new build reaches people as soon as its release is published: GitHub's
`releases/latest` moves at once.

## Updates from inside the app

A release knows its own name and where releases are published:
`make release` builds it with `OFFGRID_SLICER_RELEASE` (`0.1.0-57`) and
`OFFGRID_SLICER_RELEASES_URL` (from `GITHUB_REPOSITORY` on the build
server), and puts `site/install.sh` inside the app as
`Contents/Resources/install.sh`, with that address written in.

- Once a day (Settings › Check for updates automatically, on by default)
  it reads `releases/latest/download/latest.json` with the system's
  `curl`. Nothing about the person or their prints is sent.
- A newer release, built for this kind of Mac, shows "Update to the latest
  version" at the right end of the title bar (and in Help › About).
- A click closes the app, asking about unsaved work as quitting does. As
  it exits, it starts its bundled installer with
  `--yes --no-open --wait-for <its process> --prefix <its folder>
  --base-url <releases>`, apart from the app so it outlives it. The
  installer waits for the app to end, checks and swaps in the new release,
  and the app is opened again, the new one or, if the update failed, the
  old one. What the installer said goes to `~/Library/Logs/OffGrid
  Slicer/update.log`. The next launch reports "Updated to …" or why it
  didn't finish, then keeps the log as `update-last.log`.
- A copy that isn't in an `.app` named `OffGrid Slicer.app`, or has lost
  its installer, says it can't update itself and why.
- A build made from the source folder (`make install`) never goes online:
  its About window compares with the source folder, as before.
- Agents: `check_for_updates` and `install_update` (`docs/agents.md`).

## What the website relies on (keep these, or tell the website first)

The page at offgridevices.com/slicer shows nothing that changes per
release. It links to four fixed addresses and describes the installer in
its own words, so these must stay as they are:

- `releases/latest/download/install.sh` (the page's redirect target)
- `releases/latest/download/install.ps1` (the same for Windows)
- `releases/latest/download/OffGrid-Slicer-macos-universal.zip` (the download button)
- `blob/main/site/install.sh` ("Read the script first")
- `blob/main/site/install.ps1` (the same for Windows)
- `releases` ("All versions")

And it states that the installer:

- runs the five steps in `site/install.sh` (check the Mac, find the newest
  version, download and check it, put it in Applications, open it);
- needs macOS 13 or newer (`LSMinimumSystemVersion` in
  `scripts/bundle-macos.sh`, and the installer's check);
- takes `--yes` to replace an older copy without asking;
- leaves settings in `~/Library/Application Support/OffGrid Slicer`
  (`rs_core::profiles::config_dir`).

The website's copy lives in `offgridevices/offgrid-website`
(`src/content/slicer.ts`, `next.config.ts`); the organisation's name goes
in there too once it is chosen.

## Licence

The app is GPL-3.0-or-later (`LICENSE`). Every copy people download
carries `LICENSE.txt` and `THIRD-PARTY-NOTICES.txt` beside it: in the Mac
app's `Contents/Resources`, and in the Windows zip's `OffGrid Slicer`
folder. The notices list every library in `Cargo.lock` with its licence
and the licence texts its package carries, as MIT, Apache-2.0 and the
fonts' licences ask.

`cargo run -p notices` makes the notices file again
(`assets/licenses/THIRD-PARTY-NOTICES.txt`) after `Cargo.lock` changes.
It reads the packages Cargo already has and downloads nothing. The test
`the_shipped_notices_match_cargo_lock` fails until it is made again, and
`cargo run -p notices -- --check` checks it on its own.

## What isn't done yet

- **Apple signing.** The app is sealed ad hoc, not by Apple. The one-line
  command works without signing, because `curl` doesn't mark files as
  "from the internet". A download from the button gets Apple's warning,
  and the website's page says how to open it anyway. An Apple Developer ID
  ($99/year) plus notarization later changes only `make release`.
- **Windows.** The website says "coming soon". The app builds and runs on
  Windows and is tested there by CI (`.github/workflows/windows.yml`), with
  a zip and the one-line installer (`site/install.ps1`, which each release
  carries) ready; adding the Windows zip to the releases waits for a
  decision.
  See [windows.md](windows.md).
- **Licence:** the app is GPL-3.0-or-later (`LICENSE`). Every library in
  `Cargo.lock` is under MIT, Apache-2.0, BSD, ISC, Zlib, Unicode or the
  Unlicense, or offers one of those. egui's built-in fonts add the SIL
  OFL and the Ubuntu Font Licence.
- **Old releases** pile up on the Releases page (one per release run). Clearing
  out old ones is a later step.
