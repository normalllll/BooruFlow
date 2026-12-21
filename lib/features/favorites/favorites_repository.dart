import 'dart:async';
import 'dart:convert';

import 'package:booruflow/features/browse/collection_logic.dart';
import 'package:booruflow/features/posts/models/post.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:hive_ce/hive.dart';

/// A favorite is one post of one source. Post IDs are strings: some sources
/// use IDs that are not numbers.
typedef FavoriteKey = ({String sourceId, String postId});

FavoriteKey favoriteKeyOf(Post post) =>
    (sourceId: post.sourceId, postId: post.id);

/// A saved post and when it was saved. The post is kept whole, so the
/// favorites list shows and opens it without the source and without the
/// file having been downloaded.
final class Favorite {
  const Favorite({required this.post, required this.addedAt});
  final Post post;
  final DateTime addedAt;
  FavoriteKey get key => favoriteKeyOf(post);
}

/// Where favorites are kept: one record per favorite.
abstract interface class FavoritesStorage {
  Map<String, Object?> load();
  Future<void> put(String key, Map<String, Object?> value);
  Future<void> delete(String key);
}

final class HiveFavoritesStorage implements FavoritesStorage {
  HiveFavoritesStorage(this._box);

  static const boxName = 'favorites';

  /// Opens the box in the app's Hive directory, which settings set up first.
  static Future<HiveFavoritesStorage> open() async =>
      HiveFavoritesStorage(await Hive.openBox<dynamic>(boxName));

  final Box<dynamic> _box;

  @override
  Map<String, Object?> load() => {
    for (final key in _box.keys)
      if (key is String) key: _box.get(key),
  };

  @override
  Future<void> put(String key, Map<String, Object?> value) =>
      _box.put(key, value);

  @override
  Future<void> delete(String key) => _box.delete(key);
}

final class MemoryFavoritesStorage implements FavoritesStorage {
  final values = <String, Object?>{};
  @override
  Map<String, Object?> load() => Map.of(values);
  @override
  Future<void> put(String key, Map<String, Object?> value) async =>
      values[key] = value;
  @override
  Future<void> delete(String key) async => values.remove(key);
}

/// The favorites on this device, newest first. Nothing is synchronized with
/// the sources' own favorites.
class FavoritesRepository {
  FavoritesRepository({Future<FavoritesStorage> Function()? open})
    : _open = open ?? HiveFavoritesStorage.open;

  static final instance = FavoritesRepository();

  /// Posts per page of [load].
  static const pageSize = 60;

  final Future<FavoritesStorage> Function() _open;
  FavoritesStorage? _storage;
  Future<void>? _initializing;
  final _entries = <FavoriteKey, Favorite>{};
  List<Favorite>? _sorted;
  final _changes = StreamController<void>.broadcast(sync: true);

  /// Fires after every change, and once the stored favorites are read.
  Stream<void> get changes => _changes.stream;

  Future<void> initialize() => _initializing ??= _initialize();

  Future<void> _initialize() async {
    final storage = await _open();
    final invalid = <String>[];
    for (final MapEntry(:key, :value) in storage.load().entries) {
      final favorite = _decode(value);
      if (favorite == null || _storageKey(favorite.key) != key) {
        invalid.add(key);
      } else {
        _entries[favorite.key] = favorite;
      }
    }
    for (final key in invalid) {
      await storage.delete(key);
    }
    _storage = storage;
    _changed();
  }

  /// All favorites, the most recently added first.
  List<Favorite> get all => _sorted ??= List.unmodifiable(
    _entries.values.toList()..sort(_newestFirst),
  );

  bool contains(FavoriteKey key) => _entries.containsKey(key);

  /// The sources that have favorites, in the order of their newest one.
  List<String> get sourceIds =>
      {for (final favorite in all) favorite.post.sourceId}.toList();

  /// Saves [post], or replaces the saved copy and keeps its time when it is
  /// already a favorite.
  Future<void> add(Post post, {DateTime? at}) async {
    final storage = await _ready();
    final key = favoriteKeyOf(post);
    final favorite = Favorite(
      post: post,
      addedAt: _entries[key]?.addedAt ?? at ?? DateTime.now(),
    );
    await storage.put(_storageKey(key), _encode(favorite));
    _entries[key] = favorite;
    _changed();
  }

