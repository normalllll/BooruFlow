// GENERATED CODE - DO NOT MODIFY BY HAND

part of 'logic.dart';

// **************************************************************************
// RiverpodGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// ignore_for_file: type=lint, type=warning
/// What the updater is at. It stays across navigation, like the updater.

@ProviderFor(appUpdateState)
final appUpdateStateProvider = AppUpdateStateProvider._();

/// What the updater is at. It stays across navigation, like the updater.

final class AppUpdateStateProvider
    extends $FunctionalProvider<AppUpdateState, AppUpdateState, AppUpdateState>
    with $Provider<AppUpdateState> {
  /// What the updater is at. It stays across navigation, like the updater.
  AppUpdateStateProvider._()
    : super(
        from: null,
        argument: null,
        retry: null,
        name: r'appUpdateStateProvider',
        isAutoDispose: false,
        dependencies: null,
        $allTransitiveDependencies: null,
      );

  @override
  String debugGetCreateSourceHash() => _$appUpdateStateHash();

  @$internal
  @override
  $ProviderElement<AppUpdateState> $createElement($ProviderPointer pointer) =>
      $ProviderElement(pointer);

  @override
  AppUpdateState create(Ref ref) {
    return appUpdateState(ref);
  }

  /// {@macro riverpod.override_with_value}
  Override overrideWithValue(AppUpdateState value) {
    return $ProviderOverride(
      origin: this,
      providerOverride: $SyncValueProvider<AppUpdateState>(value),
    );
  }
}

String _$appUpdateStateHash() => r'058e6d91aea957df38b881f2376fed2205327fe5';

/// Where the user gets the available release when the app does not install it
/// itself; null when the release has nothing for this platform.

@ProviderFor(manualDownload)
final manualDownloadProvider = ManualDownloadProvider._();

/// Where the user gets the available release when the app does not install it
/// itself; null when the release has nothing for this platform.

final class ManualDownloadProvider
    extends $FunctionalProvider<AsyncValue<Uri?>, Uri?, FutureOr<Uri?>>
    with $FutureModifier<Uri?>, $FutureProvider<Uri?> {
  /// Where the user gets the available release when the app does not install it
  /// itself; null when the release has nothing for this platform.
  ManualDownloadProvider._()
    : super(
        from: null,
        argument: null,
        retry: null,
        name: r'manualDownloadProvider',
        isAutoDispose: true,
        dependencies: null,
        $allTransitiveDependencies: null,
      );

  @override
  String debugGetCreateSourceHash() => _$manualDownloadHash();

  @$internal
  @override
  $FutureProviderElement<Uri?> $createElement($ProviderPointer pointer) =>
      $FutureProviderElement(pointer);

  @override
  FutureOr<Uri?> create(Ref ref) {
    return manualDownload(ref);
  }
}

String _$manualDownloadHash() => r'ac12c065bfc84b9b4315aca2fdc536cadc816cd2';

/// The installer of the version that updates itself, for an official copy that
/// cannot.

@ProviderFor(selfUpdatingInstaller)
final selfUpdatingInstallerProvider = SelfUpdatingInstallerProvider._();

/// The installer of the version that updates itself, for an official copy that
/// cannot.

final class SelfUpdatingInstallerProvider
    extends $FunctionalProvider<AsyncValue<Uri?>, Uri?, FutureOr<Uri?>>
    with $FutureModifier<Uri?>, $FutureProvider<Uri?> {
  /// The installer of the version that updates itself, for an official copy that
  /// cannot.
  SelfUpdatingInstallerProvider._()
    : super(
        from: null,
        argument: null,
        retry: null,
        name: r'selfUpdatingInstallerProvider',
        isAutoDispose: true,
        dependencies: null,
        $allTransitiveDependencies: null,
      );

  @override
  String debugGetCreateSourceHash() => _$selfUpdatingInstallerHash();

  @$internal
  @override
  $FutureProviderElement<Uri?> $createElement($ProviderPointer pointer) =>
      $FutureProviderElement(pointer);

  @override
  FutureOr<Uri?> create(Ref ref) {
    return selfUpdatingInstaller(ref);
  }
}

String _$selfUpdatingInstallerHash() =>
    r'0b919780857bb7d38fae82bbf568d47ade5f32b8';
