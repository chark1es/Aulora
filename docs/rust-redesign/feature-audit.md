# Aulora feature audit for a Rust rebuild · revision 16

Source baseline `2eac6599`. This is a static audit of shipped surfaces, public operations and deployment tools. It does not certify live installs, provider access, load, media quality or device delivery. Development previews, historical reports and experiments are excluded. The [architecture](architecture.md) defines delivery and release gates. Verdicts below are proposals unless covered by D1–D17.

## Binding owner decisions · 16 December 2026

| Decision | Commitment |
| --- | --- |
| D1 · Design | Ember Loam. **Owner amendment · 16 December 2026.** Use an icon rail for features, a simplified title-bar server switcher and a separate Chat tab view. Hide the server list by default and offer “Show server list” in the account menu. The frozen reference is [01g Ember Loam](../../mockups/rust-app/01g-ember-loam.html). |
| D2 · Platforms | Build GPUI desktop on macOS, Windows and Linux first, then Rust-authored UIKit via objc2 on iOS. Commit to Android only if the generated JNI bridge passes its spike. Web follows later. |
| D3 · Backend | Build Rust axum and Postgres alongside desktop from milestone 0. Replace Convex in one coordinated breaking release. |
| D4 · Desktop documents | **Amended by D15 and D16.** Limit Drive access to selected or app-created files and push ordinary changes in place. The first Rust desktop release requires Google Picker, in-place Docs, Sheets and Slides editing, Aulora DOCX, XLSX and PPTX editing, PDF annotation and export, and two-way Drive sync for linked Office files and PDFs. |
| D5 · All Rust | All Aulora-authored code is Rust. Approved dependencies are PostgreSQL, OS frameworks (including UIKit, Android, AppKit and Win32), generated Java/JNI and Objective-C glue, PDFium, libwebrtc, the LiveKit server, sandboxed LibreOffice for Office fidelity, CSS and browser glue for the later web client, and every D11 dependency under the same tracked license inventory. Inference runtimes and bot interpreters remain open. |
| D6 · Calls | Route every call, including 1:1, through self-hosted LiveKit. Retire peer mesh. Disable calling without LiveKit. Gate release on an operator cost and bandwidth benchmark. |
| D7 · Launch auth | Require TOTP two-factor authentication with backup codes, self-service password reset by email and email verification at launch. Outgoing SMTP is a launch dependency. |
| D8 · Import | Operators upgrade to the final 1.x bridge release first. Only that latest 1.x release can feed the one-time import. |
| D9 · Release | Release 2.0 to self-hosters only when desktop, iOS, Android (or its approved fallback) and web all work. Support 1.x with security fixes only until then. D2 sets build order. All platforms switch together. |
| D10 · Scope | Keep full 2.0 scope, including all D4 editing and the D9 simultaneous release, despite the earlier 6–12 person-year estimate. Revisit scope at the M0 review using measured AI-agent implementation pace, with actual effort against estimate for each package. |
| D11 · Dependencies | D5 also permits coturn, MinIO / S3-compatible storage, nginx reverse proxy, Firebase Cloud Messaging (FCM), AndroidX/Jetpack including RecyclerView, SQLite for the local cache on every desktop OS, and vetted Rust crates bundling C or assembly such as ring or aws-lc-rs. Track every dependency and bundled component in the license inventory. |
| D12 · Save conflicts | **Amended by D15** because Drive history cannot guarantee recovery of every write. Keep sync recovery under D16 separate from saves. Use a server compare-and-swap against the opened head in one Postgres transaction. Append a stale save as a sibling, leave the head intact and show the editor a conflict to resolve. |
| D13 · Drop 1.x compatibility in 2.0 clients | 2.0 clients neither connect to 1.x servers nor offer legacy web access. Keep the profile for use after upgrade and show “This server runs Aulora 1.x. Ask its operator to upgrade to 2.0.” Keep the final 1.x bridge and D8 import, in-place app replacement and the update notice for old clients on upgraded servers. D9 is unchanged. Continue 1.x security fixes until 2.0 ships. |
| D14 · Convex guide scope | Apply the Convex guide to `packages/convex`, Convex client subscriptions in `apps/*` and `packages/core`, Convex dependencies and engine images, and Convex deployment and update scripts. Rust backend work under `rust/server` follows the M2/M5 benchmark and evidence requirements in the Rust architecture instead. |
| D15 · File ownership and sync | Aulora owns Word, Excel, PowerPoint and PDF bytes in S3/MinIO with Postgres metadata and an authoritative append-only log per file. Keep every version under operator retention at least as long as the conflict window. Link individual files for two-way Drive sync. Keep divergent Drive versions as Aulora siblings. **D16 governs pushes and conflicted copies.** Google Docs, Sheets and Slides stay in Drive without conversion. Use only Picker and `drive.file` for Drive access. Q5 is closed. |
| D16 · In-place Drive push | Push to the linked ID. Drain changes and verify head and checksum again before the final chunk. A competing Drive edit can still lose its place as head. Establish the upload, inspect its interval and commit the verified upload as the common pair. Continue sync with later changes. Start a new unresolved branch for each push’s captures off its pre-check base. Notify the editor and reachable Drive authors, with an audited fallback. Record missing or unverifiable history as a gap. Only pre-push divergence freezes the pair for delivery of one conflicted copy. |
| D17 · Drive revision deletion | Aulora may permanently delete an old Drive revision only if Aulora pinned it, the job record proves pin ownership, the verified bytes are stored in Aulora’s revision log and the conflict branch is resolved. **Owner amendment · 21 December 2026.** Live Drive grants cannot prove pin ownership, so this rule applies only to synthetic fixtures. On live grants Aulora never deletes or unpins a Drive revision. Never unpin any revision. Never delete anyone else's or any unattributed pin. Before linking, disclose that each capture permanently keeps one old Drive version pinned, using one of the file’s 200 pin slots and its Drive storage, and that Aulora keeps its own copy and never removes versions from Drive history. |

