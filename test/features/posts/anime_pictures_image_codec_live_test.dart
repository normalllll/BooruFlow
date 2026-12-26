import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:booruflow/src/rust/api/booru_download.dart';
import 'package:booruflow/src/rust/api/booru_engine.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:booruflow/src/rust/frb_generated.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  test(
    'Anime-Pictures post 928938 decodes with the Flutter image codec',
    () async {
      await RustLib.init();
      final support = await Directory.systemTemp.createTemp(
        'BooruFlow-anime-pictures-codec-',
      );
      addTearDown(() async {
        if (support.existsSync()) await support.delete(recursive: true);
      });

      final engine = await BooruEngine.newInstance(
        config: BooruEngineConfig(
          appSupportDirectory: support.path,
          fallbackMode: NetworkFallbackMode.persistedIpOverride,
          dnsProvider: RouteProvider.uncensoredDns,
          userAgent: 'BooruFlow/flutter-codec-test',
          customSources: const [],
        ),
      );
      await engine.initializeRouteCache();
      final post = await engine.getPost(
        sourceId: 'anime_pictures',
        postId: '928938',
      );
      final media = post.media.firstWhere(
        (media) => media.kind == MediaVariantKind.sample,
      );
      final request = await engine.prepareMediaUrl(
        sourceId: 'anime_pictures',
        postId: '928938',
        variant: MediaVariantKind.sample,
        url: media.url,
        allowDiskCache: true,
      );
      final bytes = BytesBuilder(copy: false);
      await for (final event in engine.streamMedia(request: request, cancel: MediaCancel())) {
        switch (event) {
          case MediaFetchEvent_Failed(:final error):
            throw error;
          case MediaFetchEvent_Chunk(bytes: final chunk):
            bytes.add(chunk);
        }
      }

      final encoded = bytes.takeBytes();
      expect(encoded, isNotEmpty);
      expect(encoded.take(8), <int>[137, 80, 78, 71, 13, 10, 26, 10]);
      final codec = await ui.instantiateImageCodec(encoded);
      addTearDown(codec.dispose);
      final frame = await codec.getNextFrame();
      addTearDown(frame.image.dispose);
      expect(frame.image.width, greaterThan(0));
      expect(frame.image.height, greaterThan(0));
    },
    skip: Platform.environment['BOORUFLOW_LIVE_TEST'] != '1',
  );
}
