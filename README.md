[![Build status](https://github.com/joseanicetoz/syscarta/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/joseanicetoz/syscarta/actions/workflows/ci.yml)
[![release](https://github.com/joseanicetoz/syscarta/actions/workflows/release.yml/badge.svg)](https://github.com/joseanicetoz/syscarta/actions/workflows/release.yml)

<img src="app/assets/icon/icon.png" width="48" height="48" alt="syscarta icon">

# syscarta

Shows what is in your computer, and makes a report you can share safely.

- **Summary:** processor, memory, graphics, storage, motherboard, network, connected devices and
  system, on one page. Open a row to see every value and where it was read. Click a value to copy it.
- **Load now:** processor load and memory in use. Processor temperature too, where the system gives
  it to ordinary programs. Windows does not, so it is greyed out there.
- **Share report:** saves a web page, plain text or JSON. The computer name, serial numbers and
  network addresses are hidden unless you choose to show them, and a preview shows exactly what the
  other person gets. Device names can contain a person's name, so check the preview first.

It does not need administrator rights, and sends nothing over the network.

## Systems

| | State |
|---|---|
| Windows | Works; tried on one Windows 11 laptop |
| Linux | Builds, passes the tests and runs. Memory slots and the board and system serials need administrator access |
| macOS | Builds and passes the tests, but nobody has used it yet. Some parts are not read |

## Run

You need [Rust](https://rustup.rs). On Windows you also need the Visual Studio C++ build tools with
the Windows SDK. From `app/`:

```sh
cargo run --release                      # this computer
cargo run --release -- --demo            # invented data
cargo run --release -- --json out.json   # no window; also --html and --text
cargo run --release -- --help            # all options
cargo test
```

Reports made without a window hide the same details unless you add `--no-redact`. The built program
is `app/target/release/syscarta` (`syscarta.exe` on Windows).

## Windows installer

Made with [Velopack](https://velopack.io). You need the .NET SDK and its tool, then run
`package.ps1` in `app/`:

```powershell
dotnet tool install -g vpk --version 1.2.161
./package.ps1
```

`app/target/installer` then holds:

- `syscarta-win-Setup.exe`, which installs for one person without administrator rights.
- `syscarta-win.msi`, which asks whether to install for one person or for everyone on the computer.
  Everyone needs administrator rights.
- `syscarta-win-Portable.zip`, which needs no install.

The installers are not signed, so Windows may warn about them. The program does not look for updates; to update, run a newer
installer.

## Linux and macOS downloads

Run `sh package.sh` in `app/` on the system you want the download for. Linux also needs the `vpk`
tool from above. `app/target/installer` then holds:

- **Linux:** `syscarta-<version>-linux-x86_64.AppImage`, one file that needs no install. Allow it to
  run (`chmod +x`, or in the file's properties), then open it. If it says that FUSE is missing, start
  it with `--appimage-extract-and-run`. There is also a `.tar.gz` to unpack. Releases are built on
  Ubuntu 22.04, so they need a system at least that new (glibc 2.35).
- **macOS:** `syscarta-<version>-macos.zip`, with one app for Apple Silicon and Intel, for macOS 11
  or newer. Nobody has tried it on an Intel Mac. The app is not signed with an Apple certificate, so
  macOS blocks it the first time. To allow it, try to open it once, then choose **Open Anyway** in
  System Settings, Privacy & Security.

## Releases

To make a release, set `version` in `app/Cargo.toml`, commit and push it, then push a tag with the same
version:

```sh
git tag v0.1.0
git push origin v0.1.0
```

GitHub runs the tests, builds the downloads for all three systems and puts them in a draft release. Check the draft,
then publish it. The copies that the workflow stored for the release are deleted once the draft has
them, and after 3 days if it fails. Logs are kept for 7 days, which is a setting of the repository.

The icon is drawn by `app/assets/icon/make_icon.py`.

## Measured

Release build on one Windows 11 laptop (8-core Intel, NVMe), 1 January 2027:

| | Measured | Target |
|---|---|---|
| Full scan | 0.77–0.79 s | 2.5 s |
| Scan and save a report, no window | 1.0–1.1 s | none |
| Start until the window shows | 0.06–0.25 s | 0.3 s |
| Memory with the window open | 105–161 MiB working set, 124–177 MiB private | 80 MiB (missed) |

Start time was measured with the program already in the disk cache; the first start after a reboot
will be slower.

## License

[MIT](LICENSE). The Barlow fonts have [their own license](app/assets/fonts/OFL.txt). No name or
trademark check has been done for syscarta.