  Future<void> remove(FavoriteKey key) async {
    final storage = await _ready();
    await storage.delete(_storageKey(key));
    if (_entries.remove(key) != null) _changed();
  }

  /// Adds or removes [post]; true when it is a favorite afterwards.
  Future<bool> toggle(Post post) async {
    if (contains(favoriteKeyOf(post))) {
      await remove(favoriteKeyOf(post));
      return false;
    }
    await add(post);
    return true;
  }

  /// One page of the favorites of [CollectionKey.sourceId], or of every
  /// source when it is empty. The cursor names the last favorite of the
  /// previous page, so removing a favorite never skips or repeats one.
  Future<PostPage> load(CollectionKey key, String? cursor) async {
    await initialize();
    final matching = [
      for (final favorite in all)
        if (key.sourceId.isEmpty || favorite.post.sourceId == key.sourceId)
          favorite,
    ];
    var start = 0;
    if (cursor != null) {
      final [time as int, sourceId as String, postId as String] =
          jsonDecode(cursor) as List;
      final last = (time, sourceId, postId);
      start = matching.indexWhere(
        (favorite) => _compare(_position(favorite), last) > 0,
      );
      if (start < 0) start = matching.length;
    }
    final page = matching.skip(start).take(pageSize).toList();
    final exhausted = start + page.length >= matching.length;
    return PostPage(
      items: [for (final favorite in page) favorite.post.data],
      nextCursor: exhausted || page.isEmpty
          ? null
          : jsonEncode([
              page.last.addedAt.millisecondsSinceEpoch,
              page.last.post.sourceId,
              page.last.post.id,
            ]),
      exhausted: exhausted,
    );
  }

  Future<FavoritesStorage> _ready() async {
    await initialize();
    return _storage!;
  }

  void _changed() {
    _sorted = null;
    _changes.add(null);
  }

  /// Newest first; favorites saved in the same millisecond keep a stable
  /// order by source and post.
  static int _newestFirst(Favorite a, Favorite b) =>
      _compare(_position(a), _position(b));

  static (int, String, String) _position(Favorite favorite) => (
    favorite.addedAt.millisecondsSinceEpoch,
    favorite.post.sourceId,
    favorite.post.id,
  );

  static int _compare((int, String, String) a, (int, String, String) b) {
    final byTime = b.$1.compareTo(a.$1);
    if (byTime != 0) return byTime;
    final bySource = a.$2.compareTo(b.$2);
    return bySource != 0 ? bySource : a.$3.compareTo(b.$3);
  }

  static String _storageKey(FavoriteKey key) =>
      jsonEncode([key.sourceId, key.postId]);

  static Map<String, Object?> _encode(Favorite favorite) => {
    'time': favorite.addedAt.millisecondsSinceEpoch,
    'post': encodeBooruPost(favorite.post.data),
  };

  static Favorite? _decode(Object? value) {
    if (value is! Map || value['time'] is! int) return null;
    final post = decodeBooruPost(value['post']);
    if (post == null) return null;
    return Favorite(
      post: Post(post),
      addedAt: DateTime.fromMillisecondsSinceEpoch(value['time'] as int),
    );
  }
}

