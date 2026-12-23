import 'dart:async';

import 'package:booruflow/features/update/app_updates.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:riverpod_annotation/riverpod_annotation.dart';

part 'logic.g.dart';

/// What the updater is at. It stays across navigation, like the updater.
@Riverpod(keepAlive: true)
AppUpdateState appUpdateState(Ref ref) {
  final updater = ref.watch(appUpdaterProvider);
  updater.addListener(ref.invalidateSelf);
  ref.onDispose(() => updater.removeListener(ref.invalidateSelf));
  return updater.value;
}

/// Where the user gets the available release when the app does not install it
/// itself; null when the release has nothing for this platform.
@riverpod
Future<Uri?> manualDownload(Ref ref) async {
  final state = ref.watch(appUpdateStateProvider);
  if (state is! UpdateAvailable || state.package != null) return null;
  final releases = ref.watch(appReleasesProvider);
  // The archive for this platform is no use to an installed copy.
  if (await ref.watch(appUpdaterProvider).support is SelfUpdating) {
    return Uri.parse(state.release.releaseUrl);
  }
  try {
    final url = await releases.findDownload(state.release);
    return url == null ? null : Uri.parse(url);
  } on Object {
    return null;
  }
}

/// The installer of the version that updates itself, for an official copy that
/// cannot.
@riverpod
Future<Uri?> selfUpdatingInstaller(Ref ref) async =>
    switch (await ref.watch(appUpdaterProvider).support) {
      ReplaceableByInstaller(:final installerUrl) => Uri.parse(installerUrl),
      _ => null,
    };

extension AppUpdateStateNews on AppUpdateState {
  /// Whether a newer version waits for the user.
  bool get hasUpdate => switch (this) {
    UpdateAvailable() ||
    UpdateDownloading() ||
    UpdateReady() ||
    UpdateInstalling() => true,
    UpdateFailed(:final step) => step != UpdateStep.check,
    UpdateNotChecked() || UpdateChecking() || UpdateNotNeeded() => false,
  };
}

extension AppUpdaterChecks on AppUpdater {
  /// Checks at startup. A failure leaves no trace: About offers the check with
  /// its error.
  Future<void> checkQuietly() async {
    await check();
    if (value case UpdateFailed(step: UpdateStep.check)) {
      value = const UpdateNotChecked();
    }
  }

  /// Checks, or waits for the check under way, and returns what it found.
  Future<AppUpdateState> checkNow() async {
    if (value is! UpdateChecking) {
      await check();
      return value;
    }
    final found = Completer<AppUpdateState>();
    void changed() {
      if (!found.isCompleted) found.complete(value);
    }

    addListener(changed);
    try {
      return await found.future;
    } finally {
      removeListener(changed);
    }
  }
}
