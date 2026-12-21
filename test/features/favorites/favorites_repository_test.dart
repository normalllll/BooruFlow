import 'dart:io';

import 'package:booruflow/features/browse/collection_logic.dart';
import 'package:booruflow/features/favorites/favorites_repository.dart';
import 'package:booruflow/features/posts/models/post.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:hive_ce/hive.dart';

Post favoritePost(String sourceId, String postId) => Post(
  BooruPost(
    sourceId: sourceId,
    postId: postId,
    postKey: '$sourceId:$postId',
    rating: ContentRating.general,
    tags: const [],
    media: [
      MediaVariant(
        kind: MediaVariantKind.original,
        url: 'https://example.invalid/$sourceId/$postId.png',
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

CollectionKey favoritesKey([String sourceId = '']) => CollectionKey(
  sourceId: sourceId,
  request: const FavoritesCollectionRequest(),
  ratings: const [],
  revision: 0,
);

void main() {
  final full = BooruPost(
    sourceId: 'pixiv',
    postId: 'abc-123',
    postKey: 'pixiv:abc-123',
    width: 1200,
    height: 800,
    originalFileSizeDecimal: '123456789012',
    originalFileExtension: 'png',
    originalChecksum: const Checksum(
      algorithm: ChecksumAlgorithm.md5,
      value: '0123',
    ),
    author: 'someone',
    webUrl: 'https://example.invalid/abc-123',
    rating: ContentRating.questionable,
    score: -3,
    createdAtIso8601: '2026-01-02T03:04:05Z',
    sourceUrl: 'https://example.invalid/source',
    tags: const [
      BooruTag(name: 'artist_a', category: TagCategory.artist),
      BooruTag(name: 'sky', category: TagCategory.general),
    ],
    media: const [
      MediaVariant(
        kind: MediaVariantKind.sample,
        url: 'https://example.invalid/sample.jpg',
        width: 600,
        height: 400,
        byteLengthDecimal: '1000',
        mediaType: MediaType.jpeg,
        extension_: 'jpg',
      ),
      MediaVariant(
        kind: MediaVariantKind.original,
        url: 'https://example.invalid/original.png',
        mediaType: MediaType.png,
        extension_: 'png',
        checksum: Checksum(algorithm: ChecksumAlgorithm.sha256, value: 'ff'),
      ),
    ],
    flags: const PostFlags(
      hasChildren: true,
      parentId: '7',
      isPending: true,
      isDeleted: false,
      isAiGenerated: true,
    ),
  );

  test('a stored post reads back whole', () {
    final post = decodeBooruPost(encodeBooruPost(full))!;
    expect(encodeBooruPost(post), encodeBooruPost(full));
    expect(post.tags, full.tags);
    expect(post.media, full.media);
    expect(post.flags, full.flags);
    expect(post.originalChecksum, full.originalChecksum);
  });

  test('a record that is not a post is dropped', () {
    final encoded = encodeBooruPost(full);
    expect(decodeBooruPost(null), isNull);
    expect(decodeBooruPost({...encoded, 'postId': ''}), isNull);
    expect(decodeBooruPost({...encoded, 'media': []}), isNull);
    // An unknown value is left out rather than failing the post.
    final post = decodeBooruPost({
      ...encoded,
      'rating': 'later',
      'media': [
        ...encoded['media']! as List,
        {'kind': 'later', 'url': 'https://example.invalid/x'},
      ],
    })!;
    expect(post.rating, ContentRating.unknown);
    expect(post.media, full.media);
  });

  test('favorites survive a restart, newest first', () async {
    final directory = await Directory.systemTemp.createTemp('favorites');
    addTearDown(() async {
      await Hive.close();
      await directory.delete(recursive: true);
    });
    Hive.init(directory.path);

    final repository = FavoritesRepository();
    final start = DateTime(2026, 12, 1);
    await repository.add(favoritePost('yande', '1'), at: start);
    // The same ID on another source is another favorite.
    await repository.add(
      favoritePost('konachan', '1'),
      at: start.add(const Duration(minutes: 1)),
    );
    await repository.add(Post(full), at: start.add(const Duration(minutes: 2)));
    await repository.remove((sourceId: 'yande', postId: '1'));
    await repository.add(
      favoritePost('yande', '1'),
      at: start.add(const Duration(minutes: 3)),
    );
    // Saving it again keeps its place.
    await repository.add(favoritePost('konachan', '1'), at: DateTime(2027));
    await Hive.close();

    final reopened = FavoritesRepository();
    await reopened.initialize();
    expect(
      [for (final favorite in reopened.all) favorite.key],
      [
        (sourceId: 'yande', postId: '1'),
        (sourceId: 'pixiv', postId: 'abc-123'),
        (sourceId: 'konachan', postId: '1'),
      ],
    );
    expect(encodeBooruPost(reopened.all[1].post.data), encodeBooruPost(full));
    expect(reopened.all[2].addedAt, start.add(const Duration(minutes: 1)));
    expect(reopened.sourceIds, ['yande', 'pixiv', 'konachan']);
  });

  test('a damaged record is removed when favorites are read', () async {
    final storage = MemoryFavoritesStorage()
      ..values['broken'] = {'time': 1}
      ..values['["a","1"]'] = {
        'time': 1,
        'post': encodeBooruPost(favoritePost('b', '1').data),
      };
    final repository = FavoritesRepository(open: () async => storage);
    await repository.initialize();
    expect(repository.all, isEmpty);
    expect(storage.values, isEmpty);
  });

  test('pages follow the order and survive removals', () async {
    final repository = FavoritesRepository(
      open: () async => MemoryFavoritesStorage(),
    );
    final start = DateTime(2026);
    final count = FavoritesRepository.pageSize + 5;
    for (var index = 0; index < count; index++) {
      await repository.add(
        favoritePost(index.isEven ? 'yande' : 'konachan', '$index'),
        at: start.add(Duration(seconds: index)),
      );
    }

    final first = await repository.load(favoritesKey(), null);
    expect(first.items, hasLength(FavoritesRepository.pageSize));
    expect(first.items.first.postId, '${count - 1}');
    expect(first.exhausted, isFalse);

    // Removing a listed favorite neither skips nor repeats one.
    await repository.remove((
      sourceId: first.items.last.sourceId,
      postId: first.items.last.postId,
    ));
    final second = await repository.load(favoritesKey(), first.nextCursor);
    expect(
      [for (final post in second.items) post.postId],
      ['4', '3', '2', '1', '0'],
    );
    expect(second.exhausted, isTrue);
    expect(second.nextCursor, isNull);

    final yande = await repository.load(favoritesKey('yande'), null);
    expect(yande.items.every((post) => post.sourceId == 'yande'), isTrue);
    expect(yande.exhausted, isTrue);
  });

  test('toggle adds and then removes', () async {
    final repository = FavoritesRepository(
      open: () async => MemoryFavoritesStorage(),
    );
    final post = favoritePost('yande', '9');
    final changes = <void>[];
    repository.changes.listen(changes.add);
    expect(await repository.toggle(post), isTrue);
    expect(repository.contains(favoriteKeyOf(post)), isTrue);
    expect(await repository.toggle(post), isFalse);
    expect(repository.contains(favoriteKeyOf(post)), isFalse);
    // Reading the stored favorites, adding and removing each notify.
    expect(changes, hasLength(3));
  });
}
