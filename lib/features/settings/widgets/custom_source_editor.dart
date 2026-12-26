import 'package:booruflow/app/frost_config.dart';
import 'package:booruflow/features/booru/booru_error_presentation.dart';
import 'package:booruflow/features/booru/booru_logic.dart';
import 'package:booruflow/features/settings/custom_source_logic.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/shared/app_toast.dart';
import 'package:booruflow/src/rust/api/booru_engine.dart'
    show validateCustomSource;
import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:frost_ui/frost_ui.dart';

Future<void> showCustomSourceEditor(
  BuildContext context, {
  CustomSource? source,
  String? problem,
  bool removable = false,
}) async {
  final key = GlobalKey<_CustomSourceFormState>();
  final summary = FrostFormDialogController()..errorSummary = problem;
  try {
    await showFrostFormDialog(
      context: context,
      title: source == null
          ? t.settings.customSources.addTitle
          : t.settings.customSources.editTitle,
      showsCloseButton: true,
      controller: summary,
      submitLabel: source == null
          ? t.settings.customSources.add
          : t.settings.account.save,
      sections: [
        _CustomSourceForm(
          key: key,
          source: source,
          summary: summary,
          removable: removable,
        ),
      ],
      onSubmit: () => key.currentState?.submit() ?? Future.value(false),
    );
  } finally {
    summary.dispose();
  }
}

class _CustomSourceForm extends ConsumerStatefulWidget {
  const _CustomSourceForm({
    required this.source,
    required this.summary,
    required this.removable,
    super.key,
  });
  final CustomSource? source;
  final FrostFormDialogController summary;
  final bool removable;
  @override
  ConsumerState<_CustomSourceForm> createState() => _CustomSourceFormState();
}

class _CustomSourceFormState extends ConsumerState<_CustomSourceForm> {
  late final TextEditingController _name = TextEditingController(
    text: widget.source?.name ?? '',
  );
  late final TextEditingController _address = TextEditingController(
    text: widget.source?.address ?? 'https://',
  );
  late final TextEditingController _hosts = TextEditingController(
    text: formatExtraHosts(widget.source?.extraHosts ?? const []),
  );
  late final String _id = widget.source?.id ?? newCustomSourceId();
  late BooruProtocol _protocol =
      widget.source?.protocol ?? BooruProtocol.danbooru;
  bool _testing = false;
  bool? _testPassed;
  String? _testMessage;
  bool get _open => mounted && ModalRoute.of(context)?.isCurrent != false;

  CustomSource get _draft => CustomSource(
    id: _id,
    name: _name.text.trim(),
    address: _address.text.trim(),
    protocol: _protocol,
    extraHosts: parseExtraHosts(_hosts.text),
  );

  @override
  void dispose() {
    _name.dispose();
    _address.dispose();
    _hosts.dispose();
    super.dispose();
  }

  Future<String?> _problem() async {
    try {
      await validateCustomSource(
        source: _draft,
        others: ref.read(booruServiceProvider).validCustomSources,
      );
      return null;
    } catch (error) {
      return describeBooruError(error, includeDiagnostics: false);
    }
  }

  Future<bool> submit() async {
    if (!_open) return false;
    widget.summary.errorSummary = null;
    final problem = await _problem();
    if (problem != null) {
      if (_open) widget.summary.errorSummary = problem;
      return false;
    }
    try {
      await ref.read(booruServiceProvider).saveCustomSource(_draft);
      if (_open) AppToast.success(t.settings.customSources.saved);
      return true;
    } catch (error) {
      if (_open) {
        widget.summary.errorSummary = describeBooruError(
          error,
          includeDiagnostics: false,
        );
      }
      return false;
    }
  }

  Future<void> _remove() async {
    final source = widget.source;
    if (source == null) return;
    final service = ref.read(booruServiceProvider);
    final navigator = Navigator.of(context);
    if (!await showFrostConfirm(
      context: context,
      title: t.settings.customSources.removeTitle(source: source.name),
      message: t.settings.customSources.removeHelp,
      confirmLabel: t.settings.customSources.remove,
    )) {
      return;
    }
    try {
      await service.removeCustomSource(source.id);
      if (navigator.canPop()) navigator.pop();
    } catch (error) {
      AppToast.errorWithCause(t.settings.customSources.removeFailed, error);
    }
  }

  Future<void> _test() async {
    setState(() {
      _testing = true;
      _testPassed = null;
      _testMessage = null;
    });
    final problem = await _problem();
    if (problem != null) {
      if (mounted) {
        setState(() {
          _testing = false;
          _testPassed = false;
          _testMessage = problem;
        });
      }
      return;
    }
    try {
      final check = await ref
          .read(booruServiceProvider)
          .engine
          .probeCustomSource(source: _draft);
      if (!mounted) return;
      final result = describeConnectionCheck(check);
      setState(() {
        _testPassed = result.passed;
        _testMessage = result.message;
      });
    } catch (error) {
      if (!mounted) return;
      setState(() {
        _testPassed = false;
        _testMessage = describeBooruError(error, includeDiagnostics: false);
      });
    } finally {
      if (mounted) setState(() => _testing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Translations.of(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        FrostTextField(label: t.settings.customSources.name, controller: _name),
        const SizedBox(height: FrostGap.group),
        FrostTextField(
          label: t.settings.customSources.address,
          help: t.settings.customSources.addressHelp,
          controller: _address,
        ),
        const SizedBox(height: FrostGap.group),
        FrostPicker.segmented(
          label: t.settings.customSources.protocol,
          value: _protocol,
          options: [
            for (final protocol in customSourceProtocols)
              FrostPickerOption(
                value: protocol,
                label: customProtocolLabel(protocol),
              ),
          ],
          onChanged: (value) => setState(() => _protocol = value),
        ),
        const SizedBox(height: FrostGap.group),
        FrostTextField(
          label: t.settings.customSources.mediaHosts,
          help: t.settings.customSources.mediaHostsHelp,
          controller: _hosts,
          minLines: 2,
          maxLines: 4,
        ),
        const SizedBox(height: FrostGap.group),
        Align(
          alignment: AlignmentDirectional.centerStart,
          child: FrostButton.plain(
            label: t.settings.customSources.test,
            icon: appIcons.refresh,
            size: FrostControlSize.compact,
            onPressed: _testing ? null : _test,
          ),
        ),
        if (_testing)
          FrostStatusDot(
            label: t.settings.customSources.testing,
            tone: FrostStatusTone.neutral,
          )
        else if (_testMessage case final message?)
          FrostStatusDot(
            label: message,
            tone: _testPassed == true
                ? FrostStatusTone.positive
                : FrostStatusTone.negative,
          ),
        if (widget.removable) ...[
          const SizedBox(height: FrostGap.group),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: FrostButton.plain(
              label: t.settings.customSources.remove,
              role: FrostButtonRole.destructive,
              size: FrostControlSize.compact,
              onPressed: _remove,
            ),
          ),
        ],
      ],
    );
  }
}
