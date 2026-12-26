import 'package:booruflow/core/media/booru_media_source.dart';
import 'package:booruflow/features/booru/models/web_challenge_failure.dart';
import 'package:booruflow/intl/translations.g.dart';
import 'package:booruflow/src/rust/booru/error.dart';
import 'package:flutter_media_cache/flutter_media_cache.dart';
import 'package:frost_data/frost_data.dart' show FrostRetryAfter;

String describeBooruError(Object? error, {bool includeDiagnostics = true}) {
  final booruError = switch (error) {
    BooruReadableException(:final cause) => cause,
    BooruError value => value,
    _ => null,
  };
  if (booruError == null) {
    return includeDiagnostics
        ? error?.toString() ?? t.generic.loadFailed
        : t.generic.loadFailed;
  }

  final animationError = switch (booruError.userMessageKey) {
    'booru.error.ugoiraInvalidArchive' => t.ugoira.ugoiraInvalidArchive,
    'booru.error.ugoiraMetadataMissing' => t.ugoira.ugoiraMetadataMissing,
    'booru.error.ugoiraInvalidMetadata' => t.ugoira.ugoiraInvalidMetadata,
    'booru.error.ugoiraFrameMissing' => t.ugoira.ugoiraFrameMissing,
    'booru.error.ugoiraFrameCorrupt' => t.ugoira.ugoiraFrameCorrupt,
    'booru.error.ugoiraFrameSizeMismatch' => t.ugoira.ugoiraFrameSizeMismatch,
    'booru.error.ugoiraFrameTooLarge' => t.ugoira.ugoiraFrameTooLarge,
    'booru.error.ugoiraEncodeFailed' => t.ugoira.ugoiraEncodeFailed,
    'booru.error.ugoiraOutputTooLarge' => t.ugoira.ugoiraOutputTooLarge,
    _ => null,
  };
  final primary =
      animationError ??
      switch (booruError.code) {
        _ when booruError.userMessageKey.startsWith('webChallenge.') =>
          webChallengeMessage(
            booruError.userMessageKey.substring('webChallenge.'.length),
          ),
        _ when booruError.userMessageKey == 'booru.error.routeUnavailable' =>
          t.booruError.routeUnavailable,
        _
            when booruError.userMessageKey ==
                'booru.error.anonymousAccessRefused' =>
          t.booruError.anonymousAccessRefused,
        _ when booruError.userMessageKey == 'booru.error.tagLimitReached' =>
          t.booruError.tagLimitReached,
        _ when booruError.userMessageKey == 'booru.error.membersOnly' =>
          t.booruError.membersOnly,
        _
            when booruError.userMessageKey.startsWith(
              'booru.error.customSource',
            ) =>
          customSourceMessage(booruError.userMessageKey),
        _ when booruError.userMessageKey == 'booru.error.duplicateSource' =>
          t.booruError.customSourceDuplicate,
        _ when booruError.userMessageKey == 'booru.error.mediaHostNotAllowed' =>
          t.booruError.mediaHostNotAllowed(host: booruError.details ?? ''),
        BooruErrorCode.invalidRequest => t.booruError.invalidRequest,
        BooruErrorCode.unsupportedCapability =>
          t.booruError.unsupportedCapability,
        BooruErrorCode.authenticationRequired =>
          t.booruError.authenticationRequired,
        BooruErrorCode.authenticationRejected =>
          t.booruError.authenticationRejected,
        BooruErrorCode.permissionDenied => t.booruError.permissionDenied,
        BooruErrorCode.rateLimited => t.booruError.rateLimited,
        BooruErrorCode.challengeRequired => t.booruError.challengeRequired,
        BooruErrorCode.sourceUnavailable => t.booruError.sourceUnavailable,
        BooruErrorCode.network => t.booruError.network,
        BooruErrorCode.timeout => t.booruError.timeout,
        BooruErrorCode.invalidResponse => t.booruError.invalidResponse,
        BooruErrorCode.unsafeRedirect => t.booruError.unsafeRedirect,
        BooruErrorCode.mediaValidationFailed =>
          t.booruError.mediaValidationFailed,
        BooruErrorCode.cancelled => t.booruError.cancelled,
        BooruErrorCode.internal => t.booruError.internal,
      };
  if (!includeDiagnostics) return primary;
  return '$primary\n${_booruDiagnostics(booruError)}';
}

