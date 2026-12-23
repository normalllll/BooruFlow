import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/src/rust/api/update.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:riverpod_annotation/riverpod_annotation.dart';

part 'app_updates.g.dart';

/// The repository in release_rules.json, which has everything else about the
/// releases.
const projectUrl = 'https://github.com/normalllll/BooruFlow';
const latestReleaseUrl = '$projectUrl/releases/latest';

/// The releases of the app, read through its proxy.
@Riverpod(keepAlive: true)
GitHubReleases appReleases(Ref ref) => GitHubReleases(
  channel: const String.fromEnvironment('BOORUFLOW_UPDATE_CHANNEL'),
  backend: NativeUpdateBackend(
    call: (request) => callUpdater(request: request),
    run: (request) => runUpdater(request: request),
  ),
  proxyUrl: () => SettingsService.proxyUrl,
);

/// The one updater of the app. It outlives the pages showing it.
@Riverpod(keepAlive: true)
AppUpdater appUpdater(Ref ref) {
  final releases = ref.watch(appReleasesProvider);
  return AppUpdater(
    findSupport: () => findUpdateSupport(releases),
    checkForUpdate: releases.check,
  );
}
