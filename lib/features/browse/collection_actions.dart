import 'dart:async';

import 'package:booruflow/app/frost_config.dart';
import 'package:booruflow/features/booru/booru_logic.dart';
import 'package:booruflow/features/booru/services/booru_service.dart';
import 'package:booruflow/features/browse/collection_logic.dart';
import 'package:booruflow/features/browse/widgets/rating_filter.dart';
import 'package:booruflow/features/browse/widgets/sort_menu.dart';
import 'package:booruflow/features/downloads/batch/batch_download_dialog.dart';
import 'package:booruflow/features/downloads/batch/logic.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:frost_ui/frost_ui.dart';

/// What browse and results share besides the grid: the collection they show,
/// its batch download, the query link and the header actions.
mixin CollectionActions<T extends ConsumerStatefulWidget> on ConsumerState<T> {
  BatchDownloadRequest? _batchRequest;

  String get sourceId;
  CollectionKey get collectionKey;

  BooruService get service => ref.read(booruServiceProvider);
  BooruSource get source => service.sourceById(sourceId);

  /// What the batch download dialog names the collection after.
  String get batchName => source.displayName;

  /// Loads the collection for a batch download; null for the source loader.
  CollectionLoader? get batchLoader => null;

  /// Rebuilds this page while a batch download it opened is running.
  void watchBatch() {
    if (_batchRequest case final request?) {
      ref.watch(batchDownloadProvider(request));
    }
  }

  Future<void> openBatchDownload() async {
    final request =
        _batchRequest ??
        BatchDownloadRequest(
          key: collectionKey,
          sourceName: batchName,
          loader: batchLoader,
        );
    setState(() => _batchRequest = request);
    final done = await showBatchDownloadDialog(context, request);
    if (!mounted) return;
    final state = ref.read(batchDownloadProvider(request));
    if (state.phase == BatchPhase.enqueueing ||
        (state.phase == BatchPhase.finished &&
            state.failed.isNotEmpty &&
            done != true)) {
      return;
    }
    ref.read(batchDownloadProvider(request).notifier).stopFetching();
    setState(() => _batchRequest = null);
  }

  Future<void> copyQueryLink() async {
    try {
      final key = collectionKey;
      final ratings = ratingsForSource(key, source.capabilities.ratings);
      final url = await switch (key.request) {
        TagSearchCollectionRequest(:final tags, :final sort) =>
          service.engine.searchWebUrl(
            request: SearchRequest(
              sourceId: key.sourceId,
              queryText: tags.join(' '),
              sort: sort,
              ratings: ratings,
              pageSize: 40,
            ),
          ),
        FeedCollectionRequest(
          :final kind,
          :final range,
          :final date,
          :final sort,
        ) =>
          service.engine.feedWebUrl(
            request: FeedRequest(
              sourceId: key.sourceId,
              kind: kind,
              range: range,
              date: date,
              sort: kind == FeedKind.all ? sort : null,
              ratings: ratings,
              pageSize: 40,
            ),
          ),
        // Favorites are kept on this device and have no address at a source.
        FavoritesCollectionRequest() => throw UnsupportedError(
          'Favorites have no web address',
        ),
      };
      await Clipboard.setData(ClipboardData(text: url));
      if (mounted) FrostToast.copied(t.verificationPage.linkCopied);
    } catch (error) {
      if (mounted) FrostToast.fromError(context, error);
    }
  }

  /// Sort, filter, batch download and the more menu. Batch download moves into
  /// the more menu where the layout is the compact bottom bar. [sort] is the
  /// page's sort control, for a page that has no tab row to hold it.
  List<FrostToolbarItem> toolbar(
    PostListSource collection, {
    SortChoice? sort,
    List<FrostMenuEntry> more = const [],
  }) {
    final compact = !FrostAutoScaffold.usesHorizontalLayoutOf(context);
    final batchReady =
        collection.lastError == null || collection.items.isNotEmpty;
    return [
      if (sort != null && sort.isOffered && !compact) sort.toolbarItem(context),
      FrostToolbarItem.custom(
        minWidth: FrostDensity.of(context).targetHeight,
        priority: FrostToolbarPriority.high,
        builder: (_) => const RatingFilterButton(),
        overflowEntry: FrostMenuAction(
          t.discovery.filters,
          leading: FrostGlyph.icon(appIcons.filter),
          onSelected: () => showRatingFilterSheet(context),
        ),
      ),
      if (!compact)
        FrostToolbarItem.action(
          icon: appIcons.download,
          label: t.batchDownload.title,
          onPressed: batchReady ? openBatchDownload : null,
        ),
      FrostToolbarItem.menu(
        label: t.frost.more,
        icon: appIcons.more,
        showsLabel: false,
        entries: [
          // Beside the search field the button would squeeze it, so a compact
          // layout keeps the sort in this menu.
          if (sort != null && sort.isOffered && compact) sort.menuEntry,
          if (compact)
            FrostMenuAction(
              t.batchDownload.title,
              leading: FrostGlyph.icon(appIcons.download),
              enabled: batchReady,
              onSelected: openBatchDownload,
            ),
          FrostMenuAction(
            t.generic.refresh,
            leading: FrostGlyph.icon(appIcons.refresh),
            onSelected: () => unawaited(collection.refresh(true)),
          ),
          ...more,
          FrostMenuAction(
            t.discovery.copyQueryLink,
            leading: FrostGlyph.icon(appIcons.link),
            onSelected: copyQueryLink,
          ),
        ],
      ),
    ];
  }
}