**Scope of revision 16.** This plan governs M0a–M0c (desktop shell, server round trip and import). Checkpoints A and B are independent of the [Drive sync entry gate](architecture.md#drive-sync-entry-gate). After B, M0e may proceed independently. M0d and M0f each require B. The council accepted the gate on 21 December 2026. M0g follows Checkpoint C.

**Keep one workspace per server.** Switch installations in the title bar. Use the icon rail for Chat, Meetings, Board, Notes, GitHub, Calendar and Drive. Each Chat tab has its own directory. Keep search, active call controls and settings accessible across features. Preserve operator switches and permissions when promoting addons. Start Meetings from Scheduled, guests and transcripts. Start GitHub from the Board browser. Calendar and Drive need new provider connections.

**178 audited capabilities** · 63 Port as-is · 88 Port and improve · 18 Merge into a new section · 6 Cut · 3 Open

## Inventory

“Port as-is” preserves behavior when the target platform ships. Aulora application code moves to Rust. See the [dependency exceptions](architecture.md#what-all-rust-covers). Desktop, both phones (including any approved Android fallback), web and browser guest entry must all pass before cutover. Calls on phones have everything that 1.x has, in the order of [the iPhone's plan](ios-client.md#calls). “Open” requires owner review.

One row counts one independently scoped capability, including closely related actions. S means a contained UI or rule, M spans storage or multiple surfaces, L involves a protocol, complex state, platform integration or migration. Size estimates the work to preserve current behavior, even for cuts. A merge retains the feature in the named destination. Improvements name additional work. Paths are relative to the repository root, with these prefixes to keep tables narrow.

| Prefix | Directory | Prefix | Directory |
| --- | --- | --- | --- |
| B | `packages/convex/convex/` | C | `packages/core/src/` |
| W | `apps/web/src/` | U | `apps/web/src/components/` |
| M | `apps/mobile/src/` | D | `apps/desktop/src-tauri/src/` |
| I | `infra/docker/` | P | `apps/docs/` |

### Connections, identity and membership

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| A01 Server discovery by web URL, origin normalization, strict well-known contract and live config | `C/server-url.ts`, `C/well-known.ts`, `I/setup/well-known.mjs`, `B/server.ts` | L | Port and improve — keep strict legacy discovery and add separate same-origin Rust discovery |
| A02 Add, remember, switch and forget independent servers and accounts across clients | `C/profiles.ts`, `U/WorkspaceMenu.tsx`, `M/lib/profiles.ts` | L | Port and improve — import saved profiles and active selection from WebView localStorage or Expo AsyncStorage once, rediscover and reauthenticate. Keep 1.x profiles blocked under [D13](architecture.md#discovery-and-version-gate) until their operators upgrade. Isolate tabs, search and drafts by account and origin. On the web, the other servers are only a list of links |
| A03 Stalled connection recovery offers retry, switch or confirmed local removal | `U/ConnectionRecoveryActions.tsx`, `M/components/ConnectionRecoveryActions.tsx` | S | Port as-is |
| A04 Client version prompts, mandatory block and platform-specific upgrade actions | `C/client-version.ts`, `U/ClientVersionGate.tsx`, `M/components/ClientVersionGate.tsx` | M | Port and improve — deliver the update notice to fresh and saved 1.x profiles throughout 2.x, including stale sessions via HTTP 401. Test signed update, signed apt repository upgrade, store and reload actions plus [offline bridge export destinations](architecture.md#client-replacement-during-cutover) |
| A05 Session restore, refresh, reconnect and sign-out across Better Auth and Convex | `B/auth.ts`, `C/provider-auth.ts`, `U/SessionGate.tsx`, `M/lib/auth-client.ts` | L | Port and improve — invalidate every pane on logout and keep drafts through transient refresh errors |
| A06 Local registration and password login with server minimum and provider availability | `B/auth.ts`, `B/lib/env.ts`, `U/SignInScreen.tsx`, `M/components/SignInForm.tsx` | M | Port and improve — ship local email verification and self-service password reset by email on every platform at launch |
| A07 GitHub, Google, Microsoft and Apple sign-in with same-email linking and provider verification rules | `B/auth.ts`, `B/lib/authLinking.ts`, `B/lib/env.ts` | L | Port as-is |
| A08 Custom OIDC discovery, scopes, optional email trust and group-to-role mapping | `B/lib/oidc.ts`, `B/auth.ts`, `U/admin/instance/OidcProviderForm.tsx` | L | Port as-is |
| A09 Desktop/mobile system browser handoff with transaction, challenge, expiring one-use exchange and workspace-bound callback | `B/nativeAuth.ts`, `B/nativeAuthHandoff.ts`, `C/native-auth.ts`, `M/lib/auth-handoff.ts`, `D/deep_link.rs` | L | Port and improve — add verified return links where deployments support them |
| A10 First owner claim by expiring setup token or automated seed, with pre-claim signup blocked | `B/setup.ts`, `B/setupState.ts`, `U/SetupScreen.tsx`, `I/setup/initialize.mjs` | L | Port as-is |
| A11 Account creation switch, domain restrictions and separate open versus invite-only membership gate | `B/lib/authPolicy.ts`, `B/joinAccess.ts`, `U/admin/WorkspaceSettings.tsx`, `U/JoinGate.tsx` | M | Port as-is |
| A12 Shareable invite links, email-bound single use and generated or custom codes with expiry, use caps, address locks and admin notes | `B/invites.ts`, `B/lib/inviteState.ts`, `U/admin/invites/` | M | Port as-is |
| A13 Inspect and redeem after sign-in, normalize codes, throttle attempts, track users, revoke or delete hashed invites | `B/invites.ts`, `W/routes/RedeemRoute.tsx`, `apps/mobile/app/invite/` | M | Port as-is |
| A14 Email/domain allowlist bypasses invites after provider verification or emailed challenge | `B/inviteAllowlist.ts`, `B/joinAccess.ts`, `U/join/` | M | Port as-is |
| A15 Self-service account deletion on mobile, including nonmembers. Personal state is cleared and shared history retained | `M/lib/session-account-actions.ts`, `M/components/JoinGate.tsx`, `B/accountDeletion.ts`, `B/owners.ts` | L | Port and improve — revoke grants and erase caches. Desktop and web scope pending |
| A16 Better Auth `twoFactor()` enabled server-side without client enrollment or challenge UI | `B/auth.ts`, `M/lib/auth-client.ts` | L | Port and improve — preserve existing protection and ship TOTP enrollment, challenge and single-use backup codes on all clients at launch (D7) |

### Workspace, roles and conversation access

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| R01 Permission-filtered workspace settings and separate owner-only instance controls | `U/admin/sections.ts`, `U/admin/instance/`, `B/lib/instance.ts` | M | Port as-is |
| R02 Peer owners, promotion, demotion, live last-owner checks and interrupted deletion recovery | `B/owners.ts`, `B/lib/ownerLiveness.ts`, `U/admin/MemberDetail.tsx` | L | Port and improve — require fresh authentication for owner changes |
| R03 Workspace name, description, generated icon seed and uploaded logo | `B/server.ts`, `U/admin/WorkspaceBranding.tsx`, `M/lib/branding.ts` | S | Port as-is |
| R04 Role creation, order, color preview, separate display, assignments and removal | `B/roles.ts`, `B/members.ts`, `U/admin/RoleEditor.tsx`, `M/components/admin/` | M | Port as-is |
| R05 Everyone baseline, combined 64-bit grants, administrator, role hierarchy and grant ceilings | `C/permissions.ts`, `B/lib/permissions.ts`, `B/roles.ts` | L | Port and improve — show effective rights and why an action is denied |
| R06 Category and channel member/role overrides with inherit, allow, deny and reset | `B/lib/overrides.ts`, `B/categories.ts`, `B/channels.ts`, `U/admin/OverridesEditor.tsx` | L | Port as-is |
| R07 Member management, nickname changes, kick, timeout, permanent and temporary bans with reason and expiry, ban list and unban | `B/members.ts`, `B/lib/bans.ts`, `U/admin/MemberManager.tsx`, `M/components/chat/MemberActionsSheet.tsx` | M | Port as-is |
| R08 Paged audit trail, actor, target, metadata and event details with configurable pruning | `B/auditLog.ts`, `B/lib/audit.ts`, `U/admin/AuditLogViewer.tsx` | M | Port and improve — add actor, action and date filters |
| R09 Enable Kanban, Notes, Scheduled, guests and transcription separately from role grants | `B/addons.ts`, `B/schema.ts`, `U/admin/AddonsSettings.tsx` | M | Port and improve — add integration controls and explain disabled versus inaccessible sections |
| R10 Addons chooser in the web sidebar and mobile hub | `U/chat/AddonsMenu.tsx`, `M/lib/addons.ts`, `M/components/chat/HubPane.tsx` | S | Cut — duplicates the new section navigation |
| R11 Text, announcement and voice channel creation, rename, topic, archive and restore | `B/channels.ts`, `U/chat/CreateChannelModal.tsx`, `U/chat/EditChannelModal.tsx` | M | Merge into a new section — Chat & Calls |
| R12 Join, leave, switch privacy, select or remove private members and block users from channels | `B/channels.ts`, `B/lib/channels.ts`, `U/chat/ChannelMembersModal.tsx` | L | Port as-is |
| R13 Categories, uncategorized channels, drag ordering, rename, deletion and channel moves | `B/categories.ts`, `B/channels.ts`, `U/chat/use-category-drag.ts`, `U/chat/use-channel-drag.ts` | M | Port and improve — add keyboard and touch move commands alongside drag |
| R14 Create or reuse one-to-one and group DMs with up to ten participants (`MAX_GROUP_DM_MEMBERS`) | `B/channels.ts`, `U/chat/NewConversationDialog.tsx`, `M/components/chat/NewConversationSheet.tsx` | M | Merge into a new section — Chat & Calls |
| R15 Personal DM/group pins, hide and restore channels, copy channel links | `B/channels.ts`, `B/notifications.ts`, `U/chat/sidebar-menus.tsx`, `C/chat/dm-pins.ts` | M | Port and improve — resolve links into the correct workspace and pane |
| R16 Incomplete grants for emoji management, member audio, moves and embeds | `C/permissions.ts`, `B/calls.ts` | M | Open — preserve bit positions and review the grant plan below |

### Messaging, threads and reactions

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| C01 Live conversation tail, older pages, retained previous conversation and jump-to-context highlighting | `B/messages.ts`, `C/chat/channel-tails.ts`, `U/chat/MessageList.tsx`, `U/chat/reveal-message.ts` | L | Port and improve — share subscriptions and preserve scroll anchors per pane |
| C02 Send text or attachments alone, validate 4,000 characters (`MESSAGE_MAX_LENGTH`) and ten files (`MESSAGE_MAX_ATTACHMENTS`), rate-limit and surface failures | `B/messages.ts`, `C/message-limits.ts`, `U/chat/Composer.tsx` | M | Port as-is |
| C03 Safe inline bold, italic, links, code and fenced blocks on both renderers | `C/chat/rich-text.ts`, `U/chat/RichText.tsx`, `M/components/chat/RichText.tsx` | S | Port as-is |
| C04 Per-device scoped web drafts and submission clearing | `W/lib/drafts.ts`, `U/chat/Composer.tsx` | M | Port and improve — coordinate simultaneous editors and restore mobile drafts |
| C05 Persistent offline queue, foreground retries, failure feedback and discard | `C/outbox/`, `W/lib/outbox-store.ts`, `M/lib/outbox-flush.ts`, `M/components/chat/ChatPendingFailures.tsx` | L | Port and improve — deduplicate retries by stable send ID across reconnects |
| C06 One-time recovery of unscoped drafts and text from the legacy IndexedDB outbox | `U/LegacyRecoveryNotice.tsx`, `W/lib/legacy-storage.ts` | S | Cut — offer local export through the bridge before replacement. Keep the active C05 queue |
| C07 Quoted replies and navigation to the original message | `B/messages.ts`, `U/chat/MessageList.tsx`, `M/components/chat/MessageRow.tsx` | M | Port as-is |
| C08 Copy, edit, moderate and soft-delete messages with redacted tombstones | `B/messages.ts`, `U/chat/message-menu.tsx`, `M/components/chat/MessageActionsSheet.tsx` | M | Port as-is |
| C09 User, role, channel and category autocomplete, permission-aware recipient expansion and highlighting | `C/chat/mentions.ts`, `C/chat/mention-suggestions.ts`, `B/lib/messageRecipients.ts` | L | Port as-is |
| C10 Permission-gated @here and @everyone, separate ping limits, presence filtering and no new pings on edit | `B/lib/broadcastMentions.ts`, `B/messages.ts`, `C/chat/mentions.ts` | L | Port as-is |
| C11 Shared pins, quiet system event, paged pin browser, unpin and jump to old messages or thread roots | `B/messages.ts`, `U/chat/PinnedMessagesPanel.tsx`, `U/chat/SystemEventRow.tsx` | M | Port as-is |
| C12 Emoji picker, quick and custom reactions, counts and per-user toggles on messages and replies | `B/reactions.ts`, `U/chat/EmojiPicker.tsx`, `U/chat/ReactionChips.tsx`, `M/components/chat/ReactionRow.tsx` | M | Port as-is |
| C13 Thread roots, reply summaries, paged replies, attachments and message actions | `B/messages.ts`, `U/chat/ThreadsPanel.tsx`, `M/components/chat/ThreadModal.tsx` | L | Port and improve — make a thread independently addressable in any pane |
| C14 Also send to channel posts a separate text copy after the reply, reporting partial failure | `C/chat/thread-send.ts`, `W/lib/send-thread-reply.ts` | M | Port as-is |
| C15 Participated threads inbox, mention-first paging, acknowledgement, capped badge and mobile recents | `B/lib/threadParticipants.ts`, `B/lib/threadInbox.ts`, `U/chat/ThreadsInbox.tsx`, `M/lib/thread-feed.ts` | L | Merge into a new section — Chat & Calls |
| C16 Read cursors, unread dividers, jump to first unread, mark read and bounded mention counts | `B/readStates.ts`, `C/unread.ts`, `U/chat/MessageList.tsx` | L | Port and improve — advance only for visible content and label partial counts |

### Files, search, people and presence

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| F01 File picker, paste and drop, attachment staging, image thumbnails and placeholders | `U/chat/Composer.tsx`, `W/lib/attachments.ts`, `C/blurhash.ts` | M | Port and improve — show per-file progress, cancellation and resumable uploads |
| F02 Finalize uploads, check actual size, seal originals, variants and metadata, bind to uploader, channel or board | `B/files.ts`, `B/lib/storageReferences.ts`, `B/messages.ts` | L | Port and improve — stream encryption and clean up abandoned plaintext staging |
| F03 Short-lived signed downloads, access checks and authorized metadata lookup | `B/lib/fileTokens.ts`, `B/files.ts`, `B/http.ts` | L | Port as-is |
| F04 Preview images, play audio/video after download, save other files | `U/chat/AttachmentView.tsx`, `M/components/chat/AttachmentView.tsx` | M | Port and improve — share a viewer with Drive and support authenticated range reads for large media |
| F05 Quick switcher and conversation search with keyboard shortcut and result navigation | `U/chat/SearchPanel.tsx`, `W/lib/shortcuts.ts`, `M/components/chat/SearchView.tsx` | M | Port and improve — search section titles and open results in the chosen pane |
| F06 On-device message and thread index, progressive archive reads, progress and old-context jumps. Web/desktop persist locally, mobile rebuilds in memory | `C/search/`, `W/lib/search-store.ts`, `M/lib/use-search.ts`, `B/messages.ts` | L | Port and improve — throttle backfill, encrypt persistent caches and purge revoked scopes |
| F07 Member search, paged directory, online/offline and separately displayed role groups | `B/members.ts`, `C/members-grouping.ts`, `U/chat/MembersPanel.tsx` | M | Port as-is |
| F08 Public profile, nickname, bio, generated or uploaded avatar and role colors | `B/members.ts`, `packages/avatars/`, `U/chat/MemberProfilePopover.tsx`, `M/components/chat/ProfileEditor.tsx` | M | Port as-is |
| F09 Private notes about another member, visible only to the author | `B/notes.ts`, `U/admin/MemberNote.tsx`, `M/components/chat/UserNoteSheet.tsx` | S | Port as-is |
| F10 Scoped presence, heartbeat, automatic idle/offline, manual states including DND and custom text | `B/presence.ts`, `C/presence-scope.ts`, `W/lib/use-presence-heartbeat.ts` | L | Port and improve — aggregate device activity without a heartbeat per tab |
| F11 Transient typing indicators with expiry and cleanup | `B/typing.ts`, `B/crons.ts`, `M/components/chat/use-composer-typing.ts` | S | Port as-is |

### Notifications and push

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| N01 Backend supports `level` (all, mentions, nothing) and `muteUntil`. UI offers mass-mention suppression and binary channel mute. Unmute resets to `all`. Badges count suppressed pings | `B/notifications.ts`, `C/unread.ts`, `U/chat/NotificationsSettingsSection.tsx` | M | Port and improve — build level and timed-mute controls, show effective preferences and restore the previous level on unmute |
| N02 Sound cues for messages, mentions and calls with preview, volume and per-event switches | `C/sounds.ts`, `U/chat/NotificationsSettingsSection.tsx`, `M/components/chat/SoundSettingsSection.tsx` | S | Port as-is |
| N03 Live foreground and unopened-channel alerts plus saved-workspace unread totals | `W/lib/use-unopened-channel-alerts.ts`, `W/lib/use-workspace-unread.ts`, `B/notifications.ts` | L | Port and improve — coalesce duplicate cues and suppress only for actually visible conversations |
| N04 Browser permission, service worker and content-free VAPID wakes for messages and ringing | `W/lib/web-push.ts`, `apps/web/public/push-sw.js`, `B/lib/webPush.ts`, `I/setup/vapid.mjs` | M | Port as-is |
| N05 Device registration, list, revoke, stale pruning and sign-out cleanup | `B/devices.ts`, `B/crons.ts`, `M/lib/push.ts`, `W/lib/web-push.ts` | M | Port and improve — show registered devices and last activity in Account |
| N06 Optional authenticated relay for opaque message/call wakes via APNs, FCM and UnifiedPush. Store clients register APNs/FCM | `B/lib/pushRelay.ts`, `infra/push-relay/src/`, `M/lib/push.ts` | L | Port as-is, but the server sends UnifiedPush itself, and the Android app registers for it |
| N07 Broadcast fan-out pages, eligibility checks, leased delivery claims, recovery and expiry | `B/notifications.ts`, `B/crons.ts`, `B/schema.ts` | L | Port and improve — persist continuation independently and deduplicate wakes at recipients |

### Chat & Calls and shared media

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| V01 Voice channel occupancy and pre-join, ad-hoc voice/video calls, DM/group ringing, answer, decline, leave and end | `B/calls.ts`, `U/voice/VoiceChannelView.tsx`, `U/voice/IncomingCallModal.tsx`, `M/components/voice/` | L | Merge into a new section — Chat & Calls |
| V02 Workspace calling, video, share and participant limits plus channel-level connect, speak, camera and stream grants | `U/admin/WorkspaceSettings.tsx`, `B/lib/calls.ts`, `B/calls.ts` | M | Port as-is |
| V03 Per-device seat, explicit takeover, joined-elsewhere state and generation checks against late signals or leaves | `C/voice/seat.ts`, `B/calls.ts`, `U/voice/SwitchDeviceCallModal.tsx` | L | Port and improve — one session owns media across all panes |
| V04 Heartbeats, stale seat cleanup, configurable solo timeout, warning, Stay and disconnect notice | `B/calls.ts`, `B/crons.ts`, `U/voice/CallAloneNotice.tsx` | M | Port as-is |
| V05 WebRTC peer mesh by default, Convex offer/answer, ICE, renegotiation and acknowledgement. Mobile uses react-native-webrtc | `B/calls.ts`, `W/lib/voice/peer-mesh.ts`, `M/lib/voice/webrtc.ts`, `C/voice/` | L | Port and improve — replace peer mesh and Convex signaling with Rust call control and self-hosted LiveKit for every call, including 1:1 |
| V06 STUN discovery and optional coturn relay with temporary credentials for restrictive networks | `C/voice/ice-servers.ts`, `B/turn.ts`, `I/coturn/` | L | Port and improve — add an operator connectivity test |
| V07 Optional LiveKit SFU for mic/camera above four participants (`SFU_CALL_THRESHOLD`) when everyone advertises support, with simulcast and mesh fallback | `B/callStreaming.ts`, `W/lib/voice/sfu-call-policy.ts`, `W/lib/voice/sfu-call.ts`, `I/livekit/` | L | Port and improve — remove the threshold and mesh fallback. Disable calling without LiveKit. Gate on reconnect, stale grants and measured operator cost and bandwidth |
| V08 Screen, window or tab sharing with optional sound, resolution and frame rate. Separate LiveKit share room or direct delivery | `W/lib/voice/screen-share.ts`, `W/lib/voice/sfu-room.ts`, `U/voice/StreamSettings.tsx` | L | Port and improve — qualify desktop screen/window capture and system sound with the selected transport. Browser tab sharing waits for web |
| V09 Call grid, duration, speaker and connection indicators, mute, deafen, camera, compact dock and return to stage | `U/voice/CallStage.tsx`, `U/voice/CallParticipant.tsx`, `U/voice/CallDock.tsx`, `U/voice/CallControls.tsx` | L | Port and improve — keep controls accessible beyond chat |
| V10 Mic, speaker and camera choice and resolution (`videoResolution`), gain, AGC (`autoGainControl`), levels, noise gate, echo cancellation, push-to-talk, mirroring and join defaults | `C/voice/settings.ts`, `U/voice/DeviceSettingsSection.tsx`, `M/components/voice/DeviceSettingsSection.tsx` | L | Port as-is |
| V11 Standard and enhanced on-device noise suppression with Web Audio worklets and WASM filters | `W/lib/voice/mic-pipeline.ts`, `U/voice/NoiseSuppressionSetting.tsx` | L | Port and improve — qualify native processing for latency, power and noise removal |
| V12 Separate Hush voice isolation model, consent, download, cache, deletion and fallback | `W/lib/voice/hush-model.ts`, `W/lib/voice/mic-pipeline.ts` | L | Open — measure usage and nearby-speaker privacy needs before retiring isolation |
| V13 Local background segmentation, blur and built-in or personal images | `W/lib/voice/effects/`, `U/voice/BackgroundSettings.tsx` | L | Port and improve — expose device capability and power cost before enabling |
| V14 Poor-network camera reduction, shutdown to preserve voice and manual undo | `W/lib/voice/stats.ts`, `W/lib/voice/call-engine.ts`, `U/voice/CallMediaNotice.tsx` | L | Port as-is |
| V15 Browser document or video picture-in-picture, automatic or manual depending on support | `W/lib/voice/pip.ts`, `W/lib/voice/video-pip.ts`, `U/voice/CallPictureInPicture.tsx` | L | Port and improve — use the desktop PiP window (audit D10) and requalify browser PiP in the web phase |

### Scheduled calls, visitors and transcripts

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| H01 Upcoming and past lists with local zone, open state, countdown, cancellation and join | `B/scheduledCalls.ts`, `U/scheduled/ScheduledCallsView.tsx`, `C/scheduled-calls-view.ts` | M | Merge into a new section — Meetings |
| H02 One-off scheduling, edit/cancel, title, description, UTC start, lead, duration, voice/DM channel or standalone room and person/role invitations | `U/scheduled/ScheduleCallDialog.tsx`, `B/scheduledCalls.ts`, `B/lib/scheduledCalls.ts` | L | Merge into a new section — Meetings, with a Calendar projection |
| H03 Authoritative join window, invite-only checks, channel room reuse, restricted takeover and end sweep | `B/calls.ts`, `B/lib/scheduledCalls.ts`, `B/crons.ts` | L | Port as-is |
| H04 Member waiting room, early arrival or knock, admit, decline, bulk early admission and automatic entry | `B/scheduledCalls.ts`, `U/scheduled/ScheduledWaiting.tsx` | L | Merge into a new section — Meetings |
| H05 Expiring, usage-limited guest links for live or scheduled calls, one-time display, list and revoke | `B/guestCalls.ts`, `U/voice/InviteGuestDialog.tsx`, `W/lib/guest/` | M | Merge into a new section — Meetings, also reachable during ad-hoc calls |
| H06 Account-free browser lobby, name/company, device check, waiting, retry, session resume and call-only audio/video | `W/routes/GuestCallRoute.tsx`, `U/guest/`, `B/guestCalls.ts` | L | Port as-is |
| H07 Host prompts, admit/deny, guest badges, removal, expiry and separate guest signaling | `U/voice/GuestLobbyPrompt.tsx`, `B/guestCalls.ts`, `B/lib/guestCalls.ts` | L | Port as-is |
| H08 Permission-gated transcription start/stop, live text, member and guest notice, opt-out, mute and resume | `U/voice/TranscriptionRuntime.tsx`, `U/voice/LiveTranscriptPanel.tsx`, `W/lib/transcription/`, `B/transcription.ts` | L | Port and improve — require clearly visible capture state on every participating client |
| H09 Separate Python transcriber, on-demand Parakeet ONNX model, tokenized 16 kHz (`SAMPLE_RATE_HZ`) mono PCM WebSocket streams, in-memory audio and speaker segment ingest | `infra/transcriber/app/`, `B/transcriptionHttp.ts`, `U/admin/TranscriptionSettings.tsx` | L | Port and improve — replace Python with a Rust service after wire compatibility and quality tests |
| H10 Transcript library, time offsets, speaker and guest labels, paged text, rename, correction, deletion and retention | `U/transcripts/`, `B/transcription.ts`, `B/transcriptionCleanup.ts` | L | Merge into a new section — Meetings, retaining independent transcript grants |
| H11 OpenRouter or custom OpenAI-compatible endpoint, private-network opt-in, connection test, model and secret, summary language/style, queued summary/title, edit and regenerate | `U/admin/TranscriptionSettings.tsx`, `B/transcriptionActions.ts`, `B/lib/summaryEndpoint.ts`, `U/transcripts/SummaryEditor.tsx` | L | Port and improve — disclose the destination before sending transcript text outside the workspace |

### Board, GitHub and Notes

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| K01 Multiple workspace/private boards, switcher, selected members, manager access and separate view/edit/comment/manage rights | `B/kanban.ts`, `B/lib/kanban.ts`, `U/kanban/BoardSettings.tsx` | L | Merge into a new section — Board |
| K02 Ordered columns, keyboard and drag reorder, colored labels and server-enforced work-in-progress limits | `B/kanban.ts`, `U/kanban/ColumnList.tsx`, `U/kanban/BoardLabels.tsx` | M | Merge into a new section — Board |
| K03 Rapid card creation, drag, menu moves, assign-to-self and positional ordering | `U/kanban/NewCard.tsx`, `U/kanban/use-card-drag.ts`, `B/kanban.ts` | M | Merge into a new section — Board |
| K04 Card description, assignees, labels, priority, dates, estimate, checklist and concurrent edit detection | `U/kanban/CardDetail.tsx`, `B/lib/kanbanCards.ts`, `M/components/kanban/CardProperties.tsx` | L | Port and improve — open cards by stable URL and offer conflict comparison |
| K05 Text search and multi-select assignee, priority and label filters | `U/kanban/BoardToolbar.tsx`, `M/components/kanban/BoardFilters.tsx` | S | Port as-is |
| K06 Paged comments, edit/delete own comments, moderation and recent activity | `B/kanbanComments.ts`, `U/kanban/CardComments.tsx` | M | Port as-is |
| K07 Card file upload/removal and board-scoped download rights | `B/kanban.ts`, `B/files.ts`, `U/kanban/use-card-files.ts` | M | Port and improve — distinguish uploaded copies from permission-checked Drive links |
| K08 Persistent elapsed work timer, one per person and card, manager stop and automatic stops on archive/access change | `B/kanban.ts`, `B/lib/kanban.ts`, `U/kanban/CardSidebar.tsx` | M | Port as-is |
| K09 Card/board archive, read-only state, restore and confirmed permanent deletion with dependent cleanup | `B/kanban.ts`, `B/kanbanCleanup.ts`, `U/kanban/BoardDialogs.tsx` | M | Port as-is |
| K10 Personal GitHub access token entry, sealed storage, connection status and disconnect under Kanban | `B/kanbanGithub.ts`, `U/kanban/GithubBrowser.tsx` | M | Port and improve — replace pasted tokens with GitHub App OAuth, reconnect users, retire stored tokens and preserve card links |
| K11 Read-only personal repository, issue and pull request browser with state filters and paging on the web surface | `B/kanbanGithub.ts`, `U/kanban/GithubBrowser.tsx` | M | Merge into a new section — GitHub |
| K12 Paste GitHub links, attach a reference or create a linked card. Board readers see shared titles and URLs | `U/kanban/CardLinks.tsx`, `U/kanban/KanbanView.tsx`, `C/kanban.ts` | M | Port and improve — preview what becomes visible before sharing private metadata |
| K13 Shared Notes library, nested folders, breadcrumbs, moves, previews, unfiled/all views and separate grants | `B/workspaceNotes.ts`, `B/lib/workspaceNotes.ts`, `U/notes/NotesLibrary.tsx` | M | Merge into a new section — Notes |
| K14 Markdown editing, toolbar, keybindings, undo/redo, preview, explicit save and revision guard | `U/notes/NoteEditor.tsx`, `U/notes/use-undo-history.ts`, `B/workspaceNotes.ts`, `C/notes/` | L | Port and improve — persist unsaved drafts and show a three-way conflict view |
| K15 Named colored tags, assignment, filtering, management and removal | `B/workspaceNotes.ts`, `U/notes/NoteDialogs.tsx`, `M/components/notes/NoteTagManager.tsx` | S | Merge into a new section — Notes |
| K16 Local highlighting plus server prefix/word search and snippets over the newest 300 notes (`NOTE_SEARCH_SCAN_LIMIT`) | `B/workspaceNotes.ts`, `B/lib/workspaceNotes.ts`, `U/notes/use-notes.ts` | M | Port and improve — page all readable notes and disclose incomplete coverage |
| K17 Per-note snapshots, grouped line diffs, author and change history capped at 100 revisions (`NOTE_MAX_REVISIONS`) | `C/notes/types.ts`, `B/lib/workspaceNotesMutations.ts`, `B/workspaceNotes.ts`, `U/notes/NoteHistory.tsx` | M | Merge into a new section — Notes |
| K18 Archive, restore and permanent removal with background revision purge | `B/workspaceNotesCleanup.ts`, `B/workspaceNotes.ts`, `U/notes/NotesLibraryMenus.tsx` | M | Port as-is |

### Bots, runner and webhooks

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| T01 Bot member identity, badge, create, rename, language, enable/disable, restart and delete while preserving messages | `B/bots.ts`, `B/botSchema.ts`, `U/admin/bots/BotOverviewTab.tsx` | M | Port as-is |
| T02 Zero default grants, no everyone inheritance, selected-channel scope, forbidden admin rights and manager grant limits | `B/lib/botManagement.ts`, `B/lib/permissions.ts`, `U/admin/bots/BotPermissionsTab.tsx` | L | Port as-is |
| T03 TypeScript/Python templates, multi-file editor, limits, revision save and restart | `B/lib/botTemplates.ts`, `B/lib/botFiles.ts`, `U/admin/bots/BotCodeTab.tsx` | M | Port and improve — preserve user source, author new templates in Rust and separate save from deploy |
| T04 Write-only encrypted bot environment variables injected per process | `B/bots.ts`, `U/admin/bots/BotEnvironmentTab.tsx`, `infra/bot-runner/src/launcher.mjs` | M | Port as-is |
| T05 Hosted runner reconciles desired revisions, handles crashes/backoff, separates processes and limits resources | `infra/bot-runner/src/`, `I/bot-runner.Dockerfile`, `B/botRunnerHttp.ts` | L | Port and improve — opt-in Rust supervisor with explicit network policy. Isolated bot interpreters require a D5 ruling |
| T06 Install npm and pip dependencies from bot files during startup | `infra/bot-runner/src/deps.mjs` | L | Port and improve — resolve manifests at save/deploy into locked, content-addressed environments. Report build errors before activation and start offline |
| T07 Runner availability banner, lifecycle status and recent bounded stdout/stderr | `B/botRuntime.ts`, `infra/bot-runner/src/logs.mjs`, `U/admin/bots/BotLogsTab.tsx` | M | Port and improve — show deploy revision and redact known secrets |
| T08 Externally hosted bots, one-time token display, rotation, revocation and short-lived JWT exchange | `B/botHttp.ts`, `B/lib/botAuth.ts`, `U/admin/bots/BotTokenTab.tsx` | L | Port as-is |
| T09 Permission-filtered polling for message/reaction events, one-hour retention (`RETENTION_MS`), cursor, own-event filtering, ready/error handling and backoff | `B/botEvents.ts`, `packages/bot-sdk/src/poller.ts`, `packages/bot-sdk-python/src/aulora_bot/` | L | Port and improve — version the event contract and signal expired cursors |
| T10 TypeScript and Python helpers for channels, members, history, send, reply, edit, delete and reactions | `packages/bot-sdk/src/bot.ts`, `packages/bot-sdk-python/src/aulora_bot/bot.py` | L | Port and improve — test frozen legacy SDKs against a Rust compatibility bridge and author the new SDK in Rust |
| T11 SDK escape hatch calls arbitrary named Convex functions subject to authorization | `packages/bot-sdk/src/client.ts`, `packages/bot-sdk-python/src/aulora_bot/_http.py` | L | Cut — unbounded backend coupling. Publish supported operations and a retirement schedule |
| T12 MCP token creation, scope, bot selection, expiry, revoke, creator permission checks, audit and read tools | `B/botMcpTokens.ts`, `B/botMcpHttp.ts`, `B/lib/botMcpTools.ts`, `U/admin/bots/BotMcpSettings.tsx` | M | Port as-is |
| T13 MCP write tools create disabled bots, change files, environment and enabled state or restart bots | `B/lib/botMcpRun.ts`, `B/lib/botMcpTools.ts` | L | Port and improve — keep scoped draft create/edit. Require human approval of the exact revision and environment before deploy. No MCP activation or restart |
| T14 Channel-scoped incoming webhook creation, rename, move, secret rotation, deletion and audit | `B/webhooks.ts`, `B/webhookSchema.ts`, `U/admin/webhooks/` | M | Port as-is |
| T15 POST plain text via content or Slack-style text, enforce limits, suppress pings, label author and allow moderation | `B/webhookHttp.ts`, `B/webhookIngest.ts`, `B/lib/webhookAuth.ts` | M | Port as-is |

### Shared client experience and desktop

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| D01 Web home, connect, invite and isolated guest routes. Shell retains recent views and protects dirty editors | `W/router.tsx`, `U/chat/ChatSessionShell.tsx`, `W/lib/use-visited-views.ts`, `U/KeepAlive.tsx` | L | Port and improve — give every durable object a route, tab and restore policy |
| D02 Light, dark or system appearance, role contrast, reduced motion, shared controls and typography | `W/lib/theme.ts`, `packages/tokens/`, `packages/ui-web/`, `packages/ui-native/` | M | Port and improve — use Ember Loam dark tokens and design a matching light theme |
| D03 Personal left/right message alignment on the web surface | `U/chat/UserSettingsView.tsx` | S | Open — measure preference use and reading comfort in split panes |
| D04 Local bounded debug logs, caught errors, clear, copy/export and pre-login troubleshooting | `C/debug-log.ts`, `U/DebugLogsDialog.tsx`, `M/components/chat/DebugLogsSection.tsx` | M | Port and improve — include pane and sync state with explicit export redaction |
| D05 Rust Tauri 2 shell around the web client, native title bar, macOS vibrancy, fullscreen and window handling | `D/lib.rs`, `D/window.rs`, `U/DesktopTitleBar.tsx` | L | Port and improve — replace Tauri with GPUI, use solid surfaces and test window chrome, fullscreen, focus and multi-window restore |
| D06 Native menus, tray, close-to-background, quit, quick switcher, sidebar and connect shortcuts | `D/menu.rs`, `D/tray.rs`, `W/lib/use-desktop-shortcuts.ts` | M | Port and improve — add pane focus and tab shortcuts without hijacking editor keys |
| D07 Deep-link dispatch, window focus, external browser opening and native context menus | `D/deep_link.rs`, `D/commands.rs`, `U/DesktopBridge.tsx`, `U/DesktopContextMenu.tsx` | M | Port and improve — route internal object links to an existing tab |
| D08 Desktop OS notifications and dock/taskbar unread badge while the process runs | `D/commands.rs`, `W/lib/use-desktop-notifications.ts`, `W/lib/use-desktop-unread.ts` | M | Port as-is |
| D09 Native monitor/window picker, previews, capture permission settings and platform system audio | `D/capture.rs`, `D/capture_audio/`, `U/voice/DisplaySourcePicker.tsx` | L | Port and improve — qualify capture |
| D10 Draggable always-on-top call window with live speaker, controls, sizing and independent close | `D/pip_window.rs`, `D/pip_geometry.rs`, `U/voice/CallPipWindow.tsx` | L | Port as-is |
| D11 Desktop signed update checks, notices, release notes, download progress and restart. Linux Debian packages update manually | `D/updater.rs`, `U/UpdateSettings.tsx`, `U/ReleaseNotes.tsx` | L | Port and improve — deliver GPUI via the Tauri feed with the same signing key and install path. Distribute the Debian package verified against the signed release manifest through a signed apt repository with a dedicated `signed-by` keyring. Publish verification commands for all fresh desktop installers. Preserve WebView profile handoff and recovery files |

### Mobile-specific workflows

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| M01 Expo hub, swipe between conversation and members, dock, sheet dismissal, Android Back, haptics and keyboard avoidance | `M/components/chat/ChatHubPane.tsx`, `M/components/chat/SwipePanes.tsx`, `M/components/chat/BottomSheet.tsx`, `M/lib/haptics.ts` | L | Port and improve — move the sidebar into a drawer with a section switcher and preserve pane stacks on phones |
| M02 System appearance, scalable text, touch targets, motion handling and admin role-color repair | `M/lib/theme.ts`, `packages/ui-native/src/`, `M/components/admin/RoleColorsPage.tsx` | M | Port as-is |
| M03 Mobile search scopes for people, conversations and messages, with recent searches | `M/components/chat/SearchView.tsx`, `M/lib/search-ui.ts` | M | Port as-is |
| M04 Camera, photos, documents, clipboard intake, native previews, playback and share/save sheet | `M/lib/attachments.ts`, `M/components/chat/ComposerAttachMenu.tsx`, `M/components/chat/AttachmentView.tsx` | L | Port as-is |
| M05 Device pushes, local notification presentation, settings shortcut and persistent cross-server badges with target navigation | `M/lib/notifications.ts`, `M/lib/workspace-notifications.ts`, `M/lib/use-workspace-notifications.ts` | L | Port and improve — offer open-in-background for wakes from another workspace |
| M06 Native audio routing and Bluetooth fallback, camera controls and platform-dependent screen capture | `M/lib/voice/webrtc.ts`, `M/lib/voice/media-device-choices.ts`, `apps/mobile/modules/aulora-audio-route/` | L | Port and improve — rebuild audio routing and interruption handling. Camera and screen capture follow in 2.0, because 1.x has both |
| M07 iOS/Android call picture-in-picture and Android foreground call service with ongoing notification | `apps/mobile/modules/aulora-pip/`, `apps/mobile/modules/aulora-call-service/`, `M/providers/voice-provider-pip.ts` | L | Port and improve — keep calls going in the background, on Android with a service and its notification, and add PiP. Defer system calling integration, which 1.x doesn't have |
| M08 Touch board columns, long-press actions, move pickers and reorder buttons | `M/components/kanban/` | M | Merge into a new section — Board |
| M09 Read-first note view, pencil editor, remote-change notices, tags, preview and history | `M/components/notes/`, `M/lib/note-draft.ts` | M | Merge into a new section — Notes |
| M10 Fresh-install offline review workspace with mock chat, accessed through a reserved address | `apps/mobile/app/review-demo.tsx`, `M/lib/review-demo.ts` | M | Port and improve — make demo mode explicit and keep its data isolated |
| M11 TestFlight and Play distribution, store upgrade links and signed release builds | `.github/workflows/mobile-release.yml`, `.github/workflows/mobile-testing.yml`, `M/components/ClientVersionGate.tsx` | L | Port and improve — replace Expo in place through the same listings with unchanged iOS bundle ID, Android package name and signing identity. Verify profile import and recovery exports in Files or the Android document picker |
| M12 Runtime-matched Expo over-the-air JavaScript and asset releases | `apps/mobile/app.config.js`, `scripts/ci/mobile-ota.cjs`, `.github/workflows/mobile-ota.yml` | L | Cut — a native Rust binary needs the platform release path. Plan for slower emergency rollouts |

### Instance administration, encryption and licensing

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| O01 Owner overview of version, members, channels, devices, storage, files, license and last backup | `B/instance.ts`, `U/admin/instance/InstanceSections.tsx` | M | Port and improve — include worker health and last successful restore check |
| O02 UI toggles external providers and reports local status. Backend can toggle local login and protects the last method | `B/instance.ts`, `B/lib/env.ts`, `U/admin/instance/AuthSection.tsx` | M | Port and improve — add the missing local sign-in toggle and retain the last-method guard |
| O03 Environment catalog, source and locks, grouped write-only overrides, reset, redirect hints, auditing and deployment opt-out | `B/envOverrides.ts`, `B/lib/envCatalog.ts`, `U/admin/instance/EnvironmentSection.tsx` | L | Port and improve — split integration credentials from login settings and add validation probes |
| O04 Resend or SMTP configuration, sender settings, gateway and test delivery | `B/email.ts`, `B/lib/email.ts`, `I/smtp-gateway/`, `U/admin/instance/EmailSettingsSection.tsx` | M | Port and improve — require outgoing SMTP and test delivery for setup, verification and password recovery (D7) |
| O05 Total storage and per-upload limits with usage and backend enforcement | `B/instance.ts`, `B/files.ts`, `U/admin/instance/StorageSection.tsx` | M | Port as-is |
| O06 Relay enablement, URL and opaque server identity with deployment-held shared token | `B/instance.ts`, `B/lib/pushRelay.ts`, `U/admin/instance/PushRelaySection.tsx` | M | Port and improve — send a diagnostic wake and surface relay health |
| O07 Server-side string and binary envelopes, authorized decryption and bounded plaintext cache | `B/lib/sse.ts`, `B/lib/sealed.ts`, `B/files.ts` | L | Port as-is |
| O08 Local key derivation, external unwrap via Vault Transit, HTTP, AWS or GCP adapters, priming and version registry | `B/lib/ekm.ts`, `B/encryptionKeys.ts`, `I/vault/` | L | Port and improve — verify each provider, retain historical keys and report cold-start readiness |
| O09 Owner APIs report encryption status and active/retired versions without key material. Rotation is internal | `B/encryptionKeys.ts`, `B/instance.ts` | M | Port and improve — expose status in the panel and add recovery checks before rotation |
| O10 Minimum/recommended client versions and advertised call transport, PiP and auto-degrade switches | `B/server.ts`, `B/lib/env.ts`, `C/feature-flags.ts`, `B/schema.ts` | M | Port and improve — advertise LiveKit availability, disable calls when absent and enforce the cutover gate |
| O11 Commercial key activation/removal, signed installation-bound validation, periodic refresh, expiry and license status | `B/license.ts`, `B/licenseActions.ts`, `B/lib/licenseProof.ts`, `U/admin/instance/LicensePanel.tsx` | L | Port as-is |
| O12 Licensed human monthly activity counts, provisional/final reports and delivery retries surviving local key removal | `B/lib/licenseActivity.ts`, `B/licenseUsage.ts`, `B/licenseUsageActions.ts` | L | Port as-is |

### Installation, operations and releases

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| I01 Shell and PowerShell installers, prompts or automation, release selection, pinned images or local build, dry run and reusable environment | `install.sh`, `install.ps1`, `I/install/` | L | Port and improve — share one Rust installer core with Rust entry points per platform |
| I02 Compose provisioning for Postgres, MinIO, Convex, web, setup, persistent volumes and optional services | `I/docker-compose.yml`, `I/initdb/`, `I/setup/` | L | Port and improve — require SMTP, verify bridge import and publish service budgets, including LiveKit for calls |
| I03 Convex dashboard for deployment inspection and backend administration | `I/docker-compose.yml`, `I/README.md` | M | Cut — engine-specific UI. Supply Rust service health, job inspection and recovery commands |
| I04 Setup generates secrets, registers keys, deploys functions, initializes workspace and writes discovery | `I/setup/entrypoint.sh`, `I/setup/bootstrap.sh`, `I/setup/well-known.mjs` | L | Port and improve — make setup resumable and surface incomplete migrations |
| I05 Same-origin web/auth/API routing, proxy examples, long-lived sockets, download and integration routes, asset caching | `I/nginx/`, `I/proxy/`, `B/http.ts` | L | Port as-is |
| I06 Coolify deployment, persistent generated secrets and explicit API-triggered installation | `I/docker-compose.coolify.yml`, `B/lib/coolifyUpdates.ts`, `B/updates.ts` | L | Port as-is |
| I07 Nightly backup policy, manual request and recent status, size and location. UI records intent while the runner has its own schedule | `B/backups.ts`, `B/crons.ts`, `I/backup/entrypoint.sh` | M | Port and improve — make the worker claim UI requests and acknowledge completion by job ID |
| I08 One-off or scheduled deployment export including uploads, Postgres dump, encryption manifest, S3/MinIO delivery and local pruning | `I/backup/backup.sh`, `I/backup/backup-plan.mjs` | L | Port and improve — snapshot Postgres before the bucket, delay expired object deletion through backup retention and warn when all copies share a failure domain |
| I09 Operator-led isolated restore and validation of users, history and files with separate key recovery | `P/content/backups.md`, `I/backup/README.md` | L | Port and improve — automate a dry-run restore, verify artifact checksums and every referenced key and digest, then report discrepancies |
| I10 Release checks, clean-tree guard, download, restart, apply, auto mode and host watcher for owner controls | `I/update.sh`, `I/update/`, `B/updates.ts`, `U/admin/instance/UpdatesCard.tsx` | L | Port and improve — verify signed manifests and report each step from the host |
| I11 macOS login service installation/removal for the Docker updater | `I/update/service.mjs`, `I/update.sh` | S | Port as-is |
| I12 Backend-first deployment, engine recreation, health gates, installed stamp and web-only rollback | `I/deploy.sh`, `I/update/stage.mjs`, `I/update/rollback.mjs` | L | Port and improve — gate on application probes and rehearse data rollback separately |
| I13 Scheduled cleanup, role and attachment backfills, progress cursors and one-shot migration markers | `B/maintenance.ts`, `B/crons.ts`, `B/schema.ts`, `I/setup/entrypoint.sh` | L | Port and improve — expose progress, skipped rows and safe restart commands |
| I14 Release publishing, checksums, container and desktop artifacts, signing, version and stored-shape checks | `.github/workflows/release.yml`, `.github/workflows/desktop-release.yml`, `scripts/check-release.mjs`, `scripts/ci/check-schema-compat.mjs` | L | Port and improve — gate release on mixed-client tests, importer fixtures, signed manifests and the [D11 inventory](architecture.md#d11-license-inventory) |

### Public site and documentation

| Feature and current behavior | Source | Size | Verdict |
| --- | --- | --- | --- |
| P01 Static marketing, how it works, pricing, installation and platform-aware release/store downloads | `P/landing/`, `P/static/downloads.js` | M | Port as-is |
| P02 Separate scripted landing-page chat, threads, attachments, reactions and simulated calls | `P/static/demo.js`, `P/static/demo-view.js` | M | Cut — another imitation client will drift. Reuse the offline demo or show a guided tour |
| P03 Account-free guides, troubleshooting, privacy, licensing and notices with theme, navigation, search and copyable examples | `P/content/`, `P/scripts/build.mjs`, `P/static/search.js`, `P/lib/theme.mjs` | M | Port and improve — version the guides and add migration and provider setup paths |
| P04 Generated environment reference, filters, static build and documentation checks | `P/lib/env-reference.mjs`, `P/static/env-filter.js`, `scripts/check-docs.mjs` | M | Port and improve — derive settings and secret classification from the Rust config schema |

### Boundaries confirmed in code

- The main web router has home, connect, invitation and guest entry points. Scheduled, Transcripts, Board and Notes are views inside the signed-in shell. Local retention, the thread panel, the note list/editor pair and mobile hub tabs do not provide general document tabs or arbitrary split panes.
- Mobile has chat, calls, moderation, role color tools, Board and Notes. The dedicated scheduler, guest management, transcript library, GitHub browser and full admin panels are web/desktop surfaces. A guest badge on mobile does not imply native hosting controls.
- The guides describe a broader admin surface. `B/instance.ts` accepts a local sign-in switch, while `U/admin/instance/AuthSection.tsx` reports local status and builds its toggle payload from external providers. The owner overview returns encryption data, but `U/admin/instance/InstanceAdminPanel.tsx` has no Encryption tab. `B/workspaceNotes.ts` requires a note ID for history. No workspace-wide revision browser was found.
- Permission names alone do not establish a workflow. For example, `C/permissions.ts` declares ManageEmoji, but the schema and clients show reactions and a picker without a workspace emoji administration system.

### Grant plan for owner review

**Built as the default on 28 December 2026.** Q7 stays open, and the owner can change this. See [access control](../../rust/backend/src/access/README.md#grants-from-the-r16-plan).

Keep all mask values and override positions from `C/permissions.ts`. Import existing effective permissions first. Report changes separately and require explicit approval before activating new powers. Test existing moderator end-call access independently.

| Bit | Current behavior | Proposal |
| --- | --- | --- |
| 6 · `ManageEmoji` | No workspace emoji administration. | Retire and reserve. Import roles and allow/deny overrides with bit 6 set and clear. Assert identical masks, no new management power and unchanged picker and reaction access. |
| 16 · `EmbedLinks` | Links render without embeds. | Retire the unused grant and reserve its bit. Keep ordinary links. |
| 27 · `MuteMembers` | Only gates ending calls as a moderator, alongside `MoveMembers` in `B/calls.ts`. | Build moderator mute with explicit re-grant. Never remotely unmute a microphone. |
| 28 · `DeafenMembers` | No effect. | Retire and reserve. Keep self-deafen. |
| 29 · `MoveMembers` | Also permits ending a call, no actual move. | Retire moves and reserve. Preserve legacy end-call rights in a separate rule. |

## Removed features and rationale

The first six rows correspond to Cut verdicts. The remaining rows name losses within retained capabilities or removed proposals. They do not add Cut verdicts. D1, D6, D9, D13 and D15 settle solid surfaces, mesh retirement, the client transition and Drive access. Other changes are proposals. Preserve data and publish recovery instructions before ending access.

| Cut ID or affected behavior | Remove | Reason and transition |
| --- | --- | --- |
| T11 | Arbitrary named Convex SDK calls | Inventory deployed bots, migrate callers to a versioned API and publish the SDK bridge sunset. |
| M12 | Expo JavaScript OTA pipeline | Use signed platform releases. Plan for store review delays. |
| I03 | Convex dashboard | Keep for legacy recovery and replace routine use with Rust diagnostics. |
| R10 | Addons menu | Replace with section navigation. Retain settings and grants. |
| C06 | Legacy unscoped draft and IndexedDB outbox recovery notice | Export text through the bridge before reload. The 2.0 web client cannot recover unexported 1.x drafts or sends. Never attach old text to an account automatically. Preserve C05 offline sending. |
| P02 | Separate landing simulation | Use shared demo fixtures or a tour. |
| Whole-Drive browsing (removed proposal) | In-app My Drive and shared-drive browsing and search | D15 limits consent to individual files. Use Google Picker to add files, then show selected and app-created items. This avoids granting the server access to unrelated files. |
| Folders for files (never offered) | A tree of folders in the files section | Decided 28 December 2026: not in 2.0. A file is private or in a channel, and is shared with people. Search, "Recent" and "Shared with me" are on the first page instead. A folder that someone adds becomes one batch: its files lie beside each other, and those of the same name get their folder's name added. The apps' shared state could take folders later. |
| Pictures and PDFs without a connection (never offered) | Keeping them on the device for reading offline | Decided 28 December 2026: later. Text, tables, documents and slides up to 1 MB are kept, sealed. The app says of the others that they aren't. |
| Peer mesh (affects V05/V07) | Calls without LiveKit and direct fallback | D6 requires self-hosted LiveKit even for 1:1. Disable calls when absent. Publish bandwidth, cost and connectivity tests. |
| macOS vibrancy (affects D05) | Translucent window materials | Use solid surfaces only under Ember Loam. Preserve native window behavior. |
| Automatic execution (affects T05) | Automatic hosted bot startup | Make hosting opt-in. Import disabled, retain source and environments, require operator enablement and a ruling on interpreters. |
| Python service (affects H09) | Bundled Python transcriber | Switch to Rust after quality, latency, opt-out and protocol tests. Keep transcript history. Inference runtime choice remains open. |
| Legacy/pre-Rust client support (affects A04/A05) | 1.x workspace access after operator cutover | D9 guarantees a working replacement on every platform first. Keep update notices throughout 2.x and local bridge export. |
| Mixed-version access (affects A02–A05) | Access to a 1.x workspace from a 2.0 client, including a legacy web fallback | D13 keeps 2.0 clients on one protocol. Users who update before their operator lose access to that workspace until the server upgrades. Show the upgrade message and keep the profile for reconnection. |
| Advanced phone media (affects M06/M07) | The deferral of camera, screen capture and PiP was only a proposal. The owner wants every feature of 1.x in 2.0, so it no longer holds. System calling integration stays for later | Qualify sound first, also with the phone locked, then others' pictures, the own camera, PiP and sharing the phone's screen. If sharing from an iPhone can't be done well for 2.0, the owner decides on that one point. Browser guest join (H06) must work at cutover. |
| Direct deployment and credentials (affects T13/K10) | Direct MCP activation and pasted GitHub credentials | Keep draft tools with human deployment approval. Reconnect through OAuth and retire old credentials. |

## Gaps in the new scope

New work below is excluded from current-feature counts. The [delivery breakdown](architecture.md#audit-coverage-and-estimate-basis) budgets these additions alongside the retained audit IDs. D4 and D15–D17 govern Drive scope, pushes and historical cleanup. No Google Calendar or Drive client, schema or sync worker surfaced in this checkout. GitHub login and Google login authenticate the person to Aulora. Treat data access as a separate grant.

| Destination | Existing starting point and missing behavior | OAuth and server implications |
| --- | --- | --- |
| Feature rail and server switcher | Select the feature of the focused pane’s current tab. Keep workspace identity, badges, search, settings and call controls accessible across all seven features. Hide the desktop server list by default. Provide an accessible compact server rail on phones. | No new OAuth for navigation. Advertise section availability, operator configuration and account connection state separately. Check permissions again on open and on live changes. |
| Chat & Calls | Combine DMs, channels, thread inbox, active rooms and ringing. Let a user keep reading while a meeting uses the same media controls. | No provider OAuth. Route each command to a workspace, conversation and call generation. Define behavior for an incoming call while already connected. |
| Meetings | Reuse H01–H11 for agenda, lobby and follow-up. Add missing host controls to mute others, remove participants and lock entry with audited authorization. Include browser guest calls in the web release gate. Add an explicit link between a meeting, its sessions, permitted transcripts and notes. Decide reminders, attendance, recurrence and RSVPs. | Local meetings need no OAuth. Use Calendar consent only for external synchronization. Persist stable meeting/occurrence IDs, idempotent jobs and meeting-to-call associations. Never infer transcript access from attendance or send guest secrets to calendars by default. |
| Board and Notes | Promote both addons, open cards and notes independently and link them to chats or meetings. Keep personal member notes private. | No OAuth for local objects. Store typed references, check access at render time, avoid leaking private titles and handle deleted targets. GitHub and Drive references follow their own grants. |
| GitHub | Lift K11 out of Kanban, add a standalone repository and issue/PR detail view across clients. Keep linking to Board. Start with lists, diffs and comments. Defer reviews and state changes. | Use operator-registered GitHub App user authorization separate from sign-in. Store per-user grants and any installation mapping, scope caches by accessible repo, handle pagination, revocation and rate limits. Background updates would need verified inbound events or polling. |
| Calendar with Google Calendar | Add calendar selection, day/week/month and agenda views, time zones, recurring events and exceptions. Project local Meetings once. Start with single-event writes. Define cancellation and RSVP ownership. | Separate read and write consent. Persist external calendar, event and occurrence IDs, sync cursors and revision markers. Handle revoked shares, deletions, full resync, retries, provider outages and DST. Make polling available for servers without public callbacks. |
| Google Picker (D4/D15) | Show picked and app-created files, previews and grant state. List all affected personal and workspace links before disconnect. Re-Pick expected IDs on reconnect and verify each with `files.get`. | Isolate the [Drive and Picker client](architecture.md#google-picker-and-per-file-grants) in its own project with only `drive.file`. Require 40/40 [M0f Picker cases](architecture.md#m0-provider-prototype), refreshed grants, revoke and reconnect, denied unselected controls and no token exposure. |
| In-app Google editors | Edit Docs, Sheets and Slides in Drive without conversion. Live cursors only in Yrs-backed Aulora Notes. Google exposes no corresponding cursor feed. | [Write rules](architecture.md#documents-inside-aulora) use Docs `targetRevisionId` merge, Sheets last-writer-wins without preconditions and Slides `requiredRevisionId`. Test concurrent edits and recovery. |
| Office and PDF (D12/D15) | Import authorized bytes, edit DOCX, XLSX and PPTX, annotate and export PDFs. Preserve the source. | Budget 42–67 M4 weeks for [fidelity](architecture.md#office-and-pdf-fidelity-workstream) and [server revisions](architecture.md#authoritative-office-and-pdf-revisions). Use one guarded transaction for saves, imports and resolutions. Require 10/10 save races, sibling alerts, subscriber events, replay, crash recovery, staging and GC races, verified restore, 20/20 LibreOffice and Excel results and all three smoke tests. |
| Other picked files | Import CSV, text, Markdown, code and images before editing. Save edits in the same Aulora log. | Import-only in 2.0. Verify no outbound Drive writes. |
| Linked Office and PDF sync (D15/D16) | Use one named writer per pair across grants. Pull between matching metadata reads without pins. Recheck before the final chunk and push in place. In `P → B → U → C`, establish U, capture B off P, then process C from U. Start a new capture branch per push. Record observed IDs across syncs, report gaps without copies and audit recovery or acknowledgement. | At Checkpoint C require [same-ID round trips](architecture.md#two-way-drive-sync), zero pull pin growth, windows by payload size, 10/10 exact captures by Aulora alone and [8/8 gap fixtures](architecture.md#gap-reasons-and-fault-fixtures) per drive type in both M0d and M0f. Verify later heads, consecutive pushes, live final-chunk commit and shared-drive calls. Independent history retrieval measures residual risk only. |
| Drive history and notices (D16/D17) | Before linking and during sync show history depth, unpinned count and pin headroom. Request new pins only while the pinned count, a lower bound, is below 180. Reusing an existing pin needs no slot. Warn that at 100 unpinned revisions the next upload may purge history early. Before linking disclose possible undetectable loss and that each capture permanently keeps one old Drive version pinned, using one of the file’s 200 pin slots and its Drive storage. Aulora keeps its own copy and never removes versions from Drive history. Notify editors and mapped authors in Aulora’s inbox with one notice per push branch, listing every capture and showing any gap as a line inside it. A gap without a capture sends its own notice. Audit fallback to the grant holder or link owner for missing identity or delivery failure. | At Checkpoint C require both warning displays in fixture (f) on both drive types in M0d and M0f. Test [pin ownership and cleanup](architecture.md#historical-capture-and-gaps), including concurrent external pinning during a lost acknowledgement. Count `unattributed` pins against capacity and never delete them. Verify both mapped authors’ notices on success. Fail a mapped delivery and verify fallback without duplicates after restart. Audit terminal failure if nobody is reachable. Test ledger-based omission detection after restart. |
| Diverged links | Only pre-push divergence freezes the pair and pauses ordinary pushes. Chain both branches independently and remind editors. Update one conflicted copy with the same pre-check, post-check and capture rules. Choosing **Keep both** forks a new Aulora file. | Test competing copy edits, equivalent access, expiry and revocation. Block unsafe delivery. One guarded resolution job updates the original, retains or renames the copy, suppresses echoes and advances the pair only on verified convergence. Test interruption and replay. |
| First-class tabs | Independent resource routes, open/reorder/close/reopen, scroll and draft restoration, unsaved changes and notification targeting. | No new OAuth. Namespace local state by server and account. Persist only safe resource descriptors if sync is requested. Revalidate on restore and release inactive subscriptions. |
| Split screen | A recursive binary split tree with up to four tabbed leaves per window. Support independent histories, focus, shortcuts, drag between panes and a single visible leaf on phones. | No new OAuth. Share one authenticated connection per account, deduplicate streams and media, bound live windows and track visibility per pane. Reject cross-account drops. |

**Shared connection service.** Let operators configure provider clients and register callbacks for their public origin. Bind state, PKCE and return routing to the initiating account and workspace. Seal refresh credentials separately from login sessions, keep Drive consent isolated from other grants, serialize renewal and support disconnect, deletion, audit and re-consent. Keep provider data out of shared indexes and logs. Validate provider policies, quotas and embedding feasibility in a dedicated prototype before promising coverage.

## Platform release matrix

**Pending owner approval.** D9 requires a working client on every platform. This proposal defines what to test on each. D4 remains mandatory across macOS, Windows and Linux. **R** means required for 2.0 wherever configured and authorized, **D** means proposed deferral beyond 2.0 and **U** means unsupported on that client. The web column covers signed-in use except the guest row. An Android fallback inherits the Android column.

| Capability | Desktop | iOS | Android | Web |
| --- | --- | --- | --- | --- |
| Profiles, login, D7 recovery, roles, chat, search, files and push or desktop alerts | R | R | R | R |
| Board, Notes editing and history, GitHub browser and Calendar | R | R | R | R |
| Google Picker, linked file previews, sync status and conflict notices | R | R | R | R |
| Whole-Drive browsing and search inside Aulora | U | U | U | U |
| Google Docs editing | R | D | D | D |
| Google Sheets editing | R | D | D | D |
| Google Slides editing | R | D | D | D |
| DOCX editing and guarded Aulora save | R | D | D | D |
| XLSX editing and guarded Aulora save | R | D | D | D |
| PPTX editing and guarded Aulora save | R | D | D | D |
| PDF annotation, guarded Aulora save and export | R | D | D | D |
| Image crop and rotation, text, Markdown, CSV and code file editing | R | D | D | D |
| Meeting agenda, scheduling, join, waiting room and capture notice/opt-out | R | R | R | R |
| Host admit, deny, mute, remove, lock, guest links and transcription controls | R | D | D | R |
| Transcript library, corrections and summaries | R | D | D | R |
| Account-free guest lobby and calls | U | U | U | R |
| Member moderation and role colors | R | R | R | R |
| Full workspace administration, instance controls, licensing and backups | R | D | D | R |
| Bot messages, badges and webhook posts | R | R | R | R |
| Bot management, source, deployment approval, MCP and webhook settings | R | D | D | R |
| LiveKit foreground audio, mute, routing, reconnect and seat takeover | R | R | R | R |
| Camera, video playback in calls and network degradation | R | R | R | R |
| Camera effects | R | D | D | R |
| Screen sharing, receiving shares and call PiP | R | R | R | R |
| Sharing a single window | R | U | U | R |
| Native system audio capture | R | D | D | U |
| Browser tab sharing with sound where supported | U | U | U | R |
| Calls that go on when the phone is locked or another app is in front | U | R | R | U |
| OS call integration, such as CallKit | U | D | D | U |
| Peer mesh and calls without LiveKit | U | U | U | U |

The server runs two-way sync independently of open clients. The desktop editor handles conflict resolution. Other clients show delivery status and direct users to desktop for resolution.

The [platform estimates](architecture.md#m6-m8-and-m9-work-breakdown) put M9 at **48–86 person-weeks for GPUI web** or **71–120 for Leptos**. Each includes the 12–20 week Wasm LiveKit SDK once, plus call views, V11 noise suppression, V13 segmentation and blur pending Q1, V15 browser PiP and seat takeover. The [required 2.0 floors](architecture.md#milestones-through-release) are **397–669 person-weeks** and **420–703** respectively before the maintenance reserve. Both include 1–2 weeks for the M0 Drive gate and project registration and 11–18 weeks for M4 Drive sync. Freeze the [D10 mapping and week ranges](architecture.md#d10-pace-rule) before M0a and verify both digests at Checkpoint A.

The bot runner, SDK compatibility and webhooks are server responsibilities in M5. Q2 and Q4 govern interpreter distribution and compatibility. Q16 is answered. Record approval or changes and reprice the affected platform milestones before treating this matrix as a release gate.

## Rewrite risks and acceptance gates

### 1. Moving data without changing who can read it

The database belongs to a self-hosted Convex deployment on Postgres. Its application schema, Better Auth component and object storage form one recovery set. See `B/schema.ts`, `B/botSchema.ts`, `B/webhookSchema.ts`, `B/convex.config.ts`, `B/maintenance.ts`, `I/backup/backup.sh` and [the upgrade guide](../convex/README.md).

**Rehearse v1.9.1 with synthetic identities in M0.** This is an engineering fixture. D8 supports production import only from the final 1.x bridge. Test older and skipped releases by upgrading to the bridge first. Refuse direct imports from earlier manifests. Test bridge candidates at M2 and M5 and the final version at M10.

1. Record source revision, engine, migrations, environment and key versions. Take a consistent export including file storage, a Postgres dump and an independent protected copy of deployment configuration and keys. Verify the export includes required Better Auth component data. Rehearse isolated recovery before touching live writes.
2. Import into staging with stable legacy-ID mappings, transaction checkpoints, idempotent batches and rejected-row reports. Preserve auth subjects and verified identities, legacy and multiple owners, workspace description, 64-bit masks, overrides, permanent and temporary bans with reason and expiry, private memberships, thread roots, tombstones, pins, attachment ownership, revisions, bot identities, webhook hashes, license identity and pending reports.
3. Test local and linked-provider identity recovery. Inventory Better Auth `twoFactor()` enrollments and recovery state even though clients lack UI. Block access pending verified recovery or re-enrollment for incompatible hashes or factors. Never silently downgrade protection. A14 is an invite challenge. Test the new D7 flows independently with an SMTP test inbox, including failed delivery, expired links, single-use backup codes and reset with TOTP still active.
4. Rebuild derived membership and search indexes from authorized data. Respect existing migration markers, inspect skipped file references and preserve historical mention markers without guessing from today's permissions. Drain active calls. Recreate durable jobs once and expire ephemeral signals, presence and native handoffs.
5. Compare counts, references, timestamps, decrypted message body, attachment and thumbnail digests, and old/new allow and deny decisions, including before and after ban expiry. Simulate reconnect after missed events, lost acknowledgements and access removal. Require identical authorized state with no duplicate sends. Interrupt and resume the bridge import. Freeze writes for final reconciliation. Keep the source read-only until acceptance. Define recovery for writes made after cutover before reopening.

### 2. Encryption and key recovery

Aulora trusts the server to open content for authorized users. Routing metadata remains readable. Clients also receive plaintext. This is server-side encryption at rest. The key-version registry and encryption manifest contain no recovery keys. Treat raw database dumps as sensitive because they may also include deployment configuration.

- Match `B/lib/ekm.ts` exactly. Local derivation uses a base64-decoded 32-byte `AULORA_ENCRYPTION_KEY` or legacy UTF-8 `INSTANCE_SECRET`, then HKDF-SHA256. External modes unwrap a wrapped key and prime memory. Verify access to every historical root after a cold restart. The AWS adapter expects an injected signing fetch. Registration of a version does not preserve key bytes.
- Reproduce `B/lib/sse.ts` string envelopes and binary headers. The second derivation uses workspace salt (default `default`), version and scope. AES-256-GCM authenticates the scope, version and record context. Messages bind to the channel ID. File bytes bind to the original upload ID retained in `sealedStorageId`, thumbnails to that ID plus `:thumb`. The encrypted blob lives at `storageId`. Retain those exact contexts through ID remapping.
- Generate synthetic interoperability vectors with the old implementation for text, files, notes, bot secrets and multiple versions. Test wrong keys, changed IDs, tampering and legacy unsealed rows separately. Stop on authentication failure. Re-seal only after verified reads, with resumable progress and a tested rollback. Keep old keys until their backups expire.

### 3. Mixed clients and the live protocol

Follow the [release policy](../releases.md), [discovery and version gate](architecture.md#discovery-and-version-gate) and [cutover contract](architecture.md#cutover-contract). Maintain 1.x with security fixes only until all D9 clients work. The [schedule](architecture.md#milestones-through-release) allows one day a week for this work by the sole maintainer.

- At M2 verify that strict API 1 discovery retains `convexUrl`. Rust clients use `/.well-known/aulora-v2.json` and same-origin `/v2/sync`. Capture and replay sanitized protocol fixtures from the bridge and oldest supported client, pinning each resolved `convex` version. Budget 2–4 weeks for the legacy adapter. Test fresh 1.x Connect, malformed contracts and rejected legacy commands. On confirmed 1.x servers require the D13 message, no workspace connection or browser fallback, profile retention and successful fresh login after upgrade.
- At M5 rehearse an offline saved profile reconnecting after cutover without Connect. Test the original Convex host and a separate alias. The read-only adapter must deliver `server:publicConfig` with `features` and minimum 2.0.0 throughout 2.x. Require HTTP 401 from legacy `/api/auth/get-session` and `/api/auth/convex/token` so stale credentials clear and the update screen appears without a retry loop. No 1.x workspace access survives on the migrated server.
- Exercise [in-place client replacement](architecture.md#client-replacement-during-cutover), skipped native bridge launches, profile recovery and local export with explicit archive destinations. Verify browser export through the bridge before reload and zero automatic resubmissions. Test the Debian package verified against the signed release manifest via the signed apt repository. Require apt to reject invalid metadata signatures and package hash mismatches, and the Tauri updater to reject invalid updates. For fresh desktop installs prove the documented verification commands fail closed. Test OS rejection only where macOS notarization or Windows Authenticode policy enforces it.
- At M10 publish the breaking marker, release notes, minimum versions and migration steps. Recommend the bridge first, drain authorized queued writes, freeze sockets and jobs, then set `AULORA_MIN_CLIENT_VERSION=2.0.0` on the old server before switching. Keep uncertain writes for export and explicit resubmission. Never replay them automatically. Verify every platform, including guest join, before reopening. Existing `I/deploy.sh --rollback` restores only the web image. Reconcile post-switch writes before any data rollback.

### 4. Bots and the meaning of all-Rust

Keep application code and the supervisor in Rust. Treat the TypeScript and Python SDKs as external compatibility clients. Existing user programs still need interpreters. Until the owner approves bot interpreters, plan for externally hosted programs and source export. A Rust SDK by itself cannot run existing programs.

Freeze fixtures for `/bots/token`, JWT renewal, Convex HTTP calls, 64-bit values, `botEvents:poll`, error shapes, visibility changes and revocation. Test both old SDKs against a separate, time-limited bot API bridge and new adapters against the versioned API. Inventory raw calls before retiring T11. Rebuild T06 manifests and test offline startup. Permit scoped MCP drafts, then verify a human approves the exact revision deployed. Preserve token hashes, runner signing identity or a documented rotation, sealed environment values and bot ID continuity. Disable automatic relaunch during import to prevent duplicate sends.

### 5. Media, fan-out and self-hosting limits

- Run the D6 operator cost and bandwidth benchmark for two and eight participants, including TURN. Verify calls stay disabled without LiveKit. Test desktop and browser audio/video, guest join, foreground phone audio, seat takeover and transcript opt-out. For [self-hosted LiveKit](https://docs.livekit.io/frontends/reference/tokens-grants/), cap room grants at ten minutes, refuse reissue on access loss and call `RemoveParticipant` or `UpdateParticipant`. Issued tokens can still rejoin. Test stale and refreshed tokens against the [media plan](architecture.md#voice-video-and-meetings).
- Preserve bounded live tails, cursor paging and scoped presence. Measure a busy channel and a large archive with two and four visible leaves, background workspaces and reconnecting devices. Track latency, memory, bytes, retries and subscription count. Compare Postgres NOTIFY contention with coalescing and polling. Test multi-stream lock order and expired operation receipts against the [sync contract](architecture.md#realtime-and-offline-behavior). Verify hidden tabs release resources and that an unsaved note survives eviction.
- Delivery retries can duplicate external wakes and continuation failure can miss recipients. Test crashes, expired claims and partial device failures. Keep notifications content-free and deduplicate by workspace and event. Protect the installation ID and pending commercial reports across restores, including rehearsals that must never send real notifications or billing reports.

## Open questions for the product owner

Q5 closed under D15. Picker and selected-file access are required in M0f. Keep the original question IDs for cross-references.

- **Q1** Which inference runtimes, if any, may ship for transcription and local effects?
- **Q2** May operators run isolated bot interpreters in the distribution? Which languages?
- **Q3** What downtime and local recovery windows are acceptable for the bridge migration?
- **Q4** Which bots need SDK bridge support, for how long, and are the six proposed cuts and opt-in runner acceptable?
- **Q6** Should desktop and web include self-service account deletion for members and nonmembers, as mobile does?
- **Q7** Approve the R16 plan to build moderator mute, retire the emoji management, move, remote deafen and embed grants, and preserve legacy end-call rights and bit positions?
- **Q8** After opt-in usage research, should V12 Hush stay for nearby-voice privacy? Should D03 message alignment stay for reading comfort? Evaluate these independently.
- **Q9** Which disabled sections should remain discoverable with setup guidance?
- **Q10** Which meeting recurrence, reminder, attendance and RSVP workflows must launch, and who can read follow-up notes?
- **Q11** Which calendar controls linked event cancellations and RSVP changes?
- **Q12** Which external key providers must work at launch, and who is responsible for recovering historical keys?
- **Q13** How long can offline caches remain readable without reauthorization?
- **Q14** Which regions and storage policies are allowed for provider data, including Aulora imports and backups?
- **Q15** Who can authorize sending transcripts to external summary services?
- **Q16** Answered: no. Calls on phones get everything that 1.x has, [one part after the other](ios-client.md#calls): sound that goes on when the phone is locked, others' cameras and shared screens, the own camera, PiP, and sharing the phone's screen. Only system calling such as CallKit comes later.
- **Q17** If the Android JNI spike fails, which fallback should be approved and re-estimated?
