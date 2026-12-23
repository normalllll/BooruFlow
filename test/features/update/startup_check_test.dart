import 'dart:async';

import 'package:booruflow/app/app_router.dart';
import 'package:booruflow/app/booru_flow_app.dart';
import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/features/booru/booru_logic.dart';
import 'package:booruflow/features/booru/services/booru_service.dart';
import 'package:booruflow/features/browse/collection_logic.dart';
import 'package:booruflow/features/downloads/logic.dart';
import 'package:booruflow/features/downloads/models/booru_download_item.dart';
import 'package:booruflow/features/shell/app_shell.dart';
import 'package:booruflow/features/update/app_updates.dart';
import 'package:booruflow/features/update/logic.dart';
import 'package:booruflow/features/update/update_section.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:flutter_release_updater/testing.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:frost_ui/frost_ui.dart';

import '../discovery/search_interaction_test.dart' show testSource;

class _Store implements SettingsServiceStore {
  @override
  Map<String, dynamic> load() => {};
  @override
  Future<void> write(String key, dynamic value) async {}
}

class _NoDownloads extends DownloadItems {
  @override
  List<BooruDownloadItem> build() => const [];
}

void main() {
  const window = MethodChannel('frost_window');
  setUp(() async {
    await SettingsService.initialize(store: _Store());
    LocaleSettings.setLocaleSync(AppLocale.en);
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(
          window,
          (call) async => call.method == 'getState'
              ? {'revision': 0, 'active': true}
              : null,
        );
    AppRouter.router.go('/');
  });
  tearDown(
    () => TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(window, null),
  );

  Future<void> settle(WidgetTester tester) async {
    for (var i = 0; i < 12; i++) {
      await tester.pump(const Duration(milliseconds: 100));
    }
  }

  Future<void> start(WidgetTester tester, AppUpdater updater) async {
    tester.view.physicalSize = const Size(1280, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    addTearDown(() => tester.pumpWidget(const SizedBox()));
    await tester.pumpWidget(
      TranslationProvider(
        child: ProviderScope(
          overrides: [
            appUpdaterProvider.overrideWithValue(updater),
            booruServiceProvider.overrideWithValue(
              BooruService()..useSourcesForTesting([testSource('danbooru')]),
            ),
            downloadItemsProvider.overrideWith(_NoDownloads.new),
            collectionLoaderProvider.overrideWithValue(
              (_, _) async => const PostPage(items: [], exhausted: true),
            ),
          ],
          child: BooruFlowApp(
            windowController: FrostWindowController(
              minimumSize: const Size(320, 480),
            ),
          ),
        ),
      ),
    );
    await settle(tester);
  }

  final failures = <String, AppUpdater>{
    'without a network': AppUpdater(
      findSupport: () async => const UpdatedByHand(),
      checkForUpdate: () async => throw StateError('offline'),
    ),
    'without the plugin': AppUpdater(
      findSupport: () => throw MissingPluginException(),
      checkForUpdate: () => throw MissingPluginException(),
    ),
    'with a failing library': selfUpdater(
      FakeInstaller()..checkError = StateError('library'),
    ),
    'with an unverifiable release': selfUpdater(
      FakeInstaller()..checkError = const UntrustedUpdateException('digest'),
    ),
  };
  failures.forEach((name, updater) {
    testWidgets('the app opens quietly $name', (tester) async {
      await start(tester, updater);
      expect(find.byType(AppShell), findsOneWidget);
      expect(updater.value, isA<UpdateNotChecked>());
      expect(find.text(t.update.checkUpdateFailed), findsNothing);
      expect(find.text(t.about.title), findsNothing);
    });
  });

  testWidgets('the app opens while the check has no answer', (tester) async {
    final updater = AppUpdater(
      findSupport: () async => const UpdatedByHand(),
      checkForUpdate: () => Completer<AppUpdateInfo?>().future,
    );
    await start(tester, updater);
    expect(find.byType(AppShell), findsOneWidget);
    expect(updater.value, isA<UpdateChecking>());
  });

  testWidgets('a new version is announced, not downloaded, and leads to About; '
      'a download that ends elsewhere is announced', (tester) async {
    final package = FakePackage();
    await start(tester, selfUpdater(FakeInstaller(package: package)));
    expect(
      find.text(t.update.newVersionFound(version: '9.9.9')),
      findsOneWidget,
    );
    expect(package.downloads, isEmpty);
    await tester.tap(find.text(t.about.title));
    await settle(tester);
    expect(find.byType(UpdateSection), findsOneWidget);

    await tester.tap(find.text(t.about.downloadUpdate));
    await settle(tester);
    AppRouter.router.go('/');
    await settle(tester);
    package.downloads.single.completer.complete();
    await settle(tester);
    expect(find.text(t.update.ready(version: '9.9.9')), findsOneWidget);
    expect(package.installs, 0);
  });

  testWidgets('a copy updated by hand learns of a new version too', (
    tester,
  ) async {
    await start(
      tester,
      AppUpdater(
        findSupport: () async => const UpdatedByHand(),
        checkForUpdate: () async => newRelease,
      ),
    );
    expect(
      find.text(t.update.newVersionFound(version: '9.9.9')),
      findsOneWidget,
    );
  });

  test('a check on request joins the one of the startup', () async {
    final answer = Completer<AppUpdateInfo?>();
    var checks = 0;
    final updater = AppUpdater(
      findSupport: () async => const UpdatedByHand(),
      checkForUpdate: () {
        checks++;
        return answer.future;
      },
    );
    final startup = updater.checkQuietly();
    final asked = updater.checkNow();
    answer.completeError(StateError('offline'));
    expect(await asked, isA<UpdateFailed>());
    await startup;
    expect(checks, 1);
    expect(updater.value, isA<UpdateNotChecked>());
  });
}
