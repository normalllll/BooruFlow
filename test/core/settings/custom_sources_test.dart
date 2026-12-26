import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter_test/flutter_test.dart';

class _Store implements SettingsServiceStore {
  _Store(this.values);
  final Map<String, dynamic> values;
  @override
  Map<String, dynamic> load() => Map.of(values);
  @override
  Future<void> write(String key, dynamic value) async {
    if (value == null) {
      values.remove(key);
    } else {
      values[key] = value;
    }
  }
}

const _key = 'booruCustomSources';

const _mirror = CustomSource(
  id: 'custom-abc123',
  name: 'My mirror',
  address: 'https://mirror.example.org',
  protocol: BooruProtocol.danbooru,
  extraHosts: ['cdn.example.org'],
);

const _stored = {
  'id': 'custom-abc123',
  'name': 'My mirror',
  'address': 'https://mirror.example.org',
  'protocol': 'danbooru',
  'extraHosts': ['cdn.example.org'],
};

String _summary(CustomSource source) =>
    '${source.id}|${source.name}|${source.address}|${source.protocol.name}|'
    '${source.extraHosts.join(',')}';

void main() {
  test('starts without custom sources', () async {
    await SettingsService.initialize(store: _Store({}));
    expect(SettingsService.customSources, isEmpty);
  });

  test('keeps custom sources across restarts', () async {
    final store = _Store({});
    await SettingsService.initialize(store: store);
    SettingsService.customSources = [_mirror];
    await SettingsService.initialize(store: store);
    expect(SettingsService.customSources.map(_summary), [_summary(_mirror)]);
  });

  test('stores each source as plain values', () async {
    final store = _Store({});
    await SettingsService.initialize(store: store);
    SettingsService.customSources = [_mirror];
    expect(store.values[_key], [_stored]);
    SettingsService.customSources = const [];
    expect(SettingsService.customSources, isEmpty);
  });

  test('drops stored entries that are incomplete or unknown', () async {
    final store = _Store({
      _key: [
        _stored,
        'text',
        {'id': 'custom-bad000'},
        {..._stored, 'id': 'custom-bad001', 'protocol': 'unknown'},
        {..._stored, 'id': 'custom-bad002', 'extraHosts': 'cdn.example.org'},
        {
          ..._stored,
          'id': 'custom-good03',
          'extraHosts': ['cdn.example.org', 3],
        },
      ],
    });
    await SettingsService.initialize(store: store);
    expect(SettingsService.customSources.map((source) => source.id), [
      'custom-abc123',
      'custom-good03',
    ]);
    expect(SettingsService.customSources.last.extraHosts, ['cdn.example.org']);
  });

  test('ignores a stored value that is not a list', () async {
    final store = _Store({_key: 'https://mirror.example.org'});
    await SettingsService.initialize(store: store);
    expect(SettingsService.customSources, isEmpty);
    expect(store.values.containsKey(_key), isFalse);
  });
}
