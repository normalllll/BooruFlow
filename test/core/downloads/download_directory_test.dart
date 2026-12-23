import 'dart:io';

import 'package:booruflow/core/downloads/download_file_system.dart';
import 'package:booruflow/core/settings/settings_service.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;
// path_provider already owns this interface in the dependency graph.
// ignore: depend_on_referenced_packages
import 'package:path_provider_platform_interface/path_provider_platform_interface.dart';

class _Store implements SettingsServiceStore {
  @override
  Map<String, dynamic> load() => {};
  @override
  Future<void> write(String key, dynamic value) async {}
}

class _NoDownloadsFolder extends PathProviderPlatform {
  @override
  Future<String?> getDownloadsPath() async => null;
  @override
  Future<String?> getApplicationSupportPath() async =>
      p.join(Directory.systemTemp.path, 'support');
}

void main() {
  test('downloads never default to the working directory', () async {
    await SettingsService.initialize(store: _Store());
    PathProviderPlatform.instance = _NoDownloadsFolder();
    final directory = await resolveDesktopDownloadDirectory();
    expect(p.isWithin(Directory.current.path, directory), isFalse);
    expect(p.isAbsolute(directory), isTrue);
  });

  group('the program folder', () {
    late Directory temp;
    setUp(
      () => temp = Directory(
        Directory.systemTemp
            .createTempSync('booruflow program ')
            .resolveSymbolicLinksSync(),
      ),
    );
    tearDown(() => temp.deleteSync(recursive: true));

    String at(String path) => p.joinAll([temp.path, ...path.split('/')]);
    Directory folder(String path) =>
        Directory(at(path))..createSync(recursive: true);

    /// A copy that Velopack updates, in [root].
    String velopack(String root) {
      folder('$root/current');
      File(at('$root/Update.exe')).createSync();
      return (File(at('$root/current/booruflow.exe'))..createSync()).path;
    }

    void junction(String link, String target) {
      final result = Process.runSync('cmd', [
        '/c',
        'mklink',
        '/J',
        at(link),
        at(target),
      ]);
      expect(result.exitCode, 0, reason: '${result.stderr}');
    }

    /// A drive letter that this computer does not use, such as `Z:`.
    String missingDrive() => [
      for (var letter = 0x5A; letter >= 0x41; letter--)
        '${String.fromCharCode(letter)}:',
    ].firstWhere((drive) => !Directory('$drive\\').existsSync());

    test('of a plain copy is its own', () async {
      final executable = at('Apps/BooruFlow/booruflow.exe');
      Future<bool> inside(String path) =>
          isInProgramFolder(at(path), executable: executable);
      // Nothing exists yet, then all of it.
      for (final create in [false, true]) {
        if (create) {
          folder('Apps/BooruFlow/pictures');
          File(executable).createSync();
        }
        expect(await inside('Apps/BooruFlow'), isTrue);
        expect(await inside('apps/BOORUFLOW/Pictures'), isTrue);
        expect(await inside('Apps/BooruFlow/new/deeper'), isTrue);
        expect(await inside('Apps'), isFalse);
        expect(await inside('Apps/BooruFlow pictures'), isFalse);
      }
    });

    test('of an installation is all of it', () async {
      final executable = velopack('BooruFlow');
      Future<bool> inside(String path) =>
          isInProgramFolder(at(path), executable: executable);
      expect(await inside('BooruFlow'), isTrue);
      expect(await inside('BooruFlow/pictures'), isTrue);
      expect(await inside('BooruFlow/current/pictures'), isTrue);
      expect(await inside('pictures'), isFalse);
      // The same name without the updater beside it is a plain copy.
      File(at('BooruFlow/Update.exe')).deleteSync();
      expect(await inside('BooruFlow/pictures'), isFalse);
      expect(await inside('BooruFlow/current'), isTrue);
    });

    test('is recognized through junctions on either side', () async {
      final executable = velopack('BooruFlow');
      folder('pictures');
      junction('link', 'BooruFlow');
      junction('BooruFlow/outside', 'pictures');
      Future<bool> inside(String path, [String? from]) =>
          isInProgramFolder(at(path), executable: from ?? executable);
      expect(await inside('link'), isTrue);
      expect(await inside('link/not yet/there'), isTrue);
      expect(await inside('BooruFlow', at('link/current/booruflow.exe')), true);
      expect(await inside('pictures', at('link/current/booruflow.exe')), false);
      // The link itself goes with the program.
      expect(await inside('BooruFlow/outside'), isTrue);
      expect(await inside('pictures'), isFalse);
    });

    test('is compared as text where nothing resolves', () async {
      final executable = velopack('BooruFlow');
      final drive = missingDrive();
      folder('gone');
      junction('dangling', 'gone');
      Directory(at('gone')).deleteSync();
      Future<bool> inside(String path) =>
          isInProgramFolder(path, executable: executable);
      expect(await inside(at('dangling/pictures')), isFalse);
      expect(await inside('$drive\\pictures'), isFalse);
      expect(await inside('${at('BooruFlow')}\\a\u0000b'), isTrue);
      expect(await inside(''), isA<bool>());
      expect(
        await isInProgramFolder(
          '\\\\?\\$drive\\apps\\pictures',
          executable: '${drive.toLowerCase()}\\Apps\\booruflow.exe',
        ),
        isTrue,
      );
    });

    test('is recognized with the prefix for long paths', () async {
      final executable = velopack('BooruFlow');
      const prefix = r'\\?\';
      expect(
        await isInProgramFolder(
          '$prefix${at('BooruFlow/pictures')}',
          executable: executable,
        ),
        isTrue,
      );
      expect(
        await isInProgramFolder(
          at('BooruFlow/pictures'),
          executable: '$prefix$executable',
        ),
        isTrue,
      );
      expect(
        await isInProgramFolder(
          r'\\?\UNC\server\apps\BooruFlow\pictures',
          executable: r'\\server\apps\BooruFlow\booruflow.exe',
        ),
        isTrue,
      );
    });

    test('is never a whole drive', () async {
      for (final executable in [
        '${missingDrive()}\\booruflow.exe',
        r'\\server\apps\booruflow.exe',
      ]) {
        final root = p.rootPrefix(executable);
        for (final path in [root, p.join(root, 'pictures')]) {
          expect(
            await isInProgramFolder(path, executable: executable),
            isFalse,
            reason: path,
          );
        }
      }
    });
  }, skip: Platform.isWindows ? false : 'Windows paths');

  test('the program folder is like any other outside Windows', () async {
    final folder = Directory.systemTemp.path;
    expect(
      await isInProgramFolder(
        p.join(folder, 'pictures'),
        executable: p.join(folder, 'booruflow'),
        isWindows: false,
      ),
      isFalse,
    );
  });
}
