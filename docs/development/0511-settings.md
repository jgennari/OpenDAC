# Rebuild Library in Settings

With standalone music enabled, Settings shows Rebuild Library after Vol Limit.
On Nano the title uses the same large scrolling text as other Settings cards above Scan SD Card. One wheel click queues a request and displays “Request Accepted”. Leaving the
card clears the message. The request survives navigation.

Poll `Ui::take_rebuild_library(&mut self) -> bool` to consume the request.
Multiple clicks before a poll coalesce. The message acknowledges the click
and gives no indication of rebuild progress.

Run `cargo test -p opendac --lib settings` to check navigation, request delivery
and framebuffer parity between normal and playback-serviced rendering.
