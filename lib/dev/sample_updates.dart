import 'dart:async';

import 'package:booruflow/features/update/app_updates.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';

/// What the sample app finds when it looks for an update.
enum SampleUpdate {
  /// No newer release.
  none,

  /// A newer release that downloads in a few seconds.
  available,

  /// A newer release whose download loses its connection and gives up.
  interrupted,

  /// A newer release that the system installs, which the user first has not
  /// allowed and then declines.
  systemInstall,

  /// A release whose package cannot be verified.
  untrusted,

  /// No newer release, in an archive that cannot replace itself.
  archive,

  /// A newer release for a copy that the user updates.
  manual,
}

/// What the sample updater offers, for the next one that is created.
SampleUpdate sampleUpdate = SampleUpdate.none;

/// An updater for [update] that neither uses the network nor changes files.
AppUpdater sampleUpdater(SampleUpdate update) => AppUpdater(
  findSupport: () async => switch (update) {
    SampleUpdate.archive => const ReplaceableByInstaller(latestReleaseUrl),
    SampleUpdate.none || SampleUpdate.manual => const UpdatedByHand(),
    _ => SelfUpdating(_SampleInstaller(update)),
  },
  checkForUpdate: () async =>
      update == SampleUpdate.manual ? await _findRelease() : null,
);

/// A release with every file of the rules.
Future<AppUpdateInfo> _findRelease() async {
  const version = '1.0.0';
  const build = 100;
  final rules = await ReleaseRules.load();
  return AppUpdateInfo(
    version: version,
    buildNumber: build,
    releaseUrl: latestReleaseUrl,
    assets: [
      for (final asset in rules.assets)
        AppReleaseAsset(
          name: asset.nameIn(version: version, build: build),
          downloadUrl: latestReleaseUrl,
        ),
    ],
  );
}

class _SampleInstaller implements UpdateInstaller {
  const _SampleInstaller(this._update);

  final SampleUpdate _update;

  @override
  Future<AppUpdateInfo?> checkForUpdate() => _findRelease();

  @override
  Future<UpdatePackage?> packageOf(AppUpdateInfo release) async {
    if (_update == SampleUpdate.untrusted) {
      throw const UntrustedUpdateException('sample');
    }
    if (_update == SampleUpdate.systemInstall) return _SampleApk();
    return _SamplePackage(interrupted: _update == SampleUpdate.interrupted);
  }
}

class _SamplePackage implements RestartPackage {
  const _SamplePackage({required this.interrupted});

  final bool interrupted;

  @override
  int get size => 26 << 20;

  @override
  Future<bool> isDownloaded() async => false;

  @override
  UpdateDownload download({required ValueChanged<UpdateProgress> onProgress}) =>
      _SampleDownload(size, onProgress, interrupted: interrupted);

  @override
  Future<void> installAfterExit() async =>
      throw UnsupportedError('The sample app is not installed');
}

class _SampleApk implements SystemInstallPackage {
  bool _permitted = false;
  Completer<SystemInstallAnswer>? _question;

  @override
  int get size => 26 << 20;

  @override
  Future<bool> isDownloaded() async => false;

  @override
  UpdateDownload download({required ValueChanged<UpdateProgress> onProgress}) =>
      _SampleDownload(size, onProgress, interrupted: false);

  @override
  Future<SystemInstallAnswer> install() async {
    if (!_permitted) {
      _permitted = true;
      return SystemInstallAnswer.notPermitted;
    }
    return (_question = Completer()).future;
  }

  @override
  Future<void> cancelInstall() async =>
      _question?.complete(SystemInstallAnswer.declined);
}

class _SampleDownload implements UpdateDownload {
  _SampleDownload(
    int size,
    ValueChanged<UpdateProgress> onProgress, {
    required bool interrupted,
  }) {
    const steps = 20;
    _timer = Timer.periodic(const Duration(milliseconds: 500), (timer) {
      if (interrupted && timer.tick >= steps ~/ 4) {
        onProgress(UpdateProgress(size ~/ 4, reconnecting: true));
        if (timer.tick < steps) return;
        timer.cancel();
        _done.completeError(StateError('The sample download breaks off'));
        return;
      }
      onProgress(UpdateProgress(size * timer.tick ~/ steps));
      if (timer.tick == steps) {
        timer.cancel();
        _done.complete();
      }
    });
  }

  late final Timer _timer;
  final _done = Completer<void>();

  @override
  Future<void> get done => _done.future;

  @override
  Future<void> cancel() async {
    _timer.cancel();
    if (!_done.isCompleted) _done.complete();
  }
}
