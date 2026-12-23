import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/features/update/app_updates.dart';
import 'package:booruflow/src/rust/frb_generated.dart';
import 'package:flutter_release_updater/flutter_release_updater.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';

const _hash =
    'abababababababababababababababababababababababababababababababab';

class _Settings implements SettingsServiceStore {
  @override
  Map<String, dynamic> load() => {'booruProxyUrl': 'http://127.0.0.1:7890'};

  @override
  Future<void> write(String key, dynamic value) async {}
}

/// The Rust library, with its answers decided by a test.
class _Native implements RustLibApi {
  late StreamController<String> events;
  Object? answer;
  final requests = <({String method, Map<String, Object?> arguments})>[];

  void _record(String request) {
    final json = jsonDecode(request) as Map<String, Object?>;
    requests.add((
      method: json['method']! as String,
      arguments: json['arguments']! as Map<String, Object?>,
    ));
  }

  void send(Map<String, Object?> event) =>
      events.add(jsonEncode({'protocol': 1, 'value': event}));

  @override
  Future<String> crateApiUpdateCallUpdater({required String request}) async {
    _record(request);
    return jsonEncode({'protocol': 1, 'value': answer});
  }

  @override
  Stream<String> crateApiUpdateRunUpdater({required String request}) {
    _record(request);
    return events.stream;
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

AppUpdateInfo _releaseWith(String name) => AppUpdateInfo(
  version: '1.2.3',
  buildNumber: 45,
  releaseUrl: 'https://example.test/release',
  assets: [
    AppReleaseAsset(
      name: name,
      downloadUrl: '$projectUrl/releases/download/v1.2.3%2B45/$name',
      size: 100,
      digest: 'sha256:$_hash',
    ),
  ],
);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const app = VelopackApp(packageId: 'booruflow', channel: 'win-x64');
  final native = _Native();
  final container = ProviderContainer();
  final appReleases = container.read(appReleasesProvider);

  setUpAll(() async {
    RustLib.initMock(api: native);
    await SettingsService.initialize(store: _Settings());
  });

  setUp(() {
    native
      ..events = StreamController()
      ..answer = null
      ..requests.clear();
  });

  test('downloads and their cancellation reach the library, with the proxy of the app', () async {
    final package = (await VelopackInstaller(
      appReleases,
      app,
    ).packageOf(_releaseWith('windows-x64-update.nupkg')))!;
    final progress = <int>[];
    final download = package.download(
      onProgress: (step) => progress.add(step.received),
    );
    final done = download.done;
    native
      ..send({'started': 7})
      ..send({'received': 40, 'reconnecting': false});
    await pumpEventQueue();
    expect(progress, [40]);
    final (:method, :arguments) = native.requests.single;
    expect(method, 'downloadVelopack');
    expect(arguments['app'], {'packageId': 'booruflow', 'channel': 'win-x64'});
    expect(arguments['source'], {
      'url':
          '$projectUrl/releases/download/v1.2.3%2B45/windows-x64-update.nupkg',
      'userAgent': 'io.github.normalllll.booruflow',
      'proxyUrl': 'http://127.0.0.1:7890',
    });
    expect(
      arguments['cacheDirectory'],
      endsWith('io.github.normalllll.booruflow-update'),
    );

    final cancelled = download.cancel();
    await pumpEventQueue();
    expect(native.requests.last.method, 'cancel');
    expect(native.requests.last.arguments, {'download': 7});
    await native.events.close();
    await cancelled;
    await done;
  });

  test('requests are answered by the library', () async {
    final installer = VelopackInstaller(appReleases, app);
    for (final installed in [false, true]) {
      native.answer = installed;
      expect(await installer.isInstalled(), installed);
    }
  });

  test('a build without a channel never replaces itself', () async {
    expect(appReleases.channel, isEmpty);
    expect(await findUpdateSupport(appReleases), isA<UpdatedByHand>());
    expect(native.requests, isEmpty);
  });

  test('the rules describe this app', () async {
    final rules = await appReleases.rules;
    expect(rules.repository, projectUrl);
    expect(appReleases.latestUrl(rules), latestReleaseUrl);
    expect(
      File('android/app/build.gradle.kts').readAsStringSync(),
      contains('applicationId = "${rules.applicationId}"'),
    );
  });

  test('release builds have the channels of the rules', () async {
    final rules = await appReleases.rules;
    final builds = RegExp('BOORUFLOW_UPDATE_CHANNEL=([a-z0-9-]+)')
        .allMatches(File('.github/workflows/main.yml').readAsStringSync());
    expect(
      {for (final build in builds) build[1]},
      {rules.android!.channel, rules.velopack!.channel},
    );
  });
}
