import 'package:booruflow/src/rust/api/booru_models.dart';
import 'package:booruflow/src/rust/booru/error.dart';

bool isCustomSourceId(String id) => id.startsWith('custom-');

class InvalidCustomSource {
  const InvalidCustomSource(this.source, this.error);
  final CustomSource source;
  final BooruError error;
}

class CustomSourcePartition {
  const CustomSourcePartition({required this.valid, required this.invalid});
  final List<CustomSource> valid;
  final List<InvalidCustomSource> invalid;
}

Future<CustomSourcePartition> partitionCustomSources(
  List<CustomSource> stored,
  Future<void> Function(CustomSource source, List<CustomSource> others)
  validate,
) async {
  final valid = <CustomSource>[];
  final invalid = <InvalidCustomSource>[];
  for (final source in stored) {
    try {
      await validate(source, List.of(valid));
      valid.add(source);
    } on BooruError catch (error) {
      invalid.add(InvalidCustomSource(source, error));
    }
  }
  return CustomSourcePartition(valid: valid, invalid: invalid);
}
