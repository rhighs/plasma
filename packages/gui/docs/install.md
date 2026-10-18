# Linux installation

Download the x86_64 `.deb`, `.rpm`, or AppImage attached to the [Supercode GUI release](https://github.com/superaligned-to/supercode/releases/tag/gui-v2.0.19). If Linux packages are not attached yet, follow the [local build instructions](../README.md#build-and-install-the-desktop-app). Configure a [supported agent](providers.md) before starting a session.

## Ubuntu / Debian packages

Install the downloaded `.deb` with apt so its runtime dependencies are installed too:

```bash
sudo apt install ./Supercode_*.deb
```

## Fedora / Enterprise Linux packages

On Fedora, or on an Enterprise Linux 10 system (registered RHEL, Rocky, Alma, CentOS Stream, Oracle), install the release `.rpm`. The `.rpm` declares its own runtime dependencies, so `dnf` pulls the WebKitGTK stack for you.

Fedora needs no extra repository step:

```bash
sudo dnf install ./Supercode-*.rpm
```

Enterprise Linux 10 needs EPEL first, because `webkit2gtk4.1` is an EPEL package there. CRB is not needed to run Supercode.

On Rocky, Alma, or CentOS Stream 10:

```bash
sudo dnf install -y epel-release
sudo dnf install ./Supercode-*.rpm
```

On registered RHEL 10:

```bash
sudo dnf install -y https://dl.fedoraproject.org/pub/epel/epel-release-latest-10.noarch.rpm
sudo dnf install ./Supercode-*.rpm
```

On Oracle Linux 10, `epel-release` does not enable `ol10_developer_EPEL`, which is the repository that provides WebKitGTK. Enable it before installing the rpm:

```bash
sudo dnf install -y oracle-epel-release-el10 dnf-plugins-core
sudo dnf config-manager --set-enabled ol10_developer_EPEL
sudo dnf install ./Supercode-*.rpm
```

GitHub Releases builds the `.rpm` on Enterprise Linux 10 so it loads on Fedora and EL 10. EL 9 and older are unsupported (`webkit2gtk4.1-devel` only exists in EPEL 10).

For native build dependencies and packaging commands, see [building from source](building.md#native-packages). Building on EL 10 also needs CRB; the repository's setup helper enables it and EPEL automatically.

## AppImage

The AppImage needs WebKitGTK 4.1 on the host, the same as the `.deb` and `.rpm`:

| Distribution | Host package |
| --- | --- |
| Debian / Ubuntu | `libwebkit2gtk-4.1-0` |
| Fedora / Enterprise Linux 10 | `webkit2gtk4.1` |
| Arch | `webkit2gtk-4.1` |

On Enterprise Linux 10, enable EPEL as described above before installing the host package. On Fedora, install WebKit if the launcher asks for it:

```bash
sudo dnf install webkit2gtk4.1
```

Keep the AppImage in a directory such as `~/Applications`. In that directory, make it executable and run it:

```bash
chmod +x Supercode_*.AppImage
./Supercode_*.AppImage
```

## Updates

Updates are manual. Download a newer GUI package from [GitHub Releases](https://github.com/superaligned-to/supercode/releases?q=gui-v&expanded=true) and install it with the same command used above, or replace your AppImage.

For build and publication details, see [releasing](releasing.md). No automatic updater feed is configured.

## Troubleshooting on Fedora / Wayland

The AppImage uses the host WebKitGTK 4.1 stack and native Wayland, like the `.deb` and `.rpm`. Set `GDK_BACKEND=x11` to keep the previous X11-forced behavior (for example NVIDIA plus Wayland):

```bash
GDK_BACKEND=x11 ./Supercode_*.AppImage
```

Older AppImages that bundled Ubuntu-built libraries aborted with `Could not create default EGL display: EGL_BAD_PARAMETER`; current builds do not.

Return to the [README](../README.md) for macOS and Windows downloads.
