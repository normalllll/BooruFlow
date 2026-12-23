import 'dart:async';
import 'dart:ui' show AppExitType;

import 'package:booruflow/app/frost_config.dart';
import 'package:booruflow/features/downloads/download_presentation.dart';
import 'package:booruflow/features/downloads/logic.dart';
import 'package:booruflow/features/update/app_updates.dart';
import 'package:booruflow/features/update/logic.dart';
import 'package:booruflow/features/update/update_notice.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/shared/action_runner_builder.dart';
import 'package:booruflow/shared/app_toast.dart';
import 'package:flutter/services.dart' show ServicesBinding;
import 'package:flutter/widgets.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:frost_ui/frost_ui.dart';
import 'package:url_launcher/url_launcher.dart';

/// The updates of About: the check, then the one next step for what it found.
/// A copy that updates itself downloads and installs the new version here; any
/// other opens its download.
class UpdateSection extends ConsumerStatefulWidget {
  const UpdateSection({
    this.openUrl = _launch,
    this.exitApp = _exit,
    super.key,
  });

  final Future<void> Function(Uri url) openUrl;

  /// Closes the app for the updater to replace it.
  final Future<void> Function() exitApp;

  static Future<void> _launch(Uri url) =>
      launchUrl(url, mode: LaunchMode.externalApplication);

  static Future<void> _exit() =>
      ServicesBinding.instance.exitApplication(AppExitType.required);

  @override
  ConsumerState<UpdateSection> createState() => _UpdateSectionState();
}

class _UpdateSectionState extends ConsumerState<UpdateSection> {
  AppUpdater get _updater => ref.read(appUpdaterProvider);

  Future<bool> _check() async {
    final found = await _updater.checkNow();
    if (!mounted) return false;
    switch (found) {
      case UpdateNotNeeded():
        AppToast.show(t.update.noNewVersionFound);
      case UpdateAvailable(:final release, package: null):
        final download = await ref.read(manualDownloadProvider.future);
        if (!mounted) return false;
        if (download == null) {
          AppToast.error(t.update.selectDownloadUrlFailed);
        } else {
          AppToast.show(t.update.newVersionFound(version: release.version));
        }
      case UpdateFailed(untrusted: false, :final error):
        AppToast.errorWithCause(t.update.checkUpdateFailed, error);
        return false;
      // The row shows the rest.
      case _:
    }
    return true;
  }

  /// Downloads on, even when the user leaves the page, and then says there how
  /// it ended.
  Future<void> _download() async {
    final result = await _updater.download();
    if (result != null && !_isVisible) announceUpdate(result);
  }

  /// A page in another tab or below another page stays mounted without its
  /// tickers.
  bool get _isVisible =>
      mounted && TickerMode.getValuesNotifier(context).value.enabled;

  /// Installs the new version, after asking when that would interrupt
  /// downloads: the app closes either for its updater or by the system's.
  Future<void> _install(UpdatePackage package) async {
    final unfinished = ref.read(interruptibleDownloadsProvider);
    if (unfinished > 0) {
      final labels = t.update;
      final (title, message, confirm) = switch (package) {
        RestartPackage() => (
          labels.restartWithDownloadsTitle,
          labels.restartWithDownloadsMessage(count: unfinished),
          labels.restartAnyway,
        ),
        SystemInstallPackage() => (
          labels.installWithDownloadsTitle,
          labels.installWithDownloadsMessage(count: unfinished),
          labels.installAnyway,
        ),
      };
      final confirmed = await showFrostConfirm(
        context: context,
        title: title,
        message: message,
        confirmLabel: confirm,
      );
      if (!confirmed) return;
    }
    if (await _updater.install()) await widget.exitApp();
  }

