import 'package:booruflow/app/frost_config.dart';
import 'package:booruflow/core/settings/settings_service.dart';
import 'package:booruflow/features/booru/booru_error_presentation.dart';
import 'package:booruflow/features/booru/booru_logic.dart';
import 'package:booruflow/features/settings/custom_source_logic.dart';
import 'package:booruflow/features/settings/widgets/custom_source_editor.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/shared/action_runner_builder.dart';
import 'package:booruflow/shared/app_action_group.dart';
import 'package:booruflow/shared/app_toast.dart';
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:frost_ui/frost_ui.dart';
import 'package:go_router/go_router.dart';

class CustomSourcesSection extends ConsumerWidget {
  const CustomSourcesSection({required this.onOpen, super.key});
  final ValueChanged<BooruSource> onOpen;

  FrostRowSubtitle? _subtitle(CustomSource? saved) =>
      saved == null ? null : FrostRowSubtitle(customSourceSubtitle(saved));

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final t = Translations.of(context);
    final saved = {
      for (final source in SettingsService.customSources) source.id: source,
    };
    final disabled = ref.read(booruServiceProvider).invalidCustomSources;
    return FrostGroupedSection(
      header: t.settings.customSources.title,
      children: [
        for (final source in ref.watch(booruSourcesProvider))
          if (source.isCustom)
            FrostListRow(
              key: ValueKey(source.sourceId),
              title: source.displayName,
              subtitle: _subtitle(saved[source.sourceId]),
              accessory: FrostRowAccessory.chevron,
              onPressed: () => onOpen(source),
            ),
        for (final entry in disabled)
          FrostListRow(
            key: ValueKey('disabled-${entry.source.id}'),
            title: entry.source.name,
            subtitle: FrostRowSubtitle.status(
              '${t.settings.customSources.disabled}: '
              '${describeBooruError(entry.error, includeDiagnostics: false)}',
              FrostStatusTone.negative,
            ),
            accessory: FrostRowAccessory.chevron,
            onPressed: () => showCustomSourceEditor(
              context,
              source: entry.source,
              problem: describeBooruError(
                entry.error,
                includeDiagnostics: false,
              ),
              removable: true,
            ),
          ),
        FrostListRow(
          title: t.settings.customSources.add,
          leading: FrostGlyph.icon(appIcons.add),
          onPressed: () => showCustomSourceEditor(context),
        ),
      ],
    );
  }
}

class CustomSourcePanel extends ConsumerWidget {
  const CustomSourcePanel({
    required this.source,
    required this.sourcesLocation,
    super.key,
  });
  final BooruSource source;
  final String sourcesLocation;

  Future<bool> _test(WidgetRef ref) async {
    try {
      final check = await ref
          .read(booruServiceProvider)
          .engine
          .probeSourceConnection(sourceId: source.sourceId);
      final result = describeConnectionCheck(check);
      if (result.passed) {
        AppToast.success(result.message);
        return true;
      }
      AppToast.errorWithCause(
        result.message,
        check.apiError ?? check.mediaError,
      );
    } catch (error) {
      AppToast.errorWithCause(t.settings.customSources.connectionFailed, error);
    }
    return false;
  }

  Future<void> _remove(
    BuildContext context,
    WidgetRef ref,
    CustomSource custom,
  ) async {
    final service = ref.read(booruServiceProvider);
    final router = GoRouter.of(context);
    if (!await showFrostConfirm(
      context: context,
      title: t.settings.customSources.removeTitle(source: custom.name),
      message: t.settings.customSources.removeHelp,
      confirmLabel: t.settings.customSources.remove,
    )) {
      return;
    }
    try {
      await service.removeCustomSource(custom.id);
      router.go(sourcesLocation);
    } catch (error) {
      AppToast.errorWithCause(t.settings.customSources.removeFailed, error);
    }
  }

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final t = Translations.of(context);
    ref.watch(booruSourcesProvider);
    final custom = SettingsService.customSources
        .where((known) => known.id == source.sourceId)
        .firstOrNull;
    if (custom == null) return const SizedBox.shrink();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        FrostGroupedSection(
          header: t.settings.customSources.details,
          children: [
            FrostListRow(
              title: t.settings.customSources.address,
              value: custom.address,
            ),
            FrostListRow(
              title: t.settings.customSources.protocol,
              value: customProtocolLabel(custom.protocol),
            ),
            FrostListRow(
              title: t.settings.customSources.mediaHosts,
              value: custom.extraHosts.isEmpty
                  ? t.settings.customSources.none
                  : custom.extraHosts.join(', '),
            ),
            FrostListRow(
              title: t.settings.customSources.edit,
              accessory: FrostRowAccessory.chevron,
              onPressed: () => showCustomSourceEditor(context, source: custom),
            ),
          ],
        ),
        const SizedBox(height: FrostGap.related),
        AppActionGroup(
          children: [
            ActionRunnerBuilder(
              showsResult: false,
              builder: (context, runner) => FrostButton(
                label: t.settings.customSources.test,
                icon: appIcons.refresh,
                onPressed: () => runner.run(() => _test(ref)),
                state: runner.state,
              ),
            ),
            FrostButton.plain(
              label: t.settings.customSources.remove,
              role: FrostButtonRole.destructive,
              onPressed: () => _remove(context, ref, custom),
            ),
          ],
        ),
      ],
    );
  }
}
