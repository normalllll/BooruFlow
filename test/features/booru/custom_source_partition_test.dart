import 'package:booruflow/features/booru/services/custom_source_partition.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:booruflow/src/rust/booru/error.dart';
import 'package:flutter_test/flutter_test.dart';

CustomSource _source(String id, String address) => CustomSource(
  id: id,
  name: id,
  address: address,
  protocol: BooruProtocol.danbooru,
  extraHosts: const [],
);

BooruError _rejection(String key) => BooruError(
  code: BooruErrorCode.invalidRequest,
  userMessageKey: key,
  diagnosticId: 'test',
);

void main() {
  test('an invalid entry does not hide the valid ones', () async {
    final seen = <List<String>>[];
    final result = await partitionCustomSources(
      [
        _source('custom-aaaaaa', 'https://one.example.org'),
        _source('custom-bad001', 'http://two.example.org'),
        _source('custom-cccccc', 'https://three.example.org'),
      ],
      (source, others) async {
        seen.add([for (final other in others) other.id]);
        if (source.address.startsWith('http://')) {
          throw _rejection('booru.error.customSourceAddress');
        }
      },
    );
    expect(result.valid.map((source) => source.id), [
      'custom-aaaaaa',
      'custom-cccccc',
    ]);
    expect(result.invalid.map((entry) => entry.source.id), ['custom-bad001']);
    expect(
      result.invalid.single.error.userMessageKey,
      'booru.error.customSourceAddress',
    );
    expect(seen, [
      <String>[],
      ['custom-aaaaaa'],
      ['custom-aaaaaa'],
    ]);
  });

  test('only entries that were accepted count against a new one', () async {
    final result = await partitionCustomSources(
      [
        _source('custom-aaaaaa', 'https://one.example.org'),
        _source('custom-bbbbbb', 'https://one.example.org'),
        _source('custom-cccccc', 'https://two.example.org'),
      ],
      (source, others) async {
        if (others.any((other) => other.address == source.address)) {
          throw _rejection('booru.error.duplicateSource');
        }
      },
    );
    expect(result.valid.map((source) => source.id), [
      'custom-aaaaaa',
      'custom-cccccc',
    ]);
    expect(result.invalid.map((entry) => entry.source.id), ['custom-bbbbbb']);
  });

  test('nothing stored gives nothing to disable', () async {
    final result = await partitionCustomSources(
      const [],
      (source, others) async => throw StateError('unreachable'),
    );
    expect(result.valid, isEmpty);
    expect(result.invalid, isEmpty);
  });

  test('a failure that is not a rejection still surfaces', () {
    expect(
      partitionCustomSources([
        _source('custom-aaaaaa', 'https://one.example.org'),
      ], (source, others) async => throw StateError('bridge down')),
      throwsStateError,
    );
  });

  test('custom ids are recognised by their prefix', () {
    expect(isCustomSourceId('custom-abc123'), isTrue);
    expect(isCustomSourceId('yande'), isFalse);
    expect(isCustomSourceId('gelbooru'), isFalse);
  });
}