String customSourceMessage(String key) => switch (key) {
  'booru.error.customSourceId' => t.booruError.customSourceId,
  'booru.error.customSourceName' => t.booruError.customSourceName,
  'booru.error.customSourceAddress' => t.booruError.customSourceAddress,
  'booru.error.customSourceHost' => t.booruError.customSourceHost,
  'booru.error.customSourceProtocol' => t.booruError.customSourceProtocol,
  'booru.error.customSourceLimit' => t.booruError.customSourceLimit,
  'booru.error.customSourceBuiltin' => t.booruError.customSourceBuiltin,
  _ => t.booruError.invalidRequest,
};

Object makeBooruErrorReadable(Object error) => switch (error) {
  BooruReadableException() => error,
  BooruError value => BooruReadableException(
    value,
    retryDeadline: DateTime.now().add(booruRetryDelay(value)),
  ),
  _ => error,
};

final class BooruReadableException implements Exception, FrostRetryAfter {
  const BooruReadableException(this.cause, {this.retryDeadline});
  final DateTime? retryDeadline;
  @override
  DateTime get retryAt =>
      retryDeadline ?? DateTime.fromMillisecondsSinceEpoch(0);

  final BooruError cause;

  @override
  String toString() => describeBooruError(cause);
}

String? booruErrorDetails(Object error) => switch (error) {
  MediaImageException() => _mediaDiagnostics(error),
  BooruError() => _booruDiagnostics(error),
  BooruReadableException(:final cause) => _booruDiagnostics(cause),
  _ => null,
};

String _mediaDiagnostics(MediaImageException error) {
  final request = switch (error.source) {
    BooruMediaSource(:final request) => request,
    _ => null,
  };
  if (request == null) return error.toString();
  // Keep diagnostics free of headers, credentials and signed query parameters.
  final location = mediaLocation(request);
  final cause = (booruErrorDetails(error.cause) ?? error.cause.toString())
      .replaceAll(request.url, location);
  final stage = switch (error.stage) {
    MediaImageStage.fetch => 'download',
    MediaImageStage.decode => 'decode',
  };
  return 'source=${request.sourceId} · post=${request.postId} · variant=${request.variant.name}\n'
      'stage=$stage · cache=${error.fromDisk}${error.byteCount == null ? "" : " · bytes=${error.byteCount}"}\n'
      '$location\n$cause';
}

bool isBooruRateLimited(Object error) => switch (error) {
  BooruError(code: BooruErrorCode.rateLimited) => true,
  BooruReadableException(cause: BooruError(code: BooruErrorCode.rateLimited)) =>
    true,
  _ => false,
};

Duration booruRetryDelay(Object? error) {
  final value = switch (error) {
    BooruReadableException(:final cause) => cause,
    BooruError value => value,
    _ => null,
  };
  return Duration(
    seconds: value?.code == BooruErrorCode.rateLimited
        ? (value?.retryAfterSeconds ?? 60).clamp(0, 86400)
        : 0,
  );
}

BooruError? challengeError(Object? error) {
  if (error case MediaImageException(:final cause)) {
    return challengeError(cause);
  }
  final value = switch (error) {
    BooruReadableException(:final cause) => cause,
    BooruError value => value,
    _ => null,
  };
  return switch (value?.code) {
    BooruErrorCode.challengeRequired => value,
    _ => null,
  };
}

String _booruDiagnostics(BooruError booruError) {
  final context = <String>[
    if (booruError.sourceId case final source?) 'source=$source',
    'code=${booruError.code.name}',
    if (booruError.httpStatus case final status?) 'HTTP=$status',
    if (booruError.retryAfterSeconds case final seconds?)
      'retryAfter=${seconds}s',
    if (booruError.action case final action?) 'action=${action.name}',
  ];
  final details = booruError.details;
  return '${context.join(' · ')}\n'
      'message=${booruError.userMessageKey} · id=${booruError.diagnosticId}'
      '${details == null ? '' : '\n$details'}';
}
