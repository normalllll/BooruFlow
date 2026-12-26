import 'dart:io';

import 'package:booruflow/core/downloads/download_models.dart';
import 'package:booruflow/core/downloads/platform/desktop_media_saver.dart';
import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/features/booru/services/booru_service.dart';
import 'package:booruflow/features/downloads/services/booru_downloads.dart';
import 'package:booruflow/features/posts/models/post.dart';
import 'package:booruflow/src/rust/api/booru_engine.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:booruflow/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

import '../discovery/search_interaction_test.dart' show testSource;

class _Store implements SettingsServiceStore {
  final values = <String, dynamic>{};
  @override
  Map<String, dynamic> load() => Map.of(values);
  @override
  Future<void> write(String key, dynamic value) async => values[key] = value;
}

class _Service extends BooruService {
  _Service(this.engine) {
    useSourcesForTesting([testSource('yande'), testSource('konachan_com')]);
  }
  @override
  final BooruEngine engine;
}

Post _post(String sourceId, String postId, String url) => Post(
  BooruPost(
    sourceId: sourceId,
    postId: postId,
    postKey: '$sourceId:$postId',
    rating: ContentRating.general,
    tags: const [],
    media: [
      MediaVariant(
        kind: MediaVariantKind.original,
        url: url,
        mediaType: MediaType.png,
        extension_: 'png',
      ),
    ],
    flags: const PostFlags(
      hasChildren: false,
      isPending: false,
      isDeleted: false,
      isAiGenerated: false,
    ),
  ),
);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  // The post in hand lists its original, so preparing it reads no network.
  test(
    'original names from the real engine are the names saved on disk',
    () async {
      await RustLib.init();
      final root = await Directory.systemTemp.createTemp('original-names-');
      final engine = await BooruEngine.newInstance(
        config: BooruEngineConfig(
          appSupportDirectory: p.join(root.path, 'support'),
          fallbackMode: NetworkFallbackMode.off,
          dnsProvider: RouteProvider.uncensoredDns,
          userAgent: 'test',
          customSources: const [],
        ),
      );
      try {
        await SettingsService.initialize(store: _Store());
        SettingsService.downloadFilename = DownloadFilename.original;
        final downloads = BooruDownloads(service: _Service(engine));
        final target = SaveTarget.downloadsFolder(
          directory: root.path,
          subdirectory: 'fixture',
        );
        Future<String> save(Post post, List<int> bytes, {String? batch}) async {
          final job = await downloads.prepare(
            post,
            batchId: batch,
            saveTarget: target,
          );
          final temp = File(p.join(root.path, '${job.id.hashCode}.tmp'))
            ..writeAsBytesSync(bytes);
          final saved = await const DesktopMediaSaver().saveDownloadedFile(
            job: job,
            file: DownloadedFile(path: temp.path, bytesWritten: bytes.length),
          );
          return p.relative(saved.path, from: root.path);
        }

        final folder = p.join('BooruFlow', 'fixture');
        expect(
          await save(
            _post(
              'yande',
              '123456',
              'https://files.yande.re/image/0123abcd/yande.re%20123456%20hatsune_miku%20vocaloid.png',
            ),
            [1],
          ),
          p.join(folder, 'yande.re 123456 hatsune_miku vocaloid.png'),
        );
        expect(
          await save(
            _post(
              'konachan_com',
              '345678',
              'https://konachan.com/image/0123abcd/Konachan.com%20-%20345678%20aqua_eyes%20%E5%88%9D%E9%9F%B3.png',
            ),
            [2],
            batch: 'batch',
          ),
          p.join(folder, 'Konachan.com - 345678 aqua_eyes 初音.png'),
        );
        // Another post whose source names its file the same is not replaced.
        expect(
          await save(
            _post(
              'yande',
              '7',
              'https://files.yande.re/image/ffff/yande.re%20123456%20hatsune_miku%20vocaloid.png',
            ),
            [3],
          ),
          p.join(folder, 'yande.re 123456 hatsune_miku vocaloid (1).png'),
        );
        expect(
          File(
            p.join(
              root.path,
              folder,
              'yande.re 123456 hatsune_miku vocaloid.png',
            ),
          ).readAsBytesSync(),
          [1],
        );

        SettingsService.downloadFilename = DownloadFilename.postId;
        expect(
          await save(
            _post(
              'yande',
              '123456',
              'https://files.yande.re/image/0123abcd/yande.re%20123456%20hatsune_miku%20vocaloid.png',
            ),
            [4],
          ),
          p.join(folder, '123456.png'),
        );
      } finally {
        engine.dispose();
        await root.delete(recursive: true);
      }
    },
  );
}
