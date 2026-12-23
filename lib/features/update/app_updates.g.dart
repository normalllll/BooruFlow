// GENERATED CODE - DO NOT MODIFY BY HAND

part of 'app_updates.dart';

// **************************************************************************
// RiverpodGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// ignore_for_file: type=lint, type=warning
/// The releases of the app, read through its proxy.

@ProviderFor(appReleases)
final appReleasesProvider = AppReleasesProvider._();

/// The releases of the app, read through its proxy.

final class AppReleasesProvider
    extends $FunctionalProvider<GitHubReleases, GitHubReleases, GitHubReleases>
    with $Provider<GitHubReleases> {
  /// The releases of the app, read through its proxy.
  AppReleasesProvider._()
    : super(
        from: null,
        argument: null,
        retry: null,
        name: r'appReleasesProvider',
        isAutoDispose: false,
        dependencies: null,
        $allTransitiveDependencies: null,
      );

  @override
  String debugGetCreateSourceHash() => _$appReleasesHash();

  @$internal
  @override
  $ProviderElement<GitHubReleases> $createElement($ProviderPointer pointer) =>
      $ProviderElement(pointer);

  @override
  GitHubReleases create(Ref ref) {
    return appReleases(ref);
  }

  /// {@macro riverpod.override_with_value}
  Override overrideWithValue(GitHubReleases value) {
    return $ProviderOverride(
      origin: this,
      providerOverride: $SyncValueProvider<GitHubReleases>(value),
    );
  }
}

String _$appReleasesHash() => r'3c9768489522be0ccdb60c33b07494cacc4a95b0';

/// The one updater of the app. It outlives the pages showing it.

@ProviderFor(appUpdater)
final appUpdaterProvider = AppUpdaterProvider._();

/// The one updater of the app. It outlives the pages showing it.

final class AppUpdaterProvider
    extends $FunctionalProvider<AppUpdater, AppUpdater, AppUpdater>
    with $Provider<AppUpdater> {
  /// The one updater of the app. It outlives the pages showing it.
  AppUpdaterProvider._()
    : super(
        from: null,
        argument: null,
        retry: null,
        name: r'appUpdaterProvider',
        isAutoDispose: false,
        dependencies: null,
        $allTransitiveDependencies: null,
      );

  @override
  String debugGetCreateSourceHash() => _$appUpdaterHash();

  @$internal
  @override
  $ProviderElement<AppUpdater> $createElement($ProviderPointer pointer) =>
      $ProviderElement(pointer);

  @override
  AppUpdater create(Ref ref) {
    return appUpdater(ref);
  }

  /// {@macro riverpod.override_with_value}
  Override overrideWithValue(AppUpdater value) {
    return $ProviderOverride(
      origin: this,
      providerOverride: $SyncValueProvider<AppUpdater>(value),
    );
  }
}

String _$appUpdaterHash() => r'a2f97f6590856754eba2af476ff35655f74ef8f7';
