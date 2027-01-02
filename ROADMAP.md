# Roadmap

[English](ROADMAP.md) | [中文](ROADMAP.zh.md)

Goals 1 to 3 were released as 0.1. This is 0.2, whose design is in [ARCHITECTURE.md](ARCHITECTURE.md#online-installation-and-delta-updates).

A goal is done once its automated tests pass on macOS locally and on Windows in CI. What they cannot cover is listed at the end, to be checked by hand. Goals 4 and 5 are pushed together and tested on macOS before goal 6 starts. What the engine needs for updating itself and for several installations comes before the Python manager, because uninstalling in goal 6 needs goal 7.

## The examples

Two examples show whether it works, and they are opposites on purpose. One installs somebody else's large app, of which only the newest version matters. The other is a small app of our own that manages many versions of something.

| | SuperTuxKart (`examples/supertuxkart`) | Python manager (`examples/python_manager`) |
|---|---|---|
| What it is | An installer for [a game](https://github.com/supertuxkart/stk-code) that knows nothing about it | An app with a window, and its installer |
| Versions | One, the newest | One of the manager, and many of Python side by side |
| Where files come from | Packed by us, in chunks | The manager is packed by us, in chunks. Python comes in whole archives from [python-build-standalone](https://github.com/astral-sh/python-build-standalone) |
| Installer window | The ready-made shell | Its own, using only the core |
| Updating | By running the installer of the new version | The manager updates itself while it runs. Python is upgraded when the user asks |
| Components | Music and some of the tracks on Windows, none on macOS | None |
| On macOS | The signed `.app` | The manager is an `.app`, each Python a plain directory |
| Uninstalling | Removes everything | Each Python on its own. The manager asks whether to remove them too |
| What it tests most | Large downloads and deltas, resuming, repairing, offline and online installers | Several installations, rolling back one of them, updating itself, deep links, other people's archives |

What they do not do:

- **SuperTuxKart:** no launcher, no checking for updates and no changes to the game. Developers download the game themselves. Its files are neither in the repository nor in CI, and the installer is not published.
- **Python manager:** it manages which versions are installed, not which one is used. There is no default version, `PATH` and shell configurations are left alone, and Pythons appear neither in the registry nor in "Installed apps". It does not manage packages or projects, and only shows the command that creates a virtual environment. It offers the standard CPython releases only, without previews, free-threaded builds or PyPy, and does not touch Pythons from uv or anyone else. It is not published.

What was decided for the Python manager:

- **Which versions it offers:** every minor version in the newest release of python-build-standalone, each with its newest patch version. Versions that are no longer maintained disappear by themselves, and those that are installed stay.
- **Upgrading:** the directory that stays the same is replaced with the new patch version as a whole, so programs that use it have to be closed first. The window lists them. uv keeps the old patch version instead and does not need that.
- **Changes after unpacking:** like uv, it adds `EXTERNALLY-MANAGED`, so that pip refuses to install packages directly into it. On macOS it also corrects the installation paths in sysconfig, which compiling extensions needs. Everything else is exactly what is in the archive. It does not change libpython on macOS. That needs Xcode's tools, and only matters for embedding Python in other programs.
- **Deep links:** `rs-setup-python://version/3.14` opens the window at that version. It never installs, upgrades or uninstalls anything, because any web page can have such a link. The manager has one window, and starting it again hands the link over to that.
- **Uninstalling the manager:** it asks whether to delete the Pythons too. A silent uninstallation keeps them unless `--delete-pythons` is given.

Neither needs an `Action`, a runtime or an upgrade from 0.1. Those are tested with small fakes, and the existing demo stays as the smallest example.

## Goal 4: delta updates

A local directory stands in for the server. Nothing uses the network yet.

- [x] The average size of a chunk is settled by comparing real apps
- [x] The bundler writes a signed manifest and a pack, and the second version's pack holds only new chunks
- [x] After inserting a byte at the start of a large file, only the chunks around the change are fetched
- [x] Any old version can be upgraded directly, including apps installed by 0.1
- [x] Repairing fetches only missing or damaged chunks
- [x] Unchanged files are not copied; where the file system does not support that they are, with the same result
- [x] A wrong signature and a changed manifest or chunk are reported before the system is changed
- [x] After a failure or a kill at any step of fetch and execute, the app is either the old version or the new one, and what was downloaded can still be used
- [x] If the old files change after fetch, execute reports an error and leaves the app as it is
- [x] Upgrading SuperTuxKart from an old version gives exactly the new one, and how much was fetched is recorded

## Goal 5: online installation

- [x] `rs_setup_fetch` downloads in parallel, resumes, cancels and retries, and its HTTP client can be replaced
- [x] When the server disconnects, returns wrong contents or does not support Range, the error is clear and the cache stays intact
- [x] The bundler makes the offline installer, the online installer and the update files in one run
- [x] The online installer installs, upgrades, repairs and uninstalls on both platforms
- [x] Components: chosen when installing, added and removed later, and kept when upgrading
- [x] The bundler refuses components inside an `.app`
- [x] Runtimes: downloaded, checked and run, skipped if already there, and kept when uninstalling
- [x] Downloading can be used on its own
- [x] Shell: a page to choose components, and the download's progress, speed, pausing and retrying
- [x] The SuperTuxKart example makes its offline and online installers and upgrades from one version to the next, on both platforms
- [x] On Windows its music and tracks are components that can be added and removed separately

## Goal 6: the manager itself

- [ ] Its installer draws its own window using only the core, not the ready-made shell
- [ ] The app fetches a new version while it is running, and the new version's installer replaces it and starts it again
- [ ] If the update fails, the old version is started again
- [ ] macOS also keeps an installer that can run on its own, inside the app
- [ ] Uninstalling asks whether to delete the installed Pythons too, and leaves them alone if the user keeps them
- [ ] A deep link opens the manager at a given version of Python
- [ ] The packaged manager installs, updates itself and uninstalls on Windows in CI and on macOS locally

## Goal 7: managing Python

- [ ] Available and installed versions are listed
- [ ] Several versions can be installed side by side without affecting each other
- [ ] Each minor version, such as 3.14, has a directory of its own that stays the same. A patch version can be upgraded, a failure is rolled back, and virtual environments made with it still work
- [ ] Packages that were installed into a Python itself are listed before an upgrade deletes them, and the user has to agree
- [ ] A single version can be uninstalled
- [ ] Apart from the changes above, the installed files match the archive, and the archive matches the published SHA-256
- [ ] Users are guided to create virtual environments, kept outside the install directory because an upgrade replaces all of it
- [ ] The installed Python runs, creates virtual environments, and installs packages into them with pip
- [ ] The results of installing, upgrading and uninstalling are compared with [uv](https://docs.astral.sh/uv/concepts/python-versions/)'s one by one, apart from the commands uv adds for each version

CI uses a local server and tiny fake archives. It does not download the real Python.

## Checked by hand

- [ ] Both: click through installing the Python manager, updating it, managing Python and uninstalling
- [ ] Both: install the real Python, and lose and regain the network during the download
- [ ] Windows: go through [the checklist before a release](ARCHITECTURE.md#windows-checklist-before-a-release) again
- [ ] Windows: play SuperTuxKart with and without its components
- [ ] Windows: upgrade an app installed by 0.1 to 0.2
