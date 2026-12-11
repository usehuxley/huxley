# ADR-125: Workflow completion handlers: on success, on cancel and always

- **Status:** Accepted
- **Date:** 2026-12-10

## Context

A workflow could run steps when it failed (`spec.on_error`, ADR-021), and nothing else. People asked for steps that run when a run succeeds, when it's cancelled, and in every case (sc-66). Cancelling ended a run at once: the advance that saw `cancel_requested` cancelled the steps in flight and finished the run.

## Decision

Three blocks join `spec.on_error`. The engine walks them after the run's steps, against the same journal.

- **`spec.on_success`** runs after the steps succeed and the outputs are worked out (a `return` counts as success). `outputs` is in scope. If one of its steps fails, the run fails with that error; `on_error` doesn't run, so a handler can't loop into another.
- **`spec.on_cancel`** runs when a started run is cancelled. The first advance after the cancel cancels the steps in flight (as finishing a run does), fails script tasks no runner has claimed, removes the run's other jobs and asks its subworkflow runs to stop. It then sets `runs.cancelling` and clears `cancel_requested`, so the handler's steps run like any others. The run ends `cancelled` when the handler ends, whatever it did; a failure is kept as the run's error. A second cancel sets `cancel_requested` again, and with `cancelling` set that ends the run at once.
- **`spec.finally`** runs last: after `on_success`, `on_error` or `on_cancel`, or after the outcome itself when there's no such handler. `outcome` (`succeeded`, `failed`, `cancelled`), `outputs` and `error` are in scope (null when they don't apply). A failure here fails a run that would have succeeded; it never changes a failed or cancelled run.
- **`return` isn't allowed** in `on_success`, `on_cancel` or `finally`: by then the outputs are set. Validation reports it, nested ones included. In `on_error` it still just ends the block.
- **Which cancels run handlers.** A run that hasn't started (queued, or waiting for a concurrency slot), a run whose workflow has neither `on_cancel` nor `finally`, and a run that has already started `finally` end at once, as before.
- **Resuming a failed run** sets aside what `on_error` and `finally` did, so they run again for the new outcome. `on_success` steps are resumed like the run's own steps.
- **Expressions are checked** per handler: each sees its own names, and a step in one handler can't read a step in another that won't have run. `finally` can read any of them.
- **The canvas** always shows **If the run fails**, the handler most workflows want. **Add handler** adds an empty **If the run succeeds**, **If the run is cancelled** or **Always** column; an empty one (other than **If the run fails**) can be removed. An empty handler does nothing when the workflow runs.

## Consequences

- A migration adds `runs.cancelling`. Step workers and script runners already only run steps while `cancel_requested` is false, so the handler's steps need no change there.
- `settings.timeout` still fails a run without running any handler, as before. Running `on_error` and `finally` on a timeout is a possible follow-up. A timeout while `on_cancel` runs ends the run cancelled.
- Older documents are unchanged: the new keys are optional, and with no `on_cancel` or `finally` a cancel behaves as before.
