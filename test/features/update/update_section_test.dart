import 'dart:async';

import 'package:booruflow/core/downloads/download_models.dart';
import 'package:booruflow/features/about/about_page.dart';
import 'package:booruflow/features/downloads/logic.dart';
import 'package:booruflow/features/downloads/models/booru_download_item.dart';
import 'package:booruflow/features/update/app_updates.dart';
import 'package:booruflow/features/update/update_section.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:flutter/rendering.dart' show OpacityLayer;
import 'package:flutter/widgets.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:flutter_release_updater/testing.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:frost_ui/frost_ui.dart';

import '../../support/browse_support.dart' show browseTestApp;
import '../downloads/download_tasks_test.dart' show task;

class _Downloads extends DownloadItems {
  _Downloads(this.items);
  final List<BooruDownloadItem> items;
  @override
  List<BooruDownloadItem> build() => items;
}

final _opened = <Uri>[];
int _exits = 0;

Future<void> _mount(
  WidgetTester tester,
  AppUpdater updater, {
  List<BooruDownloadItem> downloads = const [],
  double scale = 1,
  bool settle = true,
}) async {
  _opened.clear();
  _exits = 0;
  await tester.pumpWidget(const SizedBox());
  await tester.pumpWidget(
    ProviderScope(
      overrides: [
        appUpdaterProvider.overrideWithValue(updater),
        downloadItemsProvider.overrideWith(() => _Downloads(downloads)),
      ],
      child: browseTestApp(
        SingleChildScrollView(
          primary: false,
          child: UpdateSection(
            openUrl: (url) async => _opened.add(url),
            exitApp: () async => _exits++,
          ),
        ),
        scale: scale,
      ),
    ),
  );
  if (settle) {
    await tester.pumpAndSettle();
  } else {
    await tester.pump(const Duration(seconds: 1));
  }
}

AppUpdateInfo _release(List<String> assets) => AppUpdateInfo(
  version: '1.2.3',
  buildNumber: 45,
  releaseUrl: 'https://example.test/release',
  assets: [
    for (final name in assets)
      AppReleaseAsset(name: name, downloadUrl: 'https://example.test/$name'),
  ],
);

AppUpdater _byHand(
  Future<AppUpdateInfo?> Function() check, {
  UpdateSupport support = const UpdatedByHand(),
}) => AppUpdater(findSupport: () async => support, checkForUpdate: check);

