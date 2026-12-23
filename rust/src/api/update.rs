//! In-app updates: connects the `release_updater` crate to its Flutter plugin.
//! The texts are theirs.

use crate::booru::network::client_builder;
use crate::frb_generated::StreamSink;

/// Answers one request of the updater.
pub async fn call_updater(request: String) -> String {
    release_updater::call(client_builder, &request).await
}

/// Runs a download of the updater until it ends or is cancelled.
pub async fn run_updater(request: String, events: StreamSink<String>) {
    release_updater::run(client_builder, &request, |event| events.add(event).is_ok()).await;
}
