import 'package:booruflow/features/favorites/favorites_repository.dart';
import 'package:booruflow/features/posts/models/post.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/shared/app_toast.dart';
import 'package:riverpod_annotation/riverpod_annotation.dart';

part 'logic.g.dart';

@Riverpod(keepAlive: true)
FavoritesRepository favoritesRepository(Ref ref) =>
    FavoritesRepository.instance;

/// The favorites now, newest first. A widget that shows one post selects
/// [FavoriteList.contains] so it rebuilds only when that post changes.
final class FavoriteList {
  FavoriteList(List<Favorite> items)
    : items = List.unmodifiable(items),
      _keys = {for (final favorite in items) favorite.key};
  final List<Favorite> items;
  final Set<FavoriteKey> _keys;
  bool contains(FavoriteKey key) => _keys.contains(key);
}

@Riverpod(keepAlive: true)
class Favorites extends _$Favorites {
  @override
  FavoriteList build() {
    final repository = ref.watch(favoritesRepositoryProvider);
    final subscription = repository.changes.listen(
      (_) => state = FavoriteList(repository.all),
    );
    ref.onDispose(subscription.cancel);
    return FavoriteList(repository.all);
  }

  /// Adds or removes [post] and says which in a toast. A failure to save
  /// changes nothing and says so.
  Future<void> toggle(Post post) async {
    try {
      final added = await ref.read(favoritesRepositoryProvider).toggle(post);
      AppToast.success(added ? t.favorites.added : t.favorites.removed);
    } catch (error) {
      AppToast.errorWithCause(t.favorites.saveFailed, error);
    }
  }
}
