# BooruFlow

English | [Simplified Chinese](README_zh_cn.md)

**An open-source, cross-platform booru browser and image downloader.**

Search, browse, and download artwork from Danbooru, Gelbooru, Yande.re, and other image sources on Android, Windows, Linux, macOS, and iOS.

[Download](https://github.com/normalllll/BooruFlow/releases/latest) | [Features](#features) | [Screenshots](#screenshots)

![Desktop — Konachan.net search results for nekomimi](screenshots/0.webp)

## Features

- **Adaptive interface:** Compact navigation on phones, an expandable sidebar on wider screens, and layouts for touch and pointer input.
- **Desktop window integration:** App content shares the title region on Windows and Linux. macOS keeps its native traffic lights above app navigation; Linux window controls follow the desktop's button layout and icon theme where available.
- **Multiple sources:** Yande.re, Konachan.net, Konachan.com, Danbooru, AIBooru, Gelbooru, Wallhaven, Anime-Pictures, Zerochan, and Sankaku Complex.
- **Search and discovery:** Tag search, rating filters, waterfall browsing, and popular posts where supported.
- **Media viewing:** Explore images, videos, tags, attribution, metadata, and related posts, with fullscreen zooming, panning, and pull-down dismissal.
- **Download management:** Group batch downloads, inspect individual tasks, track progress, pause and resume transfers, retry failures, and organize files by source.
- **Accounts and networking:** Separate accounts for each source, shared proxy settings, connection diagnostics, and web verification on supported platforms.
- **Personalization:** Themes, background effects, layout settings, tag translations, and English, Simplified Chinese, Traditional Chinese, and Japanese interfaces.

Source features and account requirements vary by site. Zerochan needs no account: the app identifies itself to Zerochan with a random identifier kept for this installation and sent to no other site. Zerochan publishes no content ratings, so its posts are shown only when no rating filter is selected. Sankaku Complex is browsed without an account: posts it shows only to members are left out, and a search can hold up to four tags. Keep the app running while downloading; transfers may pause if the system suspends or terminates it.

## Download and install

Download packages from [GitHub Releases](https://github.com/normalllll/BooruFlow/releases/latest).

| Platform | Package | Installation |
|---|---|---|
| Android | [app-arm64-v8a-release.apk](https://github.com/normalllll/BooruFlow/releases/latest/download/app-arm64-v8a-release.apk) | Android 8.0+. Suitable for most current phones. Choose [app-universal-release.apk](https://github.com/normalllll/BooruFlow/releases/latest/download/app-universal-release.apk) if unsure about your architecture. See [Android updates](#android-updates) |
| Windows | [Installer](https://github.com/normalllll/BooruFlow/releases/latest/download/windows-x64-setup.exe) or [portable ZIP](https://github.com/normalllll/BooruFlow/releases/latest/download/windows-x64.zip) | Both support in-app updates. See [Windows packages](#windows-packages) |
| Linux | [linux_amd64.deb](https://github.com/normalllll/BooruFlow/releases/latest/download/linux_amd64.deb), [linux_amd64.rpm](https://github.com/normalllll/BooruFlow/releases/latest/download/linux_amd64.rpm), or [linux-x64.tar.gz](https://github.com/normalllll/BooruFlow/releases/latest/download/linux-x64.tar.gz) | Choose the package for your distribution. Builds target Ubuntu 24.04; older systems may lack required libraries |
| macOS | [ARM64](https://github.com/normalllll/BooruFlow/releases/latest/download/macos-arm64-nosigned.zip), [x86_64](https://github.com/normalllll/BooruFlow/releases/latest/download/macos-x86_64-nosigned.zip) | Minimum build target: macOS 12. Separate builds for Apple Silicon and Intel. The apps are not notarized |
| iOS | [ios-nosigned.ipa](https://github.com/normalllll/BooruFlow/releases/latest/download/ios-nosigned.ipa) | iOS 15+. Requires signing before installation |

Android ARM32 and x86_64 packages are also available. Check the release assets for the packages included in each version.

Linux DEB/RPM packages declare their runtime dependencies. The portable archive requires GTK 3, libstdc++, libmpv, and libepoxy to be installed separately. The macOS build target above is a technical minimum; use systems within Flutter's and the OS vendor's maintained support range.

On iOS, supported images and videos are saved to Photos; archives and formats that Photos cannot reliably preserve are saved to Files. Individual photo saves request add-only access, while batch downloads that create and reuse albums require full Photos access.

### Android updates

An APK from this repository's releases looks for a new version when it starts. **Settings → About** downloads it when you choose to and hands it to Android, which asks before it installs. The first time, Android also asks you to allow BooruFlow to install apps. Copies from a store are updated there.

Version 0.15.0 and earlier cannot update themselves: install a newer official APK over the existing app once. After that, if a download is interrupted, tap **Download** again to resume it while the cached file is still available.

### Windows packages

- **Installer:** installs for the current user without administrator rights and adds Start menu and desktop shortcuts named BooruFlow, replacing shortcuts of that name.
- **Portable:** extract all of `windows-x64.zip` to a new writable folder and run the top-level `BooruFlow.exe`. When you download a newer ZIP by hand, extract it to a fresh folder too, never over an existing copy. Keep `.portable`, `Update.exe` and the `current` folder. Updates replace all of `current`; keep personal files outside it.

The installer and the portable version look for a new version when they start. **Settings → About** downloads it and restarts into it, each only when you choose to.

Both editions share the Windows user's accounts, settings and download records. Data does not travel with the portable folder. To move from the ZIP of version 0.15.0 or earlier, close BooruFlow and run Setup, or extract the new ZIP into a fresh folder; before deleting the old folder, move out any downloads you saved in it. Uninstalling keeps your data in `%APPDATA%\io.github.normalllll\BooruFlow`.

The packages are not code-signed, so Windows SmartScreen may ask before the first start. Download them only from this repository's releases.

## Contributing

Report bugs or suggest features in [Issues](https://github.com/normalllll/BooruFlow/issues). For bugs, include your platform, image source, and steps to reproduce. Code, design, and translation contributions are welcome. For bug fixes and small, broadly useful features, please open an issue or pull request here rather than maintaining a separate fork.

## Community

[![Telegram](https://img.shields.io/badge/chat-Telegram-blue.svg)](https://t.me/+ONtNV3HTQ0NhMzVh)
[![Discord](https://img.shields.io/badge/chat-Discord-blue.svg)](https://discord.gg/jQatz6965H)

## Screenshots

### Desktop

| ![Details of Anime-Pictures post 934973](screenshots/desktop/img0.webp) | ![Download tasks](screenshots/desktop/img1.webp) |
|--------------------------------------------------------|--------------------------------------------------------|

### Mobile

| ![Anime-Pictures browsing](screenshots/mobile/img0.webp) | ![Details of Yande.re post 1272425](screenshots/mobile/img1.webp) |
|------------------------------------------------------|------------------------------------------------------|

## License

Licensed under the GNU General Public License v3.0. See [LICENSE](LICENSE).
