### The `core/app/` module folder

`App` is one flat struct declared once in `src/core/app/mod.rs`, plus the
presentation fields grouped in `App.view`. Its methods are split across sibling
modules by concern, each with its own `impl App` block. The boundaries are
organizational, not architectural.

Rules when working in here:

- **Child modules open with `use super::*;`** and declare no other top-level
  imports; all external imports live in `mod.rs`. When a type is only importable
  under a feature that does not gate the function, use a **function-local** `use`
  instead of adding a top-level import.
- **A private helper called from a sibling module needs `pub(super)`**; one reached
  from `tui/` or `infra/` needs `pub(crate)`. Private *fields* need nothing - they
  are declared in `mod.rs` and visible to all descendants.
- New `impl App` methods go to the concern module that owns that state, not `mod.rs`.

Tests are colocated (`#[cfg(test)] mod tests`) in most - not all - modules. Shared
fixtures are `pub(super) fn`s in `test_support.rs`, imported as
`use crate::core::app::test_support::*;`.

### Playback ownership

- `App::playback_owner()` folds the owners into one `PlaybackOwner`: the play
  queue slot, a decoded source, or none. The transport chains (play/pause, next,
  previous, shuffle, repeat, volume) end on `dispatch_transport`, which answers
  "Nothing is playing" instead of dispatching when there is no owner.
- A decoded start claims the sink (`App::claim_decoded_sink`) and
  `active_decoded_source()` reads the claim. Once set, the claim survives a lost
  output device until the source's queue runs out (the driver's teardown, the
  queue's exhausted-context resume) or another start replaces it. A bare resume
  leaves the claim in place.
- Radio-style endless streams are in `active_decoded_source` but deliberately out
  of `active_queueable_decoded_source` (repeat/shuffle) and
  `active_source_position_ms` (seek).
- Outside `core/app/`, read what is playing from the `PlaybackSnapshot`
  (`infra/media_metadata.rs`), not from `App` fields.

### Errors

- Nothing else clears `api_error`. `update_on_tick` retires it once the
  lifetime passes, handing the text to the status bar only when the error frame
  is the current screen, so a frontend with no dismissal gesture does not latch
  the first failure forever. Dismiss with `clear_api_error`.
- Demote a site to `set_error_status_message` only when it fires from the tick or
  a self-refreshing retry loop (so every retry restamps the lifetime and the
  backstop can never win) and the failed operation is bookkeeping rather than the
  thing the user asked for. `flush_state_save` qualifies and latches its report to
  once per failure run. Repeating a report at the retry rate would hold
  `status_message_is_error` and silently drop every ordinary status message for
  the rest of the session.