  @override
  Widget build(BuildContext context) {
    final t = Translations.of(context);
    final state = ref.watch(appUpdateStateProvider);
    final download = ref.watch(manualDownloadProvider).value;
    final installer = ref.watch(selfUpdatingInstallerProvider).value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: FrostGap.group,
      children: [
        switch (state) {
          UpdateAvailable(:final release, package: null) => FrostInlineBanner(
            tone: FrostBannerTone.info,
            message: t.settingsDetails.updateAvailable(
              version: release.version,
            ),
            actionLabel: download == null ? null : t.about.downloadUpdate,
            onAction: download == null
                ? null
                : () => unawaited(widget.openUrl(download)),
          ),
          UpdateNotChecked() ||
          UpdateChecking() ||
          UpdateNotNeeded() ||
          UpdateFailed(step: UpdateStep.check, untrusted: false) => Align(
            alignment: AlignmentDirectional.centerStart,
            child: ActionRunnerBuilder(
              // A toast reports the result.
              showsResult: false,
              builder: (context, runner) => FrostButton(
                label: t.settingsV2.checkUpdates,
                icon: appIcons.refresh,
                onPressed: () => runner.run(_check),
                state: runner.state,
              ),
            ),
          ),
          _ => FrostGroupedSection(children: [_row(t, state)]),
        },
        if (installer != null)
          FrostGroupedSection(
            children: [
              FrostListRow(
                title: t.update.getInstaller,
                subtitle: FrostRowSubtitle(t.update.getInstallerHint),
                accessory: FrostRowAccessory.external,
                onPressed: () => unawaited(widget.openUrl(installer)),
              ),
            ],
          ),
      ],
    );
  }

  /// The version the app is about to install, and how far that has come.
  Widget _row(Translations t, AppUpdateState state) {
    final labels = t.update;
    String available(UpdateAvailable state) =>
        t.settingsDetails.updateAvailable(version: state.release.version);
    final (title, subtitle) = switch (state) {
      UpdateAvailable(:final package?) => (
        available(state),
        FrostRowSubtitle(downloadBytes(package.size)),
      ),
      // The row fades over when its texts change, so the progress is not one
      // of them.
      UpdateDownloading(:final total, :final reconnecting) => (
        labels.downloading(version: state.available.release.version),
        FrostRowSubtitle(
          reconnecting ? labels.reconnecting : downloadBytes(total),
        ),
      ),
      // The second line also gives the button room above and below.
      UpdateReady(:final release, :final package, :final needsPermission) => (
        labels.ready(version: release.version),
        FrostRowSubtitle(
          needsPermission ? labels.allowInstalls : downloadBytes(package.size),
        ),
      ),
      UpdateInstalling(:final release, :final package) => (
        labels.ready(version: release.version),
        FrostRowSubtitle(switch (package) {
          RestartPackage() => labels.restarting,
          SystemInstallPackage() => labels.confirmInstall,
        }),
      ),
      UpdateFailed(:final step, :final untrusted, :final retry) => (
        retry == null ? t.settingsV2.checkUpdates : available(retry),
        FrostRowSubtitle(
          untrusted
              ? labels.untrusted
              : step == UpdateStep.install
              ? labels.installFailed
              : labels.downloadFailed,
          tone: FrostTextTone.negative,
        ),
      ),
      _ => (t.settingsV2.checkUpdates, null),
    };
    return FrostListRow(
      title: title,
      subtitle: subtitle,
      trailing: switch (state) {
        UpdateAvailable() => FrostButton.tinted(
          label: t.about.downloadUpdate,
          onPressed: () => unawaited(_download()),
        ),
        // Cancel goes below the progress where large text leaves no room.
        UpdateDownloading(:final progress) => FrostWrap(
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Row(
              mainAxisSize: MainAxisSize.min,
              spacing: FrostGap.related,
              children: [
                FrostProgressRing(value: progress, semanticLabel: title),
                _Percentage(progress),
              ],
            ),
            FrostButton.quiet(
              label: t.generic.cancel,
              onPressed: () => unawaited(_updater.cancelDownload()),
            ),
          ],
        ),
        UpdateReady(:final package) => FrostButton.prominent(
          label: switch (package) {
            RestartPackage() => labels.restart,
            SystemInstallPackage() => labels.install,
          },
          onPressed: () => unawaited(_install(package)),
        ),
        UpdateInstalling(package: SystemInstallPackage()) => FrostButton.quiet(
          label: t.generic.cancel,
          onPressed: () => unawaited(_updater.cancelInstall()),
        ),
        UpdateInstalling() => FrostActivityIndicator(
          semanticLabel: labels.restarting,
        ),
        UpdateFailed(:final retry) => FrostButton.quiet(
          label: t.generic.retry,
          onPressed: () => unawaited(retry == null ? _check() : _download()),
        ),
        _ => null,
      },
    );
  }
}

/// The percentage in the room of the widest one: the row moves its controls
/// below its texts, and fades over, once they no longer fit beside them.
class _Percentage extends StatelessWidget {
  const _Percentage(this.progress);

  final double progress;

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
    child: Stack(
      children: [
        Visibility.maintain(visible: false, child: _text(1)),
        _text(progress),
      ],
    ),
  );

  Widget _text(double progress) => FrostText(
    '${(progress * 100).floor()}%',
    role: FrostTextRole.footnote,
    tone: FrostTextTone.secondary,
    tabular: true,
  );
}
