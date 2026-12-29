# Roadmap

[English](ROADMAP.md) | [中文](ROADMAP.zh.md)

A goal is done once its automated tests pass on macOS locally and on Windows in CI. What they cannot cover is listed at the end, to be checked by hand.

## Goal 1: a complete engine

Whenever it is interrupted, the app is either the old version or the new one, never something in between.

- [x] After installing, the directory's contents, executable bits and symlinks match the manifest exactly
- [x] The same holds after upgrading and repairing, with extra files gone
- [x] After uninstalling, the install directory and the Receipt are gone, and data elsewhere is unchanged
- [x] An unknown directory that is not empty is refused and left unchanged, and replaced only once the caller agrees
- [x] A failure injected at any step restores the previous state
- [x] After the process is killed at any step, the next run recovers
- [x] When the directory is in use, retrying and aborting work as expected, tested on Windows with a file really in use
- [x] An `Action` can be applied, upgraded, reverted and retired
- [x] Downgrades are refused by default, and so are two installers running for the same app
- [x] An app can change its default install location
- [x] The demo goes all the way with `--silent` and `--uninstall`

## Goal 2: platform integration

- [x] All platforms: `--wait-pid`, `--relaunch` and `--log`
- [x] All platforms: finding programs running from the install directory before replacing it
- [x] Windows: Start menu and desktop shortcuts
- [x] Windows: a correct "Installed apps" entry that can uninstall the app
- [x] Windows: URL schemes
- [x] Windows: telling which program is using a file
- [x] Windows: running a single command elevated, with an error when the user refuses
- [x] macOS: swapping the `.app` atomically, and using `~/Applications` without permission
- [x] macOS: an error when the `Definition` has a URL scheme that `Info.plist` lacks
- [x] Everything above that is written to the system is rolled back after a failure
- [x] Shell: pages for the location, options and uninstalling, and confirming conflicts and downgrades
- [x] Shell: showing the error in a native dialog when the window cannot open

## Goal 3: packaging

- [x] Windows: a single `setup.exe` that can still read its payload once signed
- [x] Windows: a working uninstaller is left after installing
- [x] macOS: a `.dmg` with the installer `.app` inside, whose signature verifies
- [x] The payload is compressed with zstd and streamed, and memory use does not grow with its size
- [x] A damaged or truncated payload is reported before the system is changed
- [x] The signing function is called in the right order, tested with ad-hoc signing and a self-signed certificate
- [x] The packaged demo installs, upgrades and uninstalls on Windows in CI and on macOS locally
- [x] One command packages the demo on either platform

## Checked by hand

- [x] macOS: click through installing, upgrading and uninstalling in the shell
- [ ] Both: the native dialog looks right when the window cannot open
- [ ] macOS: sign with a real certificate and notarize
- [x] Windows: [the checklist before a release](ARCHITECTURE.md#windows-checklist-before-a-release)