/// [post] as plain values Hive stores. Enums are stored by name, so a
/// reordered enum still reads back.
Map<String, Object?> encodeBooruPost(BooruPost post) => {
  'sourceId': post.sourceId,
  'postId': post.postId,
  'postKey': post.postKey,
  'width': post.width,
  'height': post.height,
  'originalFileSize': post.originalFileSizeDecimal,
  'originalFileExtension': post.originalFileExtension,
  'originalChecksum': _encodeChecksum(post.originalChecksum),
  'author': post.author,
  'webUrl': post.webUrl,
  'rating': post.rating.name,
  'score': post.score,
  'createdAt': post.createdAtIso8601,
  'sourceUrl': post.sourceUrl,
  'tags': [
    for (final tag in post.tags)
      {'name': tag.name, 'category': tag.category.name},
  ],
  'media': [
    for (final media in post.media)
      {
        'kind': media.kind.name,
        'url': media.url,
        'width': media.width,
        'height': media.height,
        'byteLength': media.byteLengthDecimal,
        'mediaType': media.mediaType?.name,
        'extension': media.extension_,
        'checksum': _encodeChecksum(media.checksum),
      },
  ],
  'flags': {
    'hasChildren': post.flags.hasChildren,
    'parentId': post.flags.parentId,
    'isPending': post.flags.isPending,
    'isDeleted': post.flags.isDeleted,
    'isAiGenerated': post.flags.isAiGenerated,
  },
};

/// The post [encodeBooruPost] stored, or null when the record cannot be a
/// post: no source, ID or media. A value it does not know is left out.
BooruPost? decodeBooruPost(Object? value) {
  if (value is! Map) return null;
  final sourceId = value['sourceId'], postId = value['postId'];
  final postKey = value['postKey'];
  if (sourceId is! String || sourceId.isEmpty) return null;
  if (postId is! String || postId.isEmpty || postKey is! String) return null;
  final media = [for (final item in _list(value['media'])) ?_decodeMedia(item)];
  if (media.isEmpty) return null;
  final flags = value['flags'] is Map ? value['flags'] as Map : const {};
  return BooruPost(
    sourceId: sourceId,
    postId: postId,
    postKey: postKey,
    width: _int(value['width']),
    height: _int(value['height']),
    originalFileSizeDecimal: _string(value['originalFileSize']),
    originalFileExtension: _string(value['originalFileExtension']),
    originalChecksum: _decodeChecksum(value['originalChecksum']),
    author: _string(value['author']),
    webUrl: _string(value['webUrl']),
    rating:
        _byName(ContentRating.values, value['rating']) ?? ContentRating.unknown,
    score: _int(value['score']),
    createdAtIso8601: _string(value['createdAt']),
    sourceUrl: _string(value['sourceUrl']),
    tags: [
      for (final tag in _list(value['tags']))
        if (tag is Map && tag['name'] is String)
          BooruTag(
            name: tag['name'] as String,
            category:
                _byName(TagCategory.values, tag['category']) ??
                TagCategory.general,
          ),
    ],
    media: media,
    flags: PostFlags(
      hasChildren: flags['hasChildren'] == true,
      parentId: _string(flags['parentId']),
      isPending: flags['isPending'] == true,
      isDeleted: flags['isDeleted'] == true,
      isAiGenerated: flags['isAiGenerated'] == true,
    ),
  );
}

MediaVariant? _decodeMedia(Object? value) {
  if (value is! Map || value['url'] is! String) return null;
  final kind = _byName(MediaVariantKind.values, value['kind']);
  if (kind == null) return null;
  return MediaVariant(
    kind: kind,
    url: value['url'] as String,
    width: _int(value['width']),
    height: _int(value['height']),
    byteLengthDecimal: _string(value['byteLength']),
    mediaType: _byName(MediaType.values, value['mediaType']),
    extension_: _string(value['extension']),
    checksum: _decodeChecksum(value['checksum']),
  );
}

Map<String, Object?>? _encodeChecksum(Checksum? checksum) => switch (checksum) {
  null => null,
  _ => {'algorithm': checksum.algorithm.name, 'value': checksum.value},
};

Checksum? _decodeChecksum(Object? value) {
  if (value is! Map || value['value'] is! String) return null;
  final algorithm = _byName(ChecksumAlgorithm.values, value['algorithm']);
  return algorithm == null
      ? null
      : Checksum(algorithm: algorithm, value: value['value'] as String);
}

T? _byName<T extends Enum>(List<T> values, Object? name) =>
    values.where((value) => value.name == name).firstOrNull;
List<Object?> _list(Object? value) => value is List ? value : const [];
String? _string(Object? value) => value is String ? value : null;
int? _int(Object? value) => value is int ? value : null;
