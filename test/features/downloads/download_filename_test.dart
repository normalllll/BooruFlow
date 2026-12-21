import 'package:booruflow/core/downloads/download_models.dart';
import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/features/booru/services/booru_service.dart';
import 'package:booruflow/features/downloads/services/booru_downloads.dart';
import 'package:booruflow/src/rust/api/booru_download.dart';
import 'package:booruflow/src/rust/api/booru_engine.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter_test/flutter_test.dart';

import '../discovery/search_interaction_test.dart' show testSource;
import '../posts/media_type_presentation_test.dart' show mediaPost, variant;

class _Store implements SettingsServiceStore {
  final values = <String, dynamic>{};
  @override
  Map<String, dynamic> load() => Map.of(values);
  @override
  Future<void> write(String key, dynamic value) async {
    values[key] = value;
  }
}

class _Engine implements BooruEngine {
  String extension = 'png';
  String? original = 'yande.re 1 tag_a tag_b';
  @override
  Future<PreparedDownload> preparePostDownload({
    required BooruPost post,
    required MediaVariantKind variant,
  }) async => PreparedDownload(
    sourceId: post.sourceId,
    postId: post.postId,
    variant: variant,
    url: 'https://files.yande.re/image/a/original.$extension',
    headers: const [],
    allowedMediaKinds: const [],
    filename: '${post.postId}.$extension',
    originalFilename: switch (original) {
      final name? => '$name.$extension',
      null => null,
    },
  );
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Service extends BooruService {
  _Service(this.value) {
    useSourcesForTesting([testSource('danbooru')]);
  }
  final BooruEngine value;
  @override
  BooruEngine get engine => value;
}

void main() {
  late _Store store;
  late _Engine engine;
  late BooruDownloads downloads;
  final post = mediaPost([variant(MediaVariantKind.original, 'png')]);

  setUp(() async {
    store = _Store();
    await SettingsService.initialize(store: store);
    engine = _Engine();
    downloads = BooruDownloads(service: _Service(engine));
  });

  test('files are named after the post ID by default', () async {
    expect(SettingsService.downloadFilename, DownloadFilename.postId);
    expect((await downloads.prepare(post)).filename, '${post.id}.png');
  });

  test(
    'single and batch downloads keep the original name once chosen',
    () async {
      SettingsService.downloadFilename = DownloadFilename.original;
      await SettingsService.initialize(store: store);
      expect(SettingsService.downloadFilename, DownloadFilename.original);

      final single = await downloads.prepare(post);
      final batch = await downloads.prepare(
        post,
        batchId: 'batch',
        saveTarget: const SaveTarget.downloadsFolder(),
      );
      expect(single.filename, 'yande.re 1 tag_a tag_b.png');
      expect(batch.filename, single.filename);

      // A queued job keeps its name when the setting changes.
      SettingsService.downloadFilename = DownloadFilename.postId;
      expect(single.filename, 'yande.re 1 tag_a tag_b.png');
      expect((await downloads.prepare(post)).filename, '${post.id}.png');
    },
  );

  test('a URL without a usable name falls back to the post ID', () async {
    SettingsService.downloadFilename = DownloadFilename.original;
    engine.original = null;
    expect((await downloads.prepare(post)).filename, '${post.id}.png');
  });

  test('an Ugoira converted to WebP keeps its original name', () async {
    SettingsService.downloadFilename = DownloadFilename.original;
    engine.extension = 'zip';
    final job = await downloads.prepare(post);
    expect(job.filename, 'yande.re 1 tag_a tag_b.webp');
    expect(job.ugoiraExport, UgoiraExport.losslessWebp);
  });

  test('an unknown stored value reads as the default', () async {
    await store.write('downloadFilename', 'tags');
    await SettingsService.initialize(store: store);
    expect(SettingsService.downloadFilename, DownloadFilename.postId);
  });
}
