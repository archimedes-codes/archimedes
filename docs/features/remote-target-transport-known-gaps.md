---
status: live
last-verified: 2026-12-24
verified-by: >-
  Implementation review at `08341740`; the Lever wire contract was checked against
  the local `lever-remote-switcher` commit `fc4da26` and its TLS-pin addendum.
---

# Remote Target LAN transport — pinned TLS and remaining lifecycle boundaries

## Decision

**Plaintext LAN bearer authentication is no longer used by this branch.** The
Target requires a persisted TLS identity and publishes the matching versioned
SPKI pin in each presence beat. The Controller requires that pin and uses
HTTPS-only, exact-SPKI clients for the discovery probe, SSE stream, JSON routes,
and long-running prompt routes. Redirects are refused. CA-chain, certificate
expiry, and hostname checks are intentionally skipped: the self-signed leaf is a
container for the pinned key, and rustls also verifies the TLS handshake
signature with ring's algorithms. The existing same-user bearer verification
remains the route authorization layer.

The Lever side of the coordinated extension is present in local commit
`fc4da26`: `tls_spki_pin_sha256` uses `sha256:v1:` plus 43 unpadded base64url
characters encoding a 32-byte digest. Lever's production safeguard requires an
authenticated HTTPS channel before distributing or accepting a pin. The desktop
does not independently know `LEVER_ENV`; legacy no-pin relists therefore remain
readable on development HTTP, but a Controller refuses a target without a pin
rather than falling back to plaintext.

## Remaining lifecycle boundaries

- **Production channel trust:** pin distribution still depends on Lever's
  authenticated-HTTPS production guard. A non-production or misconfigured
  Lever deployment is not a reason for the desktop to invent a plaintext
  fallback.
- **Revocation and re-pairing:** the TLS identity persists independently of the
  Lever credential. Existing managed bearer verification refuses after
  credential replacement or removal, and a changed presence pin is learned on
  the next discovery. There is no separate TLS-key rotation/revocation protocol
  beyond persisted identity, presence lease expiry, and the next beat.
- **Platform proof:** Windows GNU type-checking is available locally; Windows
  runtime behavior and macOS-only behavior still require CI coverage.

## Related implementation boundary

The Remote command policy refuses known local-data IPC commands while a target is
selected. The frontend disables local Tasks and Workflows doors and skips local
auxiliary reads on Remote. These changes prevent local state from being mistaken
for the selected target; they are independent of the transport design.
