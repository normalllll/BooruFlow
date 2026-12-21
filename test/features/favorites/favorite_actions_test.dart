import 'package:booruflow/features/favorites/favorites_repository.dart';
import 'package:booruflow/features/favorites/logic.dart';
import 'package:booruflow/features/posts/models/post.dart';
import 'package:booruflow/features/posts/widgets/post_detail_panel.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:frost_ui/frost_ui.dart';

import '../../support/browse_support.dart' show browsePost, browseTestApp;

void main() {
  Finder button(String label) => find
      .byWidgetPredicate((w) => w is FrostButton && w.label == label)
      .hitTestable();

  testWidgets('the detail actions add and remove the post', (tester) async {
    tester.view.physicalSize = const Size(1000, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final repository = FavoritesRepository(
      open: () async => MemoryFavoritesStorage(),
    );
    final post = Post(browsePost(1));
    await tester.pumpWidget(
      ProviderScope(
        overrides: [favoritesRepositoryProvider.overrideWithValue(repository)],
        child: browseTestApp(
          Center(
            child: PostDetailActions(
              post: post,
              onOpen: () {},
              moreEntries: const [],
            ),
          ),
        ),
      ),
    );
    await tester.pump();

    await tester.tap(button(t.favorites.add));
    await tester.pump();
    await tester.pump();
    expect(repository.contains(favoriteKeyOf(post)), isTrue);
    expect(button(t.favorites.remove), findsOneWidget);
    expect(
      tester.widget<FrostButton>(button(t.favorites.remove)).selected,
      true,
    );

    await tester.tap(button(t.favorites.remove));
    await tester.pump();
    await tester.pump();
    expect(repository.contains(favoriteKeyOf(post)), isFalse);
    expect(button(t.favorites.add), findsOneWidget);
    await tester.pump(const Duration(seconds: 5));
    expect(tester.takeException(), isNull);
  });

  testWidgets('a narrow row keeps the action in its more menu', (tester) async {
    tester.view.physicalSize = const Size(140, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    final repository = FavoritesRepository(
      open: () async => MemoryFavoritesStorage(),
    );
    final post = Post(browsePost(1));
    await tester.pumpWidget(
      ProviderScope(
        overrides: [favoritesRepositoryProvider.overrideWithValue(repository)],
        child: browseTestApp(
          Center(
            child: PostDetailActions(
              post: post,
              onOpen: () {},
              moreEntries: const [],
            ),
          ),
        ),
      ),
    );
    await tester.pump();
    expect(button(t.favorites.add), findsNothing);
    await tester.tap(button(t.frost.more));
    await tester.pumpAndSettle();
    await tester.tap(find.text(t.favorites.add));
    await tester.pump();
    await tester.pump();
    expect(repository.contains(favoriteKeyOf(post)), isTrue);
    await tester.pump(const Duration(seconds: 5));
    expect(tester.takeException(), isNull);
  });
}
