import 'package:booruflow/features/booru/booru_error_presentation.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/src/rust/booru/error.dart';
import 'package:flutter_test/flutter_test.dart';

BooruError _error(String key) => BooruError(
  code: BooruErrorCode.invalidRequest,
  userMessageKey: key,
  diagnosticId: 'test',
);

String _message(String key) =>
    describeBooruError(_error(key), includeDiagnostics: false);

void main() {
  setUp(() => LocaleSettings.setLocaleSync(AppLocale.en));

  test('each custom source rule has its own message', () {
    expect(_message('booru.error.customSourceId'), t.booruError.customSourceId);
    expect(
      _message('booru.error.customSourceName'),
      t.booruError.customSourceName,
    );
    expect(
      _message('booru.error.customSourceAddress'),
      t.booruError.customSourceAddress,
    );
    expect(
      _message('booru.error.customSourceHost'),
      t.booruError.customSourceHost,
    );
    expect(
      _message('booru.error.customSourceProtocol'),
      t.booruError.customSourceProtocol,
    );
    expect(
      _message('booru.error.customSourceLimit'),
      t.booruError.customSourceLimit,
    );
    expect(
      _message('booru.error.customSourceBuiltin'),
      t.booruError.customSourceBuiltin,
    );
  });

  test('a clash with another custom source reads as one', () {
    expect(
      _message('booru.error.duplicateSource'),
      t.booruError.customSourceDuplicate,
    );
  });

  test('an unknown custom source key falls back to the generic message', () {
    expect(
      _message('booru.error.customSourceMystery'),
      t.booruError.invalidRequest,
    );
  });

  test('every language words the rules differently from the fallback', () {
    for (final locale in AppLocale.values) {
      LocaleSettings.setLocaleSync(locale);
      for (final key in [
        'booru.error.customSourceAddress',
        'booru.error.customSourceBuiltin',
        'booru.error.duplicateSource',
      ]) {
        expect(_message(key), isNot(t.booruError.invalidRequest), reason: key);
      }
    }
  });

  test('a rejected media host is named in the message', () {
    final error = BooruError(
      code: BooruErrorCode.invalidResponse,
      userMessageKey: 'booru.error.mediaHostNotAllowed',
      diagnosticId: 'test',
      details: 'cdn.example.org',
    );
    final message = describeBooruError(error, includeDiagnostics: false);
    expect(message, contains('cdn.example.org'));
    expect(message, isNot(t.booruError.invalidResponse));
  });
}
