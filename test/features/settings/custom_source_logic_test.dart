import 'dart:math';

import 'package:booruflow/features/settings/custom_source_logic.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:booruflow/src/rust/booru/error.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  setUp(() => LocaleSettings.setLocaleSync(AppLocale.en));

  test('new ids have the shape the engine accepts', () {
    final random = Random(7);
    final ids = {for (var i = 0; i < 50; i++) newCustomSourceId(random)};
    expect(ids, hasLength(50));
    for (final id in ids) {
      expect(id, matches(RegExp(r'^custom-[a-z0-9]{10}$')));
    }
  });

  test('ids need no seed', () {
    expect(newCustomSourceId(), matches(RegExp(r'^custom-[a-z0-9]{10}$')));
  });

  test('extra hosts split on whitespace, commas and semicolons', () {
    expect(
      parseExtraHosts(
        'cdn.example.org\n img.example.org, static.example.org;cdn.example.org',
      ),
      ['cdn.example.org', 'img.example.org', 'static.example.org'],
    );
    expect(parseExtraHosts('  \n , ; '), isEmpty);
  });

  test('extra hosts survive formatting and parsing', () {
    const hosts = ['cdn.example.org', 'img.example.org'];
    expect(parseExtraHosts(formatExtraHosts(hosts)), hosts);
    expect(formatExtraHosts(const []), isEmpty);
  });

  test('protocols carry the name of the site software', () {
    expect(customProtocolLabel(BooruProtocol.danbooru), 'Danbooru');
    expect(customProtocolLabel(BooruProtocol.gelbooruDapi), 'Gelbooru');
    expect(customProtocolLabel(BooruProtocol.moebooru), 'Moebooru');
    expect(customSourceProtocols, [
      BooruProtocol.danbooru,
      BooruProtocol.gelbooruDapi,
      BooruProtocol.moebooru,
    ]);
  });

  test('a subtitle shows the protocol and the host', () {
    const source = CustomSource(
      id: 'custom-abc123',
      name: 'My mirror',
      address: 'https://mirror.example.org',
      protocol: BooruProtocol.moebooru,
      extraHosts: [],
    );
    expect(customSourceSubtitle(source), 'Moebooru · mirror.example.org');
    const broken = CustomSource(
      id: 'custom-abc123',
      name: 'My mirror',
      address: 'https://',
      protocol: BooruProtocol.danbooru,
      extraHosts: [],
    );
    expect(customSourceSubtitle(broken), 'Danbooru');
  });

  group('connection checks', () {
    BooruError error(String key) => BooruError(
      code: BooruErrorCode.network,
      userMessageKey: key,
      diagnosticId: 'test',
    );
    SourceConnectionCheck check({
      bool api = true,
      bool media = true,
      BooruError? apiError,
      BooruError? mediaError,
    }) => SourceConnectionCheck(
      sourceId: 'custom-abc123',
      apiAvailable: api,
      mediaAvailable: media,
      apiError: apiError,
      mediaError: mediaError,
    );

    test('pass when the site and its images both answer', () {
      final result = describeConnectionCheck(check());
      expect(result.passed, isTrue);
      expect(result.message, t.settings.customSources.connected);
    });

    test('pass when no image was available to try', () {
      final result = describeConnectionCheck(check(media: false));
      expect(result.passed, isTrue);
    });

    test('fail when the images cannot be loaded', () {
      final result = describeConnectionCheck(
        check(media: false, mediaError: error('booru.error.network')),
      );
      expect(result.passed, isFalse);
      expect(result.message, startsWith(t.settings.customSources.mediaFailed));
    });

    test('fail when the site does not answer', () {
      final result = describeConnectionCheck(
        check(api: false, media: false, apiError: error('booru.error.network')),
      );
      expect(result.passed, isFalse);
      expect(result.message, isNot(t.settings.customSources.connected));
    });

    test('ask to save the source and refresh routes for a new host', () {
      final result = describeConnectionCheck(
        check(
          api: false,
          media: false,
          apiError: error('booru.error.routeUnavailable'),
        ),
      );
      expect(result.passed, isFalse);
      expect(result.message, t.settings.customSources.routeHint);
    });
  });
}
