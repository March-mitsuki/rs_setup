# Roadmap

[English](ROADMAP.md) | [中文](ROADMAP.zh.md)

Goals 1 to 3 were released as 0.1. This is 0.2, whose design is in [ARCHITECTURE.md](ARCHITECTURE.md#online-installation-and-delta-updates).

A goal is done once its automated tests pass on macOS locally and on Windows in CI. What they cannot cover is listed at the end, to be checked by hand.

Two real projects show whether it works:

- **A Python manager** (`examples/python_manager`): an app with a window that downloads, installs and manages several versions of Python, and that is installed and updated with rs_setup itself. Python comes from [python-build-standalone](https://github.com/astral-sh/python-build-standalone), and [uv](https://docs.astral.sh/uv/concepts/python-versions/) is the reference for what it should do.
- **[SuperTuxKart](https://github.com/supertuxkart/stk-code)**: only test data with large files. It does not get a launcher.

The existing demo stays as the smallest example.

## Goal 4: delta updates

A local directory stands in for the server. Nothing uses the network yet.

- [ ] The average size of a chunk is settled by comparing real apps
- [ ] The bundler writes a signed manifest and a pack, and the second version's pack holds only new chunks
- [ ] After inserting a byte at the start of a large file, only the chunks around the change are fetched
- [ ] Any old version can be upgraded directly, including apps installed by 0.1
- [ ] Repairing fetches only missing or damaged chunks
- [ ] Unchanged files are not copied; where the file system does not support that they are, with the same result
- [ ] A wrong signature and a changed manifest or chunk are reported before the system is changed
- [ ] After a failure or a kill at any step of fetch and execute, the app is either the old version or the new one, and what was downloaded can still be used
- [ ] If the old files change after fetch, execute reports an error and leaves the app as it is
- [ ] Upgrading SuperTuxKart from an old version gives exactly the new one, and how much was fetched is recorded

## Goal 5: online installation

- [ ] `rs_setup_fetch` downloads in parallel, resumes, cancels and retries, and its HTTP client can be replaced
- [ ] When the server disconnects, returns wrong contents or does not support Range, the error is clear and the cache stays intact
- [ ] The bundler makes the offline installer, the online installer and the update files in one run
- [ ] The online installer installs, upgrades, repairs and uninstalls on both platforms
- [ ] Components: chosen when installing, added and removed later, and kept when upgrading
- [ ] Runtimes: downloaded, checked and run, skipped if already there, and kept when uninstalling
- [ ] Downloading can be used on its own
- [ ] Shell: a page to choose components, and the download's progress, speed, pausing and retrying
- [ ] SuperTuxKart's music and tracks are components that can be added and removed separately

## Goal 6: the manager itself

- [ ] Its installer draws its own window using only the core, not the ready-made shell
- [ ] The app fetches a new version while it is running, and the new version's installer replaces it and starts it again
- [ ] If the update fails, the old version is started again
- [ ] macOS also keeps an installer that can run on its own
- [ ] Uninstalling asks whether to delete the installed Pythons too, and leaves them alone if the user keeps them
- [ ] A deep link opens the manager at a given version of Python
- [ ] The packaged manager installs, updates itself and uninstalls on Windows in CI and on macOS locally

## Goal 7: managing Python

- [ ] Available and installed versions are listed
- [ ] Several versions can be installed side by side without affecting each other
- [ ] A patch version can be upgraded, a failure is rolled back, and virtual environments made with it still work
- [ ] A single version can be uninstalled
- [ ] The installed files match the archive, and the archive matches the published SHA-256
- [ ] Users are guided to create virtual environments, kept outside the install directory because an upgrade replaces all of it
- [ ] The installed Python runs, creates virtual environments, and installs packages into them with pip
- [ ] Windows: Python can be added to and removed from `PATH`, and rolling back and uninstalling leave other programs' entries alone
- [ ] macOS: users are told what to add to their shell configuration, which is not changed for them
- [ ] The results of installing, upgrading and uninstalling are compared with uv's one by one

CI uses a local server and tiny fake archives. It does not download the real Python.

## Checked by hand

- [ ] Both: click through installing the Python manager, updating it, managing Python and uninstalling
- [ ] Both: install the real Python, and lose and regain the network during the download
- [ ] Windows: go through [the checklist before a release](ARCHITECTURE.md#windows-checklist-before-a-release) again
- [ ] Windows: upgrade an app installed by 0.1 to 0.2
