# Queue recovery handoff requirements

Recovery inspection is read-only. The Windows `experimental-batch` feature also
provides explicit recovery and archive commands. Recovery registers only
identity-verified sources, preserves current settings and does not start a batch
or authorize original-file actions. Archival is a separate user action. Default
builds leave those commands unavailable.

Current Tauri checkpoint writers record a full source fingerprint including
SHA-256. Older five-field records have no content hash and remain unverified;
they must not be promoted to verified by a later filesystem observation.

The handoff must continue to satisfy these requirements:

1. Validate the complete checkpoint and its held identity, then select only
   user-requested states. Require an exact, complete saved fingerprint and a
   fresh matching source snapshot. Preserve each failed or changed source as an
   individual error and preserve the checkpoint on every failure.
2. Retain source read pins across the final checkpoint revalidation and an
   atomic catalog update. Keep the expected fingerprint with each registered
   catalog entry, and require batch preflight to compare a fresh snapshot with
   that same fingerprint. A path-only catalog entry is insufficient: its file
   can change between recovery and conversion.
3. Coordinate the catalog handoff and checkpoint archival with the same batch
   and original-action exclusion gate. Register no sources after cancellation
   or a changed checkpoint. Do not restore settings, conversion overrides, or
   original-file actions implicitly; reviewed choices need separately verified
   source identity and an explicit, safe frontend contract.
4. Provide a separate explicit archive operation before a new batch can start.
   Use an identity-checked, same-directory, no-clobber operation for the
   app-owned checkpoint, retain an independently verifiable archive, and make
   both pre- and post-rename interruption outcomes discoverable for review.
   Respect bootstrap's archive count and size bounds. Never overwrite or delete
   the only verified checkpoint, and never resume an action during recovery.
5. Test mixed unchanged/changed/missing sources, concurrent batch or source
   mutations, cancellation and timeouts, catalog conflicts, archive collisions,
   crashes before and after each durable transition, and restart with legacy or
   malformed records using disposable fixtures only.

The renderer keeps its existing settings and existing per-file overrides when
recovery is requested. The checkpoint remains in place until the user explicitly
archives it; archived checkpoints remain available for read-only review.
They cannot currently be requeued from the archive inside the application.

The recovery worker requests cancellation after 120 seconds and waits for the
worker to finish before reporting a result, so a late catalog commit is never
reported as a timeout failure. A filesystem call that does not return can still
delay that response indefinitely. A hard time limit requires isolating the
read-only preparation in a cancellable process and keeping catalog commit in
the parent after the child has exited.
