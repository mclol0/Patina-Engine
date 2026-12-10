> **Retired design.** Patina ships as a standalone engine and editor. This document is historical and must not be used to design or integrate engine features. See the [current roadmap](../../TODO.md).

# Patina's public browser player

**Decision · 2026-11-30.** A creator publishes a project. The Hub chooses which JavaScript loader and WebAssembly player run it. The same rule applies to private previews, unlisted links and public games. A hosted preview opened by a collaborator crosses the same trust boundary as a public launch.

## Who controls what runs

| Input | Authority and handling |
| --- | --- |
| First-party HTML, JavaScript, Wasm and optional workers | An operator build creates immutable assets. The trusted runtime catalog binds their identities and digests to supported engine/language versions, and the host resolves the entry. Only the operator release pipeline can promote a runtime or change these bindings. |
| Maps, prefab data, Patina Script, media and dependencies | The creator supplies typed content with a stable entry-scene ID. An isolated ingestion job validates the declared schema, references, file kinds and pinned library content, then compiles source with the service-selected Patina compiler. Decode and normalize supported media before serving it. User-uploaded executable formats, HTML documents, remote loaders and active markup are rejected as public content. The same checks apply transitively to libraries. |
| Account and game authority | The Hub owns the account session, creator actions, access decisions, friends and publishing. A game receives only the scoped capabilities it needs for this release and play session. An authoritative multiplayer server verifies allowed game actions independently of the client. |

**Release identity.** Pin the validated content digest, approved runtime ID, compiler/language version and canonical dependency set together. The launch service resolves those identities from trusted records. A creator's filename, MIME type, extension, checksum or claim of being an operator build cannot authorize an executable. Compare downloaded runtime artifacts to digests from an independently authenticated catalog. A digest check alone establishes byte equality; it cannot establish that a program is safe.

**Process boundary.** Host account pages and game execution on separate sites with separate credentials. The player site has no Hub account cookie and no privileged account API access. Serve a platform-owned bootstrap inside a sandboxed frame with only the browser capabilities required for supported gameplay. Pin response policies for scripts, workers, connections, frames and embedding. Deny navigation of the parent, pop-ups, downloads and powerful device permissions by default. Serve content as data from controlled routes with explicit types. Give different games separate storage namespaces and validate release identity on every platform bridge operation. The Wasm runtime follows the embedding browser's security policies and can use capabilities exposed by its host. [WebAssembly security model](https://webassembly.org/docs/security/) · [HTML iframe sandbox](https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-sandbox) · [Content Security Policy](https://www.w3.org/TR/CSP3/) · [Permissions Policy](https://www.w3.org/TR/permissions-policy-1/)

**Gameplay capabilities.** Begin with render, audio after user activation, input, state scoped to this game, and a fixed set of typed Patina actions. A multiplayer join ticket is short-lived, restricted to its game/release/session, and obtained for an authorized launch. Keep account credentials and join secrets out of share URLs and logs. Constrain ingestion size, decoded asset dimensions, dependency depth, runtime memory, script work per tick and host calls. Choose limits using measured ordinary projects and verify graceful cancellation. Keep secrets and authorization decisions on the service.

**Withdrawal and recovery.** A runtime or content release can be withdrawn by ID. New launches and session admissions stop, and the catalog can select a known-good revision. Define the handling of already-running sessions separately and test the transition. Explain the limits of revocation for downloaded offline content. Keep operator approval and release history so a reported game can be traced to the exact runtime and content.

## Evidence before public uploads

1. Publish and play a legitimate sample containing a map, a Patina behavior, sprite and sound. Run it in the production-equivalent sandbox on verified browser backends. Record the runtime and content IDs, response policies and which origins the player contacted.
2. Verify the upload API accepts just the declared content kinds. Unsupported entry types, unknown actions, incompatible dependencies and oversized ordinary fixtures produce an actionable rejection and leave the prior published release active.
3. In two independent accounts and two games, verify that each receives only its own game state, permitted content and scoped session. A platform-owned test instrument records that the frame has no account cookie, publishing authority or privileged browser capabilities. Exercise access changes from public through unlisted to private.
4. Confirm the browser bootstraps exactly the promoted runtime. Compare the actual bytes with a trusted release record, reject a mismatched digest and verify the upload role cannot promote an operator runtime. Test withdrawal, rollback and launch retry.
5. Have a reviewer independent of the implementation inspect the ingestion path, content interpreter, bridge, deployment headers and account boundaries. Record the exact versions, test date, limitations, and the owner who can suspend publishing and respond to reports.

## Local rehearsal, 2026-11-30

The trusted `patina-ui-audio` 0.1.0 bundle (SHA-256 `847ee792f3538db029633ccbc64d22d2fc58ef5cd214b4454569f960b42aeee6`) ran on Windows in Chrome 158. A synthetic account page on `localhost` embedded a sandboxed player on `127.0.0.1`. The operator supplied the entry document and integrity-pinned bootstrap, and served the known JS module and Wasm at digest-bound locations. Package-provided HTML was excluded. Each hardware backend passed 14 checks.

| Observed | WebGPU and WebGL2 results |
| --- | --- |
| Launch and input | A labeled **Play** button inside the player gave it user activation. Its first click started the audio context with 48 kHz stereo. Subsequent gameplay input changed the rendered frame and selected battle music. GPU auto-start had previously attempted focus before user activation; use the in-frame button and retain the browser restriction. |
| Account boundary | The synthetic host-only account cookie appeared on a same-site account request and on zero player requests. The browser identified the frame request as cross-site and sent no referrer. Camera, microphone, location and focus without user activation were disabled. |
| Policy and errors | No final CSP or browser-permission violations, application exceptions or failed network requests. The script policy allowed the operator bootstrap and required Wasm compilation while excluding generic JavaScript evaluation and inline scripts. |

This was an HTTP loopback rehearsal with a known first-party game. Production HTTPS, headers and caching through the deployed CDN, public content ingestion, a trusted runtime catalog, bounded script execution, release withdrawal and independent review remain open. Test additional supported browsers and any cross-origin-isolated multithreaded build separately. Community-authored JavaScript, Wasm modules and native plugins would require a separately designed execution lane and new review.
