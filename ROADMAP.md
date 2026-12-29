# Roadmap

[English](ROADMAP.md) | [中文](ROADMAP.zh.md)

A goal is done once its automated tests pass on macOS locally and on Windows in CI. What they cannot cover is listed at the end, to be checked by hand.

So far there is only the skeleton: scanning files into a manifest, path validation, detect, plan, reading and writing Receipts, command-line parsing, and the shell's page flow. The plan and the Receipt still follow the old design of replacing files one by one, which Goal 1 will change.

## Goal 1: a complete engine

Whenever it is interrupted, the app is either the old version or the new one, never something in between.

- [ ] After installing, the directory's contents, executable bits and symlinks match the manifest exactly
- [ ] The same holds after upgrading and repairing, with extra files gone
- [ ] After uninstalling, the install directory and the Receipt are gone, and data elsewhere is unchanged
- [ ] An unknown directory that is not empty is refused and left unchanged, and replaced only once the caller agrees
- [ ] A failure injected at any step restores the previous state
- [ ] After the process is killed at any step, the next run recovers
- [ ] When the directory is in use, retrying and aborting work as expected, tested on Windows with a file really in use
- [ ] An `Action` can be applied, upgraded, reverted and retired
- [ ] Downgrades are refused by default, and so are two installers running for the same app
- [ ] An app can change its default install location
- [ ] The demo goes all the way with `--silent` and `--uninstall`

## Goal 2: platform integration

- [ ] All platforms: `--wait-pid`, `--relaunch` and `--log`
- [ ] All platforms: finding programs running from the install directory before replacing it
- [ ] Windows: Start menu and desktop shortcuts
- [ ] Windows: a correct "Installed apps" entry that can uninstall the app
- [ ] Windows: URL schemes
- [ ] Windows: telling which program is using a file
- [ ] Windows: running a single command elevated, with an error when the user refuses
- [ ] macOS: swapping the `.app` atomically, and using `~/Applications` without permission
- [ ] macOS: an error when the `Definition` has a URL scheme that `Info.plist` lacks
- [ ] Everything above that is written to the system is rolled back after a failure
- [ ] Shell: pages for the location, options and uninstalling, and confirming conflicts and downgrades
- [ ] Shell: showing the error in a native dialog when the window cannot open

## Goal 3: packaging

- [ ] Windows: a single `setup.exe` that can still read its payload once signed
- [ ] Windows: a working uninstaller is left after installing
- [ ] macOS: a `.dmg` with the installer `.app` inside, whose signature verifies
- [ ] The payload is compressed with zstd and streamed, and memory use does not grow with its size
- [ ] A damaged or truncated payload is reported before the system is changed
- [ ] The signing function is called in the right order, tested with ad-hoc signing and a self-signed certificate
- [ ] The packaged demo installs, upgrades and uninstalls on Windows in CI and on macOS locally
- [ ] One command packages the demo on either platform

## Checked by hand

- [ ] macOS: click through installing, upgrading and uninstalling in the shell
- [ ] macOS: sign with a real certificate and notarize
- [ ] Windows: [the checklist before a release](ARCHITECTURE.md#windows-checklist-before-a-release)
