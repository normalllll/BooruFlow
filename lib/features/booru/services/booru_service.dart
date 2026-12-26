import 'dart:async';

import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/features/booru/services/auth_storage.dart';
import 'package:booruflow/features/booru/services/custom_source_partition.dart';
import 'package:booruflow/src/rust/api/booru_auth.dart';
import 'package:booruflow/src/rust/api/booru_engine.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter/foundation.dart';
import 'package:hive_ce/hive.dart';
import 'package:path_provider/path_provider.dart';

class BooruService {
  BooruService();

  static final instance = BooruService();
  static const _credentialBoxName = 'booru_credentials';

  String _selectedSourceId = 'yande';
  String get selectedSourceId => _selectedSourceId;
  int _revision = 0;
  int get revision => _revision;
  final _changes = StreamController<void>.broadcast(sync: true);
  Stream<void> get changes => _changes.stream;
  void notifyChanged() {
    _revision++;
    _changes.add(null);
  }

  final _webChallengeRevisions = <String, String>{};
  late BooruEngine _engine;
  late List<BooruSource> _sources;
  late Box<dynamic> _credentials;
  late String _supportDirectory;
  late String _version;

  BooruEngine get engine => _engine;
  List<BooruSource> get sources => List.unmodifiable(_sources);
  List<CustomSource> _validCustomSources = const [];
  List<InvalidCustomSource> _invalidCustomSources = const [];
  List<CustomSource> get validCustomSources => _validCustomSources;
  List<InvalidCustomSource> get invalidCustomSources => _invalidCustomSources;
  @visibleForTesting
  void useSourcesForTesting(List<BooruSource> sources) {
    _sources = List.unmodifiable(sources);
    _selectedSourceId = sources.first.sourceId;
  }

  BooruSource get currentSource => sourceById(_selectedSourceId);
  String cacheRevision(String sourceId) {
    final stored = _storedRevision('$sourceId:revision', 'anonymous');
    final browser = _webChallengeRevisions[sourceId];
    return switch (browser) {
      null => stored,
      _ => '$stored:$browser',
    };
  }

  String get networkCacheRevision =>
      _storedRevision('networkRevision', 'initial');

  String _storedRevision(String key, String fallback) {
    final value = _credentials.get(key);
    if (value is String && value.isNotEmpty) return value;
    if (value != null) unawaited(_credentials.delete(key));
    return fallback;
  }

  BooruSource sourceById(String sourceId) =>
      _sources.firstWhere((source) => source.sourceId == sourceId);

  Future<void> initialize(String version) async {
    _version = version;
    _supportDirectory = (await getApplicationSupportDirectory()).path;
    _credentials = await Hive.openBox<dynamic>(_credentialBoxName);
    _selectedSourceId = SettingsService.defaultSourceId;
    await _createEngine();
  }

  Future<void> reconfigureNetwork() async {
    await _createEngine();
    await _credentials.put(
      'networkRevision',
      DateTime.now().microsecondsSinceEpoch.toString(),
    );
    notifyChanged();
  }

  Future<RouteCacheState> refreshNetworkRoutes() async {
    final state = await _engine.refreshRouteCache();
    await _credentials.put(
      'networkRevision',
      DateTime.now().microsecondsSinceEpoch.toString(),
    );
    notifyChanged();
    return state;
  }

  void selectSource(String sourceId) {
    if (!_sources.any((source) => source.sourceId == sourceId)) return;
    if (_selectedSourceId == sourceId) return;
    _selectedSourceId = sourceId;
    _changes.add(null);
  }

  Future<BooruEngine> _newEngine(List<CustomSource> customSources) =>
      BooruEngine.newInstance(
        config: BooruEngineConfig(
          appSupportDirectory: _supportDirectory,
          proxyUrl: SettingsService.proxyUrl,
          fallbackMode: SettingsService.networkFallbackMode,
          dnsProvider: SettingsService.dnsProvider,
          userAgent: 'BooruFlow/$_version',
          customSources: customSources,
        ),
      );

  Future<void> saveCustomSource(CustomSource source) {
    final sources = [...SettingsService.customSources];
    final index = sources.indexWhere((known) => known.id == source.id);
    if (index < 0) {
      sources.add(source);
    } else {
      sources[index] = source;
    }
    return _applyCustomSources(sources);
  }

  Future<void> removeCustomSource(String sourceId) => _applyCustomSources([
    for (final source in SettingsService.customSources)
      if (source.id != sourceId) source,
  ]);

  Future<void> _applyCustomSources(List<CustomSource> sources) async {
    SettingsService.customSources = sources;
    await reconfigureNetwork();
  }

