# 发行包与应用内更新

[English](README.md) | 简体中文

应用内更新和发行工具来自 [flutter_release_updater](https://github.com/normalllll/flutter_release_updater)。信任来源、下载行为和测试方法见它的 README，本页只说明 BooruFlow 特有的内容。

## 代码位置

| 路径 | 内容 |
| --- | --- |
| `release_rules.json` | 发行规则：仓库、标签、包名、证书、渠道、打包信息和全部附件名。应用、Windows 构建和发行工具都读取它 |
| `lib/features/update/app_updates.dart` | 应用的更新器 |
| `rust/src/api/update.rs` | 连接应用自身 Rust 库中的 `release_updater` |
| `lib/features/update/update_section.dart` | **设置 → 关于** 中的更新界面 |
| `lib/dev/sample_updates.dart` | 示例应用使用的更新器 |

`pubspec.yaml` 和 `rust/Cargo.toml` 固定同一个修订版本。工作流通过 `.github/actions/release-tools` 检出该版本的工具，两处不一致时会停止。升级时需同时修改两处。使用本地检出构建时，按 flutter_release_updater 的 README，在已忽略的 `pubspec_overrides.yaml` 和 `.cargo/config.toml` 中覆盖这两处依赖。

## 发布步骤

推送版本标签会立即向所有用户发布。只有负责人要求发布该版本时才能推送。

1. 按[版本号](#版本号)的要求，提高 `pubspec.yaml` 中版本号的两部分。
2. 在 `main` 上手动运行工作流，不勾选 `publish_release`。所有平台都必须通过，因为标签构建要等全部平台成功才会发布。如果任务提示 “was not acquired by Runner”，说明 GitHub 没有空闲机器，构建并未开始，与代码无关，稍后重跑失败的任务即可。
3. 编写发布说明。0.15.0 及更早版本不能自行更新，因此其后第一个版本的发布说明要告诉用户手动安装一次：Android 直接覆盖安装；Windows 运行 Setup，或把 ZIP 解压到新文件夹，不要覆盖旧版本。
4. 推送标签。工作流创建的发行版没有正文，需要把发布说明补上。
5. 发布后立即用上一版本的真实副本各更新一次：Windows 安装版、Windows 绿色版和 Android 手机。Setup 会共用当前用户的数据，请使用单独的 Windows 账户或虚拟机。如果上一版本还不能自行更新，Windows 上可从本地打包的较低版本开始，构建时加上 `--dart-define=BOORUFLOW_UPDATE_CHANNEL=win-x64`；Android 则要到再下一个版本才能测试正式版之间的更新，因为本地 APK 的证书不同。
6. 如果更新失败，把上一版本重新标记为最新（`gh release edit <tag> --latest`），避免更多用户收到新版本，然后发布修复后的更高版本。

以下内容不能改变，否则已安装的副本再也找不到更新：仓库地址、应用 ID、Android 密钥库、Velopack 包 ID 和附件名称。渠道名同时写在 `release_rules.json` 和工作流的构建命令中，修改时必须同步。发布 libmpv 构建时要加 `--latest=false`。

## 版本号

标签为 `v` 加上 `pubspec.yaml` 中的版本号 `x.y.z+build`。**两部分都必须高于以往所有版本**：`0.15.0+44` 之后可以是 `0.15.1+45`，不能是 `0.15.0+45` 或 `0.15.1+44`。Android 比较构建号，Windows 比较 `x.y.z`。版本号不符合要求时工作流会停止，同一标签也不会重复发布。不要替换已发布的文件，应发布更高的版本。

## 发行附件

已发布的名称是固定的：旧版本按这些名称查找附件。`release_rules.json` 中的顺序决定手动下载时提供哪一个。

| 附件 | 用途 |
| --- | --- |
| `windows-x64-setup.exe` | 当前用户安装包 |
| `windows-x64-update.nupkg` | 安装版和绿色版共用的全量更新包 |
| `windows-x64.zip` | 带更新器的绿色版，旧客户端只认这个文件名 |
| `app-<abi>-release.apk` | Android 安装包，`<abi>` 为 `arm64-v8a`、`armeabi-v7a`、`x86_64`，或包含全部架构的 `universal` |

Linux、macOS 和 iOS 版本需手动更新，“关于”页会打开对应的下载。

只有官方版本标签构建设置 `BOORUFLOW_UPDATE_CHANNEL`，值为 `win-x64` 或 `android`。未设置渠道的开发版和第三方构建只提供手动更新。保留原有 Android 密钥库和发布机密。

Windows 文件没有 Authenticode 签名，SmartScreen 可能会提示。能发布版本的人就能更新已安装的 Windows 副本，因此要保护仓库权限和标签，可选用 GitHub 的不可变发行版。

应用向 GitHub 查询本仓库的最新发行版，而 libmpv 构建也发布在这里。如果 libmpv 构建被标记为最新发行版，更新检查会报错，README 中的下载链接也会失效。把最新的应用发行版重新标记为 latest（`gh release edit <tag> --latest`）即可同时恢复。

## 出错时用户看到的结果

| 情况 | 结果 |
| --- | --- |
| 启动时没有网络 | 不提示；在“关于”页手动检查时会显示错误 |
| 发行中没有适用的更新包 | “关于”页提供发布页入口 |
| 附件信息或更新包无法验证 | 拒绝更新，不安装任何内容 |
| 下载途中网络中断 | 自动重新连接并从中断处继续；连续多次失败且没有进展时停止并提示错误 |
| 下载失败、被取消，或下载时关闭了应用 | 保留当前版本；下次下载同一个更新包时从中断处继续 |
| 重启或安装时仍有未完成的下载 | 先询问用户；被中断的下载可以重试。已暂停的下载不计入 |
| Android：应用还没有安装应用的权限 | 打开系统设置。授权后返回会继续安装，否则更新保持可安装状态。部分 Android 版本在权限改变时会结束应用，下次启动时更新仍可安装 |
| Android：用户在系统弹窗中拒绝，或在应用中取消 | 更新保持可安装状态 |
| Windows：更新器无法替换文件 | 恢复并重新打开旧版本，可再次更新。如果连恢复也被阻止，旧版本保留在安装目录的 `packages\VelopackTemp` 中，请重新运行安装包或将绿色版解压到新目录。日志：`%LOCALAPPDATA%\velopack\velopack_booruflow.log` |

未下载完的更新包在 Windows 上保存在 `%TEMP%\io.github.normalllll.booruflow-update` 下，在 Android 上保存在应用缓存的同名目录中。更改代理设置后，取消并重新开始下载即可使用新代理，已下载的进度会保留。

Windows 上的更新会替换整个程序文件夹，卸载还会删除外层的安装目录，因此其中不能存放任何用户数据。设置、账号和下载记录位于 `%APPDATA%\io.github.normalllll\BooruFlow`，更新和卸载都不会改动。设置中不能选择这些位置作为下载目录。

## 本地打包

在同级目录检出 flutter_release_updater 的固定修订版本，然后运行：

```
flutter build windows --release
node ../flutter_release_updater/tool/package_windows.mjs 1.2.3+45 build/packages
node ../flutter_release_updater/tool/check_apks.mjs <APK 目录> 1.2.3+45
```

Windows 安装包使用正式的包名：在装有 BooruFlow 的机器上运行，会替换同名快捷方式和已安装的副本。
