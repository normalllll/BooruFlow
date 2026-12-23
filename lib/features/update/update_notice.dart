import 'package:booruflow/app/app_router.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:frost_ui/frost_ui.dart';

/// Tells the user, away from About, what an update is waiting for.
void announceUpdate(AppUpdateState state) {
  final labels = t.update;
  final message = switch (state) {
    UpdateAvailable(:final release) => labels.newVersionFound(
      version: release.version,
    ),
    UpdateReady(:final release) => labels.ready(version: release.version),
    UpdateFailed(untrusted: true) => labels.untrusted,
    UpdateFailed(step: UpdateStep.download) => labels.downloadFailed,
    _ => null,
  };
  if (message == null) return;
  FrostToast.actionableInfo(
    message,
    actionLabel: t.about.title,
    onAction: () => AppRouter.router.go('/settings/about'),
  );
}
