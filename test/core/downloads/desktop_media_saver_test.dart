import 'dart:io';
import 'dart:typed_data';

import 'package:booruflow/core/downloads/download_file_system.dart';
import 'package:booruflow/core/downloads/download_models.dart';
import 'package:booruflow/core/downloads/platform/desktop_media_saver.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:path/path.dart' as p;

void main() {
  late Directory root;
  setUp(() => root = Directory.systemTemp.createTempSync('saver'));
  tearDown(() => root.deleteSync(recursive: true));

  DownloadJob job(String postId, {String? batchId}) => DownloadJob.create(
    resourceId: postId.hashCode,
    sourceId: 'yande',
    postId: postId,
    variantIndex: 0,
    url: Uri.parse('https://files.yande.re/image/a/name.png'),
    filename: 'yande.re 1 tag.png',
    batchId: batchId,
    saveTarget: SaveTarget.downloadsFolder(
      directory: root.path,
      subdirectory: 'yande',
    ),
  );

  Future<String> save(DownloadJob job, List<int> bytes) async {
    final temp = File(p.join(root.path, '${job.id.hashCode}.part'))
      ..writeAsBytesSync(bytes);
    final result = await const DesktopMediaSaver().saveDownloadedFile(
      job: job,
      file: DownloadedFile(path: temp.path, bytesWritten: bytes.length),
    );
    return result.path;
  }

  for (final batchId in [null, 'batch']) {
    test('a taken name gets a suffix (batch: $batchId)', () async {
      final folder = p.join(root.path, appDownloadDirectoryName, 'yande');
      final first = await save(job('1', batchId: batchId), [1, 2, 3]);
      final second = await save(job('2', batchId: batchId), [4, 5, 6]);
      final again = await save(job('3', batchId: batchId), [1, 2, 3]);

      expect(first, p.join(folder, 'yande.re 1 tag.png'));
      expect(second, p.join(folder, 'yande.re 1 tag (1).png'));
      // The same file is reused, not saved twice.
      expect(again, first);
      expect(File(first).readAsBytesSync(), [1, 2, 3]);
      expect(File(second).readAsBytesSync(), [4, 5, 6]);
    });
  }

  test('saved bytes follow the same rule', () async {
    const saver = DesktopMediaSaver();
    final first = await saver.saveBytes(
      job: job('1'),
      bytes: Uint8List.fromList([1]),
    );
    final second = await saver.saveBytes(
      job: job('2'),
      bytes: Uint8List.fromList([2]),
    );
    expect(p.basename(first.path), 'yande.re 1 tag.png');
    expect(p.basename(second.path), 'yande.re 1 tag (1).png');
  });
}
