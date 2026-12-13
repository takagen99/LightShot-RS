# Build and install Lightshot on Linux (arm64, NVIDIA GB10 / DGX Spark)

These steps build Lightshot from source on the machine itself and install it as a Debian package
(`.deb`). They are written for an NVIDIA GB10 / DGX Spark running DGX OS (based on Ubuntu 24.04,
arm64). They work the same on other Ubuntu or Debian machines, arm64 or x64.

The first build takes a few minutes, because Rust compiles every dependency. After a change it
takes about a minute.

## 1. Install the build tools

```sh
sudo apt update
sudo apt install -y git curl build-essential pkg-config \
    libfontconfig1-dev libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev
```

Install Rust with rustup (accept the defaults), then load it into the current shell:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
rustc --version        # 1.88 or newer
```

Install `cargo-deb`, which turns the build into a `.deb`:

```sh
cargo install cargo-deb
```

## 2. Get the source

```sh
git clone https://github.com/takagen99/LightShot-RS.git
cd LightShot-RS
```

## 3. Build and test

```sh
cargo test --release      # the unit tests, including the Linux-only ones
cargo deb                 # builds the release program and the package
```

The package is written to `target/debian/`, for example
`target/debian/lightshot_0.1.0-1_arm64.deb`.

The Linux-only code (portal, X11, tray, GNOME shortcut) was written and reviewed on Windows but
never compiled there. If `cargo test` or `cargo deb` stops with a compile error, that error is
the place to fix.

## 4. Install

```sh
sudo apt install ./target/debian/lightshot_*_arm64.deb
```

`apt` also installs the libraries Lightshot needs. The package puts these files in place:

| File | Where |
| --- | --- |
| The program | `/usr/bin/lightshot` |
| Menu entry, with a "Take a screenshot" action | `/usr/share/applications/lightshot.desktop` |
| Icon | `/usr/share/icons/hicolor/scalable/apps/lightshot.svg` |

## 5. First run

Start Lightshot from the applications menu, or run `lightshot`. Then:

1. **Tray icon.** GNOME shows tray icons through the AppIndicator extension, which DGX OS and
   Ubuntu enable by default. If no icon shows up:
   `sudo apt install gnome-shell-extension-appindicator`, then log out and back in.
2. **Hotkey.** In a Wayland session (the default on GNOME), Lightshot writes a GNOME keyboard
   shortcut named "Lightshot" that runs `lightshot --capture`. You can see it under Settings >
   Keyboard > Custom Shortcuts. With PrintScreen as the hotkey, it also takes PrintScreen from
   GNOME's screenshot tool. Untick "PrintScreen opens Lightshot" in Lightshot's Settings to give
   it back. In an X11 session, the hotkey is grabbed directly.
3. **Permission.** On the first capture in a Wayland session, GNOME asks whether Lightshot may
   take screenshots. Allow it. GNOME remembers the answer.
4. **Start at sign-in.** Tick "Start Lightshot when I sign in" in Settings.

## Remove

```sh
sudo apt remove lightshot
```

Before removing, untick "PrintScreen opens Lightshot" in Settings, so that GNOME gets
PrintScreen back. If you have already removed it, run this to remove the shortcut:

```sh
gsettings reset org.gnome.shell.keybindings show-screenshot-ui
```

The "Lightshot" entry under Settings > Keyboard > Custom Shortcuts can be deleted there.

## Problems

- **Nothing happens on PrintScreen:** check that `lightshot` is running (tray icon, or
  `pgrep lightshot`), and look in `~/.config/lightshot/lightshot.log`.
- **"the screenshot was cancelled or not allowed":** the screenshot portal refused, usually
  because the GNOME permission prompt was declined. The log has the details.
- **Copy does not paste:** Lightshot itself holds the copied image, so keep it running after you
  copy. The clipboard empties when Lightshot quits.
