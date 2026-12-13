# Linux packaging files

The release workflow (`.github/workflows/release.yml`) puts these files into a `linux/` folder of each Linux
release archive, and the `.deb` and Arch Linux packages install them:

| File | Installed as | What it does |
|---|---|---|
| `rustyairsdr.desktop` | `/usr/share/applications/` | the menu entry of the app |
| `60-rustyairsdr-sdr.rules` | `/usr/lib/udev/rules.d/` | lets the user at the desk (and the `plugdev` group) open the USB radios without root |
| `rustyairsdr-rtlsdr-blacklist.conf` | `/usr/lib/modprobe.d/` | keeps the kernel's DVB-T driver off RTL-SDR dongles |
| `rustyairsdr-sdrplay-blacklist.conf` | `/usr/lib/modprobe.d/` | keeps the kernel's Mirics drivers off SDRplay RSPs |
| `icons/hicolor/<size>/apps/rustyairsdr.png`, `icons/hicolor/scalable/apps/rustyairsdr.svg` | `/usr/share/icons/hicolor/` | the icon of the menu entry in 16 to 512 pixels and as SVG (from `assets/icons/` and `assets/logo.svg`; `tools/make_logo.sh` makes the PNGs) |
| (the 256 pixel PNG again) | `/usr/share/pixmaps/rustyairsdr.png` | the icon for menus that look there, or before the icon theme's cache knows the icon |
| `rustyairsdr.svg`, `rustyairsdr.png` | (not installed) | the icon as two loose files, as in archives before the sizes |
| `install.sh` | (the archive only) | puts the programs of the archive into the app menu with the icon, see below |

To use an RTL-SDR or Mirics stick as a TV stick with the kernel driver again, put an empty file with the same name in
`/etc/modprobe.d/`: it overrides the one in `/usr/lib/modprobe.d/`.

From a release archive (no package), `linux/install.sh` puts the app into the app menu with its icon:

```sh
linux/install.sh               # for this user: ~/.local/bin and ~/.local/share
sudo linux/install.sh          # for everyone: /usr/local, with the udev rules and the blacklists
linux/install.sh --uninstall   # (with sudo for the one for everyone) takes it away again
```

Or install the rules by hand:

```sh
sudo install -m 644 linux/60-rustyairsdr-sdr.rules /etc/udev/rules.d/
sudo install -m 644 linux/rustyairsdr-*-blacklist.conf /etc/modprobe.d/
sudo udevadm control --reload-rules && sudo udevadm trigger
```

then plug the radio in again.

- `deb/`: the `postinst` and `postrm` scripts of the `.deb` (`tools/package_deb.sh` makes the package).
- `../arch/PKGBUILD`: the Arch Linux package (`tools/package_arch.sh` fills in the version and checksums).
