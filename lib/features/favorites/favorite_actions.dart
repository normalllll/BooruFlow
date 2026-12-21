import 'package:booruflow/app/icons.g.dart';
import 'package:booruflow/features/favorites/favorites_repository.dart';
import 'package:booruflow/features/favorites/logic.dart';
import 'package:booruflow/features/posts/models/post.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:frost_ui/frost_ui.dart';

const favoriteIcon = FrostIconData.glyph(BooruFlowIcons.heart);
const favoritedIcon = FrostIconData.glyph(BooruFlowIcons.heartFilled);

/// Whether [post] is a favorite; the widget that asks rebuilds only when that
/// changes.
bool watchFavorite(WidgetRef ref, Post post) => ref.watch(
  favoritesProvider.select((list) => list.contains(favoriteKeyOf(post))),
);

void toggleFavorite(WidgetRef ref, Post post) =>
    ref.read(favoritesProvider.notifier).toggle(post).ignore();

/// Add to or remove from favorites, for a post's menus.
FrostMenuAction favoriteMenuAction(WidgetRef ref, Post post) {
  final favorite = watchFavorite(ref, post);
  return FrostMenuAction(
    favorite ? t.favorites.remove : t.favorites.add,
    leading: FrostGlyph.icon(favorite ? favoritedIcon : favoriteIcon),
    onSelected: () => toggleFavorite(ref, post),
  );
}

/// The favorite toggle as an icon button.
class FavoriteButton extends ConsumerWidget {
  const FavoriteButton({required this.post, super.key});
  final Post post;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final favorite = watchFavorite(ref, post);
    return FrostButton.icon(
      label: favorite ? t.favorites.remove : t.favorites.add,
      icon: favorite ? favoritedIcon : favoriteIcon,
      selected: favorite,
      onPressed: () => toggleFavorite(ref, post),
    );
  }
}
