---
status: live
last-verified: 2026-12-24
verified-by: >-
  Design review of the Remote Target transport at PR #349 HEAD (`229d8e97`).
  Source reviewed: `src-tauri/src/lever/remote/controller.rs` (plaintext `http://`
  dialing and bearer headers), `src-tauri/src/lever/remote/server.rs` (LAN listener
  and same-user bearer verification), `src-tauri/src/lever/remote/auth.rs`, and the
  Lever discovery/control types used by the controller. No network or cryptographic
  implementation was changed by this record; this is a design constraint, not a
  claim that a fix has been implemented.
---

# Remote Target LAN transport — blocked design constraint

## Decision

**Plaintext LAN bearer authentication is BLOCKED, not fixed.** The current
controller sends the paired device's long-lived Lever bearer token in an
`Authorization` header over `http://` for both the discovery probe and the SSE
stream. Network observers or an on-path attacker can copy that credential and
reuse it against the Target's same-user routes. HMAC proof alone does not make
this safe: a current-token proof still requires sending the token to Lever for
verification, and replay/current-token verification does not provide an
authenticated TLS peer identity.

Do not ship a direct-LAN authentication change based only on HMAC, a token-derived
TLS key, unauthenticated TLS, or a loopback relay. Each of those alternatives has
an independent security failure:

- **HMAC-only proof:** current-token/same-user verification still requires the
  token to reach Lever; it does not establish an authenticated channel or a safe
  rendezvous.
- **Token-derived Ed25519 TLS identities:** possession of the stolen token is
  enough to derive and impersonate the same identity. There is no authenticated
  rendezvous binding that identity to the intended device.
- **Unauthenticated TLS:** encryption without peer authentication does not stop
  credential or session interception.
- **Loopback relay:** a loopback-only relay does not provide LAN discovery and
  does not authenticate the remote peer.
- **Existing Lever fields:** settings, sync, and control payloads do not currently
  provide a suitable certificate identity or authenticated key-rendezvous field.

## Required coordinated protocol extension

A safe direct-LAN fix requires a coordinated Lever + desktop protocol extension
that provides:

1. an authenticated device identity and trust anchor established through an
   authenticated rendezvous, not derived solely from a bearer token;
2. distribution of that trust anchor to the controller before it sends any
   long-lived credential;
3. TLS for discovery probes, command routes, and the SSE stream, with peer
   verification and no redirect-based credential forwarding;
4. revocation, expiry, and re-pairing behavior for the new identity material.

Until that extension exists, the transport finding remains open. The command and
event isolation changes in this branch reduce cross-target state contamination;
they do not claim to solve LAN credential confidentiality.

## Related implementation boundary

The Remote command policy refuses known local-data IPC commands while a target is
selected. The frontend disables local Tasks and Workflows doors and skips local
auxiliary reads on Remote. These changes prevent local state from being mistaken
for the selected target; they are independent of the blocked transport design.