void main() {
  setUp(() => LocaleSettings.setLocaleSync(AppLocale.en));

  testWidgets('a copy updated by hand checks once at a time and opens the '
      'download on request', (tester) async {
    var calls = 0;
    final pending = Completer<AppUpdateInfo?>();
    await _mount(
      tester,
      _byHand(() {
        calls++;
        return pending.future;
      }),
    );
    expect(calls, 0);
    await tester.tap(find.text(t.settingsV2.checkUpdates));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 350));
    expect(find.byType(FrostActivityIndicator), findsOneWidget);
    await tester.tap(find.text(t.settingsV2.checkUpdates));
    await tester.pump();
    expect(calls, 1);
    pending.complete(
      _release([
        'windows-x64.zip',
        'linux-x64.tar.gz',
        'macos-arm64-nosigned.zip',
        'macos-x86_64-nosigned.zip',
      ]),
    );
    await tester.pumpAndSettle();
    expect(_opened, isEmpty);
    await tester.tap(find.text(t.about.downloadUpdate));
    await tester.pumpAndSettle();
    expect(_opened, hasLength(1));
    expect(find.text(t.update.getInstaller), findsNothing);
  });

  testWidgets('a release without a download for this platform is only named', (
    tester,
  ) async {
    await _mount(tester, _byHand(() async => _release([])));
    await tester.tap(find.text(t.settingsV2.checkUpdates));
    await tester.pumpAndSettle();
    expect(
      find.text(t.settingsDetails.updateAvailable(version: '1.2.3')),
      findsOneWidget,
    );
    expect(find.text(t.about.downloadUpdate), findsNothing);
  });

  testWidgets('a failed check leaves the button to try again', (tester) async {
    var attempts = 0;
    await _mount(
      tester,
      _byHand(() async {
        attempts++;
        throw StateError('offline');
      }),
    );
    for (var i = 0; i < 2; i++) {
      await tester.tap(find.text(t.settingsV2.checkUpdates));
      await tester.pumpAndSettle();
    }
    expect(attempts, 2);
  });

  testWidgets('an official archive points to the installer', (tester) async {
    await _mount(
      tester,
      _byHand(
        () async => null,
        support: const ReplaceableByInstaller('https://example.test/setup'),
      ),
    );
    await tester.tap(find.text(t.update.getInstaller));
    await tester.pumpAndSettle();
    expect(_opened, [Uri.parse('https://example.test/setup')]);
  });

  testWidgets('an installed copy opens the release page when the release has '
      'no package for it', (tester) async {
    await _mount(
      tester,
      selfUpdater(FakeInstaller(release: _release(['windows-x64.zip']))),
    );
    await tester.tap(find.text(t.settingsV2.checkUpdates));
    await tester.pumpAndSettle();
    await tester.tap(find.text(t.about.downloadUpdate));
    await tester.pumpAndSettle();
    expect(_opened, [Uri.parse('https://example.test/release')]);
  });

  testWidgets('an installed copy downloads on request, can cancel, retries and '
      'restarts on request', (tester) async {
    final package = FakePackage();
    await _mount(tester, selfUpdater(FakeInstaller(package: package)));
    await tester.tap(find.text(t.settingsV2.checkUpdates));
    await tester.pumpAndSettle();
    expect(find.text('40 MB'), findsOneWidget);
    expect(package.downloads, isEmpty);

    await tester.tap(find.text(t.about.downloadUpdate));
    await tester.pumpAndSettle();
    final first = package.downloads.single
      ..report(UpdateProgress(package.size ~/ 4, reconnecting: true));
    await tester.pumpAndSettle();
    expect(find.text(t.update.reconnecting), findsOneWidget);
    first.report(UpdateProgress(package.size ~/ 4));
    await tester.pumpAndSettle();
    expect(find.text('25%'), findsOneWidget);
    final row = find.byType(FrostListRow);
    final before = tester.widget<FrostListRow>(row);
    first.report(UpdateProgress(package.size ~/ 2));
    await tester.pumpAndSettle();
    expect(find.text('50%'), findsOneWidget);
    // The row fades over whenever one of these changes.
    final after = tester.widget<FrostListRow>(row);
    expect(after.title, before.title);
    expect(after.subtitle?.text, before.subtitle?.text);
    await tester.tap(find.text(t.generic.cancel));
    await tester.pumpAndSettle();
    expect(first.cancelled, isTrue);

    await tester.tap(find.text(t.about.downloadUpdate));
    await tester.pumpAndSettle();
    package.downloads.last.completer.completeError(StateError('offline'));
    await tester.pumpAndSettle();
    expect(find.text(t.update.downloadFailed), findsOneWidget);
    await tester.tap(find.text(t.generic.retry));
    await tester.pumpAndSettle();
    package.downloads.last.completer.complete();
    await tester.pumpAndSettle();
    expect(package.downloads, hasLength(3));
    expect(find.text(t.update.ready(version: '9.9.9')), findsOneWidget);
    expect((package.installs, _exits), (0, 0));
    await tester.tap(find.text(t.update.restart));
    await tester.pump();
    expect((package.installs, _exits), (1, 1));
    expect(find.text(t.update.restarting), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  for (final locale in AppLocale.values) {
    testWidgets('the row stands still while the percentage runs in '
        '${locale.languageTag}', (tester) async {
      LocaleSettings.setLocaleSync(locale);
      addTearDown(() => LocaleSettings.setLocaleSync(AppLocale.en));
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      // Somewhere in these ranges the controls move from below the texts to
      // beside them. The steps are smaller than two digits of the test font.
      for (final (width, scale) in [
        for (var width = 320.0; width <= 760; width += 20) (width, 1.0),
        for (var width = 320.0; width <= 1200; width += 40) (width, 2.0),
      ]) {
        tester.view.physicalSize = Size(width, 780);
        final package = FakePackage();
        final updater = selfUpdater(FakeInstaller(package: package));
        await updater.check();
        await _mount(tester, updater, scale: scale);
        await tester.tap(find.text(t.about.downloadUpdate));
        await tester.pump();
        final download = package.downloads.single;
        for (final reconnecting in [false, true]) {
          UpdateProgress at(double part) => UpdateProgress(
            (package.size * part).floor(),
            reconnecting: reconnecting,
          );
          download.report(at(.05));
          await tester.pumpAndSettle();
          // A row that fades over is painted in a layer of rising opacity.
          List<int?> layers() => [
            for (final layer in tester.layers.whereType<OpacityLayer>())
              layer.alpha,
          ];
          Rect cancel() => tester.getRect(find.text(t.generic.cancel));
          final (atRest, place) = (layers(), cancel());
          for (final part in [.5, 1.0]) {
            download.report(at(part));
            for (var frame = 0; frame < 5; frame++) {
              await tester.pump(const Duration(milliseconds: 40));
              final reason =
                  '$width wide, text x$scale, ${part * 100}%, frame $frame';
              expect(layers(), atRest, reason: reason);
              expect(cancel(), place, reason: reason);
            }
          }
        }
        unawaited(updater.cancelDownload());
        await tester.pump();
      }
    });
  }

  testWidgets('unfinished downloads hold the restart until the user agrees', (
    tester,
  ) async {
    final package = FakePackage()..downloaded = true;
    final updater = selfUpdater(FakeInstaller(package: package));
    await updater.check();
    await _mount(
      tester,
      updater,
      downloads: [
        task('running', DownloadStatus.running),
        task('queued', DownloadStatus.queued),
        task('saving', DownloadStatus.downloaded, save: SaveState.saving),
        task('paused', DownloadStatus.paused),
        task('failed', DownloadStatus.failed),
      ],
    );
    await tester.tap(find.text(t.update.restart));
    await tester.pumpAndSettle();
    expect(
      find.text(t.update.restartWithDownloadsMessage(count: 3)),
      findsOneWidget,
    );
    await tester.tap(find.text(t.generic.cancel));
    await tester.pumpAndSettle();
    expect((package.installs, _exits), (0, 0));
    await tester.tap(find.text(t.update.restart));
    await tester.pumpAndSettle();
    await tester.tap(find.text(t.update.restartAnyway));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect((package.installs, _exits), (1, 1));
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('an Android copy hands the update to the system and stays open', (
    tester,
  ) async {
    final package = FakeSystemPackage()..downloaded = true;
    final updater = selfUpdater(FakeInstaller(package: package));
    await updater.check();
    await _mount(
      tester,
      updater,
      downloads: [task('running', DownloadStatus.running)],
    );
    expect(find.text(t.update.restart), findsNothing);
    Future<void> install() async {
      await tester.tap(find.text(t.update.install));
      await tester.pumpAndSettle();
      expect(
        find.text(t.update.installWithDownloadsMessage(count: 1)),
        findsOneWidget,
      );
      await tester.tap(find.text(t.update.installAnyway));
      await tester.pumpAndSettle();
      expect(find.text(t.update.confirmInstall), findsOneWidget);
    }

    await install();
    package.questions.last.complete(SystemInstallAnswer.notPermitted);
    await tester.pumpAndSettle();
    expect(find.text(t.update.allowInstalls), findsOneWidget);

    await install();
    await tester.tap(find.text(t.generic.cancel));
    await tester.pumpAndSettle();
    expect(find.text(t.update.ready(version: '9.9.9')), findsOneWidget);
    expect((package.questions.length, _exits), (2, 0));
  });

  testWidgets('the button to install has room in its row', (tester) async {
    for (final package in <UpdatePackage>[FakePackage(), FakeSystemPackage()]) {
      final updater = _byHand(() async => null)
        ..value = UpdateReady(newRelease, package);
      await _mount(tester, updater);
      final row = tester.getRect(find.byType(FrostListRow));
      final button = tester.getRect(find.byType(FrostButton));
      expect(button.top - row.top, greaterThanOrEqualTo(6));
      expect(row.bottom - button.bottom, greaterThanOrEqualTo(6));
    }
  });

  testWidgets('an unverifiable update is refused without a way to install it', (
    tester,
  ) async {
    final installer = FakeInstaller(package: FakePackage())
      ..checkError = const UntrustedUpdateException('digest');
    await _mount(tester, selfUpdater(installer));
    await tester.tap(find.text(t.settingsV2.checkUpdates));
    await tester.pumpAndSettle();
    expect(find.text(t.update.untrusted), findsOneWidget);
    expect(find.text(t.about.downloadUpdate), findsNothing);
    await tester.tap(find.text(t.generic.retry));
    await tester.pumpAndSettle();
    expect(find.text(t.about.downloadUpdate), findsOneWidget);
  });

  testWidgets('a failed installation says so and checks again', (tester) async {
    final package = FakePackage()
      ..downloaded = true
      ..installError = StateError('in use');
    final updater = selfUpdater(FakeInstaller(package: package));
    await updater.check();
    await _mount(tester, updater);
    await tester.tap(find.text(t.update.restart));
    await tester.pumpAndSettle();
    expect(find.text(t.update.installFailed), findsOneWidget);
    expect(_exits, 0);
    await tester.tap(find.text(t.generic.retry));
    await tester.pumpAndSettle();
    expect(find.text(t.update.restart), findsOneWidget);
  });

  testWidgets('About holds the update above its links', (tester) async {
    await tester.pumpWidget(
      ProviderScope(
        overrides: [
          appUpdaterProvider.overrideWithValue(_byHand(() async => null)),
        ],
        child: browseTestApp(
          const SingleChildScrollView(primary: false, child: AboutPage()),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(
      tester.getTopLeft(find.text(t.settingsV2.checkUpdates)).dy,
      lessThan(tester.getTopLeft(find.text(t.about.projectUrl)).dy),
    );
  });

  for (final locale in AppLocale.values) {
    testWidgets('every step fits a phone at double text size in '
        '${locale.languageTag}', (tester) async {
      LocaleSettings.setLocaleSync(locale);
      addTearDown(() => LocaleSettings.setLocaleSync(AppLocale.en));
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      final apk = FakeSystemPackage()..downloaded = true;
      for (final state in <AppUpdateState>[
        const UpdateNotChecked(),
        const UpdateChecking(),
        const UpdateNotNeeded(),
        UpdateFailed(UpdateStep.check, StateError('offline')),
        UpdateAvailable(newRelease, package: apk),
        UpdateDownloading(
          UpdateAvailable(newRelease, package: apk),
          received: 1 << 20,
          total: apk.size,
        ),
        UpdateDownloading(
          UpdateAvailable(newRelease, package: apk),
          received: 1 << 20,
          total: apk.size,
          reconnecting: true,
        ),
        UpdateReady(newRelease, FakePackage()),
        UpdateReady(newRelease, apk),
        UpdateReady(newRelease, apk, needsPermission: true),
        UpdateInstalling(newRelease, FakePackage()),
        UpdateInstalling(newRelease, apk),
        UpdateFailed(UpdateStep.install, StateError('in use')),
        UpdateFailed(
          UpdateStep.download,
          StateError('offline'),
          retry: UpdateAvailable(newRelease, package: apk),
        ),
        const UpdateFailed(
          UpdateStep.download,
          UntrustedUpdateException('digest'),
        ),
        const UpdateAvailable(newRelease),
      ]) {
        for (final width in [320.0, 360.0]) {
          tester.view.physicalSize = Size(width, 780);
          final updater = _byHand(() async => null)..value = state;
          await _mount(tester, updater, scale: 2, settle: false);
          expect(tester.takeException(), isNull, reason: '$width: $state');
        }
      }
    });
  }
}
