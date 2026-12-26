import 'dart:math';

import 'package:booruflow/features/booru/booru_error_presentation.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:booruflow/src/rust/booru/error.dart';

const customSourceProtocols = [
  BooruProtocol.danbooru,
  BooruProtocol.gelbooruDapi,
  BooruProtocol.moebooru,
];

String newCustomSourceId([Random? random]) {
  const alphabet = 'abcdefghijklmnopqrstuvwxyz0123456789';
  final source = random ?? Random.secure();
  final tail = List.generate(
    10,
    (_) => alphabet[source.nextInt(alphabet.length)],
  ).join();
  return 'custom-$tail';
}

List<String> parseExtraHosts(String text) => text
    .split(RegExp(r'[\s,;]+'))
    .where((host) => host.isNotEmpty)
    .toSet()
    .toList(growable: false);

String formatExtraHosts(List<String> hosts) => hosts.join('\n');

String customProtocolLabel(BooruProtocol protocol) => switch (protocol) {
  BooruProtocol.danbooru => t.settings.customSources.protocols.danbooru,
  BooruProtocol.gelbooruDapi => t.settings.customSources.protocols.gelbooru,
  BooruProtocol.moebooru => t.settings.customSources.protocols.moebooru,
  _ => protocol.name,
};

String customSourceSubtitle(CustomSource source) {
  final host = Uri.tryParse(source.address)?.host ?? '';
  return [
    customProtocolLabel(source.protocol),
    if (host.isNotEmpty) host,
  ].join(' · ');
}

({bool passed, String message}) describeConnectionCheck(
  SourceConnectionCheck check,
) {
  if (!check.apiAvailable) {
    return (passed: false, message: _checkProblem(check.apiError));
  }
  if (!check.mediaAvailable && check.mediaError != null) {
    return (
      passed: false,
      message:
          '${t.settings.customSources.mediaFailed} '
          '${_checkProblem(check.mediaError)}',
    );
  }
  return (passed: true, message: t.settings.customSources.connected);
}

String _checkProblem(BooruError? error) =>
    error?.userMessageKey == 'booru.error.routeUnavailable'
    ? t.settings.customSources.routeHint
    : describeBooruError(error, includeDiagnostics: false);