  Future<void> _createEngine() async {
    final partition = await partitionCustomSources(
      SettingsService.customSources,
      (source, others) => validateCustomSource(source: source, others: others),
    );
    _validCustomSources = partition.valid;
    _invalidCustomSources = partition.invalid;
    _engine = await _newEngine(partition.valid);
    _sources = await _engine.listSources();
    if (!_sources.any((source) => source.sourceId == _selectedSourceId)) {
      selectSource(_sources.first.sourceId);
    }
    await _restoreCredentials();
    // Load persisted routes only. DNS refresh is an explicit, visible action.
    await _engine.initializeRouteCache();
    final restored = await _engine.restoreWebChallenges();
    if (restored.isNotEmpty) {
      await recordWebChallengeChanges(
        restored.map((state) => state.sourceId).toList(),
      );
    }
  }

  Future<void> recordWebChallengeChanges(List<String> sourceIds) async {
    final stamp = DateTime.now().microsecondsSinceEpoch.toString();
    for (final sourceId in sourceIds) {
      _webChallengeRevisions[sourceId] = stamp;
      try {
        await _credentials.put('$sourceId:revision', stamp);
      } catch (_) {
        /* Cache bookkeeping cannot undo a committed Rust session. */
      }
    }
    notifyChanged();
  }

  AuthState authState(String sourceId) => _engine.authState(sourceId: sourceId);

  AuthSchema authSchema(String sourceId) =>
      _engine.authSchema(sourceId: sourceId);

  Future<AuthState> saveCredentials(
    String sourceId,
    SourceCredentials value,
  ) async {
    await _credentials.put(sourceId, encodeStoredCredentials(value));
    final state = await _engine.setCredentials(
      sourceId: sourceId,
      credentials: value,
    );
    await _credentials.put(
      '$sourceId:revision',
      DateTime.now().microsecondsSinceEpoch.toString(),
    );
    notifyChanged();
    return state;
  }

  Future<AuthState> saveWebSession(
    String sourceId, {
    required String cookieHeader,
    required String userAgent,
  }) async {
    final cookies = _parseCookieHeader(cookieHeader);
    await _credentials.put(sourceId, <String, Object?>{
      'cookieHeader': cookieHeader,
      'userAgent': userAgent,
    });
    final state = await _engine.setWebSession(
      sourceId: sourceId,
      cookies: cookies,
      userAgent: userAgent,
    );
    await _credentials.put(
      '$sourceId:revision',
      DateTime.now().microsecondsSinceEpoch.toString(),
    );
    notifyChanged();
    return state;
  }

  Future<void> clearAuth(String sourceId) async {
    await _credentials.delete(sourceId);
    await _engine.clearAuth(sourceId: sourceId);
    await _credentials.put(
      '$sourceId:revision',
      DateTime.now().microsecondsSinceEpoch.toString(),
    );
    notifyChanged();
  }

  Map<String, String> savedAuth(String sourceId) {
    final raw = _credentials.get(sourceId);
    final decoded = decodeStoredAuth(raw);
    if (decoded == null) {
      if (raw != null) unawaited(_credentials.delete(sourceId));
      return const {};
    }
    return decoded;
  }

  Future<void> _restoreCredentials() async {
    for (final source in _sources) {
      final saved = savedAuth(source.sourceId);
      if (saved.isEmpty) continue;
      try {
        if (source.capabilities.authKind == AuthKind.webSession) {
          await _engine.setWebSession(
            sourceId: source.sourceId,
            cookies: _parseCookieHeader(saved['cookieHeader'] ?? ''),
            userAgent: saved['userAgent'] ?? '',
          );
        } else {
          await _engine.setCredentials(
            sourceId: source.sourceId,
            credentials: SourceCredentials(
              username: _nullIfEmpty(saved['username']),
              userId: _nullIfEmpty(saved['userId']),
              apiKey: _nullIfEmpty(saved['apiKey']),
            ),
          );
        }
      } catch (_) {
        // A stale optional account must never prevent anonymous browsing.
      }
    }
  }

  List<WebCookie> _parseCookieHeader(String value) {
    return value
        .split(';')
        .map((part) => part.trim())
        .where((part) => part.contains('='))
        .map((part) {
          final separator = part.indexOf('=');
          return WebCookie(
            name: part.substring(0, separator).trim(),
            value: part.substring(separator + 1).trim(),
            domain: '.anime-pictures.net',
            path: '/',
            secure: true,
          );
        })
        .where((cookie) => cookie.name.isNotEmpty)
        .toList(growable: false);
  }
}

String? _nullIfEmpty(String? value) {
  final normalized = value?.trim();
  return normalized == null || normalized.isEmpty ? null : normalized;
}
