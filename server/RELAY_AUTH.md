# Relay account authorization

The broker requires an account service configuration before startup. Every direct rendezvous checks for an active account before looking up a control code. Every connection and reconnect checks the current account and relay grant before opening a session. Missing tokens, invalid or disabled accounts, account service errors, redirects, malformed responses, and missing configuration fail closed. P2P needs a valid account. Sustained media and file relay require explicit relay permission. A bounded assisted connection is available after direct negotiation.

Configure the broker process with the following environment variables.

- Set `AIRHAND_AUTH_URL` to the HTTPS base URL of the account service. The broker requests `/v1/me` below this base. A co-located service may instead use `AIRHAND_AUTH_LOCAL_PORT`, which targets IPv4 loopback. The service refuses to start when both settings are absent or invalid.
- Manage per-account relay permission through `yunshu-allowlist`, then select its relay permission menu. Existing and newly created accounts default to P2P-only. Granting or revoking permission takes effect on the next connection request.

The account endpoint must return HTTP 200 and a JSON object with a string `id` and a boolean `relay_allowed` set to `true` for an authorized account. Missing fields, false, and string values are denied. The broker sends the token only as a Bearer authorization header over HTTPS for public services or the explicitly configured loopback endpoint. Redirects are disabled. Authorization requests have bounded token and response sizes, a short timeout, and a concurrency limit. The broker does not log tokens.

When both full relay and assistance are denied, no broker session is created, so no application streams or datagrams can be relayed for that request. Devices can still use native LAN or Tailscale direct listeners without creating a broker session.

## Direct connection negotiation

Account checks are always enabled. Controllers send an account token only to their configured, pinned first-party broker. Missing, invalid, disabled or unverifiable accounts receive `AccountRequired` before any device lookup. A valid P2P-only account can negotiate a direct connection. Relay permission is checked independently for each relay attempt. Older clients that cannot send a token must be upgraded before deploying this broker version. Direct connections to a paired device by its LAN or Tailscale address still authenticate the device using Noise and the host pairing policy independently of the broker.

The version handshake advertises `direct_lookup` when the broker supports direct endpoint discovery. Controllers can request a short Noise rendezvous using a control code and the existing resume credential. The host applies its usual device identity and pairing gate before returning encrypted LAN, Tailscale and STUN listener candidates. Successful pairing is retained for the subsequent direct connection.

The rendezvous runs on the controller's persistent signal connection so offline notifications and resume handling survive the lookup. It creates no application session or media lanes. Each lookup expires after eight seconds and allows at most eight frames, four KiB per frame and sixteen KiB total. There are global, per-host and per-controller limits. Cancellation, disconnection and expiry release the pending state.

Controllers try saved device identities and discovered local endpoints first, followed by authenticated endpoint lookup. The peers exchange bounded endpoint candidates after authentication and send short NAT keepalives from their advertised sockets. Public direct connections reuse the socket that supplied the STUN candidates. Authorized accounts can fall back to a broker session and its existing public NAT traversal. A new controller can opt into assistance only after completing an authenticated lookup and failing to dial the advertised addresses. The broker requires an explicit boolean false relay grant, verifies the account again, and consumes the lookup ID once within 15 seconds on the same signal connection. The account, device code and host connection must still match. The host still verifies the pairing and the controller pins the authenticated identity.

Assistance lets the original QUIC sockets negotiate a direct path. Video streams and all datagrams share a 12 second / 6 MiB startup allowance. The server rejects file streams for these sessions. Ordered control and clipboard streams remain rate limited (32 and 8 KiB/s per direction) because peers keep these streams open while direct media is active. If no direct transport is established, the controller ends the session after a short grace period with DirectRequired. Legacy clients and missing or malformed relay grants cannot opt into assistance. Account rooms and ScanDrop grants are unchanged.

## Account transfer rooms

Any valid account can obtain its account transfer room through the pinned TLS signal connection. Room credentials derive from the verified account ID and the broker's persistent key. This operation does not grant relay authorization. Keep the broker database and key when upgrading so device ownership and account room credentials remain stable.

The broker also returns a short-lived, signed WebSocket admission ticket for this room. The ticket binds the room ID, expiry and verified relay grant. Account-room clients obtain a fresh ticket on reconnect and send it in their first `room-auth` message over TLS. The service verifies it before sending `welcome` or exposing the room's peers. The ticket never appears in a share link.

Install the matching ScanDrop integration with `server/scripts/configure-scandrop-relay.py`. Supply `--service-root`, `--broker-db` and `--service-uid`. Run once to validate the installed scripts, then use `--apply --backup-dir` with a new rollback directory. Restart the WebSocket service after applying. Its signing key is domain-separated from the broker key. The WebSocket service permits bounded signalling for every device and accepts file payloads only on connections admitted with relay permission. Each reconnect checks the latest account grant.

## Account service integration

`server/scripts/configure-auth-relay.py` integrates the current account service and the `yunshu-allowlist` admin tool. Pass the account service directory with `--auth-root` and the installed tool path with `--admin-cli`. A dry run validates both modified scripts. Applying requires `--apply` and `--backup-dir`, which creates rollback copies before atomic file replacement. Restart the account service after applying.

The admin endpoint `POST /v1/admin/users/{id}/relay` requires existing administrator authentication and a JSON boolean `allowed`. The existing account record stores `relayAllowed`, while `/v1/me` and the admin user list expose `relay_allowed`. The integration preserves user sessions and account data. No account receives relay permission during installation.
